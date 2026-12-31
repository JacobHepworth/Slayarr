//! What happened to each release: the history and blocklist resources of both APIs.
use super::*;
use std::collections::HashMap;

/// Asks a list to put what each row is sorted by into its `order`.
pub const ORDER: &str = "slayarr.order";
/// The order of those values: nothing, numbers, texts without regard to capitals, then lists.
pub fn compare(a: &Value, b: &Value) -> std::cmp::Ordering {
    let class = |v: &Value| match v {
        Value::Null => 0,
        Value::Bool(_) | Value::Number(_) => 1,
        Value::String(_) => 2,
        _ => 3,
    };
    let number = |v: &Value| v.as_f64().unwrap_or(if *v == true { 1. } else { 0. });
    match (a, b) {
        (Value::String(a), Value::String(b)) => a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()),
        (Value::Array(a), Value::Array(b)) => {
            a.iter().zip(b).map(|(a, b)| compare(a, b)).find(|o| o.is_ne()).unwrap_or(a.len().cmp(&b.len()))
        }
        _ if class(a) == 1 && class(b) == 1 => number(a).total_cmp(&number(b)),
        _ => class(a).cmp(&class(b)),
    }
}
/// Event names and numbers. Radarr and Sonarr number the later ones differently.
const FILMS: [(&str, i64); 7] = [
    ("unknown", 0),
    ("grabbed", 1),
    ("downloadFolderImported", 3),
    ("downloadFailed", 4),
    ("movieFileDeleted", 6),
    ("movieFileRenamed", 8),
    ("downloadIgnored", 9),
];
const EPISODES: [(&str, i64); 8] = [
    ("unknown", 0),
    ("grabbed", 1),
    ("seriesFolderImported", 2),
    ("downloadFolderImported", 3),
    ("downloadFailed", 4),
    ("episodeFileDeleted", 5),
    ("episodeFileRenamed", 6),
    ("downloadIgnored", 7),
];
/// The recorded job states that are events upstream. The others only say where a job is.
const STATES: [(&str, &str); 9] = [
    ("Imported", "downloadFolderImported"),
    ("Deleted", "movieFileDeleted"),
    ("Deleted", "episodeFileDeleted"),
    ("Renamed", "movieFileRenamed"),
    ("Renamed", "episodeFileRenamed"),
    ("Ignored", "downloadIgnored"),
    ("Sent", "grabbed"),
    ("Completed", "downloadFolderImported"),
    ("Blocked", "downloadFailed"),
];

