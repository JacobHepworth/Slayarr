//! Event log views are generated from local rows. A filename is never opened as a path.
use super::*;
use regex::Regex;
use std::sync::LazyLock;

pub fn redact(line: &str) -> String {
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:https?://|magnet:)\S+|(?:\b(?:api[_-]?key|private[_-]?key|preshared[_-]?key|password|secret|token|authorization)\b\s*[:=]\s*|bearer\s+)\S+(?:\s+\S+)?").unwrap()
    });
    PRIVATE
        .replace_all(line, "[redacted]")
        .chars()
        .take(4096)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
/// Adds a line to the log.
pub fn add(db: &Connection, text: &str) -> Result<()> {
    db.prepare_cached("INSERT INTO events(note) VALUES(?)")?.execute([redact(text)])?;
    Ok(())
}
/// Adds a line about something that may go on for a while, such as a service that is down or a program with the wrong
/// key. The same line is only news once an hour. It must never stop the work it is about.
pub fn trouble(db: &Connection, text: &str) {
    let text = redact(text);
    let known = db
        .prepare_cached("SELECT 1 FROM (SELECT note,stamp FROM events ORDER BY id DESC LIMIT 500) WHERE note=? AND stamp>datetime('now','-1 hour')")
        .and_then(|mut st| st.exists([&text]));
    if matches!(known, Ok(true)) {
        return;
    }
    // The container's output has it, too, as before.
    if !matches!(catalog::option(db, "console_level").unwrap_or_default().as_str(), "off" | "fatal") {
        eprintln!("{text}");
    }
    let _ = add(db, &text);
}
/// A request that was refused or failed. As upstream, asking for something that isn't there is no problem.
pub fn request(db: &Connection, what: &str, e: &anyhow::Error, reading: bool) {
    let (code, _) = system::problem(e, reading);
    // Nor is somebody who has to wait, because of a limit or a pause.
    if code == 404 || outbound::patience(e).is_some() {
        return;
    }
    let text = redact(&format!("{e:#}"));
    // What failed may have said so itself.
    let said = db
        .prepare_cached("SELECT 1 FROM (SELECT note,stamp FROM events ORDER BY id DESC LIMIT 5) WHERE instr(note,?)>0 AND stamp>datetime('now','-10 seconds')")
        .and_then(|mut st| st.exists([&text]));
    if matches!(said, Ok(true)) {
        return;
    }
    trouble(db, &if code == 500 { format!("{what} failed • {text}") } else { format!("Could not carry out {what}. {text}") });
}
static LATER: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(vec![]);
/// Keeps a line for `flush`, where there is no database at hand.
pub fn later(text: String) {
    if let Ok(mut all) = LATER.lock() {
        all.push(text);
    }
}
/// The same for a step that may fail without undoing the rest.
pub fn attempt<T>(what: &str, result: Result<T>) {
    if let Err(e) = result {
        later(format!("{what} failed. {e}"));
    }
}
pub fn flush(db: &Connection) {
    let all = LATER.lock().map(|mut all| std::mem::take(&mut *all)).unwrap_or_default();
    for text in all {
        trouble(db, &text);
    }
}
/// Forgets what was written up to midnight (UTC) seven days ago, as upstream does. Log files show the same lines.
pub fn trim(db: &Connection) -> Result<usize> {
    Ok(db.execute("DELETE FROM events WHERE stamp<=datetime('now','start of day','-7 days')", [])?)
}
pub fn rotation(db: &Connection) -> Result<usize> {
    Ok(catalog::option(db, "log_rotate")?
        .parse::<usize>()
        .unwrap_or(1000)
        .clamp(1, 1000))
}
pub fn files(db: &Connection, app: &str, version: &str) -> Result<Value> {
    let mut q=db.prepare_cached("SELECT json_object('id',1+(id-1)/1000,'lastWriteTime',strftime('%Y-%m-%dT%H:%M:%SZ',max(stamp))) FROM events GROUP BY (id-1)/1000 ORDER BY (id-1)/1000 DESC LIMIT ?")?;
    let mut data = Value::Array(
        q.query_map([rotation(db)?], |r| r.get::<_, String>(0))?
            .map(|row| Ok(serde_json::from_str(&row?)?))
            .collect::<Result<Vec<_>>>()?,
    );
    for row in data.as_array_mut().unwrap() {
        let filename = format!("slayarr-{}.txt", row["id"]);
        let url = format!("/{app}/api/{version}/log/file/{filename}");
        row["filename"] = json!(filename);
        row["contentsUrl"] = json!(url);
        row["downloadUrl"] = json!(format!("{url}?download=true"));
    }
    Ok(data)
}
pub fn contents(db: &Connection, name: &str) -> Result<String> {
    let page = name
        .strip_prefix("slayarr-")
        .and_then(|s| s.strip_suffix(".txt"))
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n > 0 && *n < i64::MAX / 1000)
        .context("Invalid log name")?;
    ensure!(name == format!("slayarr-{page}.txt"), "Invalid log name");
    ensure!(db.prepare_cached("SELECT 1 FROM (SELECT (id-1)/1000+1 AS page FROM events GROUP BY (id-1)/1000 ORDER BY (id-1)/1000 DESC LIMIT ?) WHERE page=?")?.exists(params![rotation(db)?,page])?,"Log has rotated");
    let mut st =
        db.prepare_cached("SELECT stamp,note FROM events WHERE id>? AND id<=? ORDER BY id")?;
    let mut rows = st.query(params![(page - 1) * 1000, page * 1000])?;
    let mut text = String::new();
    while let Some(r) = rows.next()? {
        let note = redact(&r.get::<_, String>(1)?);
        text.push_str(&format!("{} UTC | {}\r\n", r.get::<_, String>(0)?, note));
    }
    ensure!(!text.is_empty(), "Unknown log");
    Ok(text)
}
pub fn download(db: &Connection, url: &str) -> Result<String> {
    let path = url
        .split('?')
        .next()
        .unwrap_or("")
        .trim_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    let [app, "api", version, "log", "file", tail @ ..] = path.as_slice() else {
        bail!("Unknown log route")
    };
    ensure!(
        matches!(
            (*app, *version),
            ("radarr", "v3") | ("sonarr", "v3" | "v5") | ("prowlarr", "v1")
        ),
        "Unknown mount"
    );
    match tail {
        ["update", name] => update_text(db, name),
        [name] => contents(db, name),
        _ => bail!("Unknown log route"),
    }
}

