//! The bell in the header: a short list of what happened, for the administrator. It hears of the same events as the
//! connections, whether or not there are any.
use super::*;

/// Name and words of each event, and whether it appears until the person chooses.
const EVENTS: [(&str, &str, bool); 10] = [
    ("request", "New requests", true),
    ("grab", "Releases sent to a download client", false),
    ("download", "Imported and upgraded files", true),
    ("manual", "Downloads that need your help", true),
    ("health", "Problems, and when they are solved", true),
    ("update", "New versions of Slayarr", true),
    ("added", "Added movies and series", false),
    ("deleted", "Removed movies and series", false),
    ("rename", "Renamed files", false),
    ("fileDeleted", "Deleted files", false),
];
const MOST: i64 = 200;
const DAYS: i64 = 30;

/// Whether the bell shows this event. Those that only go with another one, such as the old file of an upgrade, never do.
pub fn wants(db: &Connection, event: &str) -> Result<bool> {
    let chosen = db.prepare_cached("SELECT value FROM options WHERE name='bell_events'")?.query_map([], |r| r.get::<_, String>(0))?.next().transpose()?;
    Ok(EVENTS.iter().any(|(name, _, usual)| *name == event && chosen.as_ref().map_or(*usual, |c| c.split(',').any(|c| c == event))))
}
fn link(notice: &Value) -> String {
    let id = notice["media"]["id"].as_i64();
    match (notice["event"].as_str().unwrap_or_default(), id) {
        ("request", _) => "Requests".into(),
        ("manual", _) => "Queue".into(),
        ("update", _) => "Updates".into(),
        ("deleted", _) | (_, None) => String::new(),
        (_, Some(id)) => format!("{}?q={id}", if notice["tv"] == true { "Show" } else { "Movie" }),
    }
}
pub fn add(db: &Connection, notice: &Value) -> Result<()> {
    let event = notice["event"].as_str().unwrap_or_default();
    let (title, text, link) = (messages::heading(notice, messages::Named::Never, true), messages::message(notice), link(notice));
    // Episodes that arrive together would push everything else out of sight.
    let joined = notice["tv"] == true
        && matches!(event, "download" | "grab" | "fileDeleted")
        && db.prepare_cached("UPDATE bell SET count=count+1,message=?,created=unixepoch() WHERE id=(SELECT max(id) FROM bell WHERE event=? AND link=? AND link<>'' AND NOT seen AND NOT gone AND created>unixepoch()-3600)")?
            .execute(params![text, event, link])?
            > 0;
    if !joined {
        db.prepare_cached("INSERT INTO bell(event,title,message,link) VALUES(?,?,?,?)")?.execute(params![event, title, text, link])?;
    }
    tidy(db)
}
/// Problems stay until they are solved. The others leave with age, or when there are many newer ones.
fn tidy(db: &Connection) -> Result<()> {
    db.execute(
        "DELETE FROM bell WHERE event<>'health' AND (created<unixepoch()-?1*86400 OR id NOT IN(SELECT id FROM bell WHERE event<>'health' ORDER BY created DESC,id DESC LIMIT ?2))",
        [DAYS, MOST],
    )?;
    Ok(())
}
/// Compares the list with all problems there are now. It outlasts a restart, so none is told twice.
pub fn health(db: &Connection, found: &HashMap<String, Value>) -> Result<()> {
    let known = db
        .prepare_cached("SELECT id,topic,message,gone FROM bell WHERE event='health'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<(i64, String, String, bool)>>>()?;
    for (id, topic, text, gone) in &known {
        if found.contains_key(topic) {
            continue;
        }
        if *gone {
            db.execute("DELETE FROM bell WHERE id=?", [id])?;
        } else {
            db.execute("UPDATE bell SET event='restored',title='Problem Solved',message=?,topic='',seen=0,created=unixepoch() WHERE id=?", params![text, id])?;
        }
    }
    if wants(db, "health")? {
        for (topic, row) in found.iter().filter(|(topic, _)| !known.iter().any(|k| k.1 == **topic)) {
            let title = if row["type"] == "error" { "Problem" } else { "Warning" };
            db.execute(
                "INSERT INTO bell(event,title,message,link,topic) VALUES('health',?,?,'Status',?)",
                params![title, row["message"].as_str().unwrap_or_default(), topic],
            )?;
        }
    }
    Ok(())
}
fn list(db: &Connection) -> Result<Value> {
    tidy(db)?;
    let items: Vec<Value> = db
        .prepare_cached("SELECT id,event,title,message,link,count,seen,strftime('%Y-%m-%dT%H:%M:%SZ',created,'unixepoch') FROM bell WHERE NOT gone ORDER BY created DESC,id DESC")?
        .query_map([], |r| {
            Ok(json!({"id":r.get::<_, i64>(0)?,"event":r.get::<_, String>(1)?,"title":r.get::<_, String>(2)?,"message":r.get::<_, String>(3)?,"link":r.get::<_, String>(4)?,
                "count":r.get::<_, i64>(5)?,"seen":r.get::<_, bool>(6)?,"date":r.get::<_, String>(7)?}))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let events = EVENTS.iter().map(|(name, label, _)| Ok(json!({"name":name,"label":label,"on":wants(db, name)?}))).collect::<Result<Vec<_>>>()?;
    let unread = items.iter().filter(|i| i["seen"] == false).count();
    Ok(json!({"items":items,"unread":unread,"events":events}))
}
/// The web page's own calls.
pub fn ui(db: &Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", |s| s.trim());
    match path {
        "bell" => return list(db),
        "bell-seen" => {
            let ids = get("ids").split(',').filter(|s| !s.is_empty()).map(|s| s.parse::<i64>()).collect::<Result<Vec<_>, _>>().context("Invalid ID")?;
            db.execute("UPDATE bell SET seen=1 WHERE NOT seen AND id IN(SELECT value FROM json_each(?))", [json!(ids).to_string()])?;
        }
        // A problem that is still there is only hidden, or it would come back at once.
        "bell-clear" => {
            let id = if get("id").is_empty() { None } else { Some(get("id").parse::<i64>().context("Invalid ID")?) };
            db.execute("UPDATE bell SET gone=1,seen=1 WHERE event='health' AND (?1 IS NULL OR id=?1)", [id])?;
            db.execute("DELETE FROM bell WHERE event<>'health' AND (?1 IS NULL OR id=?1)", [id])?;
        }
        "bell-events" => {
            let chosen: Vec<&str> = get("events").split(',').filter(|s| !s.is_empty()).collect();
            ensure!(chosen.iter().all(|c| EVENTS.iter().any(|e| e.0 == *c)), "Unknown event");
            db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('bell_events',?)", [chosen.join(",")])?;
        }
        _ => bail!("Unknown command"),
    }
    Ok(json!({"message":"Saved"}))
}
