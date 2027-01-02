//! What the APIs say about the application itself: status, scheduled tasks, health and library statistics.
use super::*;
use catalog::json_rows;
use rusqlite::OptionalExtension;
use std::{sync::OnceLock, time::SystemTime};

static STARTED: OnceLock<SystemTime> = OnceLock::new();
/// Remember when Slayarr started.
pub fn started() {
    STARTED.get_or_init(SystemTime::now);
}
fn seconds(at: SystemTime) -> i64 {
    at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
fn stamp(db: &Connection, at: i64) -> Result<String> {
    Ok(db.prepare_cached("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?,'unixepoch')")?.query_row([at], |r| r.get(0))?)
}
/// A line of /etc/os-release.
fn release(key: &str) -> Option<String> {
    let text = std::fs::read_to_string("/etc/os-release").ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))?;
    Some(line.trim_matches('"').to_owned()).filter(|s| !s.is_empty())
}
/// The version of the original whose API this is. Clients choose by it what they ask for: below Sonarr 4,
/// Seerr wants a language profile. Slayarr's own version is the package version.
pub fn original(tv: bool) -> &'static str {
    if tv { "5.0.0.0" } else { "7.2.0.0" }
}
pub fn status(db: &Connection, app: &str, version: &str) -> Result<Value> {
    let ver = env!("CARGO_PKG_VERSION");
    let start = seconds(*STARTED.get_or_init(SystemTime::now));
    let built = std::env::current_exe().and_then(|p| p.metadata()?.modified()).map_or(start, seconds);
    let schema: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let login = account::guarded(db)?;
    let mut out = json!({
        "appName":"Slayarr","instanceName":preferences::text(db, "instance_name")?,"version":if app == "prowlarr" { ver } else { original(app == "sonarr") },"buildTime":stamp(db, built)?,
        "isDebug":cfg!(debug_assertions),"isProduction":!cfg!(debug_assertions),"isAdmin":false,"isUserInteractive":false,
        "startupPath":std::env::current_dir().map_or_else(|_| ".".into(), |p| p.to_string_lossy().into_owned()),"appData":"data",
        "osName":release("ID").unwrap_or_else(|| std::env::consts::OS.into()),"osVersion":release("VERSION_ID").unwrap_or_default(),
        "isNetCore":false,"isLinux":cfg!(target_os = "linux"),"isOsx":cfg!(target_os = "macos"),"isWindows":cfg!(windows),"isDocker":true,
        "mode":"console","branch":"local","authentication":if login { "forms" } else { "none" },"databaseType":"sqLite","databaseVersion":rusqlite::version(),
        "migrationVersion":schema,"urlBase":format!("{}/{app}", url_base()),"runtimeName":"Rust","runtimeVersion":ver,"startTime":stamp(db, start)?,
        "packageVersion":ver,"packageAuthor":"Slayarr","packageUpdateMechanism":"docker","packageUpdateMechanismMessage":"Update the container image"
    });
    if version != "v5" {
        out["isContainerized"] = json!(true);
    }
    Ok(out)
}