pub fn record_version(db: &Connection, old: i64, version: &str) -> Result<()> {
    let branch = catalog::option(db, "update_branch")?;
    let branch = if branch.is_empty() { "main" } else { &branch };
    db.execute("INSERT INTO version_history(version,branch,previous_schema,current_schema) SELECT ?1,?2,?3,user_version FROM pragma_user_version WHERE user_version<>?3 OR coalesce((SELECT version FROM version_history ORDER BY id DESC LIMIT 1),'')<>?1",params![version,branch,old])?;
    Ok(())
}
pub fn versions(db: &Connection) -> Result<Value> {
    catalog::json_rows(
        db,
        "SELECT json_object('id',id,'version',version,'branch',branch,'releaseDate',strftime('%Y-%m-%dT%H:%M:%SZ',observed),'fileName','','url','','installed',json(iif(id=(SELECT max(id) FROM version_history),'true','false')),'installedOn',strftime('%Y-%m-%dT%H:%M:%SZ',observed),'installable',json('false'),'latest',json(iif(id=(SELECT max(id) FROM version_history),'true','false')),'changes',json_object('new',json_array(),'fixed',json_array()),'hash','') FROM version_history ORDER BY id DESC",
    )
}
pub fn update_files(db: &Connection, app: &str, version: &str) -> Result<Value> {
    let mut data = catalog::json_rows(
        db,
        "SELECT json_object('id',id,'lastWriteTime',strftime('%Y-%m-%dT%H:%M:%SZ',observed)) FROM version_history WHERE id>coalesce((SELECT CAST(value AS INTEGER) FROM task_state WHERE name='update_logs'),0) ORDER BY id DESC",
    )?;
    for row in data.as_array_mut().unwrap() {
        let file = format!("update-{}.txt", row["id"]);
        let url = format!("/{app}/api/{version}/log/file/update/{file}");
        row["filename"] = json!(file);
        row["contentsUrl"] = json!(url);
        row["downloadUrl"] = json!(format!("{url}?download=true"));
    }
    Ok(data)
}
pub fn update_text(db: &Connection, file: &str) -> Result<String> {
    let id = file
        .strip_prefix("update-")
        .and_then(|s| s.strip_suffix(".txt"))
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n > 0)
        .context("Invalid log name")?;
    ensure!(file == format!("update-{id}.txt"), "Invalid log name");
    let (stamp,version,branch,old,new)=db.query_row("SELECT observed,version,branch,previous_schema,current_schema FROM version_history WHERE id=?",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,i64>(4)?))).context("Unknown update log")?;
    Ok(format!(
        "{} UTC | Observed Slayarr {} with channel preference {}. Database schema {} to {}.\r\n",
        redact(&stamp),
        redact(&version),
        redact(&branch),
        old,
        new
    ))
}
