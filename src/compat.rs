//! Read adapters. The mount point disambiguates overlapping Sonarr and Radarr paths.
use super::*;
use catalog::{json_rows, option};
fn list(db: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<Value> {
    let mut st = db.prepare_cached(sql)?;
    let mut out = Vec::new();
    let mut rows = st.query(params)?;
    while let Some(row) = rows.next()? {
        out.push(serde_json::from_str::<Value>(&row.get::<_, String>(0)?)?);
    }
    Ok(Value::Array(out))
}
fn paged(db: &Connection, from: &str, projection: &str, order: &str, f: &Fields) -> Result<Value> {
    paged_by(db, &format!("SELECT count(*) {from}"), from, projection, order, f)
}
/// `count` is a query for the number of all rows, for lists that have a quicker one than going through them.
fn paged_by(db: &Connection, count: &str, from: &str, projection: &str, order: &str, f: &Fields) -> Result<Value> {
    let page = f
        .get("page")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1) as i64;
    let size = f
        .get("pageSize")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(10)
        .clamp(1, 1000) as i64;
    let count: i64 = db.query_row(count, [], |r| r.get(0))?;
    let desc = f.get("sortDirection").is_none_or(|v| !v.eq_ignore_ascii_case("ascending"));
    let dir = if desc { "DESC" } else { "ASC" };
    let records = list(
        db,
        &format!("SELECT {projection} {from} ORDER BY {order} {dir} LIMIT ? OFFSET ?"),
        params![size, (page - 1) * size],
    )?;
    Ok(
        json!({"page":page,"pageSize":size,"totalRecords":count,"sortKey":"id","sortDirection":if desc{"descending"}else{"ascending"},"records":records}),
    )
}
const MOVIE: &str = "json_object('id',m.id,'title',m.title,'sortTitle',lower(m.title),'monitored',json(iif(m.monitored,'true','false')),'qualityProfileId',m.target,'hasFile',json(iif(m.quality>=0,'true','false')),'movieFileId',iif(m.path IS NULL,0,m.id),'tmdbId',coalesce(d.external_id,0),'overview',d.summary,'year',CAST(substr(m.air,1,4) AS INTEGER),'releaseDate',strftime('%Y-%m-%dT00:00:00Z',r.released),'inCinemas',strftime('%Y-%m-%dT00:00:00Z',r.cinema),'digitalRelease',strftime('%Y-%m-%dT00:00:00Z',r.digital),'physicalRelease',strftime('%Y-%m-%dT00:00:00Z',r.physical),'status',r.status,'minimumAvailability',r.minimum,'isAvailable',json(iif(r.available,'true','false')),'tags',json(m.tags))";
const EPISODE: &str = "json_object('id',m.id,'title',coalesce(d.subtitle,m.title),'seriesId',coalesce(a.id,0),'seasonNumber',d.season,'episodeNumber',d.episode,'monitored',json(iif(m.monitored OR EXISTS(SELECT 1 FROM resting WHERE media_id=m.id),'true','false')),'hasFile',json(iif(m.quality>=0,'true','false')),'episodeFileId',coalesce((SELECT min(o.id) FROM media o WHERE o.path=m.path),0),'airDate',nullif(m.air,''),'airDateUtc',strftime('%Y-%m-%dT00:00:00Z',m.air),'overview',d.summary,'tvdbId',0,'runtime',coalesce((SELECT nullif(minutes,0) FROM episode_runtime WHERE media_id=m.id),(SELECT json_extract(t.body,'$.runtime') FROM shows s JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb WHERE s.series=d.series),0),'lastSearchTime',(SELECT strftime('%Y-%m-%dT%H:%M:%SZ',searched,'unixepoch') FROM title_times WHERE media_id=m.id),'still',(SELECT still FROM episode_extra WHERE media_id=m.id),'finaleType',(SELECT finale FROM episode_extra WHERE media_id=m.id))";
/// Where the quality of a title stands in its profile.
const PLACE: &str = "coalesce((SELECT position FROM profile_quality WHERE profile=m.target AND quality=m.quality),-1)";
const JOINS: &str = " FROM media m LEFT JOIN details d ON d.media_id=m.id LEFT JOIN api_ids a ON a.domain='series' AND a.label=d.series ";
fn numeric(f: &Fields, k: &str) -> Result<Option<i64>> {
    Ok(f.get(k).map(|v| v.parse()).transpose()?)
}
fn media(db: &Connection, tv: bool, resource: &str, id: Option<i64>, f: &Fields) -> Result<Value> {
    let projection = if tv { EPISODE } else { MOVIE };
    let mut from = format!(
        "{JOINS}{}",
        if tv {
            "WHERE m.kind='episode'"
        } else {
            "JOIN film_release r ON r.id=m.id WHERE m.kind='movie'"
        }
    );
    if let Some(mid) = id {
        from += &format!(" AND m.id={mid}");
    }
    if tv {
        if let Some(s) = numeric(f, "seriesId")? {
            // The name finds the episodes through an index. The number alone would go through every episode there is.
            from += &format!(" AND a.id={s} AND d.series=(SELECT label FROM api_ids WHERE id={s})");
        }
        if let Some(n) = numeric(f, "seasonNumber")? {
            from += &format!(" AND d.season={n}");
        }
        if let Some(n) = numeric(f, "episodeFileId")?.filter(|_| resource == "episode") {
            from += &format!(" AND m.path=(SELECT path FROM media WHERE id={n})");
        }
        if let Some(ids) = f.get("episodeIds").filter(|_| resource == "episode") {
            let ids = ids.split(',').map(str::parse::<i64>).collect::<std::result::Result<Vec<_>, _>>().context("Invalid episode ID")?;
            from += &format!(" AND m.id IN ({})", ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
        }
    } else if let Some(mid) = numeric(f, "movieId")? {
        from += &format!(" AND m.id={mid}");
    }
    if resource == "calendar" && id.is_none() {
        let start = f.get("start").and_then(|s| s.get(..10)).unwrap_or("now");
        let end = f.get("end").and_then(|s| s.get(..10)).unwrap_or("");
        let mut tagged = vec![];
        for tag in f.get("tags").filter(|s| !s.trim().is_empty()).into_iter().flat_map(|s| s.split(',')) {
            tagged.push(tags::known(db, tag)?.to_string());
        }
        let tagged = if tagged.is_empty() { String::new() } else { format!("AND EXISTS(SELECT 1 FROM json_each(m.tags) t WHERE t.value IN ({}))", tagged.join(",")) };
        if tv && f.get("includeSpecials").is_some_and(|v| v.eq_ignore_ascii_case("false")) {
            from += " AND d.season>0";
        }
        let rows = list(
            db,
            &format!(
                "SELECT {projection} {from} AND EXISTS(SELECT 1 FROM release_days c WHERE c.id=m.id AND c.day BETWEEN date(?) AND coalesce(date(?),date('now','+2 days'))) {} {tagged} ORDER BY {},m.key",
                if f.get(if f.get("version").is_some_and(|v| v == "v5") { "includeUnmonitored" } else { "unmonitored" }).is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                    ""
                } else {
                    "AND m.monitored=1"
                },
                if tv { "m.air" } else { "r.released" }
            ),
            [start, end],
        )?;
        return located(db, rows, tv, None, f, false);
    }
    if resource.starts_with("wanted/") {
        let on = !f.get("monitored").is_some_and(|v| v.eq_ignore_ascii_case("false"));
        from += &format!(" AND m.monitored={}", on as i64);
        // Sonarr's filters. The web page has those that make sense for films, too, which Radarr's API doesn't know.
        let more = tv || f.contains_key(history::ORDER);
        for (key, column) in [if tv { ("seriesIds", "a.id") } else { ("movieIds", "m.id") }, ("qualityProfileIds", "m.target")] {
            let ids = history::numbers(f, key)?;
            if !ids.is_empty() && more {
                from += &format!(" AND {column} IN ({})", ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
            }
        }
        let tagged = history::numbers(f, if tv { "seriesTags" } else { "movieTags" })?;
        if !tagged.is_empty() && more {
            from += &format!(" AND EXISTS(SELECT 1 FROM json_each(m.tags) t WHERE t.value IN ({}))", tagged.iter().map(ToString::to_string).collect::<Vec<_>>().join(","));
        }
        if tv {
            let kinds = history::texts(f, "seriesType").into_iter().map(|k| {
                let known = ["standard", "daily", "anime"];
                let place = k.parse::<usize>().ok().or_else(|| known.iter().position(|n| n.eq_ignore_ascii_case(k)));
                place.and_then(|n| known.get(n)).map(|k| format!("'{k}'")).context("Unknown series type")
            }).collect::<Result<Vec<_>>>()?;
            if !kinds.is_empty() {
                from += &format!(" AND coalesce((SELECT type FROM series_types k WHERE k.series=d.series COLLATE NOCASE),'standard') IN ({})", kinds.join(","));
            }
            if resource == "wanted/missing" && f.get("includeSpecials").is_some_and(|v| v.eq_ignore_ascii_case("false")) {
                from += " AND d.season>0";
            }
        }
        if resource == "wanted/cutoff" && more {
            let qualities = history::numbers(f, "quality")?;
            if !qualities.is_empty() {
                let known = qualities.into_iter().map(|n| grade::accept(n, tv).unwrap_or(-1).to_string()).collect::<Vec<_>>();
                from += &format!(" AND m.quality IN ({})", known.join(","));
            }
        }
        from += if resource == "wanted/missing" && tv {
            // An episode is not missing before it has aired.
            " AND m.quality=-1 AND iif(m.air='',NOT EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb'),date(m.air)<=date('now'))"
        } else if resource == "wanted/missing" {
            " AND m.quality=-1"
        } else {
            " AND m.quality>=0 AND m.unmet=1"
        };
        if id.is_none() {
            let asked = f.get("sortKey").map(|k| k.to_ascii_lowercase()).unwrap_or_default();
            let (key, order) = if tv {
                match asked.rsplit('.').next().unwrap_or_default() {
                    "lastsearchtime" => ("episodes.lastSearchTime", "(SELECT searched FROM title_times WHERE media_id=m.id)"),
                    "sorttitle" => ("series.sortTitle", "d.series COLLATE NOCASE"),
                    "quality" if resource == "wanted/cutoff" => ("quality", PLACE),
                    _ => ("episodes.airDateUtc", "nullif(m.air,'')"),
                }
            } else {
                match asked.rsplit('.').next().unwrap_or_default() {
                    "digitalrelease" => ("movieMetadata.digitalRelease", "r.digital"),
                    "incinemas" => ("movieMetadata.inCinemas", "r.cinema"),
                    "physicalrelease" => ("movieMetadata.physicalRelease", "r.physical"),
                    "year" => ("movieMetadata.year", "m.air"),
                    "quality" if resource == "wanted/cutoff" && f.contains_key(history::ORDER) => ("quality", PLACE),
                    "lastsearchtime" => ("movies.lastSearchTime", "(SELECT searched FROM title_times WHERE media_id=m.id)"),
                    _ => ("movieMetadata.sortTitle", "m.key"),
                }
            };
            let ranked = if f.contains_key(history::ORDER) { format!("json_insert({projection},'$.order',{order})") } else { projection.to_owned() };
            // Equal ones keep their order from page to page.
            let way = if f.get("sortDirection").is_none_or(|v| !v.eq_ignore_ascii_case("ascending")) { "DESC" } else { "ASC" };
            let mut page = paged(db, &from, &ranked, &format!("{order} {way},m.id"), f)?;
            page["sortKey"] = json!(key);
            page["records"] = located(db, page["records"].take(), tv, None, f, false)?;
            return Ok(page);
        }
    }
    if let Some(tmdb) = numeric(f, "tmdbId")?.filter(|_| !tv && resource == "movie") {
        from += &format!(" AND d.external_id={tmdb}");
    }
    if resource.ends_with("file") {
        if tv {
            from += " AND m.id=(SELECT min(o.id) FROM media o WHERE o.path=m.path)";
        }
        return files(db, &policy::Profiles::load(db)?, tv, &from, []);
    }
    located(
        db,
        json_rows(db, &format!("SELECT {projection} {from} ORDER BY m.key"))?,
        tv,
        numeric(f, "languageId")?.map(|n| languages::from_app(n, tv).context("Unknown language")).transpose()?,
        f,
        id.is_some(),
    )
}
/// The file of one title.
pub fn file(db: &Connection, formats: &policy::Profiles, tv: bool, id: i64) -> Result<Option<Value>> {
    // Episodes in one file share its number, which is that of the first.
    let mut rows = files(db, formats, tv, &format!("{JOINS} WHERE m.id=(SELECT min(o.id) FROM media o WHERE o.path=(SELECT path FROM media WHERE id=?))"), [id])?;
    Ok(rows.as_array_mut().and_then(Vec::pop))
}
fn files(db: &Connection, formats: &policy::Profiles, tv: bool, from: &str, params: impl rusqlite::Params) -> Result<Value> {
    let projection = if tv {
            "json_object('id',m.id,'seriesId',a.id,'seasonNumber',d.season,'path',m.path,'qualityCutoffNotMet',json(iif(m.unmet=1,'true','false')),'quality',m.quality)"
        } else {
            "json_object('id',m.id,'movieId',m.id,'path',m.path,'qualityCutoffNotMet',json(iif(m.unmet=1,'true','false')),'quality',m.quality)"
        };
        let mut rows = list(
            db,
            &format!(
                "SELECT json_patch({projection},coalesce((SELECT body FROM file_attributes WHERE path=m.path),'{{}}')) {from} AND m.path IS NOT NULL ORDER BY m.key"
            ),
            params,
        )?;
        for row in rows.as_array_mut().unwrap() {
            file_details(db, formats, row, tv)?;
        }
    Ok(rows)
}
/// Films and episodes with everything that belongs to them. One episode by itself has all its parts.
fn located(db: &Connection, mut rows: Value, tv: bool, language: Option<i64>, f: &Fields, single: bool) -> Result<Value> {
    if tv {
        series::episodes(db, &mut rows, f.get("version").is_some_and(|v| v == "v5"), series::Parts::read(f, single))?;
    } else {
        spread(db, rows.as_array_mut().map_or(&mut [], |all| all), |db, part| {
            let films = titles::Films::load(db, language)?;
            part.iter_mut().try_for_each(|row| films.complete(row))
        })?;
    }
    Ok(rows)
}
/// Work on a long list in parts side by side, each on a connection of its own. Inside a transaction the others
/// couldn't see what it has written, so the list is then done in one.
fn spread(db: &Connection, rows: &mut [Value], work: impl Fn(&Connection, &mut [Value]) -> Result<()> + Sync) -> Result<()> {
    const FEW: usize = 200;
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let file = db.path().filter(|p| !p.is_empty() && db.is_autocommit() && rows.len() >= FEW && workers > 1);
    let Some(file) = file else { return work(db, rows) };
    let size = rows.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let parts: Vec<_> = rows.chunks_mut(size).map(|part| scope.spawn(|| {
            let db = open_at(file)?;
            // One transaction for the whole part. Otherwise each small query would lock and check the database again.
            db.execute_batch("BEGIN")?;
            work(&db, part)
        })).collect();
        parts.into_iter().try_for_each(|part| part.join().map_err(|_| anyhow::anyhow!("Unable to list the library"))?)
    })
}
/// Exact quality, revision, release group and matched formats of a stored file.
fn file_details(
    db: &Connection,
    formats: &policy::Profiles,
    row: &mut Value,
    tv: bool,
) -> Result<()> {
    let path = row["path"].as_str().unwrap_or_default().to_owned();
    let mid = row["id"].as_i64().context("Missing file ID")?;
    let quality = row["quality"].as_i64().unwrap_or(0);
    let subject = subjects::listed(db, mid, &path, quality, tv)?;
    let (profile, tags) = db
        .prepare_cached("SELECT target,tags FROM media WHERE id=?")?
        .query_row([mid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let name = subject.name().to_owned();
    let (score, ids) = formats.score(profile, &tags::read(&tags), &name, &subject);
    row["quality"] = subject.grade.json(tv);
    if let Some(group) = subject.group() {
        row["releaseGroup"] = json!(group);
    }
    row["customFormats"] = formats::named(db, &ids, tv)?;
    row["customFormatScore"] = json!(score);
    if row["languages"].is_null() {
        row["languages"] = languages::list(subject.languages());
    }
    row["indexerFlags"] = json!(profiles::flags_for_app(row["indexerFlags"].as_u64().unwrap_or(0), tv));
    if let Some(info) = probe::known(db, &path)? {
        row["mediaInfo"] = probe::resource(&info, &name);
        row["mediaInfo"]["id"] = json!(0);
    }
    let meta = std::fs::metadata(&path).ok();
    row["size"] = json!(meta.as_ref().map_or(0, |m| m.len()));
    let written = meta.and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    row["dateAdded"] = db
        .prepare_cached("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',coalesce((SELECT added FROM file_times WHERE path=?1),(SELECT unixepoch(max(stamp)) FROM imported WHERE destination=?1),?2,0),'unixepoch')")?
        .query_row(params![path, written], |r| r.get::<_, String>(0))?
        .into();
    if tv {
        if row["releaseType"].is_null() {
            row["releaseType"] = json!(episode::read(&name).map_or("unknown", |i| i.kind().1));
        }
    } else {
        if row["edition"].is_null() {
            row["edition"] = json!(grade::edition(&name));
        }
        let source: Option<String> = db.prepare_cached("SELECT max(source) FROM imported WHERE destination=?")?.query_row([&path], |r| r.get(0))?;
        if let Some(source) = source {
            row["originalFilePath"] = json!(source);
        }
    }
    // Below the folder of its title when it is there, as it should be.
    let (home, _) = folders::home(db, mid)?;
    let at = std::path::Path::new(&path);
    row["relativePath"] = json!(home.as_deref().and_then(|h| at.strip_prefix(h).ok()).unwrap_or(at));
    row["path"] = json!(std::env::current_dir()?.join(at));
    row.as_object_mut().unwrap().remove("revision");
    Ok(())
}
pub fn checks(db: &Connection) -> Result<Value> {
    let mut out = vec![];
    if option(db, "tmdb")?.is_empty() {
        out.push(
            json!({"id":1,"source":"Metadata","type":"warning","message":"TMDB is not configured"}),
        )
    }
    for (id, column, level, msg) in [
        (2, "rss", "error", "No indexer is enabled for RSS, so new releases are not found"),
        (15, "automatic", "warning", "No indexer is enabled for automatic searches"),
        (16, "interactive", "warning", "No indexer is enabled for interactive searches"),
    ] {
        if !db.prepare(&format!("SELECT 1 FROM effective_sources WHERE enabled AND {column}"))?.exists([])? {
            out.push(json!({"id":id,"source":"Indexers","type":level,"message":msg}));
        }
    }
    for (i, sql, msg) in [
        (
            3,
            "SELECT 1 FROM transfers WHERE status='Unconfirmed'",
            "Review unconfirmed submissions",
        ),
        (
            4,
            "SELECT 1 FROM pending_links",
            "Existing series need TMDB links",
        ),
    ] {
        if db.prepare(sql)?.exists([])? {
            out.push(json!({"id":i,"source":"Slayarr","type":"warning","message":msg}));
        }
    }
    if !probe::available() {
        out.push(json!({"id":30,"source":"MediaInfo","type":"warning","message":"ffprobe is missing, so samples are not recognised and files are judged by name only"}));
    }
    health_details(db, &mut out)?;
    out.extend(health::rows(db)?);
    Ok(Value::Array(out))
}
pub fn read(db: &Connection, url: &str) -> Result<Value> {
    respond(db, url, false)
}
/// A paged list in which each row says what it is sorted by, for joining the lists of both APIs.
pub fn ranked(db: &Connection, url: &str) -> Result<Value> {
    respond(db, url, true)
}
fn respond(db: &Connection, url: &str, ranked: bool) -> Result<Value> {
    let mut out = answer(db, url, ranked)?;
    if url.trim_start_matches('/').starts_with("sonarr/") {
        one_media_info(&mut out, url.contains("/api/v5/"));
    }
    Ok(out)
}
/// Version 5 lists the audio and subtitle streams of a file. Version 3 sums them up.
fn one_media_info(value: &mut Value, v5: bool) {
    match value {
        Value::Array(all) => all.iter_mut().for_each(|v| one_media_info(v, v5)),
        Value::Object(fields) => {
            for (key, v) in fields.iter_mut() {
                match v {
                    Value::Object(info) if key == "mediaInfo" => info.retain(|k, _| {
                        !if v5 { k == "subtitles" || k.starts_with("audio") && k != "audioStreams" } else { matches!(k.as_str(), "audioStreams" | "subtitleStreams") }
                    }),
                    _ => one_media_info(v, v5),
                }
            }
        }
        _ => {}
    }
}
fn answer(db: &Connection, url: &str, ranked: bool) -> Result<Value> {
    tmdb::expire(db)?;
    autotag::settle(db)?;
    let (raw, query) = url.split_once('?').unwrap_or((url, ""));
    let mut fields = Fields::new();
    for (k, v) in form_urlencoded::parse(query.as_bytes()).into_owned() {
        if matches!(
            k.as_str(),
            "downloadIds" | "downloadId" | "seriesIds" | "movieIds" | "eventType" | "languages" | "quality" | "protocols" | "includeSubresources" | "episodeIds" | "status" | "qualityProfileIds" | "seriesType" | "seriesTags"
        ) && let Some(values) = fields.get_mut(&k)
        {
            values.push(',');
            values.push_str(&v);
        } else {
            fields.insert(k, v);
        }
    }
    // Only Slayarr itself can ask for this.
    fields.remove(history::ORDER);
    if !ranked {
        fields.remove(queue::NAMELESS);
    }
    if ranked {
        fields.insert(history::ORDER.into(), String::new());
    }
    let mut parts = raw.trim_matches('/').split('/');
    let app = parts.next().unwrap_or("");
    let tv = app == "sonarr";
    let pr = app == "prowlarr";
    ensure!(tv || pr || app == "radarr", "Unsupported mount");
    let route = parts.next().unwrap_or("");
    if route == "ping" && parts.next().is_none() {
        return Ok(json!({"status":"OK"}));
    }
    ensure!(route == "api", "Invalid API mount");
    if let Some(version) = parts.clone().next() {
        fields.insert("version".into(), version.to_owned());
    }
    let Some(version) = parts.next() else {
        return Ok(
            json!({"current":if tv{"v5"}else if pr{"v1"}else{"v3"},"deprecated":if tv{vec!["v3"]}else{vec![]}}),
        );
    };
    ensure!(
        matches!(
            (app, version),
            ("sonarr", "v3" | "v5") | ("radarr", "v3") | ("prowlarr", "v1")
        ),
        "Unsupported API version"
    );
    let mut path = parts.collect::<Vec<_>>();
    let mut id = None;
    let mut parent = None;
    if let [resource, id, "folder"] = path.as_slice()
        && matches!((app, *resource), ("sonarr", "series") | ("radarr", "movie"))
    {
        let local = id.parse::<i64>()?;
        let folder = if tv {
            let name: String = db.query_row(
                "SELECT label FROM api_ids WHERE domain='series' AND id=?",
                [local],
                |r| r.get(0),
            )?;
            folders::new_series(db, &name)?
        } else {
            let title: String = db.query_row(
                "SELECT title FROM media WHERE id=? AND kind='movie'",
                [local],
                |r| r.get(0),
            )?;
            folders::new_film(db, Some(local), &title)?
        };
        return Ok(json!({"folder":folder}));
    }
    if path.len() == 3 && path[0] == "series" && path[2] == "season" {
        parent = Some(path.remove(1).parse::<i64>()?);
    }
    if let Some(parsed) = path.last().and_then(|v| v.parse::<i64>().ok()) {
        id = Some(parsed);
        path.pop();
    }
    let name = path.join("/");
    let resource = name.as_str();
    if let Some(section) = resource.strip_prefix(if version == "v5" {
        "settings/"
    } else {
        "config/"
    }) {
        ensure!(id.is_none_or(|n| n == 1), "Unknown setting ID");
        if section == "naming/examples" && !pr {
            return naming::trial(db, tv, &fields);
        }
        return preferences::read(db, app, if version == "v5" && section == "ui" { "ui5" } else { section });
    }
    if resource == "localization" {
        ensure!(id.is_none_or(|n| n == 1), "Unknown language record");
    }
    let mut rows = match resource {
        "movie/lookup"|"movie/lookup/tmdb"|"movie/lookup/imdb" if app=="radarr"=>return tmdb::lookup_resource(db,&tmdb::Tmdb::new(db)?,false,resource,&fields),
        "series/lookup" if tv=>return tmdb::lookup_resource(db,&tmdb::Tmdb::new(db)?,true,resource,&fields),
        "localization/language"=>return Ok(json!({"identifier":words::identifier(words::locale(db)?,tv)})),
        "localization/options" if pr=>return Ok(words::choices()),
        "localization"=>return Ok({let all=words::strings(words::locale(db)?);if pr{json!(all)}else if tv{json!({"id":1,"strings":all})}else{json!({"Strings":all})}}),
        "filesystem"|"filesystem/type"|"filesystem/mediafiles"=>return files::browse(db,resource,&fields),
        "extrafile" if app=="radarr"=>{let mid=numeric(&fields,"movieId")?.context("Provide movieId")?;ensure!(db.prepare_cached("SELECT 1 FROM media WHERE id=? AND kind='movie'")?.exists([mid])?,"Unknown movie");return files::extras(db,mid)},
        "remotepathmapping" if !pr=>files::mappings(db)?,
        "language" if !pr=>languages::resources(tv),
        "languageprofile" if tv && version=="v3"=>profiles::language_rows(db)?,
        "languageprofile/schema" if tv && version=="v3"=>return Ok(profiles::language_schema()),
        "indexerflag" if !pr=>profiles::flag_list(tv),
        "applications" if pr=>applications::rows(db,false)?,
        "applications/schema" if pr=>return applications::schema(),
        "appprofile" if pr=>profiles::sync_rows(db)?,
        "appprofile/schema" if pr=>return Ok(profiles::sync_schema()),
        "release" if !pr=>return releases::search(db,app,version,&fields),
        "release/push" if tv&&version=="v5"=>return releases::pushed(db,id.context("Provide a push ID")?),
        "command"=>commands::rows(db,id)?,
        "manualimport" if !pr=>return import::preview(db,tv,version,&fields,None),
        "parse" if !pr =>return integration::parse(db,tv,version,&fields),
        "rename"|"rename/bulk" if !pr=>return naming::suggestions(db,tv,&fields),
        "diskspace" if !pr=>roots::disks(db,if tv{"series"}else{"movie"})?,
        "update"=>return updates::list(db),
        "log/file/update"=>return logs::update_files(db,app,version),
        "log/file"=>return logs::files(db,app,version),
        "log"=>return system::log(db,&fields),
        "history"|"history/since"|"history/series"|"history/movie"|"history/episode"|"history/indexer"|"history/season"|"blocklist"|"blocklist/movie"=>return if pr{indexer_history(db,resource,&fields)}else{history::read(db,app,version,resource,&fields)},
        "downloadclient"=>clients::list(db,false,app)?,
        "autotagging/schema" if !pr=>return Ok(autotag::schema(tv)),
        "customformat/schema" if !pr=>return Ok(formats::schema(tv)),
        "importlist/schema" if !pr=>return lists::schema(db,app),
        "downloadclient/schema"=>return clients::list(db,true,app),
        "notification"|"connection"=>connections::list(db,app)?,
        "notification/schema"|"connection/schema"=>return Ok(connections::schema(app)),
        "autotagging" if !pr=>autotag::list(db,tv)?,
        "customfilter"=>list(db,"SELECT json_object('id',id,'type',type,'label',label,'filters',json(body)) FROM custom_filters WHERE app=? ORDER BY id",[app])?,
        "customformat" if !pr=>formats::list(db,tv)?,
        "delayprofile" if !pr=>json_rows(db,"SELECT json_object('id',r.id,'order',position,'enableUsenet',json(iif(usenet,'true','false')),'enableTorrent',json(iif(torrent,'true','false')),'preferredProtocol',preferred,'usenetDelay',usenet_delay,'torrentDelay',torrent_delay,'bypassIfHighestQuality',json(iif(skip_best,'true','false')),'bypassIfAboveCustomFormatScore',json(iif(skip_score,'true','false')),'minimumCustomFormatScore',enough_score,'tags',json(r.tags)) FROM restrictions r ORDER BY r.id")?,
        "releaseprofile" if !pr=>restrictions::list(db,app,version)?,
        "qualitydefinition" if !pr=>{
            let mut rows=quality::definitions(db,tv)?;
            if version=="v5" {
                // The sizes are in the profiles there.
                for row in rows.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
                    row.retain(|k,_|!k.ends_with("Size"));
                }
            }
            rows
        },
        "qualitydefinition/limits" if !pr=>return Ok(json!({"min":0,"max":quality::highest(tv)})),
        "qualityprofile/schema" if !pr=>return quality::template(db,tv),
        "importlist" if !pr=>lists::list(db,app)?,
        "exclusions/paged" if app=="radarr"=>return exclusions::paged(db,false,&fields),
        "importlistexclusion" if tv&&version=="v5"&&id.is_none()=>return exclusions::paged(db,true,&fields),
        "importlistexclusion" if tv=>Value::Array(exclusions::list(db,true)?),
        "importlistexclusion/paged" if tv=>return exclusions::paged(db,true,&fields),
        "exclusions" if app=="radarr"=>Value::Array(exclusions::list(db,false)?),
        "alttitle" if app=="radarr"=>{
            let mut st=db.prepare_cached("SELECT d.media_id,json_extract(m.body,'$.titles') FROM metadata m JOIN details d ON d.provider='tmdb' AND d.external_id=m.tmdb AND d.series IS NULL WHERE m.kind='movie' AND json_type(m.body,'$.titles')='array' ORDER BY 1")?;
            let mut found=st.query([])?;
            let mut out=vec![];
            while let Some(r)=found.next()? {
                if let Value::Array(names)=titles::alternate(r.get(0)?,&serde_json::from_str(&r.get::<_,String>(1)?)?) {out.extend(names)}
            }
            Value::Array(out)
        },
        "credit" if app=="radarr"=>json_rows(db,"SELECT json_object('id',c.id,'movieMetadataId',d.media_id,'personName',c.name,'creditTmdbId',c.credit,'personTmdbId',c.person,'character',c.role,'department',c.department,'job',c.job,'order',c.position,'type',iif(c.crew,'crew','cast'),'images',json(iif(c.photo IS NULL,'[]',json_array(json_object('coverType','headshot','url','https://image.tmdb.org/t/p/original'||c.photo,'remoteUrl','https://image.tmdb.org/t/p/original'||c.photo))))) FROM credits c JOIN details d ON d.provider='tmdb' AND d.external_id=c.tmdb AND d.series IS NULL ORDER BY d.media_id,c.crew,c.position")?,
        "collection" if app=="radarr"=>collection::movie_collections(db,id.or(numeric(&fields,"tmdbId")?))?,
        "importlist/movie" if app=="radarr"=>return collection::list_movies(db,&fields),
        "statistics" if tv=>return system::statistics(db,query),

        "indexer/categories" if pr => {
            return json_rows(
                db,
                "SELECT value FROM capabilities,json_each(body,'$.categories') GROUP BY json_extract(value,'$.id') ORDER BY json_extract(value,'$.id')",
            );
        }
        "search" if pr => {
            let mut q = Fields::new();
            for (from, to) in [
                ("query", "q"),
                ("indexerIds", "indexerIds"),
                ("categories", "cat"),
            ] {
                if let Some(v) = fields.get(from) {
                    q.insert(to.into(), v.clone());
                }
            }
            let kind = fields
                .get("type")
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            q.insert(
                "t".into(),
                match kind.as_str() {
                    "movie" => "movie",
                    "tv" | "tvsearch" => "tvsearch",
                    "music" => "music",
                    "book" => "book",
                    _ => "search",
                }
                .into(),
            );
            let limit = numeric(&fields, "limit")?.unwrap_or(100).clamp(1, 1000) as usize;
            let offset = numeric(&fields, "offset")?.unwrap_or(0).max(0) as usize;
            let result = indexer::query(db, &q, "interactive")?;
            let mut releases:Vec<Value>=result["items"].as_array().unwrap().iter().skip(offset).take(limit).enumerate().map(|(n,v)|{
                let mut row=json!({"id":n+offset+1,"title":v["title"],"size":v["bytes"],"indexerId":v["indexerId"],"indexer":v["source"],"guid":v["url"],"downloadUrl":v["url"]});
                if v["seeders"].is_number(){row["seeders"]=v["seeders"].clone()}
                if v["tmdb"].is_number(){row["tmdbId"]=v["tmdb"].clone()}
                row
            }).collect();
            indexer::cache_downloads(db,&mut releases)?;
            return Ok(Value::Array(releases));
        }
        "system/routes"|"system/routes/duplicate" if id.is_none()=>{
          let routes=manifest(app,version);
          return Ok(if resource.ends_with("/duplicate"){duplicates(&routes)}else{json!(routes.join("\n"))})
        }
        "system/status" => return system::status(db, app, version),
        "health" => return if pr { checks(db) } else { system::health(db, app, version) },
        "tag" | "tag/detail" => tags::rows(db, app, resource == "tag/detail")?,
        "system/task" => system::tasks(db, tv)?,
        "system/backup" => maintenance::backups(db)?,
        "metadata" if !pr=>sidecar::list(db,tv)?,
        "metadata/schema" if !pr=>return Ok(sidecar::schema(tv)),
        "indexerproxy/schema" if pr=>return Ok(indexer_proxy::schema()),
        "indexerproxy" if pr=>indexer_proxy::list(db)?,
        "indexer/schema"=>return Ok(if pr { indexer::schema(db, pr, tv)? } else { providers::shown(indexer::schema(db, pr, tv)?, app, true) }),
        "indexer" => json_rows(
            db,
            "SELECT json_object('id',id,'name',name,'tags',json(coalesce((SELECT json_array(t.tag) FROM provider_tags t WHERE t.source=effective_sources.name),'[]')),'priority',priority,'appProfileId',profile,'enable',json(iif(enabled,'true','false')),'enableRss',json(iif(enabled AND rss,'true','false')),'enableAutomaticSearch',json(iif(enabled AND automatic,'true','false')),'enableInteractiveSearch',json(iif(enabled AND interactive,'true','false')),'supportsSearch',json('true'),'supportsRss',json('true'),'implementation','Generic','fields',json_array(json_object('name','endpoint','type','password','value',''),json_object('name','categories','type','tag','value',json(iif(json_valid('['||cats||']'),'['||cats||']','[]'))))) FROM effective_sources",
        )?,
        "indexerstats" if pr => {
            let stats = json_rows(
                db,
                "SELECT json_object('indexerId',a.id,'indexerName',p.name,'numberOfQueries',coalesce(m.calls,0),'numberOfFailedQueries',coalesce(m.failed,0),'averageResponseTime',coalesce(m.elapsed/m.calls,0)) FROM providers p JOIN api_ids a ON a.domain='indexer' AND a.label=p.name LEFT JOIN metrics m ON m.provider=p.name",
            )?;
            return Ok(json!({"indexers":stats,"hosts":[],"userAgents":[]}));
        }
        "indexerstatus" if pr => json_rows(
            db,
            "SELECT json_object('id',a.id,'indexerId',a.id,'mostRecentFailure',strftime('%Y-%m-%dT%H:%M:%SZ',m.last_run)) FROM providers p JOIN api_ids a ON a.domain='indexer' AND a.label=p.name JOIN metrics m ON m.provider=p.name WHERE m.last_ok=0",
        )?,
        "rootfolder" if !pr => roots::listing(db,if tv{"series"}else{"movie"},version,true)?,
        "qualityprofile" if !pr => quality::list(db,tv)?,
        "series" if tv => {
            let mut filter = id.map(|n| format!(" AND a.id={n}")).unwrap_or_default();
            if let Some(tvdb) = numeric(&fields, "tvdbId")? {
                filter += &format!(" AND a.label IN (SELECT s.series FROM shows s JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb WHERE json_extract(t.body,'$.tvdb')={tvdb})");
            }
            let mut rows = json_rows(
                db,
                &format!(
                    "SELECT json_object('id',a.id,'title',a.label,'premiered',s.premiered,'added',coalesce((SELECT strftime('%Y-%m-%dT%H:%M:%SZ',added,'unixepoch') FROM series_choices WHERE series=a.label),'0001-01-01T00:00:00Z'),'tmdbId',coalesce(s.tmdb,0),'overview',s.summary,'seriesType',coalesce((SELECT type FROM series_types WHERE series=a.label),'standard'),'qualityProfileId',coalesce((SELECT profile FROM series_quality WHERE series=a.label),s.target,max(m.target)),'tags',json(coalesce((SELECT json_group_array(value) FROM (SELECT DISTINCT j.value FROM details e JOIN media o ON o.id=e.media_id JOIN json_each(o.tags) j WHERE e.series=a.label ORDER BY 1)),'[]'))) FROM api_ids a LEFT JOIN shows s ON s.series=a.label LEFT JOIN details d ON d.series=a.label COLLATE NOCASE LEFT JOIN media m ON m.id=d.media_id WHERE a.domain='series'{filter} GROUP BY a.id"
                ),
            )?;
            let pictures = fields.get("includeSeasonImages").is_some_and(|v| v.eq_ignore_ascii_case("true"))
                || fields.get("includeSubresources").is_some_and(|v| v.split(',').any(|v| v.eq_ignore_ascii_case("seasonImages")));
            spread(db, rows.as_array_mut().map_or(&mut [], |all| all), |db, part| {
                let shows = series::Shows::load(db, version == "v5", pictures)?;
                part.iter_mut().try_for_each(|row| shows.complete(row))
            })?;
            rows
        }
        "series/season" if tv => {
            let id = parent.context("Missing series ID")?;
            return Ok(read(db, &format!("/sonarr/api/{version}/series/{id}"))?["seasons"].take());
        }
        "movie" | "moviefile" if app == "radarr" => media(db, false, resource, id, &fields)?,
        "episode" | "episodefile" if tv => media(db, true, resource, id, &fields)?,
        "calendar" | "wanted/missing" | "wanted/cutoff" if !pr => {
            media(db, tv, resource, id, &fields)?
        }
        "queue" | "queue/details" | "queue/status" if !pr => return queue::read(db, app, version, resource, &fields),
        _ => bail!("No adapter for this endpoint"),
    };
    if resource == "indexer" {
        site::describe(db, &mut rows)?;
    }
    if resource == "indexer" && !pr {
        let allowed=db.prepare_cached("SELECT source,enabled AND rss,enabled AND automatic,enabled AND interactive,priority FROM target_sources WHERE target=?")?.query_map([if tv{1}else{2}],|r|Ok((r.get::<_,i64>(0)?,(r.get::<_,bool>(1)?,r.get::<_,bool>(2)?,r.get::<_,bool>(3)?,r.get::<_,i64>(4)?))))?.collect::<rusqlite::Result<HashMap<_,_>>>()?;
        let reserved = db
            .prepare_cached("SELECT source,tags FROM source_tags WHERE target=?")?
            .query_map([if tv { 1 } else { 2 }], |r| Ok((r.get::<_, String>(0)?, tags::read(&r.get::<_, String>(1)?))))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let goals = db
            .prepare_cached("SELECT source,ratio,minutes FROM seed_goals")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, Option<f64>>(1)?, r.get::<_, Option<i64>>(2)?))))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let settings = trackers::all(db)?;
        let clients = clients::configured(db)?;
        let routes = db
            .prepare_cached("SELECT provider,client FROM routes")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let packs = db
            .prepare_cached("SELECT source,days FROM season_only")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        rows.as_array_mut().unwrap().retain_mut(|v| {
            let Some((rss, auto, interactive, priority)) =
                v["id"].as_i64().and_then(|id| allowed.get(&id))
            else {
                return false;
            };
            v["enableRss"] = json!(rss);
            v["enableAutomaticSearch"] = json!(auto);
            v["enableInteractiveSearch"] = json!(interactive);
            v["priority"] = json!(priority);
            let own = v["name"].as_str().and_then(|n| settings.get(n));
            let route = v["name"].as_str().and_then(|n| routes.get(n));
            v["downloadClientId"] = json!(clients.iter().find(|c| Some(&c.1) == route).map_or(0, |c| c.0));
            if tv {
                v["seasonSearchMaximumSingleEpisodeAge"] = json!(v["id"].as_i64().and_then(|id| packs.get(&id)).copied().unwrap_or(0));
            }
            v["protocol"] = json!("unknown");
            v["tags"] = json!(v["name"].as_str().and_then(|n| reserved.get(n)).cloned().unwrap_or_default());
            let (ratio, minutes) = v["name"].as_str().and_then(|n| goals.get(n)).copied().unwrap_or_default();
            if let Some(fields) = v["fields"].as_array_mut() {
                fields.push(json!({"name":"seedCriteria.seedRatio","type":"number","value":ratio}));
                fields.push(json!({"name":"seedCriteria.seedTime","type":"number","value":minutes}));
            }
            if let Some(s) = own {
                trackers::dress(v, s);
            }
            true
        });
        rows = providers::shown(rows, app, false);
    }
    if let Some(records) = rows.as_array_mut() {
        for rec in records {
            if let Some(obj) = rec.as_object_mut() {
                match resource {
                    "indexer" if pr => {
                        for field in [
                            "enableRss",
                            "enableAutomaticSearch",
                            "enableInteractiveSearch",
                        ] {
                            obj.remove(field);
                        }
                    }
                    "indexer" => {
                        obj.remove("enable");
                        obj.remove("appProfileId");
                    }
                    "rootfolder" if version != "v5" => {
                        obj.remove("isEmpty");
                    }
                    _ => (),
                }
            }
        }
    }
    if matches!(resource, "credit" | "alttitle")
        && let Some(mid) = numeric(&fields, "movieId")?.or(numeric(&fields, "movieMetadataId")?)
    {
        if let Some(items) = rows.as_array_mut() {
            items.retain(|v| v["movieMetadataId"] == mid);
        }
    }
    if let Some(id) = id {
        return rows
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == id))
            .cloned()
            .context("Record not found");
    }
    Ok(rows)
}

