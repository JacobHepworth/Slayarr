use super::*;
use catalog::json_rows;
/// Read the same snapshot across the dashboard. Each panel reads only the fields it displays.
pub fn dashboard(db: &Connection) -> Result<Value> {
    tmdb::expire(db)?;
    let tx = db.unchecked_transaction()?;
    let mut result = json_rows(
        &tx,
        "SELECT json_object(
'movies',(SELECT total FROM library_counts WHERE kind='movie'),
'movie_files',(SELECT available FROM library_counts WHERE kind='movie'),
'episodes',(SELECT total FROM library_counts WHERE kind='episode'),
'episode_files',(SELECT available FROM library_counts WHERE kind='episode'),
'series',(SELECT count(*) FROM series_names),
'missing',(SELECT sum(missing) FROM library_counts),
'cutoff',(SELECT sum(below) FROM library_counts),
'queued',(SELECT count(*) FROM jobs WHERE state='Queued'),
'waiting',(SELECT count(*) FROM jobs WHERE state='Awaiting import'),
'blocked',(SELECT count(*) FROM jobs WHERE state='Blocked'),
'active',(SELECT count(*) FROM providers WHERE enabled=1),
'linked',(SELECT linked FROM tmdb_totals WHERE id=1),
'legacy',(SELECT count(*) FROM pending_links),
'setup',EXISTS(SELECT 1 FROM options WHERE name='setup' AND value='open'),
'keys',EXISTS(SELECT 1 FROM options WHERE name='tmdb' AND value<>''),
'scheduled',enabled,'last',CASE WHEN last_run>0 THEN datetime(last_run,'unixepoch') END,
'dispatch',EXISTS(SELECT 1 FROM options WHERE name='dispatch' AND value='1'),
'asof',datetime('now')) FROM settings",
    )?[0]
        .take();
    for (name, sql) in [
        (
            "next",
            "SELECT json_object('date',day,'title',title||label,'kind',kind) FROM release_days WHERE day>=date('now') AND monitored=1 ORDER BY day,key LIMIT 6",
        ),
        (
            "activity",
            "SELECT json_object('date',stamp,'title',note) FROM events ORDER BY id DESC LIMIT 6",
        ),
        (
            "queue",
            "SELECT json_object('title',title,'status',coalesce(status,state),'state',state,'progress',progress,'client',client) FROM jobs LEFT JOIN transfers ON job=id WHERE state IN ('Queued','Awaiting import') ORDER BY id DESC LIMIT 6",
        ),
        (
            "indexers",
            "SELECT json_object('title',name,'enabled',enabled,'failed',failed,'queries',coalesce(calls,0),'ok',last_ok,'ms',elapsed/calls) FROM providers LEFT JOIN metrics ON provider=name ORDER BY enabled DESC,name LIMIT 6",
        ),
        (
            "tasks",
            "SELECT json_object('title',name,'status',value) FROM task_state WHERE name LIKE 'task:%' ORDER BY name",
        ),
    ] {
        result[name] = json_rows(&tx, sql)?;
    }
    tx.commit()?;
    Ok(result)
}
/// Combine two bounded keyset pages before expanding only the visible series.
pub fn browse(db: &Connection, q: &str, after: &str, kind: &str) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let mut entries = vec![];
    if kind != "series" {
        entries.extend(
            library::list(&tx, "movie", q, after)?
                .as_array()
                .context("Invalid movie page")?
                .iter()
                .cloned(),
        );
    }
    if kind != "movie" {
        let mut st=tx.prepare_cached("SELECT n.series,n.sortkey,s.tmdb,s.premiered,s.name,p.series IS NOT NULL,s.specials FROM series_names n LEFT JOIN shows s ON s.series=n.series LEFT JOIN pending_links p ON p.series=n.series WHERE n.sortkey>?1 AND n.sortkey>=lower(?2) AND n.sortkey<lower(?2)||char(1114111) ORDER BY n.sortkey LIMIT 51")?;
        let rows=st.query_map(params![after,q],|r|Ok(json!({"kind":"series","title":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"tmdb":r.get::<_,Option<i64>>(2)?,"air":r.get::<_,Option<String>>(3)?,"name":r.get::<_,Option<String>>(4)?,"pending":r.get::<_,bool>(5)?,"specials":r.get::<_,Option<bool>>(6)?})))?;
        for row in rows {
            entries.push(row?)
        }
    }
    entries.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    entries.truncate(51);
    {
        let mut counts=tx.prepare_cached("SELECT count(DISTINCT season),count(*),coalesce(sum(quality>=0),0),coalesce(sum(monitored),0),min(air) FILTER(WHERE air>=date('now') AND monitored=1) FROM details d JOIN media m ON m.id=d.media_id WHERE series=? COLLATE NOCASE")?;
        let mut movie = tx.prepare_cached(
            "SELECT external_id FROM details WHERE media_id=? AND provider='tmdb'",
        )?;
        let mut art = tx.prepare_cached("SELECT poster FROM metadata WHERE kind=? AND tmdb=?")?;
        for entry in &mut entries {
            use rusqlite::OptionalExtension;
            if entry["kind"] == "movie" {
                entry["tmdb"] = json!(
                    movie
                        .query_row([entry["id"].as_i64()], |r| r.get::<_, i64>(0))
                        .optional()?
                );
            }
            if let Some(id) = entry["tmdb"].as_i64() {
                entry["poster"] = json!(
                    art.query_row(params![entry["kind"].as_str(), id], |r| r
                        .get::<_, Option<String>>(0))
                        .optional()?
                );
            }
            if entry["kind"] == "series" {
                let title = entry["title"].as_str().unwrap();
                let vals = counts.query_row([title], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                })?;
                let kind = resolve::kind(&tx, title)?.name();
                let id: Option<i64> = tx
                    .prepare_cached("SELECT id FROM api_ids WHERE domain='series' AND label=? COLLATE NOCASE")?
                    .query_row([title], |r| r.get(0))
                    .optional()?;
                let season_folder = folders::seasons(&tx, title)?;
                let (watched, follow) = series::choices(&tx, title)?;
                entry["id"] = json!(id);
                entry["type"] = json!(kind);
                entry["watched"] = json!(watched);
                entry["newSeasons"] = json!(follow);
                entry["seasonFolder"] = json!(season_folder);
                entry["seasons"] = json!(vals.0);
                entry["episodes"] = json!(vals.1);
                entry["files"] = json!(vals.2);
                entry["monitored"] = json!(vals.3);
                entry["next"] = json!(vals.4);
            }
        }
    }
    tx.commit()?;
    Ok(Value::Array(entries))
}
pub fn seasons(db: &Connection, name: &str) -> Result<Value> {
    let mut st=db.prepare_cached("SELECT season,count(*),sum(quality>=0),sum(monitored),min(air) FILTER(WHERE air>=date('now') AND monitored=1) FROM details JOIN media ON id=media_id WHERE series=? COLLATE NOCASE GROUP BY season ORDER BY season")?;
    let rows=st.query_map([name],|r|Ok(json!({"season":r.get::<_,i64>(0)?,"episodes":r.get::<_,i64>(1)?,"files":r.get::<_,i64>(2)?,"monitored":r.get::<_,i64>(3)?,"next":r.get::<_,Option<String>>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!(rows))
}
/// Every film and series with the names, IDs and tags that the search bar looks through.
pub fn titles(db: &Connection) -> Result<Value> {
    tmdb::expire(db)?;
    let films = format!(
        "SELECT json_object('id',m.id,'kind','movie','title',m.title,'names',json(coalesce(json_extract(x.body,'$.titles'),'[]')),'original',json_extract(x.body,'$.original'),
'tmdb',d.external_id,'tvdb',NULL,'imdb',json_extract(x.body,'$.imdb'),'wikidata',json_extract(x.body,'$.wikidata'),'poster',x.poster,'tags',{})
FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' LEFT JOIN metadata x ON x.kind='movie' AND x.tmdb=d.external_id WHERE m.kind='movie'",
        tags::labels("m.tags")
    );
    // Every episode has the tags of its series.
    let shows = format!(
        "SELECT json_object('id',(SELECT id FROM api_ids WHERE domain='series' AND label=n.series COLLATE NOCASE),'kind','series','title',n.series,'names',(SELECT json_group_array(name) FROM (
SELECT value AS name FROM json_each(x.body,'$.titles') UNION SELECT json_extract(value,'$.title') FROM json_each(x.body,'$.translated')) WHERE name<>''),
'original',NULL,'tmdb',s.tmdb,'tvdb',json_extract(x.body,'$.tvdb'),'imdb',json_extract(x.body,'$.imdb'),'poster',x.poster,
'tags',(SELECT {} FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=n.series COLLATE NOCASE LIMIT 1))
FROM series_names n LEFT JOIN shows s ON s.series=n.series LEFT JOIN metadata x ON x.kind='series' AND x.tmdb=s.tmdb",
        tags::labels("m.tags")
    );
    let mut rows = vec![];
    for sql in [films, shows] {
        for mut row in json_rows(db, &sql)?.as_array_mut().map(std::mem::take).unwrap_or_default() {
            if row["kind"] == "series" {
                let scene = scene::names_of(db, row["title"].as_str().unwrap_or_default())?;
                if let Some(names) = row["names"].as_array_mut() {
                    names.extend(scene.iter().map(|n| json!(n.title)));
                }
            }
            rows.push(row);
        }
    }
    Ok(Value::Array(rows))
}
/// The application and the place that custom filters for a kind of title belong to, as upstream names them.
/// Those of a list with films and series are Slayarr's own.
pub fn filters_of(kind: &str) -> Result<(&'static str, &'static str)> {
    match kind {
        "movie" => Ok(("radarr", "movieIndex")),
        "series" => Ok(("sonarr", "series")),
        "" => Ok((panel::OWN, "library")),
        "queue" => Ok((panel::OWN, "queue")),
        "history" => Ok((panel::OWN, "history")),
        "blocklist" => Ok((panel::OWN, "blocklist")),
        "missing" => Ok((panel::OWN, "missing")),
        "cutoff" => Ok((panel::OWN, "cutoff")),
        "calendar" => Ok((panel::OWN, "calendar")),
        "discover" => Ok(("radarr", "discoverMovie")),
        "collections" => Ok(("radarr", "movieCollections")),
        "releases-movie" => Ok(("radarr", "releases")),
        "releases-series" => Ok(("sonarr", "releases")),
        "statistics" => Ok(("sonarr", "statistics")),
        _ => bail!("This list has no filters of its own"),
    }
}
/// Answers of `index`, and the state of the database they were worked out from.
struct Kept {
    /// Writes nothing, so SQLite's data version counts every change of everyone else.
    watch: Connection,
    state: (i64, String),
    /// As text, which takes far less memory than the values.
    answers: std::collections::HashMap<(String, bool), Answer>,
}
/// An answer as text, and compressed for those who take it that way.
pub type Answer = (std::sync::Arc<String>, std::sync::Arc<Vec<u8>>);
static KEPT: std::sync::Mutex<Option<Kept>> = std::sync::Mutex::new(None);
/// The database may be another one after a restart.
pub fn forget() {
    *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = None;
}
/// `index`, worked out again only after something in the database has changed, or on another day.
pub fn library(db: &Connection, kind: &str, described: bool) -> Result<Answer> {
    tmdb::expire(db)?;
    let key = (kind.to_owned(), described);
    let state = {
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if kept.is_none() {
            let watch = open_at(db.path().context("No database")?)?;
            *kept = Some(Kept { watch, state: Default::default(), answers: Default::default() });
        }
        let kept = kept.as_mut().context("No database")?;
        let state: (i64, String) = (kept.watch.query_row("PRAGMA data_version", [], |r| r.get(0))?, kept.watch.query_row("SELECT date('now')", [], |r| r.get(0))?);
        if kept.state != state {
            kept.answers.clear();
            kept.state = state.clone();
        }
        if let Some(answer) = kept.answers.get(&key) {
            return Ok(answer.clone());
        }
        state
    };
    let text = index(db, kind, described)?.to_string();
    let packed = compressed(text.as_bytes())?;
    let answer: Answer = (text.into(), packed.into());
    // Whatever changed meanwhile makes the next request work it out again.
    if let Some(kept) = KEPT.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|k| k.state == state) {
        kept.answers.insert(key, answer.clone());
    }
    Ok(answer)
}
/// The whole library for its page, which sorts and filters it: titles as the APIs describe them, each with its `row`.
/// The long descriptions are left out unless the page shows them.
pub fn index(db: &Connection, kind: &str, described: bool) -> Result<Value> {
    ensure!(matches!(kind, "" | "movie" | "series"), "Choose movies or series");
    tmdb::expire(db)?;
    let mut rows = vec![];
    let take = |url: &str| -> Result<Vec<Value>> { Ok(compat::read(db, url)?.as_array_mut().map(std::mem::take).unwrap_or_default()) };
    if kind != "series" {
        let mut own = db
            .prepare(&format!("SELECT {} FROM media m WHERE m.kind='movie'", own_fields()))?
            .query_map([], own_row)?
            .map(|r| r.map(|r| (r["id"].as_i64(), r)))
            .collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
        for mut film in take("/radarr/api/v3/movie")? {
            let mut row = own.remove(&film["id"].as_i64()).context("Unknown film")?;
            row["tmdb"] = json!(film["tmdbId"].as_i64().filter(|n| *n > 0));
            film["row"] = row;
            rows.push(film);
        }
    }
    if kind != "movie" {
        let known = tags::rows(db, "sonarr", false)?;
        let label = |id: &Value| known.as_array().into_iter().flatten().find(|t| t["id"] == *id).and_then(|t| t["label"].as_str());
        let mut title = db.prepare("SELECT label FROM api_ids WHERE domain='series' AND id=?")?;
        // Version 5 also counts monitored episodes, release types and qualities, which filters ask for.
        for mut show in take("/sonarr/api/v5/series")? {
            let name: String = title.query_row([show["id"].as_i64()], |r| r.get(0))?;
            let labels: Vec<_> = show["tags"].as_array().into_iter().flatten().filter_map(label).collect();
            show["row"] = series_row(&show, &name, json!(labels.join(",")));
            // The page names the country in its own language, for which it needs the short code.
            show["row"]["country"] = json!(show["originalCountry"].as_str().and_then(autotag::region));
            rows.push(show);
        }
    }
    // The types of the files of each series, by its name.
    let mut types = std::collections::HashMap::<String, std::collections::BTreeSet<String>>::new();
    if kind != "movie" {
        let mut st = db.prepare("SELECT d.series,m.path FROM details d JOIN media m ON m.id=d.media_id WHERE d.series IS NOT NULL AND m.path IS NOT NULL")?;
        let mut found = st.query([])?;
        while let Some(r) = found.next()? {
            types.entry(r.get::<_, String>(0)?.to_ascii_lowercase()).or_default().extend(file_type(&r.get::<_, String>(1)?));
        }
    }
    // A series is as abnormal as any of its episodes.
    let odd = db
        .prepare("SELECT DISTINCT lower(d.series) FROM media m JOIN details d ON d.media_id=m.id WHERE m.naming_convention=1 AND d.series IS NOT NULL")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<String>>>()?;
    for row in &mut rows {
        if row["row"]["kind"] == "series" {
            let name = row["row"]["title"].as_str().unwrap_or_default().to_ascii_lowercase();
            row["row"]["namingConvention"] = json!(odd.contains(&name));
        }
        let kinds = if row["row"]["kind"] == "series" {
            let name = row["row"]["title"].as_str().unwrap_or_default().to_ascii_lowercase();
            types.get(&name).map(|all| all.iter().map(String::as_str).collect::<Vec<_>>().join(", "))
        } else {
            row["row"]["path"].as_str().and_then(file_type)
        };
        if let Some(kinds) = kinds {
            row["row"]["fileType"] = json!(kinds);
        }
        // The page never shows these, and they are most of the answer.
        let row = row.as_object_mut().context("Invalid title")?;
        for key in ["alternateTitles", "translations"] {
            row.remove(key);
        }
        if !described {
            row.remove("overview");
        }
    }
    let filters;
    let labels;
    if kind.is_empty() {
        filters = panel::filters(db, "library")?;
        // Tags are shared.
        labels = tags::rows(db, "radarr", false)?;
    } else {
        let (app, purpose) = filters_of(kind)?;
        filters = take(&format!("/{app}/api/v3/customfilter"))?.into_iter().filter(|f| f["type"] == purpose).collect();
        labels = tags::rows(db, app, false)?;
    }
    Ok(json!({"rows":rows,"filters":filters,"tags":labels}))
}
/// The extension of a file, as the library names its type.
fn file_type(path: &str) -> Option<String> {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).map(str::to_ascii_uppercase)
}
fn own_fields() -> String {
    format!("m.id,m.title,m.kind,m.path,m.air,m.target,m.quality,m.naming_convention,{}", tags::labels("m.tags"))
}
fn own_row(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({"id":r.get::<_, i64>(0)?,"title":r.get::<_, String>(1)?,"kind":r.get::<_, String>(2)?,"path":r.get::<_, Option<String>>(3)?,"air":r.get::<_, String>(4)?,
        "target":r.get::<_, i64>(5)?,"quality":r.get::<_, i64>(6)?,"namingConvention":r.get::<_, bool>(7)?,"tag":r.get::<_, String>(8)?}))
}
fn series_row(item: &Value, title: &str, tag: Value) -> Value {
    json!({"id":item["id"],"title":title,"kind":"series","tag":tag,"tmdb":item["tmdbId"].as_i64().filter(|n| *n > 0),"type":item["seriesType"],
        "seasonFolder":item["seasonFolder"],"newSeasons":item["monitorNewItems"] == "all"})
}
/// The number of a title. After a ~ comes its part of an address in Radarr or Sonarr.
fn numbered(db: &Connection, tv: bool, id: &str) -> Result<i64> {
    use rusqlite::OptionalExtension;
    let found = match id.strip_prefix('~') {
        Some(slug) if tv => {
            let mut st = db.prepare_cached("SELECT id,label FROM api_ids a WHERE domain='series' AND EXISTS(SELECT 1 FROM series_names WHERE series=a.label) ORDER BY id")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().find(|(_, label)| series::slug(label) == slug).map(|(id, _)| id)
        }
        Some(slug) => db
            .prepare_cached("SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?")?
            .query_row([slug.parse::<i64>().unwrap_or(0)], |r| r.get(0))
            .optional()?,
        None => db
            .prepare_cached(if tv {
                "SELECT a.id FROM api_ids a JOIN series_names n ON n.series=a.label WHERE a.domain='series' AND a.id=?"
            } else {
                "SELECT id FROM media WHERE kind='movie' AND id=?"
            })?
            .query_row([id.parse::<i64>().unwrap_or(0)], |r| r.get(0))
            .optional()?,
    };
    found.context("This title is not in your library")
}
/// All that the page of a film or series shows: `item` as the API describes it, and `row` as the library lists it.
pub fn page(db: &Connection, kind: &str, id: &str) -> Result<Value> {
    ensure!(matches!(kind, "movie" | "series"), "Choose a movie or series");
    tmdb::expire(db)?;
    let tv = kind == "series";
    let id = numbered(db, tv, id)?;
    let mut st = db.prepare_cached(if tv {
        "SELECT a.id,n.series FROM series_names n JOIN api_ids a ON a.domain='series' AND a.label=n.series ORDER BY n.sortkey"
    } else {
        "SELECT id,title FROM media WHERE kind='movie' ORDER BY key"
    })?;
    let all = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let at = all.iter().position(|(n, _)| *n == id).context("This title is not in your library")?;
    // The last title leads to the first, and the other way round.
    let other = |n: usize| {
        let (id, title) = &all[n % all.len()];
        if all.len() > 1 { json!({"id":id,"title":title}) } else { Value::Null }
    };
    let mut out = json!({"previous":other(at + all.len() - 1),"next":other(at + 1)});
    let title = &all[at].1;
    let fields = own_fields();
    if tv {
        let item = compat::read(db, &format!("/sonarr/api/v3/series/{id}"))?;
        let mut episodes = compat::read(db, &format!("/sonarr/api/v5/episode?seriesId={id}&includeSubresources=episodeFile"))?;
        let mut find = db.prepare_cached(&format!("SELECT {fields} FROM media m WHERE m.id=?"))?;
        let mut tag = json!("");
        for episode in episodes.as_array_mut().into_iter().flatten() {
            episode["row"] = find.query_row([episode["id"].as_i64()], own_row)?;
            // Every episode has the tags of its series.
            tag = episode["row"]["tag"].clone();
        }
        out["row"] = series_row(&item, title, tag);
        out["row"]["country"] = json!(item["originalCountry"].as_str().and_then(autotag::region));
        out["item"] = item;
        out["episodes"] = episodes;
    } else {
        let item = compat::read(db, &format!("/radarr/api/v3/movie/{id}"))?;
        let mut own = db.prepare_cached(&format!("SELECT {fields} FROM media m WHERE m.id=?"))?.query_row([id], own_row)?;
        own["tmdb"] = json!(item["tmdbId"].as_i64().filter(|n| *n > 0));
        out["row"] = own;
        out["extras"] = files::extras(db, id)?;
        out["credits"] = compat::read(db, &format!("/radarr/api/v3/credit?movieId={id}"))?;
        out["item"] = item;
    }
    Ok(out)
}
/// A film or episode as the lists of the page have it.
pub fn own(db: &Connection, id: i64) -> Result<Value> {
    db.prepare_cached(&format!("SELECT {} FROM media m WHERE m.id=?", own_fields()))?.query_row([id], own_row).context("Unknown title")
}
/// What happened to a film or series, the newest first.
pub fn history(db: &Connection, kind: &str, id: i64) -> Result<Value> {
    compat::read(
        db,
        &match kind {
            "movie" => format!("/radarr/api/v3/history/movie?movieId={id}"),
            "series" => format!("/sonarr/api/v3/history/series?seriesId={id}"),
            _ => bail!("Choose a movie or series"),
        },
    )
}