pub fn texts<'a>(f: &'a Fields, key: &str) -> Vec<&'a str> {
    f.get(key)
        .into_iter()
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect()
}
pub fn numbers(f: &Fields, key: &str) -> Result<Vec<i64>> {
    texts(f, key)
        .into_iter()
        .map(|v| v.parse().with_context(|| format!("Invalid {key}")))
        .collect()
}
fn among(column: &str, ids: &[i64]) -> String {
    let ids = ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
    format!(" AND {column} IN ({ids})")
}
/// The job states behind the requested events, given by name or number.
fn events(f: &Fields, tv: bool) -> Result<Option<String>> {
    let wanted = texts(f, "eventType");
    if wanted.is_empty() {
        return Ok(None);
    }
    let known: &[(&str, i64)] = if tv { &EPISODES } else { &FILMS };
    let mut states = vec![];
    for text in wanted {
        let (name, _) = match text.parse::<i64>() {
            // Upstream compares numbers, so one without a meaning matches nothing.
            Ok(n) => match known.iter().find(|(_, id)| *id == n) {
                Some(event) => event,
                None => continue,
            },
            Err(_) => known
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(text))
                .context("Unknown event type")?,
        };
        states.extend(STATES.iter().filter(|(_, event)| event == name).map(|(state, _)| format!("'{state}'")));
    }
    Ok(Some(format!(" AND h.state IN ({})", states.join(","))))
}
/// Capitals as in upstream's own words.
fn capital(word: &str) -> String {
    let mut all = word.chars();
    all.next().map_or_else(String::new, |c| c.to_ascii_uppercase().to_string() + all.as_str())
}
/// A library file as it is now, for events about it. Read it before the file goes.
pub struct FileFacts {
    tv: bool,
    mids: Vec<i64>,
    pub file: Value,
}
pub fn facts(db: &Connection, path: &str) -> Result<Option<FileFacts>> {
    let rows = db
        .prepare_cached("SELECT m.id,m.kind='episode' FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE m.path=? ORDER BY d.season,d.episode,m.id")?
        .query_map([path], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let Some(&(first, tv)) = rows.first() else { return Ok(None) };
    let file = compat::file(db, &policy::Profiles::load(db)?, tv, first)?;
    Ok(file.map(|file| FileFacts { tv, mids: rows.into_iter().map(|r| r.0).collect(), file }))
}
impl FileFacts {
    /// Save one event for each title in the file. `data` holds what only this kind of event says.
    fn save(&self, db: &Connection, state: &str, job: Option<i64>, title: &str, mut data: Value) -> Result<()> {
        let all = data.as_object_mut().context("Invalid event")?;
        all.insert("releaseGroup".into(), self.file["releaseGroup"].clone());
        if let Some(size) = self.file["size"].as_u64().filter(|s| *s > 0) {
            all.insert("size".into(), json!(size.to_string()));
        }
        all.insert("indexerFlags".into(), json!(profiles::flag_names(self.file["indexerFlags"].as_u64().unwrap_or(0), self.tv)));
        if self.tv {
            all.insert("releaseType".into(), json!(capital(self.file["releaseType"].as_str().unwrap_or("unknown"))));
        }
        all.retain(|_, v| !v.is_null());
        let body = json!({"quality":self.file["quality"],"languages":self.file["languages"],"data":data}).to_string();
        for mid in &self.mids {
            db.prepare_cached("INSERT INTO job_history(job,state) VALUES(?,?)")?.execute(params![job, state])?;
            db.prepare_cached("INSERT INTO file_history(id,media_id,title,body) VALUES(?,?,?,?)")?
                .execute(params![db.last_insert_rowid(), mid, title, body])?;
        }
        Ok(())
    }
    fn path(&self) -> &str {
        self.file["path"].as_str().unwrap_or_default()
    }
    /// The reason is Manual, Upgrade or MissingFromDisk.
    pub fn deleted(&self, db: &Connection, reason: &str) -> Result<()> {
        self.save(db, "Deleted", None, self.path(), json!({"reason":reason}))
    }
    /// This is the file under its new name.
    pub fn renamed(&self, db: &Connection, old: &str) -> Result<()> {
        let old = std::env::current_dir()?.join(old);
        let relative = self.file["relativePath"].as_str().unwrap_or_default();
        let home = self.path().strip_suffix(relative).unwrap_or_default();
        let source = old.to_string_lossy();
        self.save(
            db,
            "Renamed",
            None,
            &source,
            json!({"sourcePath":source,"sourceRelativePath":source.strip_prefix(home).unwrap_or(&source),"path":self.path(),"relativePath":relative}),
        )
    }
    pub fn imported(&self, db: &Connection, from: &std::path::Path) -> Result<()> {
        let dropped = std::env::current_dir()?.join(from);
        let mut title = from.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
        let job = client::awaited(db, &self.mids, from)?.first().copied();
        let mut data = json!({"fileId":self.file["id"].to_string(),"droppedPath":dropped,"importedPath":self.path(),"customFormatScore":self.file["customFormatScore"].to_string()});
        if let Some(job) = job {
            let (name, titles): (String, usize) = db.query_row(
                "SELECT title,(SELECT count(*) FROM job_media WHERE job=j.id) FROM jobs j WHERE id=?",
                [job],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            // The files of a pack are known by their own names.
            if titles <= self.mids.len() {
                title = name;
            }
            let client = db
                .prepare_cached("SELECT t.client,(SELECT nullif(value,'') FROM options WHERE name=t.client||'_name') FROM transfers t WHERE t.job=?")?
                .query_row([job], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))
                .unwrap_or_default();
            data["downloadClient"] = json!(client.0);
            data["downloadClientName"] = json!(client.1);
        }
        self.save(db, "Imported", job, &title, data)
    }
}
fn grade_of(db: &Connection, job: i64, title: &str, tv: bool) -> Result<grade::Grade> {
    Ok(upgrade::job_grade(db, job)?.unwrap_or_else(|| grade::read(title, tv)))
}

/// Slayarr's number of a quality that is saved as that API shows it.
fn stored(quality: &Value, tv: bool) -> i64 {
    quality["id"].as_i64().and_then(|id| grade::accept(id, tv)).unwrap_or(0)
}
/// Where a quality stands in a profile, or -1.
pub fn rank(db: &Connection, profile: i64, quality: i64) -> Result<i64> {
    use rusqlite::OptionalExtension;
    Ok(db
        .prepare_cached("SELECT position FROM profile_quality WHERE profile=? AND quality=?")?
        .query_row([profile, quality], |r| r.get(0))
        .optional()?
        .unwrap_or(-1))
}

pub fn read(db: &Connection, app: &str, version: &str, name: &str, f: &Fields) -> Result<Value> {
    let tv = app == "sonarr";
    let blocked = name.starts_with("blocklist");
    let paged = matches!(name, "history" | "blocklist");
    // Releases that belong to no title, which only the web page shows.
    let (join, also) = if !tv && f.contains_key(queue::NAMELESS) {
        ("LEFT JOIN", " OR m.id IS NULL AND x.id IS NULL AND g.job IS NULL AND j.id IS NOT NULL AND j.media_id IS NULL")
    } else {
        ("JOIN", "")
    };
    let mut from = format!(
        "FROM job_history h LEFT JOIN file_history x ON x.id=h.id LEFT JOIN jobs j ON h.job=j.id LEFT JOIN job_media g ON g.job=j.id AND x.id IS NULL {join} media m ON m.id=coalesce(x.media_id,g.media_id) LEFT JOIN details d ON d.media_id=m.id LEFT JOIN api_ids a ON a.domain='series' AND a.label=d.series LEFT JOIN transfers t ON t.job=j.id LEFT JOIN automation_jobs u ON u.job=j.id LEFT JOIN transfer_state s ON s.job=j.id LEFT JOIN job_protocol p ON p.job=j.id LEFT JOIN job_dates y ON y.job=j.id WHERE (m.kind='{}'{also})",
        if tv { "episode" } else { "movie" }
    );
    for (key, column) in if tv {
        &[("seriesId", "a.id"), ("seriesIds", "a.id"), ("seasonNumber", "d.season"), ("episodeId", "m.id")][..]
    } else {
        &[("movieId", "m.id"), ("movieIds", "m.id")][..]
    } {
        let ids = numbers(f, key)?;
        if !ids.is_empty() {
            from += &among(column, &ids);
        }
    }
    if let Some(date) = f.get("date") {
        let epoch: Option<i64> = db.query_row("SELECT unixepoch(?)", [date], |r| r.get(0))?;
        from += &format!(" AND h.stamp>=datetime({},'unixepoch')", epoch.context("Invalid date")?);
    }
    if blocked {
        from += " AND h.state='Blocked' AND j.state='Blocked' AND h.id=(SELECT max(id) FROM job_history WHERE job=j.id)";
        let mut wanted = vec![];
        for text in texts(f, "protocols") {
            let name = text.to_ascii_lowercase();
            wanted.push(match name.as_str() {
                "0" | "unknown" => "'unknown'",
                "1" | "usenet" => "'usenet'",
                "2" | "torrent" => "'torrent'",
                _ => bail!("Unknown protocol"),
            });
        }
        if !wanted.is_empty() {
            from += &format!(" AND coalesce(nullif(p.protocol,''),'unknown') IN ({})", wanted.join(","));
        }
    } else {
        from += &events(f, tv)?.unwrap_or_else(|| {
            format!(" AND h.state IN ({})", STATES.map(|(state, _)| format!("'{state}'")).join(","))
        });
        // The import says more than the end of its download.
        from += " AND NOT (h.state='Completed' AND EXISTS(SELECT 1 FROM job_history i WHERE i.job=h.job AND i.state='Imported'))";
        if let Some(id) = f.get("downloadId").map(|s| s.trim()).filter(|s| !s.is_empty()) {
            from += &format!(" AND coalesce(t.remote,json_extract(x.body,'$.downloadId'))='{}'", id.replace('\'', "''"));
        }
    }
    let ids = match (tv, blocked) {
        (true, true) => "'seriesId',a.id,'episodeIds',json_array(m.id),'series',json_object('id',a.id,'title',d.series)",
        (true, false) => "'seriesId',a.id,'episodeId',m.id",
        _ => "'movieId',m.id",
    };
    let category = if blocked {
        "'message',coalesce(nullif(s.message,''),'Blocked locally'),'protocol',coalesce(nullif(p.protocol,''),'unknown'),'indexer',u.source"
    } else {
        "'downloadId',coalesce(t.remote,json_extract(x.body,'$.downloadId')),'eventType',CASE h.state WHEN 'Sent' THEN 'grabbed' WHEN 'Blocked' THEN 'downloadFailed' WHEN 'Ignored' THEN 'downloadIgnored' WHEN 'Deleted' THEN iif(m.kind='movie','movieFileDeleted','episodeFileDeleted') WHEN 'Renamed' THEN iif(m.kind='movie','movieFileRenamed','episodeFileRenamed') ELSE 'downloadFolderImported' END,'known',json(x.body),'grab',iif(h.state='Sent',json_object('downloadUrl',j.url,'guid',j.url,'published',y.published,'at',unixepoch(h.stamp),'torrentInfoHash',(SELECT hash FROM job_hash WHERE job=j.id),'protocol',p.protocol,'flags',(SELECT body FROM release_flags WHERE job=j.id)),NULL),'data',json_object('indexer',u.source,'downloadClient',t.client,'downloadClientName',(SELECT nullif(value,'') FROM options WHERE name=t.client||'_name'),'size',CAST(u.bytes AS TEXT),'message',CASE h.state WHEN 'Blocked' THEN nullif(s.message,'') WHEN 'Ignored' THEN 'Manually ignored' END)"
    };
    let mut projection = format!(
        "json_object('id',h.id,{ids},'sourceTitle',coalesce(x.title,j.title),'quality',j.id,'date',strftime('%Y-%m-%dT%H:%M:%SZ',h.stamp),{category})"
    );

    // Upstream falls back to the date when it cannot sort by the requested key.
    let modern = version == "v5";
    let ranked = f.contains_key(ORDER);
    let sort = f.get("sortKey").map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    let (key, column) = match sort.as_str() {
        "quality" if paged && (!tv || modern) => ("quality", ""),
        "languages" if paged && (!tv || ranked) => ("languages", ""),
        "series.sorttitle" if tv => ("series.sortTitle", "d.series COLLATE NOCASE"),
        "moviemetadata.sorttitle" if !tv => ("movieMetadata.sortTitle", "coalesce(m.title,j.title) COLLATE NOCASE"),
        "sourcetitle" if blocked => ("sourceTitle", "j.title COLLATE NOCASE"),
        "indexer" if blocked => ("indexer", "u.source COLLATE NOCASE"),
        _ => ("date", "h.stamp"),
    };
    if ranked && !column.is_empty() {
        projection = format!("json_insert({projection},'$.order',{column})");
    }
    let up = if paged {
        f.get("sortDirection").is_some_and(|v| v.eq_ignore_ascii_case("ascending"))
    } else {
        name == "history/since"
    };
    let way = if up { "ASC" } else { "DESC" };
    let order = if column.is_empty() { format!("h.id {way}") } else { format!("{column} {way},h.id {way}") };

    let (languages, qualities) = if name == "history" {
        (numbers(f, "languages")?.into_iter().filter_map(|n| languages::from_app(n, tv)).collect(), numbers(f, "quality")?.into_iter().map(|n| grade::accept(n, tv).unwrap_or(-1)).collect())
    } else {
        (vec![], vec![])
    };
    let mut rows: Value;
    let mut total = 0;
    let page = f.get("page").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).max(1);
    let size = f.get("pageSize").and_then(|s| s.parse::<usize>().ok()).unwrap_or(10).clamp(1, 1000);
    let skip = (page - 1).saturating_mul(size);
    if !paged {
        rows = catalog::json_rows(db, &format!("SELECT {projection} {from} ORDER BY {order}"))?;
    } else if languages.is_empty() && qualities.is_empty() && !column.is_empty() {
        let narrow = ["seriesId", "seriesIds", "seasonNumber", "episodeId", "movieId", "movieIds", "date", "downloadId"].iter().any(|k| f.contains_key(*k));
        let count = if blocked || narrow || !also.is_empty() {
            format!("SELECT count(*) {from}")
        } else {
            // The whole history. Two indexes know nearly everything that decides whether an event counts, so the
            // events themselves, with all they say, needn't be read.
            let kind = if tv { "episode" } else { "movie" };
            let states = events(f, tv)?.unwrap_or_else(|| format!(" AND h.state IN ({})", STATES.map(|(state, _)| format!("'{state}'")).join(",")));
            let counts = format!("m.kind='{kind}'{states} AND NOT (h.state='Completed' AND EXISTS(SELECT 1 FROM job_history i WHERE i.job=h.job AND i.state='Imported'))");
            format!("SELECT (SELECT count(*) FROM file_history x INDEXED BY file_history_media CROSS JOIN media m ON m.id=x.media_id CROSS JOIN job_history h ON h.id=x.id WHERE {counts})+(SELECT count(*) FROM job_history h JOIN job_media g ON g.job=h.job JOIN media m ON m.id=g.media_id WHERE h.job IS NOT NULL AND {counts} AND NOT EXISTS(SELECT 1 FROM file_history WHERE id=h.id))")
        };
        total = db.query_row(&count, [], |r| r.get::<_, i64>(0))? as usize;
        rows = catalog::json_rows(db, &format!("SELECT {projection} {from} ORDER BY {order} LIMIT {size} OFFSET {skip}"))?;
    } else {
        // Quality and language are read from the release name, so SQL cannot select them.
        type Entry = (i64, i64, i64, Vec<i64>);
        let mut read = HashMap::<i64, (i64, Vec<i64>)>::new();
        let mut found: Vec<Entry> = vec![];
        let mut st = db.prepare(&format!("SELECT h.id,coalesce(m.id,0),coalesce(j.id,0),coalesce(x.title,j.title),coalesce(m.target,0),x.body {from} ORDER BY {order}"))?;
        let mut list = st.query([])?;
        while let Some(r) = list.next()? {
            let (job, title): (i64, String) = (r.get(2)?, r.get(3)?);
            let (quality, spoken) = match (r.get::<_, Option<String>>(5)?, read.get(&job)) {
                (Some(body), _) => {
                    let body: Value = serde_json::from_str(&body)?;
                    let spoken = body["languages"].as_array().into_iter().flatten().filter_map(|l| l["id"].as_i64()).collect();
                    (stored(&body["quality"]["quality"], tv), spoken)
                }
                (None, Some(known)) => known.clone(),
                (None, None) => {
                    let grade = grade_of(db, job, &title, tv)?;
                    let known = (grade.quality, formats::Subject::release(&title, tv, grade, 0, "").for_title(db, r.get(1)?)?.as_grabbed(db, job)?.languages().to_vec());
                    read.insert(job, known.clone());
                    known
                }
            };
            if (qualities.is_empty() || qualities.contains(&quality))
                && (languages.is_empty() || spoken.iter().any(|l| languages.contains(l)))
            {
                found.push((r.get(0)?, r.get(1)?, rank(db, r.get(4)?, quality)?, spoken));
            }
        }
        match key {
            "quality" => found.sort_by_key(|e| e.2),
            "languages" => found.sort_by(|a, b| a.3.cmp(&b.3)),
            _ => (),
        }
        if column.is_empty() && !up {
            found.sort_by(|a, b| if key == "quality" { b.2.cmp(&a.2) } else { b.3.cmp(&a.3) });
        }
        total = found.len();
        rows = json!([]);
        for (event, mid, place, spoken) in found.into_iter().skip(skip).take(size) {
            let mut one = catalog::json_rows(db, &format!("SELECT {projection} {from} AND h.id={event} AND coalesce(m.id,0)={mid}"))?;
            if ranked && column.is_empty() {
                one[0]["order"] = if key == "quality" { json!(place) } else { json!(spoken) };
            }
            rows.as_array_mut().unwrap().extend(one.as_array().into_iter().flatten().cloned());
        }
    }
    describe(db, &mut rows, tv)?;
    if !blocked {
        embed(db, &mut rows, app, version, f)?;
    }
    Ok(if paged {
        json!({"page":page,"pageSize":size,"sortKey":key,"sortDirection":if up{"ascending"}else{"descending"},"totalRecords":total,"records":rows})
    } else {
        rows
    })
}
/// Add the film, series or episode that the request wants beside each event.
fn embed(db: &Connection, rows: &mut Value, app: &str, version: &str, f: &Fields) -> Result<()> {
    let also = texts(f, "includeSubresources");
    let wants = |flag: &str, sub: &str| {
        f.get(flag).is_some_and(|v| v.eq_ignore_ascii_case("true")) || also.iter().any(|s| s.eq_ignore_ascii_case(sub))
    };
    let parts: &[(&str, &str, bool)] = if app == "radarr" {
        &[("movie", "movieId", wants("includeMovie", "movie"))]
    } else {
        &[
            ("series", "seriesId", wants("includeSeries", "series")),
            ("episode", "episodeId", wants("includeEpisode", "episode")),
        ]
    };
    for &(name, key, wanted) in parts {
        if !wanted {
            continue;
        }
        let mut seen = HashMap::<i64, Value>::new();
        for row in rows.as_array_mut().into_iter().flatten() {
            let Some(id) = row[key].as_i64() else { continue };
            if !seen.contains_key(&id) {
                seen.insert(id, compat::read(db, &format!("/{app}/api/{version}/{name}/{id}"))?);
            }
            row[name] = seen[&id].clone();
        }
    }
    Ok(())
}
/// Replaces the job number in each row's quality with what its release name says.
fn describe(db: &Connection, rows: &mut Value, tv: bool) -> Result<()> {
    let judge = Judge::load(db, tv)?;
    for row in rows.as_array_mut().into_iter().flatten() {
        let title = row["sourceTitle"].as_str().unwrap_or_default().to_owned();
        let job = row["quality"].as_i64().unwrap_or(0);
        let owner = [&row["movieId"], &row["episodeId"], &row["episodeIds"][0]]
            .into_iter()
            .find_map(Value::as_i64);
        let known = row["known"].take();
        let grab = row["grab"].take();
        for part in ["known", "grab"] {
            row.as_object_mut().context("Invalid event")?.remove(part);
        }
        // What is known of a file outranks its name.
        let grade = known["quality"].is_object().then(|| {
            let (of, at) = (&known["quality"]["quality"], &known["quality"]["revision"]);
            grade::Grade {
                quality: stored(of, tv),
                version: at["version"].as_i64().unwrap_or(1),
                real: at["real"].as_i64().unwrap_or(0),
                repack: at["isRepack"] == true,
                source_named: true,
                resolution_named: true,
            }
        });
        let named = title.rsplit('/').next().unwrap_or_default();
        let (score, met) = if let Some(owner) = owner {
            judge.release_as(db, row, job, owner, if grade.is_some() { named } else { &title }, grade)?
        } else {
            judge.nameless(db, row, job, &title)?;
            (0, true)
        };
        if grade.is_some() {
            row["languages"] = known["languages"].clone();
            row["data"] = known["data"].clone();
            row["customFormatScore"] = json!(score);
            row["qualityCutoffNotMet"] = json!(!met);
            continue;
        }
        if let (Some(data), Some(grab)) = (row["data"].as_object_mut(), grab.as_object()) {
            for key in ["downloadUrl", "guid", "torrentInfoHash"] {
                data.insert(key.into(), grab[key].clone());
            }
            if let Some(time) = preferences::published(db, grab["published"].as_str().unwrap_or_default())? {
                let old = (grab["at"].as_i64().unwrap_or(time) - time).max(0);
                data.insert("age".into(), json!((old / 86400).to_string()));
                data.insert("ageHours".into(), json!((old as f64 / 3600.).to_string()));
                data.insert("ageMinutes".into(), json!((old as f64 / 60.).to_string()));
                let date: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?,'unixepoch')", [time], |r| r.get(0))?;
                data.insert("publishedDate".into(), json!(date));
            }
            let protocol = match grab["protocol"].as_str() {
                Some("usenet") => "1",
                Some("torrent") => "2",
                _ => "0",
            };
            data.insert("protocol".into(), json!(protocol));
            data.insert("customFormatScore".into(), json!(score.to_string()));
            let (mode, flags) = grab["flags"].as_str().and_then(|b| b.split_once('|')).unwrap_or_default();
            let flags = profiles::flags_for_app(profiles::flag_bits(flags), tv);
            data.insert("indexerFlags".into(), json!(profiles::flag_names(flags, tv)));
            let source = match mode {
                "rss" => "Rss",
                "automatic" => "Search",
                "interactive" => "InteractiveSearch",
                _ => "Unknown",
            };
            data.insert("releaseSource".into(), json!(source));
        }
        if let Some(data) = row["data"].as_object_mut() {
            if let Some(group) = grade::release_group(&title, tv) {
                data.insert("releaseGroup".into(), json!(group));
            }
            data.retain(|_, v| !v.is_null());
            row["customFormatScore"] = json!(score);
            row["qualityCutoffNotMet"] = json!(!met);
        }
    }
    Ok(())
}
/// Reads quality, languages and matching formats from the names of releases.
pub struct Judge {
    tv: bool,
    policy: policy::Profiles,
    formats: Value,
}
impl Judge {
    pub fn load(db: &Connection, tv: bool) -> Result<Self> {
        Ok(Self { tv, policy: policy::Profiles::load(db)?, formats: formats::list(db, tv)? })
    }
    /// Adds them to a row. Returns the score, and whether the quality is good enough for the profile.
    pub fn release(&self, db: &Connection, row: &mut Value, job: i64, owner: i64, title: &str) -> Result<(i64, bool)> {
        self.release_as(db, row, job, owner, title, None)
    }
    /// What the name of a release tells when it belongs to no title.
    pub fn nameless(&self, db: &Connection, row: &mut Value, job: i64, title: &str) -> Result<()> {
        let grade = grade_of(db, job, title, self.tv)?;
        row["quality"] = grade.json(self.tv);
        row["languages"] = languages::list(formats::Subject::release(title, self.tv, grade, 0, "").as_grabbed(db, job)?.languages());
        row["customFormats"] = json!([]);
        Ok(())
    }
    fn release_as(&self, db: &Connection, row: &mut Value, job: i64, owner: i64, title: &str, grade: Option<grade::Grade>) -> Result<(i64, bool)> {
        let tv = self.tv;
        let of_file = grade.is_some();
        let grade = match grade {
            Some(grade) => grade,
            None => grade_of(db, job, title, tv)?,
        };
        let (profile, tags, flags, met) = db
            .prepare_cached("SELECT m.target,m.tags,coalesce((SELECT body FROM release_flags WHERE job=?2),''),coalesce((SELECT met FROM profile_quality WHERE profile=m.target AND quality=?3),0) FROM media m WHERE m.id=?1")?
            .query_row(params![owner, job, grade.quality], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, bool>(3)?))
            })?;
        let flags = flags.split_once('|').map_or("", |(_, flags)| flags);
        let mut subject = formats::Subject::release(title, tv, grade, 0, flags).for_title(db, owner)?;
        if !of_file {
            subject = subject.as_grabbed(db, job)?;
        }
        let (score, ids) = self.policy.score(profile, &tags::read(&tags), title, &subject);
        row["quality"] = grade.json(tv);
        row["languages"] = languages::list(subject.languages());
        row["customFormats"] = self
            .formats
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["id"].as_i64().is_some_and(|id| ids.contains(&id)))
            .cloned()
            .collect();
        Ok((score, met))
    }
}