/// The numbers TheXEM gives each episode.
pub fn number_like_releases(db: &Connection, rows: &mut Value) -> Result<()> {
    for row in rows.as_array_mut().into_iter().flatten() {
        let scene = scene::of(db, row["id"].as_i64().unwrap_or(0))?;
        row["unverifiedSceneNumbering"] = json!(scene.unverified);
        for (key, value) in [
            ("sceneSeasonNumber", scene.season),
            ("sceneEpisodeNumber", scene.episode),
            ("sceneAbsoluteEpisodeNumber", scene.absolute),
        ] {
            if let Some(n) = value {
                row[key] = json!(n);
            }
        }
    }
    Ok(())
}
/// Anime episodes are also counted through every season.
pub fn number_absolutely(db: &Connection, rows: &mut Value) -> Result<()> {
    let anime = db
        .prepare_cached("SELECT a.id,t.series FROM series_types t JOIN api_ids a ON a.domain='series' AND a.label=t.series COLLATE NOCASE WHERE t.type='anime'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<HashMap<i64, String>>>()?;
    let mut counted = HashMap::new();
    for row in rows.as_array_mut().into_iter().flatten() {
        let Some((id, series)) = row["seriesId"].as_i64().and_then(|id| Some((id, anime.get(&id)?)))
        else {
            continue;
        };
        if !counted.contains_key(&id) {
            counted.insert(id, resolve::absolute(&resolve::episodes(db, series)?));
        }
        if let Some(n) = row["id"].as_i64().and_then(|mid| counted[&id].get(&mid)) {
            row["absoluteEpisodeNumber"] = json!(n);
        }
    }
    Ok(())
}
fn indexer_history(db: &Connection, name: &str, f: &Fields) -> Result<Value> {
    let mut from = "FROM indexer_events h JOIN api_ids a ON a.domain='indexer' AND a.label=h.source WHERE 1=1".to_string();
    if let Some(id) = numeric(f, "indexerId")? {
        from += &format!(" AND a.id={id}")
    }
    if let Some(date) = f.get("date") {
        let epoch: i64 = db.query_row("SELECT unixepoch(?)", [date], |r| r.get(0))?;
        from += &format!(" AND h.stamp>=datetime({epoch},'unixepoch')");
    }
    let projection = "json_object('id',h.id,'indexerId',a.id,'successful',json(iif(h.success,'true','false')),'date',strftime('%Y-%m-%dT%H:%M:%SZ',h.stamp),'eventType',iif(h.mode='rss','indexerRss','indexerQuery'),'data',json_object('elapsed',CAST(h.elapsed AS TEXT)))";
    if name == "history" {
        if f.contains_key("date") {
            return paged(db, &from, projection, "h.id", f);
        }
        let only = numeric(f, "indexerId")?.map_or(String::new(), |id| format!(" WHERE a.id={id}"));
        let count = format!("SELECT coalesce(sum(n),0) FROM (SELECT source,count(*) n FROM indexer_events GROUP BY source) h JOIN api_ids a ON a.domain='indexer' AND a.label=h.source{only}");
        paged_by(db, &count, &from, projection, "h.id", f)
    } else {
        json_rows(db, &format!("SELECT {projection} {from} ORDER BY h.id DESC"))
    }
}

// This is the mapped compatibility surface for the requested version.
// Keep the report scoped to the current mount and free of query values.
fn manifest(app: &str, version: &str) -> Vec<String> {
    let prefix = format!("{app} {version} ");
    include_str!("routes.txt")
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .map(str::to_owned)
        .collect()
}
pub fn duplicates(routes: &[String]) -> Value {
    let mut groups = std::collections::BTreeMap::<String, Vec<&String>>::new();
    for route in routes {
        let key = route
            .split('/')
            .map(|part| {
                if part.starts_with('{') && part.ends_with('}') {
                    "{}"
                } else {
                    part
                }
            })
            .collect::<Vec<_>>()
            .join("/")
            .to_ascii_lowercase();
        groups.entry(key).or_default().push(route);
    }
    groups.retain(|_, v| v.len() > 1);
    json!(groups)
}

fn health_details(db: &Connection, out: &mut Vec<Value>) -> Result<()> {
    let mut report = |id: i64, source: &str, level: &str, message: &str| {
        out.push(json!({"id":id,"source":source,"type":level,"message":message}));
    };
    for (id, source, sql, message) in [
        (
            7,
            "Commands",
            "SELECT 1 FROM commands c WHERE status IN ('failed','orphaned') AND NOT EXISTS(SELECT 1 FROM commands later WHERE later.name=c.name AND later.id>c.id AND later.status='completed') LIMIT 1",
            "A command failed or was interrupted. Review command history before retrying.",
        ),
        (
            8,
            "Commands",
            "SELECT 1 FROM commands WHERE status='queued' AND queued<datetime('now','-1 hour') LIMIT 1",
            "Work has been queued for over an hour. Check the running command.",
        ),
        (
            9,
            "Downloads",
            "SELECT 1 FROM transfers t JOIN jobs j ON j.id=t.job WHERE j.state='Blocked' AND t.status IN ('error','Failed','removed') LIMIT 1",
            "A download failed. Review the client history before retrying.",
        ),
        (
            10,
            "Imports",
            "SELECT 1 FROM transfer_outputs o JOIN jobs j ON j.id=o.job WHERE j.state='Awaiting import' AND EXISTS(SELECT 1 FROM path_mappings p WHERE p.host=o.host) AND NOT EXISTS(SELECT 1 FROM path_mappings p WHERE p.host=o.host AND (p.remote=o.location OR substr(o.location,1,length(p.remote)+1)=p.remote||'/' OR (substr(o.location,2,2)=':/' AND (p.remote=o.location COLLATE NOCASE OR substr(o.location,1,length(p.remote)+1)=p.remote||'/' COLLATE NOCASE)))) LIMIT 1",
            "A completed download has no matching client path. Review remote path mappings.",
        ),
    ] {
        if db.prepare_cached(sql)?.exists([])? {
            report(id, source, "warning", message);
        }
    }
    if outbound::tmdb_paused().unwrap_or(false) {
        report(
            13,
            "TMDB",
            "warning",
            "New TMDB requests are paused. Review credentials and access in Settings.",
        );
    }
    let seconds = outbound::remaining().unwrap_or(-1);
    if seconds > 0 {
        report(
            12,
            "TMDB",
            "warning",
            &format!(
                "TMDB requests paused for {seconds} more seconds. Check credentials and recent rate limits before retrying."
            ),
        );
    }
    if seconds < 0 {
        report(
            12,
            "TMDB",
            "error",
            "Provider cooldown storage is unavailable. Outbound requests are blocked.",
        );
    }
    let (failing, all) = connections::failing(db)?;
    if !failing.is_empty() {
        let message = if all {
            "All connections are unavailable due to failures".to_owned()
        } else {
            format!("Connections unavailable due to failures: {}", failing.join(", "))
        };
        report(40, "Connections", if all { "error" } else { "warning" }, &message);
    }
    let (paused, all, lost) = lists::health(db)?;
    if !paused.is_empty() {
        let message = if all { "All lists are unavailable due to failures".to_owned() } else { format!("Lists unavailable due to failures: {}", paused.join(", ")) };
        report(41, "Import lists", if all { "error" } else { "warning" }, &message);
    }
    if !lost.is_empty() {
        report(42, "Import lists", "error", &format!("Missing root folders for import lists: {}", lost.join(" | ")));
    }
    let offline = library::offline(db, std::path::Path::new("media"))?;
    if !offline.is_empty() {
        report(14, "Library", "error", &library::warning(&offline));
    }
    let reserve = if preferences::flag(db, "skip_space")? { 0 } else { preferences::whole(db, "min_space")? as u64 * 1048576 };
    let mut st = db.prepare_cached("SELECT id,path FROM managed_roots ORDER BY id")?;
    for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))? {
        let (id, raw) = row?;
        let source = format!("Root folder {id}");
        let code = 1000i64.saturating_add(id);
        let Ok(path) = files::scoped(&raw) else {
            report(
                code,
                &source,
                "error",
                "Root folder unavailable. Check the root folders under Settings → Media Management.",
            );
            continue;
        };
        if !path.starts_with("media") || std::fs::read_dir(&path).is_err() {
            report(
                code,
                &source,
                "error",
                "Cannot read the registered folder. Check its location and permissions.",
            );
        } else if path.metadata().is_ok_and(|m| m.permissions().readonly()) {
            report(
                code,
                &source,
                "warning",
                "The registered folder has the read-only attribute. Verify import permissions.",
            );
        } else {
            match integration::disk_at(&raw)
                .ok()
                .and_then(|v| v[0]["freeSpace"].as_u64())
            {
                None => report(
                    code,
                    &source,
                    "warning",
                    "Unable to determine available storage.",
                ),
                Some(free) if free < reserve => report(
                    code,
                    &source,
                    "error",
                    "Available space is below the configured import reserve.",
                ),
                _ => {}
            }
        }
    }
    Ok(())
}