/// Remember that a task ran, whether by schedule or by command.
pub fn ran(db: &Connection, name: &str, start: SystemTime) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO task_runs(name,started,ended) VALUES(?,?,unixepoch())")?
        .execute(params![name, seconds(start)])?;
    Ok(())
}
/// The upstream task that a step of the schedule does.
pub fn steps(step: &str) -> &'static [&'static str] {
    match step {
        "sync" => &["RefreshMonitoredDownloads"],
        "lists" => &["ImportListSync", "RefreshCollections"],
        "tmdb-due" => &["RefreshMovie", "RefreshSeries"],
        "scene" => &["UpdateSceneMapping"],
        "poll" => &["RssSync"],
        "backup" => &["Backup"],
        "health" => &["CheckHealth"],
        "updates" => &["ApplicationCheckUpdate", "ApplicationUpdateCheck"],
        _ => &[],
    }
}
/// The tasks that run by themselves, as upstream names them, with the minutes in between.
pub fn tasks(db: &Connection, tv: bool) -> Result<Value> {
    let interval = catalog::option(db, "interval")?.parse::<i64>().unwrap_or(30);
    let mut all = vec![
        ("ApplicationUpdateCheck", 360),
        ("Backup", preferences::whole(db, "backup_days")? * 1440),
        ("CheckHealth", 360),
        ("CleanUpRecycleBin", 60),
        ("Housekeeping", 60),
        ("ImportListSync", 60),
        ("RefreshMonitoredDownloads", preferences::whole(db, "check_interval")?),
        ("RssSync", interval),
    ];
    all.extend(if tv { [("RefreshSeries", 1440), ("UpdateSceneMapping", 180)] } else { [("RefreshCollections", 1440), ("RefreshMovie", 1440)] });
    all.sort();
    let mut out = vec![];
    let scheduled: bool = db.query_row("SELECT enabled FROM settings", [], |r| r.get(0))?;
    for (n, (name, interval)) in all.into_iter().enumerate() {
        // With the schedule off, only the tidying up goes on. An interval of 0 means disabled.
        let interval = if scheduled || matches!(name, "CleanUpRecycleBin" | "Housekeeping") { interval } else { 0 };
        let name = if name == "ApplicationUpdateCheck" && !tv { "ApplicationCheckUpdate" } else { name };
        let (start, end) = db
            .prepare_cached("SELECT started,ended FROM task_runs WHERE name=?")?
            .query_row([name], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .optional()?
            .unwrap_or_else(|| {
                // Nothing yet. Then the first run is counted from the start.
                let at = seconds(*STARTED.get_or_init(SystemTime::now));
                (at, at)
            });
        let took = (end - start).max(0);
        out.push(json!({
            "id":n + 1,"name":commands::words(name),"taskName":name,"interval":interval,"lastExecution":stamp(db, end)?,"lastStartTime":stamp(db, start)?,
            "nextExecution":stamp(db, end + interval * 60)?,"lastDuration":format!("{:02}:{:02}:{:02}", took / 3600, took / 60 % 60, took % 60)
        }));
    }
    Ok(Value::Array(out))
}

/// The part of Slayarr that an event comes from. Only commands and the steps of a cycle say so.
fn component(note: &str) -> &str {
    let head = note.split_once(" • ").map_or("", |(head, _)| head);
    let command = head.strip_suffix(" completed").or_else(|| head.strip_suffix(" failed")).filter(|name| commands::known(name));
    command.unwrap_or(if automation::STEPS.contains(&head) { "Schedule" } else { "Slayarr" })
}
pub fn log(db: &Connection, f: &Fields) -> Result<Value> {
    let number = |k: &str, other: i64| f.get(k).and_then(|s| s.parse::<i64>().ok()).filter(|n| *n > 0).unwrap_or(other);
    let (page, size) = (number("page", 1), number("pageSize", 10).min(1000));
    let up = f.get("sortDirection").is_some_and(|v| v.eq_ignore_ascii_case("ascending"));
    // A task that failed is an error. Anything else that didn't work out is a warning.
    const LEVEL: &str = "CASE WHEN note LIKE '% failed • %' OR note LIKE '%error • %' THEN 'error'
        WHEN note LIKE '%fail%' OR note LIKE 'could not %' OR note LIKE 'unable to %' OR note LIKE 'imported any available %' OR note LIKE '% was not %' OR note LIKE '% could not be %' THEN 'warn' ELSE 'info' END";
    // A level includes everything that is more serious.
    let only = match f.get("level").map(String::as_str) {
        Some("fatal") => "0".into(),
        Some("error") => format!("{LEVEL}='error'"),
        Some("warn") => format!("{LEVEL}<>'info'"),
        _ => "1".to_owned(),
    };
    let total: i64 = db.query_row(&format!("SELECT count(*) FROM events WHERE {only}"), [], |r| r.get(0))?;
    let mut records = json_rows(
        db,
        &format!(
            "SELECT json_object('id',id,'time',strftime('%Y-%m-%dT%H:%M:%SZ',stamp),'level',{LEVEL},'logger','Slayarr','message',note) FROM events WHERE {only} ORDER BY id {} LIMIT {size} OFFSET {}",
            if up { "ASC" } else { "DESC" },
            (page - 1).saturating_mul(size)
        ),
    )?;
    for row in records.as_array_mut().into_iter().flatten() {
        let note = row["message"].as_str().unwrap_or_default().to_owned();
        row["logger"] = json!(component(&note));
        row["message"] = json!(logs::redact(&note));
    }
    Ok(json!({"page":page,"pageSize":size,"sortKey":"time","sortDirection":if up{"ascending"}else{"descending"},"totalRecords":total,"records":records}))
}

/// Gives a problem the name and the help page that upstream has for the same one, and returns its reason.
fn describe(row: &mut Value, app: &str) -> Result<String> {
    let own = row.as_object_mut().context("Invalid health check")?;
    own.remove("only");
    if let (Some(Value::String(reason)), Some(Value::String(wiki))) = (own.remove("reason"), own.remove("wiki")) {
        row["wikiUrl"] = json!(format!("https://wiki.servarr.com/{app}/system#{wiki}"));
        return Ok(reason);
    }
    let (source, reason, help) = match row["id"].as_i64().unwrap_or(0) {
        2 => ("IndexerRssCheck", "indexerRssNoIndexersEnabled", "no-indexers-available-with-rss-sync-enabled"),
        15 => ("IndexerSearchCheck", "indexerSearchNoAutomatic", "no-indexers-available-with-automatic-search-enabled"),
        16 => ("IndexerSearchCheck", "indexerSearchNoInteractive", "no-indexers-available-with-interactive-search-enabled"),
        10 => ("RemotePathMappingCheck", "remotePathMappingGenericPermissions", "remote-path-mapping"),
        40 => ("NotificationStatusCheck", if row["type"] == "error" { "notificationStatusAll" } else { "notificationStatusSingle" }, "notifications-are-unavailable-due-to-failures"),
        41 => ("ImportListStatusCheck", if row["type"] == "error" { "importListStatusAllUnavailable" } else { "importListStatusUnavailable" }, "import-lists-are-unavailable-due-to-failures"),
        42 => ("ImportListRootFolderCheck", if row["message"].as_str().is_some_and(|m| m.contains(" | ")) { "importListRootFolderMultipleMissing" } else { "importListRootFolderMissing" }, "import-list-missing-root-folder"),
        14 | 1001.. => ("RootFolderCheck", "rootFolderMissing", "missing-root-folder"),
        _ => ("", OWN, "health"),
    };
    if !source.is_empty() {
        row["source"] = json!(source);
    }
    row["wikiUrl"] = json!(format!("https://wiki.servarr.com/{app}/system#{help}"));
    Ok(reason.to_owned())
}
/// The reason of a problem that only Slayarr knows.
const OWN: &str = "serverNotification";
/// The health checks with the names, reasons and help pages that upstream gives the same problems.
pub fn health(db: &Connection, app: &str, version: &str) -> Result<Value> {
    let mut rows = compat::checks(db)?;
    let all = rows.as_array_mut().context("Invalid health checks")?;
    all.retain(|row| matches!(row["only"].as_str(), None | Some("")) || row["only"] == app);
    for row in all {
        let reason = describe(row, app)?;
        if version == "v5" {
            row["reason"] = json!(reason);
        }
    }
    Ok(rows)
}
/// The same for the web page. What both applications report is there once, and `only` is the type that
/// anything else is about. The help is upstream's, so Slayarr's own problems have none.
pub fn problems(db: &Connection) -> Result<Value> {
    let mut rows = compat::checks(db)?;
    for row in rows.as_array_mut().into_iter().flatten() {
        let (app, only) = match row["only"].as_str() {
            Some("sonarr") => ("sonarr", "series"),
            Some("radarr") => ("radarr", "movie"),
            _ => ("radarr", ""),
        };
        if describe(row, app)? == OWN {
            row["wikiUrl"] = json!("");
        }
        row["only"] = json!(only);
    }
    Ok(rows)
}

/// What the web page counts beside Queue and System, for both types together, and what tasks said just now. The health
/// checks look at disks, so they only run when they are asked for.
pub fn signs(db: &Connection, health: bool) -> Result<Value> {
    let (mut count, mut errors, mut warnings) = (0, false, false);
    for (app, version) in [("radarr", "v3"), ("sonarr", "v5")] {
        let mut fields = Fields::new();
        // Downloads without a title belong to neither type, so only one of the two counts them.
        if app == "radarr" {
            fields.insert(queue::NAMELESS.into(), "1".into());
        }
        let part = queue::read(db, app, version, "queue/status", &fields)?;
        count += part["totalCount"].as_i64().unwrap_or(0);
        errors |= part["errors"] == true;
        warnings |= part["warnings"] == true;
    }
    let mut tasks = commands::listed(db)?;
    let just_now: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now','-15 seconds')", [], |r| r.get(0))?;
    if let Some(rows) = tasks.as_array_mut() {
        rows.retain(|r| r["sendUpdatesToClient"] == true && r["ended"].as_str().is_none_or(|at| at >= just_now.as_str()));
    }
    let mut out = json!({"queue":{"count":count,"errors":errors,"warnings":warnings},"tasks":tasks});
    if health {
        let rows = problems(db)?;
        let rows = rows.as_array().context("Invalid health checks")?;
        out["health"] = json!({"count":rows.len(),"errors":rows.iter().any(|r| r["type"] == "error"),"warnings":rows.iter().any(|r| r["type"] == "warning")});
    }
    Ok(out)
}

/// Counts of the series that a filter leaves over. `query` is the address after the question mark,
/// because a value may be given more than once.
pub fn statistics(db: &Connection, query: &str) -> Result<Value> {
    let asked = |key: &str| -> Vec<String> {
        form_urlencoded::parse(query.as_bytes())
            .filter(|(k, v)| k.trim_end_matches("[]").eq_ignore_ascii_case(key) && !v.is_empty())
            .map(|(_, v)| v.into_owned())
            .collect()
    };
    let flag = |key: &str| asked(key).first().map(|v| v.eq_ignore_ascii_case("true"));
    // An empty choice leaves everything, and otherwise the choice may be turned around.
    let keeps = |key: &str, test: &dyn Fn(&str) -> bool| {
        let all = asked(key);
        all.is_empty() || all.iter().any(|v| test(v)) != flag(&format!("{key}Not")).unwrap_or(false)
    };
    let mut shows = compat::read(db, "/sonarr/api/v5/series")?;
    let mut shows = std::mem::take(shows.as_array_mut().context("Invalid series list")?);
    shows.retain(|s| {
        let is = |v: &Value, n: &str| n.parse::<i64>().is_ok_and(|n| *v == n);
        let path = format!("{}/", s["path"].as_str().unwrap_or_default().trim_end_matches('/'));
        keeps("rootFolderPaths", &|v| path.starts_with(&format!("{}/", v.trim_end_matches(['/', '\\']))))
            && keeps("tagIds", &|v| s["tags"].as_array().is_some_and(|t| t.iter().any(|t| is(t, v))))
            && keeps("qualityProfileIds", &|v| is(&s["qualityProfileId"], v))
            && keeps("seriesTypes", &|v| s["seriesType"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(v)))
            && flag("monitored").is_none_or(|on| s["monitored"] == on)
    });
    let count = |test: &dyn Fn(&Value) -> bool| shows.iter().filter(|s| test(s)).count();
    let sum = |rows: &[&Value], key: &str| rows.iter().map(|s| s["statistics"][key].as_i64().unwrap_or(0)).sum::<i64>();
    let full = |s: &Value| s["statistics"]["episodeCount"].as_i64().is_some_and(|n| n > 0 && s["statistics"]["episodeFileCount"] == n);
    let all: Vec<&Value> = shows.iter().collect();
    let seasons: Vec<&Value> = shows.iter().flat_map(|s| s["seasons"].as_array().into_iter().flatten()).filter(|s| s["seasonNumber"].as_i64().is_some_and(|n| n > 0)).collect();
    let mut out = json!({"seriesCount":shows.len(),"monitoredSeriesCount":count(&|s| s["monitored"] == true),"completedSeriesCount":count(&full),
        "seasonCount":seasons.len(),"completedSeasonCount":seasons.iter().filter(|s| full(s)).count(),
        "sizeOnDisk":sum(&all, "sizeOnDisk"),"totalEpisodeCount":sum(&all, "totalEpisodeCount")});
    for status in ["continuing", "ended", "upcoming", "deleted"] {
        out[format!("{status}SeriesCount")] = json!(count(&|s| s["status"] == status));
    }
    for kind in ["standard", "daily", "anime"] {
        out[format!("{kind}SeriesCount")] = json!(count(&|s| s["seriesType"] == kind));
    }

    // Episodes and files, for the series that are left. Several episodes may share a file.
    let ids = json!(shows.iter().map(|s| &s["id"]).collect::<Vec<_>>()).to_string();
    let mut episodes = db.prepare("SELECT a.id,m.monitored,EXISTS(SELECT 1 FROM resting WHERE media_id=m.id),m.air,m.quality,m.path FROM api_ids a JOIN details d ON d.series=a.label COLLATE NOCASE JOIN media m ON m.id=d.media_id WHERE a.domain='series' AND a.id IN (SELECT value FROM json_each(?))")?;
    let mut rows = episodes.query([ids])?;
    let today: String = db.query_row("SELECT date('now')", [], |r| r.get(0))?;
    let (mut on, mut have, mut missing, mut later) = (0, 0, 0, 0);
    let mut files = HashMap::<String, (i64, i64, u64)>::new();
    while let Some(r) = rows.next()? {
        // An episode of a series that is off keeps its own choice, and only that is counted here.
        let (series, monitored, resting, air, quality, path) = (r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, bool>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?, r.get::<_, Option<String>>(5)?);
        on += (monitored || resting) as i64;
        if quality >= 0 {
            have += 1;
            if let Some(path) = path {
                let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
                files.entry(path).or_insert((series, quality, bytes));
            }
        } else if air.is_empty() || air > today {
            later += 1;
        } else {
            missing += monitored as i64;
        }
    }
    out["monitoredEpisodeCount"] = json!(on);
    out["downloadedEpisodeCount"] = json!(have);
    out["missingEpisodeCount"] = json!(missing);
    out["unairedEpisodeCount"] = json!(later);
    out["episodeFileCount"] = json!(files.len());
    let mut kinds = std::collections::BTreeMap::<i64, (i64, u64)>::new();
    let mut held = HashMap::<i64, (i64, u64)>::new();
    for (series, quality, bytes) in files.values() {
        let id = grade::tv_id(*quality).unwrap_or(0);
        for entry in [kinds.entry(id).or_default(), held.entry(*series).or_default()] {
            entry.0 += 1;
            entry.1 += bytes;
        }
    }
    out["qualityStatistics"] = kinds
        .into_iter()
        .map(|(id, (n, bytes))| json!({"quality":grade::model(grade::accept(id, true).unwrap_or(0), true),"episodeFileCount":n,"sizeOnDisk":bytes}))
        .collect();
    let group = |test: &dyn Fn(&Value) -> bool| {
        let those: Vec<i64> = shows.iter().filter(|s| test(s)).filter_map(|s| s["id"].as_i64()).collect();
        let (n, bytes) = those.iter().filter_map(|id| held.get(id)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        json!({"seriesCount":those.len(),"episodeFileCount":n,"sizeOnDisk":bytes})
    };
    let named = |mut row: Value, id: &str, label: &str, from: (i64, String)| {
        row[id] = json!(from.0);
        row[label] = json!(from.1);
        row
    };
    let pairs = |sql: &str| -> Result<Vec<(i64, String)>> { Ok(db.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?) };
    out["qualityProfileStatistics"] = pairs("SELECT id,name FROM profiles ORDER BY name")?
        .into_iter()
        .map(|p| named(group(&|s| s["qualityProfileId"] == p.0), "qualityProfileId", "name", p))
        .collect();
    out["tagStatistics"] = pairs("SELECT id,label FROM api_ids WHERE domain='tag' ORDER BY label")?
        .into_iter()
        .map(|p| named(group(&|s| s["tags"].as_array().is_some_and(|t| t.iter().any(|t| *t == p.0))), "tagId", "label", p))
        .collect();
    Ok(out)
}

/// How the APIs report an error: a status code and a body.
pub fn problem(e: &anyhow::Error, reading: bool) -> (u16, Value) {
    let text = e.to_string();
    let missing = text.ends_with("not found")
        || text == "Unknown series"
        || ["Unknown queue entry", "Unknown job", "Unknown delayed release", "Couldn't find requested", "Unable to find matching", "Unable to parse"].iter().any(|s| text.starts_with(s));
    let code = if let Some(s) = e.downcast_ref::<Status>() {
        s.0
    } else if missing || text == rusqlite::Error::QueryReturnedNoRows.to_string() {
        404
    } else if let Some(sql) = e.downcast_ref::<rusqlite::Error>().filter(|e| !matches!(e, rusqlite::Error::QueryReturnedNoRows)) {
        let clash = sql.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation);
        if clash && !reading { 409 } else { 500 }
    } else if e.downcast_ref::<std::io::Error>().is_some() {
        500
    } else if reading {
        404
    } else {
        // A rule was broken. Its text begins with the property when it is about one.
        let property = text.strip_prefix('\'').and_then(|s| s.split_once("' must ")).map_or_else(String::new, |(name, _)| name.replace(' ', ""));
        return (400, json!([{"propertyName":property,"errorMessage":text,"severity":"error"}]));
    };
    (code, json!({"message":text}))
}
/// The status code that upstream answers when something was created or changed.
pub fn code(app: &str, version: &str, method: &Method, resource: &str, tail: &[&str], code: u16) -> u16 {
    if code != 200 || app == "prowlarr" {
        return code;
    }
    let kept = matches!(
        resource,
        "autotagging" | "customfilter" | "customformat" | "delayprofile" | "downloadclient" | "exclusions" | "importlist" | "importlistexclusion" | "indexer"
            | "connection" | "metadata" | "movie" | "notification" | "qualityprofile" | "releaseprofile" | "remotepathmapping" | "rootfolder" | "series" | "tag"
    );
    match (method, tail) {
        (Method::Post, []) if kept => 201,
        // Radarr answers a changed path mapping with 200.
        (Method::Put, [id]) if (kept || matches!(resource, "episode" | "episodefile" | "moviefile" | "languageprofile")) && id.parse::<i64>().is_ok() => {
            if resource == "remotepathmapping" && app == "radarr" { 200 } else { 202 }
        }
        (Method::Put, ["bulk"]) if app == "sonarr" && version == "v3" => 202,
        _ => code,
    }
}
