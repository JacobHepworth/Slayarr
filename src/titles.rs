//! Films as the Radarr API describes them, and what the series resources share with them.
use super::*;
use rusqlite::OptionalExtension;

/// Everything TMDB says about a title that is kept or shown, from its answer.
pub fn credits_of(v: &Value) -> Value {
    let list = |all: &Value| -> Vec<Value> {
        all.as_array().into_iter().flatten().filter_map(|k| k["name"].as_str()).take(100).map(|s| json!(s)).collect()
    };
    let films = &v["keywords"]["keywords"];
    let trailer = v["videos"]["results"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| t["site"] == "YouTube" && t["type"] == "Trailer")
        .map(|t| t["key"].clone());
    let premiere = v["release_dates"]["results"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|area| area["release_dates"].as_array().into_iter().flatten())
        .filter(|r| r["type"] == 1)
        .filter_map(|r| r["release_date"].as_str()?.get(..4)?.parse::<i64>().ok())
        .min()
        // Only a year that differs says anything.
        .filter(|y| v["release_date"].as_str().and_then(|d| d.get(..4)).is_some_and(|own| own != y.to_string()));
    json!({
        "keywords":list(films),"website":v["homepage"].as_str().filter(|s| !s.is_empty()),"trailer":trailer,
        "studio":v["production_companies"][0]["name"],"popularity":v["popularity"],"vote":v["vote_average"],"votes":v["vote_count"],
        "premiere":premiere
    })
}
/// TMDB's lists name the genres of a film by number.
const GENRES: [(i64, &str); 19] = [
    (28, "Action"), (12, "Adventure"), (16, "Animation"), (35, "Comedy"), (80, "Crime"), (99, "Documentary"), (18, "Drama"),
    (10751, "Family"), (14, "Fantasy"), (36, "History"), (27, "Horror"), (10402, "Music"), (9648, "Mystery"), (10749, "Romance"),
    (878, "Science Fiction"), (10770, "TV Movie"), (53, "Thriller"), (10752, "War"), (37, "Western"),
];
/// What one of TMDB's lists says about a film, under the names that its metadata has here.
pub fn brief(v: &Value) -> Value {
    let named = |id: &Value| GENRES.iter().find(|g| id.as_i64() == Some(g.0)).map(|g| g.1);
    json!({
        "summary":v["overview"],"poster":v["poster_path"],"backdrop":v["backdrop_path"],"original":v["original_title"],"language":v["original_language"],
        "vote":v["vote_average"],"votes":v["vote_count"],"popularity":v["popularity"],"genres":v["genre_ids"].as_array().into_iter().flatten().filter_map(named).collect::<Vec<_>>()
    })
}
/// The title used for sorting: no punctuation and no article in front.
pub fn sort_title(title: &str) -> String {
    let plain: String = title.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '_').collect();
    let mut words: Vec<_> = plain.split_whitespace().collect();
    if words.len() > 1 && ["a", "an", "the"].iter().any(|a| words[0].eq_ignore_ascii_case(a)) {
        words.remove(0);
    }
    words.join(" ").to_lowercase()
}
/// Posters and backdrops. Those of library titles are also served here.
pub fn images(app: &str, id: Option<i64>, poster: &Value, backdrop: &Value) -> Value {
    [("poster", poster), ("fanart", backdrop)]
        .into_iter()
        .filter_map(|(kind, image)| {
            let leaf = image.as_str().filter(|s| s.starts_with('/') && !s.contains(".."))?;
            let remote = format!("https://image.tmdb.org/t/p/original{leaf}");
            let own = id.map_or_else(|| remote.clone(), |id| format!("{}/{app}/MediaCover/{id}/{kind}.jpg", url_base()));
            Some(json!({"coverType":kind,"url":own,"remoteUrl":remote}))
        })
        .collect()
}
/// Names from TMDB other than the title itself.
pub fn alternate(metadata: i64, titles: &Value) -> Value {
    let row = |(n, title): (usize, &str)| {
        json!({"id":metadata*100+n as i64,"sourceType":"tmdb","movieMetadataId":metadata,"title":title,"cleanTitle":episode::clean(title)})
    };
    titles.as_array().into_iter().flatten().filter_map(Value::as_str).enumerate().map(row).collect()
}
/// The original leaves out what is not known.
pub fn prune(row: &mut Value) {
    if let Some(fields) = row.as_object_mut() {
        // Radarr gives this one also when there is none.
        fields.retain(|k, v| !v.is_null() || k == "wikidataId");
    }
}
pub fn size(path: &str) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}
fn status(cinema: Option<&str>, home: Option<&str>, db: &Connection) -> Result<String> {
    Ok(db
        .prepare_cached("SELECT CASE WHEN coalesce(date(?2),date(?1,'+90 days'))<=date('now') THEN 'released' WHEN date(?1)<=date('now') THEN 'inCinemas' ELSE 'announced' END")?
        .query_row([cinema.filter(|s| !s.is_empty()), home], |r| r.get(0))?)
}

