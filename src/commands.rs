use super::*;
use rusqlite::{OptionalExtension, TransactionBehavior};
use std::path::Path;
use std::sync::{Condvar, Mutex};
static SIGNAL: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
/// Commands that need no request of their own. The web page uses the last three.
const NAMES: [&str; 8] = [
    "Backup",
    "CheckHealth",
    "RssSync",
    "RefreshMonitoredDownloads",
    "ImportListSync",
    "RescanFolders",
    "MissingSearch",
    "RefreshMetadata",
];
const BOTH: [&str; 18] = [
    "ApplicationUpdate",
    "CheckForFinishedDownload",
    "CleanUpRecycleBin",
    "ClearBlocklist",
    "ClearExpiredCache",
    "ClearLog",
    "DeleteLogFiles",
    "DeleteUpdateLogFiles",
    "Housekeeping",
    "ManualImport",
    "MessagingCleanup",
    "ProcessMonitoredDownloads",
    "RenameFiles",
    "ResetApiKey",
    "ResetQualityDefinitions",
    "Restart",
    "Shutdown",
    "Unknown",
];
const FILMS: [&str; 12] = [
    "ApplicationCheckUpdate",
    "BulkMoveMovie",
    "CutoffUnmetMoviesSearch",
    "DownloadedMoviesScan",
    "MissingMoviesSearch",
    "MoveMovie",
    "MoviesSearch",
    "RefreshCollections",
    "RefreshMovie",
    "RenameMovie",
    "RenameMovieFolder",
    "RescanMovie",
];
const SERIES: [&str; 14] = [
    "ApplicationUpdateCheck",
    "BulkMoveSeries",
    "CutoffUnmetEpisodeSearch",
    "DeleteSeriesFiles",
    "DownloadedEpisodesScan",
    "EpisodeSearch",
    "MissingEpisodeSearch",
    "MoveSeries",
    "RefreshSeries",
    "RenameSeries",
    "RescanSeries",
    "SeasonSearch",
    "SeriesSearch",
    "UpdateSceneMapping",
];
fn one(db: &Connection, id: i64) -> Result<Value> {
    rows(db, Some(id))?
        .as_array_mut()
        .unwrap()
        .pop()
        .context("Command not found")
}
/// Those that upstream runs without a word to the page. All others say how they are doing.
const QUIET: [&str; 15] = [
    "CheckForFinishedDownload",
    "CheckHealth",
    "CleanUpRecycleBin",
    "ClearExpiredCache",
    "DownloadedEpisodesScan",
    "DownloadedMoviesScan",
    "Housekeeping",
    "MessagingCleanup",
    "ProcessMonitoredDownloads",
    "RefreshMonitoredDownloads",
    "ResetQualityDefinitions",
    "Restart",
    "Shutdown",
    "Unknown",
    "UpdateSceneMapping",
];
pub fn known(name: &str) -> bool {
    NAMES.iter().chain(&BOTH).chain(&FILMS).chain(&SERIES).any(|n| *n == name)
}
/// "RssSync" as "Rss Sync".
pub fn words(name: &str) -> String {
    let mut words = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !words.is_empty() {
            words.push(' ');
        }
        words.push(c);
    }
    words
}
pub fn rows(db: &Connection, id: Option<i64>) -> Result<Value> {
    let sql = format!(
        "SELECT json_object('id',id,'name',name,'message',message,'status',status,'priority',priority,'trigger','manual',
          'body',json(coalesce(d.request,'{{}}')),
          'result',CASE status WHEN 'completed' THEN coalesce(d.result,'successful') WHEN 'failed' THEN 'unsuccessful' ELSE 'unknown' END,
          'queued',strftime('%Y-%m-%dT%H:%M:%SZ',queued),'started',strftime('%Y-%m-%dT%H:%M:%SZ',started),'ended',strftime('%Y-%m-%dT%H:%M:%SZ',ended),
          'duration',CASE WHEN ended IS NOT NULL AND started IS NOT NULL THEN time(unixepoch(ended)-unixepoch(started),'unixepoch') END,
          'stateChangeTime',strftime('%Y-%m-%dT%H:%M:%SZ',coalesce(started,ended)),'updateScheduledTask',json('false'))
         FROM commands LEFT JOIN command_details d ON d.command=id {} ORDER BY CASE status WHEN 'started' THEN 0 WHEN 'queued' THEN 1 ELSE 2 END,id DESC LIMIT 250",
        id.map(|i| format!("WHERE id={i}")).unwrap_or_default()
    );
    let mut rows = catalog::json_rows(db, &sql)?;
    for row in rows.as_array_mut().unwrap() {
        let name = row["name"].as_str().unwrap_or_default().to_owned();
        row["commandName"] = json!(words(&name));
        row["sendUpdatesToClient"] = json!(!QUIET.contains(&name.as_str()));
        row["body"]["name"] = json!(name);
        // Browsers all start like this, and say nothing about who asked.
        if let Some(agent) = row["body"]["clientUserAgent"].as_str().filter(|a| !a.starts_with("Mozilla/5.0")).map(str::to_owned) {
            row["clientUserAgent"] = json!(agent);
        }
    }
    Ok(rows)
}
/// The commands for the web page, with the names of the titles that they are about.
pub fn listed(db: &Connection) -> Result<Value> {
    let mut rows = rows(db, None)?;
    let mut series = db.prepare("SELECT label FROM api_ids WHERE domain='series' AND id=?")?;
    let mut media = db.prepare("SELECT title FROM media WHERE id=?")?;
    for row in rows.as_array_mut().unwrap() {
        let mut names = vec![];
        for (key, tv) in [("seriesId", true), ("seriesIds", true), ("movieId", false), ("movieIds", false), ("episodeIds", false)] {
            let given = &row["body"][key];
            for id in given.as_array().map_or(std::slice::from_ref(given), Vec::as_slice).iter().filter_map(Value::as_i64) {
                let name: Option<String> = if tv { &mut series } else { &mut media }.query_row([id], |r| r.get(0)).optional()?;
                names.extend(name);
            }
        }
        names.sort_by_cached_key(|n| n.to_lowercase());
        names.dedup();
        row["titles"] = json!(names);
    }
    Ok(rows)
}
/// A command with the name of the app that sends it, as upstream keeps it. Only the app's own request says it.
pub fn signed(data: &[u8], agent: Option<&str>) -> Result<Vec<u8>> {
    let mut body: Value = serde_json::from_slice(data)?;
    ensure!(body.is_object(), "Expected command object");
    body["clientUserAgent"] = json!(agent.map(|a| a.chars().take(200).collect::<String>()));
    Ok(body.to_string().into_bytes())
}
pub fn enqueue(db: &mut Connection, name: &str, priority: &str) -> Result<Value> {
    let name = NAMES
        .into_iter()
        .find(|v| v.eq_ignore_ascii_case(name))
        .context("Unsupported command name")?;
    submit(db, name, priority, None)
}
fn submit(db: &mut Connection, name: &str, priority: &str, body: Option<Value>) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let v = insert(&tx, name, priority, body)?;
    tx.commit()?;
    wake();
    Ok(v)
}
/// Queue a command as part of a larger change. Call `wake` once that is saved.
pub fn insert(tx: &Connection, name: &str, priority: &str, body: Option<Value>) -> Result<Value> {
    ensure!(
        matches!(priority, "high" | "normal" | "low"),
        "Invalid priority"
    );
    let body = body.map(|v| v.to_string());
    // The same request is only queued once. Different ones wait side by side.
    // A list may have been saved after a running sync passed it, so only a waiting sync counts.
    if let Some(id) = tx
        .query_row(
            "SELECT c.id FROM commands c LEFT JOIN command_inputs i ON i.command=c.id WHERE c.name=?1 AND (c.status='queued' OR c.status='started' AND ?1<>'ImportListSync') AND i.body IS ?2",
            params![name, body],
            |r| r.get(0),
        )
        .optional()?
    {
        return one(tx, id);
    }
    tx.execute("INSERT INTO commands(name,priority) VALUES(?,?)", [name, priority])?;
    let id = tx.last_insert_rowid();
    if let Some(body) = body {
        tx.execute("INSERT INTO command_inputs(command,body) VALUES(?,?)", params![id, body])?;
    }
    one(tx, id)
}
pub fn cancel(db: &Connection, id: i64) -> Result<()> {
    ensure!(db.execute("UPDATE commands SET status='cancelled',ended=CURRENT_TIMESTAMP,message='Cancelled before starting' WHERE id=? AND status='queued'",[id])?==1,"Only queued commands may be cancelled");
    Ok(())
}
/// What ended more than a day ago is forgotten.
fn trim(db: &Connection) -> Result<usize> {
    Ok(db.execute("DELETE FROM commands WHERE ended<datetime('now','-1 day')", [])?)
}
fn claim(db: &Connection) -> Result<Option<(i64, String)>> {
    Ok(db.query_row("UPDATE commands SET status='started',started=CURRENT_TIMESTAMP,message='Running' WHERE id=(SELECT id FROM commands WHERE status='queued' ORDER BY CASE priority WHEN 'high' THEN 0 WHEN 'normal' THEN 1 ELSE 2 END,id LIMIT 1) RETURNING id,name",[],|r|Ok((r.get(0)?,r.get(1)?))).optional()?)
}
fn numbers(v: &Value) -> Result<Vec<i64>> {
    Ok(serde_json::from_value(v.clone())?)
}
/// Runs a command. False when it ended normally without doing what was asked.
fn execute(db: &mut Connection, id: i64, name: &str) -> Result<(String, bool)> {
    let body: Value = db
        .query_row("SELECT body FROM command_inputs WHERE command=?", [id], |r| r.get::<_, String>(0))
        .optional()?
        .map_or(Ok(Value::Null), |raw| serde_json::from_str(&raw))?;
    let done = match name {
        "ManualImport" => return import::chosen(db, &body),
        "DownloadedMoviesScan" | "DownloadedEpisodesScan" => {
            return import::folder(db, &body, name == "DownloadedEpisodesScan");
        }
        "DeleteSeriesFiles" => {
            let (mut files, mut notes) = (0, vec![]);
            for id in numbers(&body["ids"])? {
                match series_name(db, id).and_then(|name| recycle::series(db, &name)) {
                    Ok(n) => files += n,
                    Err(e) => notes.push(format!("Unable to delete files for series {id}. {e}")),
                }
            }
            notes.insert(0, format!("Deleted {files} files"));
            return Ok((notes.join(". "), notes.len() == 1));
        }
        "RenameFiles" | "RenameMovie" | "RenameSeries" => return naming::rename(db, &numbers(&body["ids"])?),
        "RefreshMovie" | "RefreshSeries" => refresh(db, name == "RefreshMovie", &body)?,
        "RefreshCollections" => collections(db, &numbers(&body["ids"])?, body["known"] != true)?,
        "MoveMovie" | "BulkMoveMovie" | "MoveSeries" | "BulkMoveSeries" => {
            bulk::run(db, name.ends_with("Series"), &body)?
        }
        "EpisodeSearch" => automation::search_chosen(db, &numbers(&body["ids"])?)?,
        "MoviesSearch" => {
            let ids = automation::improvable(db, &numbers(&body["ids"])?)?;
            automation::search_chosen(db, &ids)?
        }
        "SeasonSearch" | "SeriesSearch" => {
            let series = series_name(db, body["seriesId"].as_i64().context("Missing series")?)?;
            automation::search_series(db, &series, body["seasonNumber"].as_i64())?
        }
        "MissingMoviesSearch" | "CutoffUnmetMoviesSearch" => {
            automation::search_wanted(db, false, name.starts_with("Missing"), &body)?
        }
        "MissingEpisodeSearch" | "CutoffUnmetEpisodeSearch" => {
            automation::search_wanted(db, true, name.starts_with("Missing"), &body)?
        }
        "Backup" => maintenance::snapshot(db, "backup")?,
        "CheckHealth" => {
            let result: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            ensure!(result == "ok", "Database check failed");
            health::look(db, true)?;
            "Database check passed".into()
        }
        "RescanFolders" | "RescanMovie" | "RescanSeries" => {
            let changes = library::scan(db)?;
            let offline = library::offline(db, Path::new("media"))?;
            ensure!(offline.is_empty(), library::warning(&offline));
            format!("{changes} library changes")
        }
        "RssSync" => automation::poll(db, false)?,
        "MissingSearch" => automation::wanted(db, false)?,
        "RefreshMonitoredDownloads" => automation::monitor(db)?,
        "CheckForFinishedDownload" | "ProcessMonitoredDownloads" => automation::completed(db)?,
        "RefreshMetadata" if body == tmdb::unread_only() => tmdb::unread(db, &tmdb::Tmdb::new(db)?)?,
        "RefreshMetadata" => tmdb::due(db, &tmdb::Tmdb::new(db)?)?,
        "ImportListSync" => lists::sync(db, &tmdb::Tmdb::new(db)?, body["definitionId"].as_i64(), Duration::from_secs(3600))?,
        "UpdateSceneMapping" => scene::due(db, &scene::Xem::new())?.unwrap_or_else(|| "Nothing to update".into()),
        "CleanUpRecycleBin" => format!("Deleted {} old files", recycle::clean(db)?),
        "ClearBlocklist" => format!("Removed {} releases from the blocklist", queue::clear(db, body["tv"] == true)?),
        "ClearExpiredCache" => {
            db.execute("DELETE FROM release_cache WHERE expires<=unixepoch()", [])?;
            "Cleared expired search results".into()
        }
        // The log and its files are two views of the same events.
        "ClearLog" | "DeleteLogFiles" => {
            format!("Deleted {} log lines", db.execute("DELETE FROM events", [])?)
        }
        "DeleteUpdateLogFiles" => {
            db.execute("INSERT OR REPLACE INTO task_state(name,value) SELECT 'update_logs',coalesce(max(id),0) FROM version_history", [])?;
            "Deleted the update logs".into()
        }
        "Housekeeping" => {
            tmdb::expire(db)?;
            covers::sweep(db)?;
            db.execute("DELETE FROM release_cache WHERE expires<=unixepoch()", [])?;
            trim(db)?;
            logs::trim(db)?;
            db.execute_batch("PRAGMA optimize")?;
            "Cleaned up".into()
        }
        "MessagingCleanup" => format!("Forgot {} old commands", trim(db)?),
        "ResetApiKey" => {
            db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('api_key',lower(hex(randomblob(16))))", [])?;
            "The old API key no longer works. Enter a new one in Settings".into()
        }
        "ResetQualityDefinitions" => {
            quality::reset(db, body["tv"] == true, body["resetTitles"] == true)?;
            "Reset quality definitions".into()
        }
        "Restart" | "Shutdown" => {
            request_stop(if name == "Restart" { RELOAD } else { STOP })?;
            format!("{name} started")
        }
        "ApplicationUpdate" => bail!("Slayarr runs in Docker. Update the container image instead"),
        "ApplicationCheckUpdate" | "ApplicationUpdateCheck" => updates::check(db)?,
        "RenameMovieFolder" => bail!("Radarr has no action for this command either"),
        "Unknown" => "Skipped".into(),
        _ => bail!("Unknown command"),
    };
    if matches!(name, "RefreshMovie" | "RefreshSeries" | "RescanFolders" | "RescanMovie" | "RescanSeries" | "RefreshMetadata") {
        sidecar::work(db)?;
    }
    Ok((done, true))
}
/// Every title when none is named, as the button above the library does upstream.
fn refresh(db: &mut Connection, movie: bool, body: &Value) -> Result<String> {
    let kind = if movie { "movie" } else { "series" };
    let mut count = 0;
    let mut notes = String::new();
    let items = body.as_array().map(Vec::as_slice).unwrap_or_default();
    if items.is_empty() {
        let all = db
            .prepare("SELECT tmdb FROM refresh_queue WHERE kind=? ORDER BY due,tmdb")?
            .query_map([kind], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !all.is_empty() && catalog::option(db, "tmdb")?.is_empty() {
            notes = ". Save a TMDB key in Settings to refresh their details".into();
        } else if !all.is_empty() {
            let source = tmdb::Tmdb::new(db)?;
            let mut failed = 0;
            for (n, tmdb) in all.iter().enumerate() {
                ensure!(running(), "Stopped after {count} titles");
                match tmdb::refresh(db, &source, kind, *tmdb, true) {
                    Ok(_) => count += 1,
                    // Nothing more may be asked for now. What is left is due as soon as it may.
                    Err(_) if outbound::tmdb_paused().unwrap_or(true) || outbound::remaining().unwrap_or(1) > 0 => {
                        let left = &all[n..];
                        db.execute("UPDATE refresh_queue SET due=min(due,unixepoch()) WHERE kind=? AND tmdb IN (SELECT value FROM json_each(?))", params![kind, json!(left).to_string()])?;
                        notes = format!(". {} wait until TMDB may be asked again", left.len());
                        break;
                    }
                    // The others are still refreshed.
                    Err(e) => {
                        failed += 1;
                        db.execute("INSERT INTO events(note) VALUES(?)", [format!("Could not refresh TMDB {kind} {tmdb}. {e}")])?;
                    }
                }
            }
            if failed > 0 {
                notes = format!(". {failed} failed, see System → Logs{notes}");
            }
        }
    } else {
        let source = tmdb::Tmdb::new(db)?;
        for item in items {
            let local = item["local"].as_i64().context("Missing local ID")?;
            let tmdb = target(db, movie, local)?;
            ensure!(item["tmdb"] == tmdb, "Title assignment changed during refresh");
            tmdb::refresh(db, &source, kind, tmdb, false)?;
            count += 1;
        }
    }
    if (count > 0 || items.is_empty()) && preferences::text(db, "rescan")? != "never" {
        library::scan(db)?;
    }
    Ok(format!("Refreshed {count} titles{notes}"))
}
/// Reads the chosen collections again, or all of them. Those that are monitored then add their missing films.
fn collections(db: &mut Connection, ids: &[i64], read: bool) -> Result<String> {
    let mut all = titles::collections(db)?;
    all.retain(|id| ids.is_empty() || ids.contains(id));
    if all.is_empty() {
        return Ok("No collections to refresh".into());
    }
    let source = tmdb::Tmdb::new(db)?;
    let (mut done, mut problem) = (0, String::new());
    for id in all.into_iter().filter(|_| read) {
        match titles::read_collection(db, &source, id) {
            Ok(()) => done += 1,
            Err(e) => problem = format!(". TMDB collection {id} failed. {e}"),
        }
    }
    let chosen = "source='collection' AND enabled=1 AND (json_array_length(?1)=0 OR remote IN (SELECT value FROM json_each(?1)))";
    let n = db.execute(&format!("UPDATE import_lists SET due=0 WHERE {chosen}"), [json!(ids).to_string()])?;
    if n > 0 {
        lists::follow(db, &source)?;
    }
    Ok(format!("Refreshed {} collections{problem}", if read { done } else { n }))
}
fn recover(db: &Connection) -> Result<()> {
    db.execute("UPDATE commands SET status='orphaned',ended=CURRENT_TIMESTAMP,message='Interrupted. Check results before retrying.' WHERE status='started'",[])?;
    Ok(())
}
pub fn wake() {
    if let Ok(mut flag) = SIGNAL.0.lock() {
        *flag = true;
        SIGNAL.1.notify_all();
    }
}
pub fn start() -> Result<std::thread::JoinHandle<()>> {
    let mut db = open()?;
    recover(&db)?;
    Ok(std::thread::spawn(move || {
        while running() {
            match claim(&db) {
                Ok(Some((id, name))) => {
                    let start = std::time::SystemTime::now();
                    let (status, msg) = match execute(&mut db, id, &name) {
                        Ok((m, done)) => {
                            if !done {
                                let _ = db.execute("INSERT INTO command_details(command,result) VALUES(?,'unsuccessful') ON CONFLICT(command) DO UPDATE SET result=excluded.result", [id]);
                            }
                            ("completed", m)
                        }
                        Err(e) => ("failed", e.to_string()),
                    };
                    if let Err(e) = db.execute(
                        "UPDATE commands SET status=?,message=?,ended=CURRENT_TIMESTAMP WHERE id=?",
                        params![status, msg, id],
                    ) {
                        logs::trouble(&db, &format!("Could not finalize command {id}. {e}"));
                    }
                    let _ = db.execute(
                        "INSERT INTO events(note) VALUES(?)",
                        [format!("{name} {status} • {msg}")],
                    );
                    let _ = system::ran(&db, &name, start);
                    let _ = trim(&db);
                    // It makes way for other commands, and goes on after them.
                    if name == "RefreshMetadata" && status == "completed" {
                        let _ = tmdb::catch_up(&db);
                    }
                }
                Ok(None) => {
                    if let Ok(flag) = SIGNAL.0.lock()
                        && let Ok((mut flag, _)) = SIGNAL.1.wait_timeout_while(
                            flag,
                            Duration::from_secs(60),
                            |signalled| !*signalled && running(),
                        )
                    {
                        *flag = false;
                    }
                }
                Err(e) => {
                    logs::trouble(&db, &format!("The command worker failed. {e}"));
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        }
    }))
}
#[test]
fn queue_priority_recovery_and_cancel() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    upgrade::install(&db)?;
    let one = enqueue(&mut db, "CheckHealth", "low")?;
    let two = enqueue(&mut db, "Backup", "high")?;
    assert_eq!(one["id"], enqueue(&mut db, "CheckHealth", "normal")?["id"]);
    let (id, name) = claim(&db)?.unwrap();
    assert_eq!(name, "Backup");
    assert_eq!(two["id"], id);
    assert!(cancel(&db, id).is_err());
    recover(&db)?;
    assert_eq!(rows(&db, Some(id))?[0]["status"], "orphaned");
    cancel(&db, one["id"].as_i64().unwrap())?;
    assert!(claim(&db)?.is_none());
    assert!(enqueue(&mut db, "Unsupported", "low").is_err());
    Ok(())
}

fn series_name(db: &Connection, id: i64) -> Result<String> {
    db.query_row(
        "SELECT label FROM api_ids WHERE domain='series' AND id=?",
        [id],
        |r| r.get(0),
    )
    .context("Unknown series")
}
fn target(db: &Connection, movie: bool, id: i64) -> Result<i64> {
    let sql = if movie {
        "SELECT d.external_id FROM media m JOIN details d ON d.media_id=m.id WHERE m.kind='movie' AND m.id=? AND d.provider='tmdb'"
    } else {
        "SELECT s.tmdb FROM api_ids a JOIN shows s ON s.series=a.label COLLATE NOCASE WHERE a.domain='series' AND a.id=?"
    };
    db.query_row(sql, [id], |r| r.get(0))
        .context("Unknown title or missing TMDB link")
}
/// The command a client asks for, as the input that `execute` reads. Fields nobody knows are ignored.
pub fn request(db: &mut Connection, app: &str, body: &Value) -> Result<Value> {
    ensure!(body.is_object(), "Expected command object");
    let name = body["name"]
        .as_str()
        .or_else(|| body["commandName"].as_str())
        .context("Missing name")?;
    let tv = app == "sonarr";
    let own: &[&str] = match app {
        "sonarr" => &SERIES,
        "radarr" => &FILMS,
        _ => &[],
    };
    let shared: &[&str] = if own.is_empty() { &[] } else { &BOTH };
    let name = NAMES
        .iter()
        .chain(shared)
        .chain(own)
        .find(|known| known.eq_ignore_ascii_case(name))
        .context("Unsupported command name")?;
    let priority = match body["priority"].as_str() {
        Some(priority) => priority.to_ascii_lowercase(),
        None if *name == "ManualImport" => "high".into(),
        None => "normal".into(),
    };
    let input = input(db, name, tv, body)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let id = insert(&tx, name, &priority, input)?["id"].as_i64().unwrap();
    tx.execute("INSERT OR IGNORE INTO command_details(command,request) VALUES(?,?)", params![id, body.to_string()])?;
    let row = one(&tx, id)?;
    tx.commit()?;
    wake();
    Ok(row)
}
fn input(db: &Connection, name: &str, tv: bool, body: &Value) -> Result<Option<Value>> {
    let list = |key: &str| -> Result<Vec<i64>> {
        let mut out = vec![];
        for id in body[key].as_array().with_context(|| format!("Provide {key}"))? {
            let id = id.as_i64().filter(|n| *n > 0).context("Invalid ID")?;
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out.sort_unstable();
        Ok(out)
    };
    let (single, plural) = if tv { ("seriesId", "seriesIds") } else { ("movieId", "movieIds") };
    let titles = || if body[plural].is_null() { Ok(vec![]) } else { list(plural) };
    let film = |id: i64| -> Result<()> {
        ensure!(db.prepare_cached("SELECT 1 FROM media WHERE kind='movie' AND id=?")?.exists([id])?, "Unknown movie");
        Ok(())
    };
    // Every episode or film file of the chosen titles, or only the chosen files.
    let files = |owners: &[i64], chosen: Option<&[i64]>| -> Result<Vec<i64>> {
        let mut out = vec![];
        for owner in owners {
            out.extend(
                db.prepare_cached(if tv {
                    "SELECT m.id FROM media m JOIN details d ON d.media_id=m.id JOIN api_ids a ON a.label=d.series COLLATE NOCASE WHERE a.domain='series' AND a.id=? AND m.path IS NOT NULL ORDER BY d.season,d.episode"
                } else {
                    "SELECT id FROM media WHERE kind='movie' AND id=? AND path IS NOT NULL"
                })?
                .query_map([owner], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?,
            );
        }
        if let Some(chosen) = chosen {
            ensure!(chosen.iter().all(|id| out.contains(id)), "File belongs to a different title");
            out.retain(|id| chosen.contains(id));
        }
        Ok(out)
    };
    Ok(Some(match name {
        "RefreshMovie" | "RefreshSeries" => {
            let mut ids = titles()?;
            ids.extend(body[single].as_i64().filter(|id| !ids.contains(id)));
            let mut items = vec![];
            for id in ids {
                items.push(json!({"local":id,"tmdb":target(db, !tv, id)?}));
            }
            json!(items)
        }
        "RenameFiles" => {
            let owner = body[single].as_i64().filter(|n| *n > 0).context("Missing parent title ID")?;
            json!({"ids":files(&[owner], Some(&list("files")?))?})
        }
        "RenameMovie" | "RenameSeries" => json!({"ids":files(&list(plural)?, None)?}),
        "DeleteSeriesFiles" => json!({"ids":list(plural)?}),
        "RefreshCollections" => json!({"ids":if body["collectionIds"].is_null() { vec![] } else { list("collectionIds")? }}),
        "MoviesSearch" => {
            let ids = list(plural)?;
            for id in &ids {
                film(*id)?;
            }
            json!({"ids":ids})
        }
        "EpisodeSearch" => json!({"ids":list("episodeIds")?}),
        "SeriesSearch" | "SeasonSearch" => {
            let id = body["seriesId"].as_i64().context("Provide a series ID")?;
            series_name(db, id)?;
            let mut wanted = json!({"seriesId":id});
            if name == "SeasonSearch" {
                let number = body["seasonNumber"].as_i64().filter(|n| *n >= 0);
                wanted["seasonNumber"] = json!(number.context("Provide a season number")?);
            }
            wanted
        }
        "MissingEpisodeSearch" | "CutoffUnmetEpisodeSearch" => {
            let mut wanted = json!({"monitored":body["monitored"] != false});
            for key in ["seriesIds", "qualityProfileIds", "seriesTags", "quality"] {
                if !body[key].is_null() {
                    wanted[key] = json!(list(key)?);
                }
            }
            if let Some(id) = body["seriesId"].as_i64() {
                wanted["seriesId"] = json!(id);
            }
            if let Some(kinds) = body["seriesType"].as_array() {
                wanted["seriesType"] = json!(kinds);
            }
            wanted
        }
        "MoveMovie" | "MoveSeries" => {
            let text = |key: &str| body[key].as_str().with_context(|| format!("Provide {key}"));
            let id = body[single].as_i64().context("Missing title")?;
            json!([bulk::journey(db, tv, id, text("sourcePath")?, Path::new(text("destinationPath")?))?])
        }
        "BulkMoveMovie" | "BulkMoveSeries" => {
            let root = Path::new(body["destinationRootFolder"].as_str().context("Provide destinationRootFolder")?);
            let mut moves = vec![];
            for row in body[if tv { "series" } else { "movies" }].as_array().context("Select titles to move")? {
                let id = row[single].as_i64().context("Missing title")?;
                let folder = bulk::folder_name(db, tv, id)?;
                moves.push(bulk::journey(db, tv, id, row["sourcePath"].as_str().context("Provide sourcePath")?, &root.join(folder))?);
            }
            json!(moves)
        }
        "ManualImport" => {
            json!({"tv":tv,"files":body["files"].as_array().context("Provide files")?,"mode":import::mode(&body["importMode"])?})
        }
        "DownloadedMoviesScan" | "DownloadedEpisodesScan" => {
            json!({"path":body["path"].as_str().filter(|s| !s.trim().is_empty()),"downloadClientId":body["downloadClientId"].as_str(),"mode":import::mode(&body["importMode"])?})
        }
        "ImportListSync" if body["definitionId"].is_i64() => json!({"definitionId":body["definitionId"]}),
        "ClearBlocklist" => json!({"tv":tv}),
        "ResetQualityDefinitions" => json!({"tv":tv,"resetTitles":body["resetTitles"] == true}),
        _ => return Ok(None),
    }))
}

#[test]
fn scoped_payloads_are_deduplicated_and_invalidated() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    upgrade::install(&db)?;
    db.execute_batch("INSERT INTO media(id,title,key,kind) VALUES(1,'Ice','ice|movie','movie'),(2,'Snow','snow|movie','movie');INSERT INTO details(media_id,provider,external_id) VALUES(1,'tmdb',4),(2,'tmdb',5)")?;
    let body = json!({"name":"RefreshMovie","movieIds":[2,1],"priority":"High"});
    let first = request(&mut db, "radarr", &body)?;
    let id = first["id"].as_i64().unwrap();
    assert_eq!(first["priority"], "high");
    assert_eq!(first["id"], request(&mut db, "radarr", &body)?["id"]);
    assert!(request(&mut db, "sonarr", &body).is_err());
    let other = request(&mut db, "radarr", &json!({"name":"RefreshMovie","movieId":1}))?;
    assert_ne!(first["id"], other["id"]);
    let same = request(&mut db, "radarr", &json!({"name":"RefreshMovie","movieIds":[1,1]}))?;
    assert_eq!(same["id"], other["id"]);
    cancel(&db, id)?;
    assert!(
        !db.prepare("SELECT 1 FROM command_inputs WHERE command=?")?
            .exists([id])?
    );
    Ok(())
}
