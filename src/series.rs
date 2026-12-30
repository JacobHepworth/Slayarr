//! Series, seasons and episodes as the Sonarr API describes them, and what is monitored of them.
//!
//! `media.monitored` says whether an episode is wanted. While its series is not monitored that is never so.
//! The table `resting` then remembers which episodes are monitored themselves. Triggers keep the two in step.
use super::*;
use rusqlite::OptionalExtension;

/// Whether an episode is monitored itself, whatever its series says. For a query with `media m`.
pub const OWN: &str = "(m.monitored OR EXISTS(SELECT 1 FROM resting WHERE media_id=m.id))";

/// Monitor a series or not. Its seasons and episodes keep their own choice.
pub fn monitor(db: &Connection, name: &str, on: bool) -> Result<()> {
    db.prepare_cached("UPDATE series_choices SET monitored=?1 WHERE series=?2 AND monitored<>?1")?
        .execute(params![on, name])?;
    Ok(())
}
/// Whether seasons that TMDB lists later are monitored.
pub fn follow(db: &Connection, name: &str, on: bool) -> Result<()> {
    db.prepare_cached("UPDATE series_choices SET follow=? WHERE series=?")?.execute(params![on, name])?;
    Ok(())
}
/// The upstream names of that choice.
pub fn new_items(value: &Value) -> Result<Option<bool>> {
    Ok(match value.as_str().map(str::to_ascii_lowercase).as_deref() {
        None if value.is_null() => None,
        Some("all") => Some(true),
        Some("none") => Some(false),
        _ => bail!("Choose to monitor all new seasons or none"),
    })
}
pub fn choices(db: &Connection, name: &str) -> Result<(bool, bool)> {
    Ok(db
        .prepare_cached("SELECT monitored,follow FROM series_choices WHERE series=?")?
        .query_row([name], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or((true, true)))
}
/// Note the choice for a season without touching its episodes.
pub fn note_season(db: &Connection, name: &str, number: i64, on: bool) -> Result<()> {
    ensure!((0..=999).contains(&number), "Invalid season");
    db.prepare_cached("INSERT INTO season_policy(series,season,monitored) VALUES(?,?,?) ON CONFLICT(series,season) DO UPDATE SET monitored=excluded.monitored")?
        .execute(params![name, number, on])?;
    Ok(())
}
/// Every season with its choice. One without a choice of its own follows its episodes.
pub fn season_choices(db: &Connection, name: &str) -> Result<std::collections::BTreeMap<i64, bool>> {
    Ok(db
        .prepare_cached(&format!("SELECT d.season,coalesce(max(p.monitored),max({OWN})) FROM details d JOIN media m ON m.id=d.media_id LEFT JOIN season_policy p ON p.series=d.series AND p.season=d.season WHERE d.series=? COLLATE NOCASE AND d.season IS NOT NULL GROUP BY d.season"))?
        .query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

#[derive(Default)]
struct Tally {
    files: i64,
    due: i64,
    total: i64,
    monitored: i64,
    bytes: u64,
    groups: std::collections::BTreeSet<String>,
    types: Vec<String>,
    qualities: Vec<Value>,
    next: Option<String>,
    previous: Option<String>,
    last: Option<String>,
}
impl Tally {
    fn episode(&mut self, day: &str, today: &str, on: bool, file: bool) {
        let aired = !day.is_empty() && day <= today;
        self.total += 1;
        self.files += file as i64;
        self.monitored += on as i64;
        self.due += (file || on && aired) as i64;
        if day.is_empty() {
            return;
        }
        let day = day.to_owned();
        if on && day.as_str() >= today {
            self.next = Some(self.next.take().map_or(day.clone(), |d| d.min(day.clone())));
        } else if on {
            self.previous = self.previous.take().max(Some(day.clone()));
        }
        self.last = self.last.take().max(Some(day));
    }
    fn file(&mut self, bytes: u64, subject: &formats::Subject, kind: &str) {
        self.bytes += bytes;
        self.groups.extend(subject.group().map(str::to_owned));
        if !self.types.iter().any(|k| k == kind) {
            self.types.push(kind.to_owned());
        }
        let quality = subject.grade.json(true)["quality"].take();
        if !self.qualities.contains(&quality) {
            self.qualities.push(quality);
        }
    }
    fn json(&self, v5: bool) -> Value {
        let mut out = json!({
            "episodeFileCount":self.files,"episodeCount":self.due,"totalEpisodeCount":self.total,"sizeOnDisk":self.bytes,"releaseGroups":self.groups,
            "percentOfEpisodes":if self.due == 0 { 0.0 } else { self.files as f64 / self.due as f64 * 100.0 }
        });
        if v5 {
            out["monitoredEpisodeCount"] = json!(self.monitored);
            out["releaseTypes"] = json!(self.types);
            out["episodeFileQualities"] = json!(self.qualities);
        }
        out
    }
}
fn midnight(day: Option<&str>) -> Value {
    json!(day.filter(|d| d.len() == 10).map(|d| format!("{d}T00:00:00Z")))
}
/// What upstream has as the address of a series: its title in small letters with dashes.
pub fn slug(title: &str) -> String {
    title.to_lowercase().replace('\'', "").split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}
/// The language that a request gives a series. TMDB has to know it.
pub fn asked_language(v: &Value) -> Result<Option<i64>> {
    let asked = &v["language"];
    if asked.is_null() {
        return Ok(None);
    }
    asked["id"].as_i64().filter(|id| preferences::tmdb_language(*id).is_some()).context("Invalid Language value").map(Some)
}
/// The language of its own that a series has, and whether some of its episodes may still lack it.
pub fn own_language(db: &Connection, series: &str) -> Result<Option<(i64, bool)>> {
    Ok(db
        .prepare_cached("SELECT language,stale FROM series_languages WHERE series=?")?
        .query_row([series], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}
pub fn keep_language(db: &Connection, series: &str, language: i64, stale: bool) -> Result<()> {
    db.prepare_cached("INSERT INTO series_languages(series,language,stale) VALUES(?,?,?) ON CONFLICT(series) DO UPDATE SET language=excluded.language,stale=excluded.stale")?
        .execute(params![series, language, stale])?;
    Ok(())
}
/// Choose the language of a series in the library. Returns its TMDB ID if everything has to be read again.
pub fn speak(db: &Connection, series: &str, language: i64) -> Result<Option<i64>> {
    let now = match own_language(db, series)? {
        Some((own, _)) => own,
        None => preferences::info_language(db, true)?.max(1),
    };
    // A client that sends back what it read has chosen nothing.
    if now == language {
        return Ok(None);
    }
    keep_language(db, series, language, true)?;
    let tmdb = db.query_row("SELECT tmdb FROM shows WHERE series=?", [series], |r| r.get(0)).optional()?;
    db.execute("UPDATE refresh_queue SET due=min(due,unixepoch()) WHERE kind='series' AND tmdb=?", [tmdb])?;
    Ok(tmdb)
}
fn language(code: &Value) -> Option<Value> {
    code.as_str().and_then(languages::of_code).map(languages::lang)
}

pub struct Shows<'a> {
    db: &'a Connection,
    language: i64,
    country: String,
    today: String,
    v5: bool,
    /// Whether the pictures of seasons are asked for.
    pictures: bool,
    /// What TMDB has removed.
    gone: std::collections::HashSet<i64>,
}
impl<'a> Shows<'a> {
    pub fn load(db: &'a Connection, v5: bool, pictures: bool) -> Result<Self> {
        Ok(Self {
            db,
            language: preferences::info_language(db, true)?,
            country: preferences::country(db)?,
            today: db.query_row("SELECT date('now')", [], |r| r.get(0))?,
            v5,
            pictures,
            gone: db.prepare_cached("SELECT tmdb FROM gone_titles WHERE kind='series'")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?,
        })
    }
    /// The same for answers that were asked for in another language.
    pub fn speaking(mut self, language: Option<i64>) -> Self {
        self.language = language.unwrap_or(self.language);
        self
    }
    /// What TMDB says, for a series with or without a place in the library.
    pub fn describe(&self, row: &mut Value, premiered: &str, body: &Value, id: Option<i64>) {
        let title = row["title"].as_str().unwrap_or_default().to_owned();
        let (name, year) = folders::dated(&title);
        let known = body["status"].as_str().unwrap_or_default();
        let status = if self.gone.contains(&row["tmdbId"].as_i64().unwrap_or(0)) {
            "deleted"
        } else if matches!(known, "Ended" | "Canceled") {
            "ended"
        } else if premiered > self.today.as_str() || premiered.is_empty() && matches!(known, "Planned" | "In Production" | "Pilot") {
            "upcoming"
        } else {
            "continuing"
        };
        let list = |v: &Value| if v.is_array() { v.clone() } else { json!([]) };
        let original = body["original"].as_str();
        let year = premiered.get(..4).unwrap_or(year).parse::<i64>().unwrap_or(0);
        for (key, value) in [
            ("sortTitle", json!(titles::sort_title(name))),
            ("cleanTitle", json!(episode::clean(&title))),
            ("titleSlug", json!(slug(&title))),
            ("originalTitle", json!(original)),
            ("cleanOriginalTitle", json!(original.map(episode::clean))),
            ("language", languages::lang(self.language.max(1))),
            ("originalLanguage", language(&body["language"]).unwrap_or_else(|| languages::lang(1))),
            ("status", json!(status)),
            ("ended", json!(status == "ended")),
            ("year", json!(year)),
            ("network", body["network"].clone()),
            ("images", titles::images("sonarr", id, &body["poster"], &body["backdrop"])),
            ("runtime", json!(body["runtime"].as_i64().unwrap_or(0))),
            ("tvdbId", json!(body["tvdb"].as_i64().unwrap_or(0))),
            ("tvRageId", json!(0)),
            ("tvMazeId", json!(0)),
            ("imdbId", body["imdb"].clone()),
            ("firstAired", midnight(Some(premiered))),
            ("lastAired", midnight(body["last"].as_str())),
            ("certification", json!(body["ratings"][self.country.as_str()].as_str().map(str::to_uppercase))),
            ("genres", list(&body["genres"])),
            ("ratings", json!({"votes":body["votes"].as_i64().unwrap_or(0),"value":body["vote"].as_f64().unwrap_or(0.0)})),
            ("seasonType", json!("official")),
            ("useSceneNumbering", json!(false)),
            ("alternateTitles", json!([])),
            (
                "translations",
                body["translated"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| Some(json!({"language":language(&t["language"])?,"title":t["title"],"overview":t["overview"]})))
                    .collect(),
            ),
        ] {
            row[key] = value;
        }
        if self.v5 {
            row["originalCountry"] = json!(body["country"].as_str().and_then(autotag::country));
            row["malIds"] = json!([]);
            row["aniListIds"] = json!([]);
        } else {
            row["languageProfileId"] = json!(1);
        }
    }
    fn season(&self, number: i64, on: bool, body: &Value, tally: &Tally) -> Value {
        let mut out = json!({"seasonNumber":number,"monitored":on,"title":body["names"][number.to_string()],"statistics":tally.json(self.v5)});
        out["statistics"]["nextAiring"] = midnight(tally.next.as_deref());
        out["statistics"]["previousAiring"] = midnight(tally.previous.as_deref());
        titles::prune(&mut out["statistics"]);
        if self.pictures {
            out["images"] = titles::images("sonarr", None, &body["season_posters"][number.to_string()], &Value::Null);
        }
        titles::prune(&mut out);
        out
    }
    fn order(seasons: &[Value], episodes: i64) -> Value {
        let numbers: Vec<_> = seasons.iter().map(|s| &s["seasonNumber"]).collect();
        json!([{"name":"Aired Order","type":"official","seasonNumbers":numbers,"episodeCount":episodes}])
    }
    /// Complete the row of a series in the library.
    pub fn complete(&self, row: &mut Value) -> Result<()> {
        let id = row["id"].as_i64().context("Missing series")?;
        let title = row["title"].as_str().unwrap_or_default().to_owned();
        let tmdb = row["tmdbId"].as_i64();
        folders::describe(self.db, row, true)?;
        let body = self
            .db
            .prepare_cached("SELECT body FROM metadata WHERE kind='series' AND tmdb=?")?
            .query_row([tmdb], |r| r.get::<_, String>(0))
            .optional()?;
        let body: Value = serde_json::from_str(body.as_deref().unwrap_or("{}"))?;
        let premiered = row["premiered"].as_str().unwrap_or_default().to_owned();
        row.as_object_mut().context("Invalid series")?.remove("premiered");
        self.describe(row, &premiered, &body, Some(id));
        if let Some((own, _)) = own_language(self.db, &title)? {
            row["language"] = languages::lang(own);
        }
        let (monitored, follow) = choices(self.db, &title)?;
        row["monitored"] = json!(monitored);
        row["monitorNewItems"] = json!(if follow { "all" } else { "none" });
        row["alternateTitles"] = scene::names_of(self.db, &title)?.iter().map(scene::Name::json).collect();
        row["useSceneNumbering"] = json!(scene::used(self.db, tmdb)?);

        let mut whole = Tally::default();
        let mut parts = std::collections::BTreeMap::<i64, Tally>::new();
        let mut seen = std::collections::HashSet::new();
        let mut st = self.db.prepare_cached(&format!("SELECT m.id,coalesce(d.season,0),m.air,m.path,m.quality,{OWN} FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE ORDER BY d.season,d.episode"))?;
        let mut rows = st.query([&title])?;
        while let Some(r) = rows.next()? {
            let (mid, day, path, quality, on): (i64, String, Option<String>, i64, bool) = (r.get(0)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
            let part = parts.entry(r.get(1)?).or_default();
            for tally in [&mut whole, part] {
                tally.episode(&day, &self.today, on, quality >= 0);
            }
            let Some(path) = path.filter(|p| !seen.contains(p)) else { continue };
            let subject = subjects::listed(self.db, mid, &path, quality, true)?;
            let kept = quality::attributes(self.db, &path)?;
            let kind = match kept.as_ref().and_then(|v| v["releaseType"].as_str()) {
                Some(kind) => kind.to_owned(),
                None => episode::read(subject.name()).map_or("unknown", |i| i.kind().1).to_owned(),
            };
            let bytes = titles::size(&path);
            for tally in [&mut whole, parts.entry(r.get(1)?).or_default()] {
                tally.file(bytes, &subject, &kind);
            }
            seen.insert(path);
        }
        let on = season_choices(self.db, &title)?;
        let seasons: Vec<_> = parts.iter().map(|(n, tally)| self.season(*n, on.get(n).copied().unwrap_or(true), &body, tally)).collect();
        row["seasonTypes"] = Self::order(&seasons, whole.total);
        row["statistics"] = whole.json(self.v5);
        row["statistics"]["seasonCount"] = json!(parts.keys().filter(|n| **n > 0).count());
        row["seasons"] = json!(seasons);
        row["nextAiring"] = midnight(whole.next.as_deref());
        row["previousAiring"] = midnight(whole.previous.as_deref());
        if row["lastAired"].is_null() {
            row["lastAired"] = midnight(whole.last.as_deref());
        }
        titles::prune(row);
        Ok(())
    }
    /// A series that was looked up.
    pub fn found(&self, answer: &Value, row: &mut Value, body: &Value) -> Result<()> {
        let id = row["id"].as_i64();
        let title = row["title"].as_str().unwrap_or_default().to_owned();
        let premiered = answer["first_air_date"].as_str().unwrap_or_default();
        self.describe(row, premiered, body, id);
        let tmdb = row["tmdbId"].as_i64();
        let own = |name: &str| folders::unlisted_series(self.db, name, premiered, tmdb, body);
        let folder = own(&title)?;
        let mut others = vec![];
        for t in row["translations"].as_array().into_iter().flatten() {
            others.push(json!({"language":t["language"],"folder":own(t["title"].as_str().unwrap_or_default())?}));
        }
        let poster = row["images"].as_array().into_iter().flatten().find(|i| i["coverType"] == "poster").map_or(Value::Null, |i| i["remoteUrl"].clone());
        let mut total = 0;
        let seasons: Vec<_> = answer["seasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let number = s["season_number"].as_i64()?;
                total += s["episode_count"].as_i64().unwrap_or(0);
                Some(self.season(number, number > 0, body, &Tally::default()))
            })
            .collect();
        row["seasonTypes"] = Self::order(&seasons, total);
        row["statistics"] = Tally::default().json(self.v5);
        row["statistics"]["seasonCount"] = json!(seasons.iter().filter(|s| s["seasonNumber"] != 0).count());
        row["seasons"] = json!(seasons);
        for (key, value) in [
            ("monitored", json!(false)),
            ("monitorNewItems", json!("all")),
            ("seasonFolder", json!(false)),
            ("seriesType", json!(anime::kind(self.db, answer)?)),
            ("qualityProfileId", json!(0)),
            ("tags", json!([])),
            ("added", json!(titles::UNKNOWN_TIME)),
        ] {
            row[key] = value;
        }
        if let Some(id) = id {
            // One that is already in the library is shown as it is there.
            *row = compat::read(self.db, &format!("/sonarr/api/{}/series/{id}", if self.v5 { "v5" } else { "v3" }))?;
        }
        row["folder"] = json!(folder);
        row["folders"] = json!(others);
        row["remotePoster"] = poster;
        row["isExcluded"] = json!(exclusions::holds(self.db, true, tmdb, body["tvdb"].as_i64())?);
        titles::prune(row);
        Ok(())
    }
}

/// What a caller wants to see with each episode.
#[derive(Clone, Copy)]
pub struct Parts {
    pub series: bool,
    pub file: bool,
    pub images: bool,
}
impl Parts {
    pub fn read(f: &Fields, all: bool) -> Self {
        let asked = |plain: &[&str], name: &str| {
            all || plain.iter().any(|key| f.get(*key).is_some_and(|v| v.eq_ignore_ascii_case("true")))
                || f.get("includeSubresources").is_some_and(|v| v.split(',').any(|v| v.eq_ignore_ascii_case(name)))
        };
        Self {
            series: asked(&["includeSeries"], "series"),
            file: asked(&["includeEpisodeFile"], "episodeFile"),
            images: asked(&["includeImages", "includeEpisodeImages"], "images"),
        }
    }
}
pub fn episodes(db: &Connection, rows: &mut Value, v5: bool, parts: Parts) -> Result<()> {
    compat::number_absolutely(db, rows)?;
    compat::number_like_releases(db, rows)?;
    let formats = if parts.file { Some(policy::Profiles::load(db)?) } else { None };
    let mut known = HashMap::new();
    for row in rows.as_array_mut().into_iter().flatten() {
        let still = row["still"].take();
        if parts.images {
            row["images"] = still
                .as_str()
                .filter(|s| s.starts_with('/') && !s.contains(".."))
                .map(|leaf| format!("https://image.tmdb.org/t/p/original{leaf}"))
                .map(|url| json!({"coverType":"screenshot","url":url,"remoteUrl":url}))
                .into_iter()
                .collect();
        }
        if let Some(id) = row["seriesId"].as_i64().filter(|n| parts.series && *n > 0) {
            if !known.contains_key(&id) {
                known.insert(id, compat::read(db, &format!("/sonarr/api/{}/series/{id}", if v5 { "v5" } else { "v3" }))?);
            }
            row["series"] = known[&id].clone();
        }
        if let (Some(formats), Some(mid)) = (&formats, row["id"].as_i64().filter(|_| row["hasFile"] == true)) {
            row["episodeFile"] = json!(compat::file(db, formats, true, mid)?);
        }
        titles::prune(row);
    }
    Ok(())
}