pub struct Films<'a> {
    db: &'a Connection,
    formats: policy::Profiles,
    language: i64,
    country: String,
}
impl<'a> Films<'a> {
    pub fn load(db: &'a Connection, language: Option<i64>) -> Result<Self> {
        Ok(Self {
            db,
            formats: policy::Profiles::load(db)?,
            language: match language.filter(|n| *n > 0) {
                Some(n) => n,
                None => preferences::info_language(db, false)?,
            },
            country: preferences::country(db)?,
        })
    }
    /// The title in the chosen language, given the usual one.
    fn title(&self, body: &Value, usual: &str) -> String {
        let other = if self.language == preferences::ORIGINAL {
            &body["original"]
        } else {
            // A regional variety builds on the language itself.
            let code = languages::iso(self.language).filter(|_| self.language != 1).unwrap_or_default();
            [code, code.split('-').next().unwrap_or_default()].iter().map(|code| &body["names"][code]).find(|name| !name.is_null()).unwrap_or(&Value::Null)
        };
        other.as_str().filter(|s| !s.is_empty()).unwrap_or(usual).to_owned()
    }
    /// What TMDB says, for a film with or without a place in the library.
    pub fn describe(&self, row: &mut Value, stored: &str, body: &Value, id: Option<i64>) {
        let (name, year) = folders::dated(stored);
        let title = self.title(body, name);
        if row["year"].as_i64().unwrap_or(0) == 0 {
            row["year"] = json!(year.parse::<i64>().unwrap_or(0));
        }
        let tmdb = row["tmdbId"].as_i64().unwrap_or(0);
        let language = body["language"].as_str().and_then(languages::of_code).unwrap_or(1);
        let mut ratings = json!({});
        if let Some(value) = body["vote"].as_f64() {
            ratings["tmdb"] = json!({"votes":body["votes"].as_i64().unwrap_or(0),"value":value,"type":"user"});
        }
        let list = |v: &Value| if v.is_array() { v.clone() } else { json!([]) };
        for (key, value) in [
            ("sortTitle", json!(sort_title(&title))),
            ("cleanTitle", json!(episode::clean(name))),
            ("title", json!(title)),
            ("originalTitle", body["original"].clone()),
            ("originalLanguage", languages::lang(language)),
            ("alternateTitles", alternate(id.unwrap_or(0), &body["titles"])),
            ("secondaryYear", body["premiere"].clone()),
            ("secondaryYearSourceId", json!(0)),
            ("images", images("radarr", id, &body["poster"], &body["backdrop"])),
            ("website", body["website"].clone()),
            ("youTubeTrailerId", body["trailer"].clone()),
            ("studio", body["studio"].clone()),
            ("runtime", json!(body["runtime"].as_i64().unwrap_or(0))),
            ("imdbId", body["imdb"].clone()),
            ("wikidataId", body["wikidata"].clone()),
            ("titleSlug", json!(tmdb.to_string())),
            ("certification", body["ratings"][self.country.as_str()].clone()),
            ("genres", list(&body["genres"])),
            ("keywords", list(&body["keywords"])),
            ("ratings", ratings),
            ("popularity", json!(body["popularity"].as_f64().unwrap_or(0.0))),
        ] {
            row[key] = value;
        }
        if let Some(id) = body["collection"]["id"].as_i64() {
            row["collection"] = json!({"title":body["collection"]["name"],"tmdbId":id});
        }
    }
    fn stored(&self, tmdb: i64) -> Result<Value> {
        let body = self
            .db
            .prepare_cached("SELECT body FROM metadata WHERE kind='movie' AND tmdb=?")?
            .query_row([tmdb], |r| r.get::<_, String>(0))
            .optional()?;
        Ok(serde_json::from_str(body.as_deref().unwrap_or("{}"))?)
    }
    /// Complete the row of a film in the library.
    pub fn complete(&self, row: &mut Value) -> Result<()> {
        let id = row["id"].as_i64().context("Missing film")?;
        let title = row["title"].as_str().unwrap_or_default().to_owned();
        folders::describe(self.db, row, false)?;
        let body = self.stored(row["tmdbId"].as_i64().unwrap_or(0))?;
        self.describe(row, &title, &body, Some(id));
        if health::gone(self.db, "movie", row["tmdbId"].as_i64().unwrap_or(0))? {
            row["status"] = json!("deleted");
        }
        let times: Option<(Option<String>, Option<String>)> = self
            .db
            .prepare_cached("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',added,'unixepoch'),strftime('%Y-%m-%dT%H:%M:%SZ',searched,'unixepoch') FROM title_times WHERE media_id=?")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let (added, searched) = times.unwrap_or_default();
        row["added"] = json!(added.unwrap_or_else(|| UNKNOWN_TIME.into()));
        row["lastSearchTime"] = json!(searched);
        let file = compat::file(self.db, &self.formats, false, id)?;
        let bytes = file.as_ref().map_or(0, |f| size(f["path"].as_str().unwrap_or_default()));
        row["sizeOnDisk"] = json!(bytes);
        row["statistics"] = json!({
            "movieFileCount":file.is_some() as i64,"sizeOnDisk":bytes,
            "releaseGroups":file.iter().filter_map(|f| f["releaseGroup"].as_str()).collect::<Vec<_>>(),
            "movieFileQualities":file.iter().map(|f| f["quality"]["quality"].clone()).collect::<Vec<_>>()
        });
        row["movieFile"] = json!(file);
        prune(row);
        Ok(())
    }
    /// A film that was looked up.
    pub fn found(&self, answer: &Value, row: &mut Value, stored: &str, body: &Value) -> Result<()> {
        let id = row["id"].as_i64();
        self.describe(row, stored, body, id);
        let [cinema, digital, physical] = availability::dates(answer);
        let home = digital.into_iter().chain(physical).min();
        let cinema = cinema.or_else(|| answer["release_date"].as_str().filter(|_| home.is_none()));
        row["status"] = json!(status(cinema, home, self.db)?);
        for (key, day) in [("inCinemas", cinema), ("digitalRelease", digital), ("physicalRelease", physical)] {
            row[key] = json!(day.filter(|d| d.len() == 10).map(|d| format!("{d}T00:00:00Z")));
        }
        row["remotePoster"] = row["images"].as_array().into_iter().flatten().find(|i| i["coverType"] == "poster").map_or(Value::Null, |i| i["remoteUrl"].clone());
        row["folder"] = json!(folders::unlisted_film(self.db, stored, row["tmdbId"].as_i64())?);
        row["monitored"] = json!(false);
        row["minimumAvailability"] = json!("released");
        row["isAvailable"] = json!(row["status"] == "released");
        row["hasFile"] = json!(false);
        row["movieFileId"] = json!(0);
        row["qualityProfileId"] = json!(0);
        row["tags"] = json!([]);
        row["added"] = json!(UNKNOWN_TIME);
        if let Some(id) = id {
            // One that is already in the library is shown as it is there.
            let (folder, poster) = (row["folder"].take(), row["remotePoster"].take());
            *row = compat::read(self.db, &format!("/radarr/api/v3/movie/{id}"))?;
            row["folder"] = folder;
            row["remotePoster"] = poster;
        }
        row["isExcluded"] = json!(exclusions::holds(self.db, false, row["tmdbId"].as_i64(), None)?);
        prune(row);
        Ok(())
    }
    /// A film that a list names, given what the list says about it. The library knows more about its own.
    pub fn listed(&self, tmdb: i64, title: &str, air: &str, listed: &Value) -> Result<Value> {
        let own: Option<[Option<String>; 3]> = self
            .db
            .prepare_cached("SELECT f.cinema,f.digital,f.physical FROM details d LEFT JOIN films f ON f.media_id=d.media_id WHERE d.provider='tmdb' AND d.series IS NULL AND d.external_id=?")?
            .query_row([tmdb], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?]))
            .optional()?;
        let mut body = self.stored(tmdb)?;
        for (key, value) in listed.as_object().into_iter().flatten() {
            if body[key].is_null() {
                body[key] = value.clone();
            }
        }
        let mut row = json!({"tmdbId":tmdb,"year":air.get(..4).and_then(|y| y.parse::<i64>().ok())});
        self.describe(&mut row, title, &body, None);
        row["isExisting"] = json!(own.is_some());
        row["isExcluded"] = json!(exclusions::holds(self.db, false, Some(tmdb), None)?);
        let [cinema, digital, physical] = own.unwrap_or_default();
        let home = digital.iter().chain(&physical).min().cloned();
        let cinema = cinema.or_else(|| (home.is_none() && !air.is_empty()).then(|| air.to_owned()));
        row["status"] = json!(status(cinema.as_deref(), home.as_deref(), self.db)?);
        // A list that knows no more than the year has no date.
        for (key, day) in [("inCinemas", cinema.filter(|_| !body["language"].is_null())), ("digitalRelease", digital), ("physicalRelease", physical)] {
            row[key] = json!(day.filter(|d| d.len() == 10).map(|d| format!("{d}T00:00:00Z")));
        }
        row["overview"] = body["summary"].take();
        row["folder"] = json!(folders::unlisted_film(self.db, title, Some(tmdb))?);
        Ok(row)
    }
    /// The films of a collection, and how many of them are missing from the library.
    pub fn collection(&self, id: i64) -> Result<(Vec<Value>, usize)> {
        let rows = self
            .db
            .prepare_cached("SELECT tmdb,title,air,body FROM collection_films WHERE collection=? ORDER BY air='',air,tmdb")?
            .query_map([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut films = vec![];
        let mut missing = 0;
        for (tmdb, title, air, listed) in rows {
            let mut row = self.listed(tmdb, &title, &air, &serde_json::from_str(&listed)?)?;
            let (existing, excluded) = (row["isExisting"] == true, row["isExcluded"] == true);
            let mut film = json!({});
            for key in ["tmdbId", "imdbId", "title", "cleanTitle", "sortTitle", "status", "overview", "runtime", "images", "year", "ratings", "genres", "folder", "isExisting", "isExcluded"] {
                film[key] = row[key].take();
            }
            missing += (!existing && !excluded) as usize;
            prune(&mut film);
            films.push(film);
        }
        Ok((films, missing))
    }
}
/// What the original shows when it has no time.
pub const UNKNOWN_TIME: &str = "0001-01-01T00:00:00Z";
/// Remember that these titles were searched for just now.
pub fn searched(db: &Connection, ids: &[i64]) -> Result<()> {
    let mut st = db.prepare_cached("INSERT INTO title_times(media_id,searched) VALUES(?,unixepoch()) ON CONFLICT(media_id) DO UPDATE SET searched=excluded.searched")?;
    for id in ids {
        st.execute([id])?;
    }
    Ok(())
}
/// Read the films of one collection from TMDB.
pub fn read_collection(db: &Connection, source: &impl tmdb::Source, id: i64) -> Result<()> {
    // A failure waits an hour before the next attempt.
    db.execute("INSERT INTO collection_info(tmdb,due) VALUES(?,unixepoch()+3600) ON CONFLICT(tmdb) DO UPDATE SET due=excluded.due", [id])?;
    let v = source.get(&format!("collection/{id}"), None)?;
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "UPDATE collection_info SET name=?,overview=?,poster=?,backdrop=?,fetched=unixepoch(),due=unixepoch()+30*86400 WHERE tmdb=?",
        params![v["name"].as_str(), v["overview"].as_str(), v["poster_path"].as_str(), v["backdrop_path"].as_str(), id],
    )?;
    tx.execute("DELETE FROM collection_films WHERE collection=?", [id])?;
    for part in v["parts"].as_array().into_iter().flatten().filter(|p| p["adult"] != true) {
        let (Some(tmdb), Some(title)) = (part["id"].as_i64(), part["title"].as_str()) else { continue };
        let air = part["release_date"].as_str().unwrap_or_default();
        tx.execute(
            "INSERT OR REPLACE INTO collection_films(collection,tmdb,title,air,body) VALUES(?,?,?,?,?)",
            params![id, tmdb, format!("{title} {}", air.get(..4).unwrap_or("")).trim(), air, brief(part).to_string()],
        )?;
    }
    tx.commit()?;
    Ok(())
}
/// Every collection of a library film, and those that are followed.
pub fn collections(db: &Connection) -> Result<Vec<i64>> {
    Ok(db
        .prepare_cached("SELECT json_extract(body,'$.collection.id') c FROM metadata WHERE kind='movie' AND c>0 UNION SELECT remote FROM import_lists WHERE source='collection'")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Collections of library films that were never read, or not for a month.
pub fn collections_due(db: &Connection) -> Result<Vec<i64>> {
    Ok(db
        .prepare_cached("SELECT DISTINCT json_extract(m.body,'$.collection.id') c FROM metadata m LEFT JOIN collection_info i ON i.tmdb=json_extract(m.body,'$.collection.id') WHERE m.kind='movie' AND c>0 AND coalesce(i.due,0)<=unixepoch() ORDER BY c LIMIT 5")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
#[test]
fn details_kept_from_tmdb() {
    let v = json!({"release_date":"2010-09-30","homepage":"","popularity":2.5,"vote_average":7.1,"vote_count":9,"keywords":{"keywords":[{"name":"dragon"}]},
        "videos":{"results":[{"site":"YouTube","type":"Clip","key":"a"},{"site":"Other","type":"Trailer","key":"b"},{"site":"YouTube","type":"Trailer","key":"c"}]},
        "production_companies":[{"name":"One"},{"name":"Two"}],"release_dates":{"results":[{"release_dates":[{"type":1,"release_date":"2009-12-01T00:00:00Z"},{"type":3,"release_date":"2008-01-01T00:00:00Z"}]}]}});
    assert_eq!(credits_of(&v), json!({"keywords":["dragon"],"website":null,"trailer":"c","studio":"One","popularity":2.5,"vote":7.1,"votes":9,"premiere":2009}));
    assert_eq!(sort_title("The Sintel: Part"), "sintel part");
    assert_eq!(sort_title("A"), "a");
}
