//! Connections: who is told about what, through which service. One list serves films and series.
//! Events wait in `notices` until the connection thread delivers them. As in Radarr and Sonarr, each is
//! tried once, and a connection that keeps failing is left alone for a while.
use super::*;
use fields::{Settings, Trouble};
use rusqlite::OptionalExtension;
use services::Kind;
use std::time::Instant;

/// Name in the database, in the Radarr API and in the Sonarr API.
/// Requests are Slayarr's own, so the APIs don't name them.
const EVENTS: [(&str, &str, &str); 15] = [
    ("grab", "OnGrab", "OnGrab"),
    ("download", "OnDownload", "OnDownload"),
    ("upgrade", "OnUpgrade", "OnUpgrade"),
    ("complete", "", "OnImportComplete"),
    ("rename", "OnRename", "OnRename"),
    ("added", "OnMovieAdded", "OnSeriesAdd"),
    ("deleted", "OnMovieDelete", "OnSeriesDelete"),
    ("fileDeleted", "OnMovieFileDelete", "OnEpisodeFileDelete"),
    ("fileReplaced", "OnMovieFileDeleteForUpgrade", "OnEpisodeFileDeleteForUpgrade"),
    ("health", "OnHealthIssue", "OnHealthIssue"),
    ("warnings", "IncludeHealthWarnings", "IncludeHealthWarnings"),
    ("restored", "OnHealthRestored", "OnHealthRestored"),
    ("update", "OnApplicationUpdate", "OnApplicationUpdate"),
    ("manual", "OnManualInteractionRequired", "OnManualInteractionRequired"),
    ("request", "", ""),
];
const MOST: i64 = 5;
const GRACE: i64 = 300;

/// Whether anybody hears of renamed and deleted files, which are only looked up for that.
pub fn any(db: &Connection) -> Result<bool> {
    Ok(bell::wants(db, "rename")? || bell::wants(db, "fileDeleted")? || db.prepare_cached("SELECT 1 FROM connections LIMIT 1")?.exists([])?)
}
/// Queues one event for each connection that wants it, and shows it at the bell. `build` runs only when somebody does.
/// "upgrade" also needs "download", and "fileReplaced" also needs "fileDeleted".
pub fn report(db: &Connection, event: &str, tags: &[i64], build: impl FnOnce() -> Result<Value>) -> Result<()> {
    let base = match event {
        "upgrade" => "download",
        "fileReplaced" => "fileDeleted",
        other => other,
    };
    let ids = db
        .prepare_cached("SELECT id FROM connections c WHERE EXISTS(SELECT 1 FROM json_each(c.events) WHERE value=?1) AND EXISTS(SELECT 1 FROM json_each(c.events) WHERE value=?2) AND coalesce(c.paused,0)<=unixepoch()
            AND (c.tags='[]' OR ?4 OR EXISTS(SELECT 1 FROM json_each(c.tags) t JOIN json_each(?3) m ON m.value=t.value)) ORDER BY id")?
        .query_map(params![event, base, json!(tags).to_string(), event == "update"], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    queue(db, &ids, base, bell::wants(db, if event == "upgrade" { base } else { event })?, build)
}
pub fn report_health(db: &Connection, event: &str, severe: bool, build: impl FnOnce() -> Result<Value>) -> Result<()> {
    let ids = db
        .prepare_cached("SELECT id FROM connections c WHERE EXISTS(SELECT 1 FROM json_each(c.events) WHERE value=?1) AND (?2 OR EXISTS(SELECT 1 FROM json_each(c.events) WHERE value='warnings')) AND coalesce(c.paused,0)<=unixepoch() ORDER BY id")?
        .query_map(params![event, severe], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    // The bell compares problems by itself.
    queue(db, &ids, event, false, build)
}
fn queue(db: &Connection, ids: &[i64], event: &str, shown: bool, build: impl FnOnce() -> Result<Value>) -> Result<()> {
    if ids.is_empty() && !shown {
        return Ok(());
    }
    let mut notice = build()?;
    notice["event"] = json!(event);
    notice["time"] = json!(db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ')", [], |r| r.get::<_, String>(0))?);
    if shown {
        bell::add(db, &notice)?;
    }
    let body = notice.to_string();
    for id in ids {
        db.prepare_cached("INSERT INTO notices(connection,body) VALUES(?,?)")?.execute(params![id, body])?;
    }
    Ok(())
}

struct Connected {
    id: i64,
    name: String,
    kind: &'static Kind,
    settings: Value,
    events: Vec<String>,
    tags: Vec<i64>,
    trouble: Trouble,
}
fn load(db: &Connection, id: Option<i64>) -> Result<Vec<Connected>> {
    let mut found = db.prepare_cached("SELECT id,name,kind,settings,events,tags,level,failed,paused FROM connections WHERE ?1 IS NULL OR id=?1 ORDER BY name COLLATE NOCASE")?;
    let mut rows = found.query([id])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        out.push(Connected {
            id: r.get(0)?,
            name: r.get(1)?,
            kind: services::kind(&r.get::<_, String>(2)?)?,
            settings: serde_json::from_str(&r.get::<_, String>(3)?)?,
            events: serde_json::from_str(&r.get::<_, String>(4)?)?,
            tags: serde_json::from_str(&r.get::<_, String>(5)?)?,
            trouble: Trouble { level: r.get(6)?, first: r.get(7)?, until: r.get(8)? },
        });
    }
    Ok(out)
}
fn one(db: &Connection, id: i64) -> Result<Connected> {
    load(db, Some(id))?.pop().context("Unknown connection")
}
impl Connected {
    fn settings(&self) -> Settings<'_> {
        Settings { fields: self.kind.fields, stored: &self.settings }
    }
}
/// Both fine-grained names count: films without an "upgrade" switch, for example, have none here.
fn supports(kind: &Kind, event: &str, app: &str) -> bool {
    let event = match event {
        "upgrade" => "download",
        "fileReplaced" => "fileDeleted",
        "warnings" => "health",
        other => other,
    };
    (app.is_empty() || kind.app.is_empty() || kind.app == app)
        && kind.events.contains(&event)
        && !(app == "radarr" && kind.not_films.contains(&event))
}
fn camel(name: &str) -> String {
    name[..1].to_ascii_lowercase() + &name[1..]
}
fn resource(kind: &'static Kind, row: Option<&Connected>, app: &str) -> Value {
    let mut out = json!({"name":row.map_or("", |r| &r.name),"fields":fields::schema(kind.fields, row.map_or(&Value::Null, |r| &r.settings), app),"implementationName":kind.title,"implementation":kind.name,"configContract":format!("{}Settings", kind.name),
        "infoLink":format!("https://wiki.servarr.com/{}/supported#{}", if app == "sonarr" { "sonarr" } else { "radarr" }, kind.name.to_ascii_lowercase()),"tags":row.map_or(&[][..], |r| &r.tags)});
    if let Some(row) = row {
        out["id"] = json!(row.id);
    } else {
        out["presets"] = json!([]);
    }
    for (event, film, series) in EVENTS {
        let name = if app == "sonarr" { series } else { film };
        let on = row.is_some_and(|r| r.events.iter().any(|e| e == event));
        if app.is_empty() {
            out["app"] = json!(kind.app);
            let one = |app: &str, name: &str| !name.is_empty() && supports(kind, event, app);
            out["events"][event] = json!({"on":on,"supported":supports(kind, event, ""),"movies":one("radarr", film),"series":one("sonarr", series)});
        } else if !name.is_empty() {
            out[camel(name)] = json!(on);
            if event != "warnings" {
                out[format!("supports{name}")] = json!(supports(kind, event, app));
            }
        }
    }
    out
}
pub fn list(db: &Connection, app: &str) -> Result<Value> {
    Ok(load(db, None)?
        .iter()
        .filter(|r| app.is_empty() || r.kind.app.is_empty() || r.kind.app == app)
        .map(|r| resource(r.kind, Some(r), app))
        .collect())
}
pub fn schema(app: &str) -> Value {
    let mut all: Vec<_> = services::KINDS.iter().filter(|k| app.is_empty() || k.app.is_empty() || k.app == app).collect();
    all.sort_by_key(|k| k.title.to_lowercase());
    all.into_iter().map(|k| resource(k, None, app)).collect()
}
/// What the connection would be after a request, without storing it.
fn proposed(db: &Connection, app: &str, body: &Value, id: Option<i64>) -> Result<Connected> {
    ensure!(body.is_object(), "Expected provider configuration");
    let mut row = match id {
        Some(id) => one(db, id)?,
        None => Connected {
            id: 0,
            name: String::new(),
            kind: services::kind(body["implementation"].as_str().context("Choose a connection type")?)?,
            settings: json!({}),
            events: vec![],
            tags: vec![],
            trouble: Trouble { level: 0, first: None, until: None },
        },
    };
    ensure!(body.get("implementation").is_none_or(|i| i.is_null() || i == row.kind.name), "Connection type mismatch");
    row.settings = fields::merge(row.kind.fields, &row.settings, body, app)?;
    if let Some(name) = body.get("name") {
        row.name = name.as_str().unwrap_or_default().trim().to_owned();
    }
    if let Some(tags) = body.get("tags").filter(|t| !t.is_null()) {
        row.tags = serde_json::from_value(tags.clone()).context("Expected tag IDs")?;
        for id in &row.tags {
            ensure!(db.prepare_cached("SELECT 1 FROM api_ids WHERE domain='tag' AND id=?")?.exists([id])?, "Unknown tag");
        }
    }
    for (event, film, series) in EVENTS {
        let sent = [film, series].into_iter().filter(|n| !n.is_empty()).find_map(|n| body.get(camel(n)));
        let Some(sent) = sent.or_else(|| body["events"].get(event)) else { continue };
        let on = sent.as_bool().context("Expected true or false")?;
        row.events.retain(|e| e != event);
        if on && supports(row.kind, event, "") {
            row.events.push(event.into());
        }
    }
    Ok(row)
}
fn check(row: &Connected) -> Result<()> {
    fields::complete(row.kind.fields, &row.settings)?;
    (row.kind.check)(&row.settings())
}
fn renew(db: &Connection, row: &mut Connected) -> Result<()> {
    match row.kind.account {
        Some(service) => service.renew(db, "connections", row.id, row.kind.fields, &mut row.settings),
        None => Ok(()),
    }
}
fn test(db: &Connection, row: &mut Connected) -> Result<()> {
    check(row)?;
    // The person is waiting and may just have corrected the settings.
    if let Some(url) = (row.kind.address)(&row.settings()) {
        outbound::settings_saved(&url)?;
    }
    renew(db, row)?;
    (row.kind.test)(&row.settings()).context("Unable to send test message")
}
fn explained(e: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("{}", logs::redact(&format!("{e:#}")))
}
/// `force` stores the connection without trying it first.
pub fn save(db: &mut Connection, app: &str, body: &Value, id: Option<i64>, force: bool) -> Result<i64> {
    let mut row = proposed(db, app, body, id)?;
    ensure!(!row.name.is_empty() && row.name.len() <= 120, "Enter a name");
    ensure!(
        !db.prepare("SELECT 1 FROM connections WHERE name=? COLLATE NOCASE AND id<>?")?.exists(params![row.name, row.id])?,
        "Name should be unique"
    );
    let before = id.map(|id| one(db, id)).transpose()?;
    let changed = before.is_none_or(|b| {
        b.name != row.name || b.settings != row.settings || b.events != row.events || b.tags != row.tags
    });
    if !row.events.is_empty() {
        check(&row)?;
        if !force && changed {
            test(db, &mut row).map_err(explained)?;
        }
    }
    let (settings, events, tags) = (row.settings.to_string(), json!(row.events).to_string(), json!(row.tags).to_string());
    if let Some(id) = id {
        db.execute("UPDATE connections SET name=?,settings=?,events=?,tags=? WHERE id=?", params![row.name, settings, events, tags, id])?;
        if !force && changed {
            record(db, id, Ok(()))?;
        }
        return Ok(id);
    }
    db.execute("INSERT INTO connections(name,kind,settings,events,tags) VALUES(?,?,?,?,?)", params![row.name, row.kind.name, settings, events, tags])?;
    Ok(db.last_insert_rowid())
}
pub fn remove(db: &Connection, id: i64) -> Result<()> {
    ensure!(db.execute("DELETE FROM connections WHERE id=?", [id])? == 1, "Unknown connection");
    Ok(())
}
pub fn write(db: &mut Connection, method: &Method, app: &str, version: &str, tail: &[&str], url: &str, body: &Value) -> Result<(Value, u16)> {
    let query: Fields = form_urlencoded::parse(url.split_once('?').map_or("", |v| v.1).as_bytes()).into_owned().collect();
    let force = query.get("forceSave").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let modern = app == "radarr" || version == "v5";
    let id = |s: &str| s.parse::<i64>().context("Invalid connection ID");
    match (method, tail) {
        (Method::Post, []) => {
            let id = save(db, app, body, None, force)?;
            Ok((resource_of(db, app, id)?, 201))
        }
        (Method::Put, [n]) => {
            let id = save(db, app, body, Some(id(n)?), force)?;
            Ok((resource_of(db, app, id)?, 202))
        }
        (Method::Delete, [n]) => {
            remove(db, id(n)?)?;
            Ok((if version == "v5" { Value::Null } else { json!({}) }, if version == "v5" { 204 } else { 200 }))
        }
        (Method::Post, ["test"]) => {
            let id = body["id"].as_i64().filter(|n| *n > 0);
            let result = test(db, &mut proposed(db, app, body, id)?);
            if let Some(id) = id {
                record(db, id, result.as_ref().map(|_| ()).map_err(|_| 0))?;
            }
            result.map_err(explained)?;
            Ok((Value::Null, if modern { 204 } else { 200 }))
        }
        (Method::Post, ["testall"]) => {
            let mut all = vec![];
            for row in load(db, None)?.iter_mut().filter(|r| !r.events.is_empty() && check(r).is_ok()) {
                let result = test(db, row);
                record(db, row.id, result.as_ref().map(|_| ()).map_err(|_| 0))?;
                let failures: Vec<_> = result.err().map(|e| json!({"propertyName":"","errorMessage":explained(e).to_string()})).into_iter().collect();
                all.push(json!({"id":row.id,"isValid":failures.is_empty(),"validationFailures":failures}));
            }
            let failed = all.iter().any(|r| r["isValid"] == false);
            Ok((Value::Array(all), if failed { 400 } else { 200 }))
        }
        (Method::Post, ["action", name]) => {
            let id = body["id"].as_i64().filter(|n| *n > 0);
            let row = proposed(db, app, body, id)?;
            Ok(((row.kind.action)(&row.settings(), name, &query).map_err(explained)?, 200))
        }
        _ => bail!("Unsupported connection action"),
    }
}
fn resource_of(db: &Connection, app: &str, id: i64) -> Result<Value> {
    let row = one(db, id)?;
    Ok(resource(row.kind, Some(&row), app))
}
/// The web page's own calls.
pub fn ui(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let id = || get("id").parse::<i64>().ok().filter(|n| *n > 0);
    let mut body: Value = serde_json::from_str(f.get("body").map_or("{}", String::as_str))?;
    ensure!(body.is_object(), "Expected settings");
    if let Some(names) = f.get("tags") {
        body["tags"] = json!(tags::read(&tags::typed(db, names)?));
    }
    Ok(match path {
        "connections" => {
            let mut rows = list(db, "")?;
            for row in rows.as_array_mut().into_iter().flatten() {
                let names: String = db.query_row("SELECT coalesce(group_concat(a.label,', '),'') FROM json_each(?) t JOIN api_ids a ON a.id=t.value AND a.domain='tag'", [row["tags"].to_string()], |r| r.get(0))?;
                row["tagNames"] = json!(names);
                row["paused"] = db.query_row("SELECT datetime(paused,'unixepoch') FROM connections WHERE id=? AND paused>unixepoch()", [row["id"].as_i64()], |r| r.get::<_, Option<String>>(0)).optional()?.flatten().into();
            }
            rows
        }
        "connection-kinds" => schema(""),
        "save-connection" => {
            save(db, "", &body, id(), get("test") == "0")?;
            json!({"message":"Connection saved"})
        }
        "test-connection" => {
            let id = id();
            let result = test(db, &mut proposed(db, "", &body, id)?);
            if let Some(id) = id {
                record(db, id, result.as_ref().map(|_| ()).map_err(|_| 0))?;
            }
            result.map_err(explained)?;
            json!({"message":"Test sent"})
        }
        "connection-action" => {
            let row = proposed(db, "", &body, id())?;
            (row.kind.action)(&row.settings(), get("action"), f).map_err(explained)?
        }
        "remove-connection" => {
            remove(db, id().context("Unknown connection")?)?;
            json!({"message":"Connection removed"})
        }
        _ => bail!("Unknown connection action"),
    })
}

/// The error side holds the seconds the service asked to be left alone.
fn record(db: &Connection, id: i64, result: std::result::Result<(), i64>) -> Result<()> {
    let Ok(row) = one(db, id) else { return Ok(()) };
    let mut trouble = row.trouble;
    match result {
        Ok(()) if !trouble.success() => return Ok(()),
        Ok(()) => (),
        Err(wait) => {
            let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
            trouble.failure(now, now - uptime(), GRACE, MOST, wait);
        }
    }
    db.execute("UPDATE connections SET level=?,failed=?,paused=? WHERE id=?", params![trouble.level, trouble.first, trouble.until, id])?;
    Ok(())
}
static STARTED: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
/// Seconds since Slayarr started.
pub fn uptime() -> i64 {
    STARTED.elapsed().as_secs() as i64
}
/// Names of connections that failed and have not recovered.
pub fn failing(db: &Connection) -> Result<(Vec<String>, bool)> {
    let names = db
        .prepare_cached("SELECT name FROM connections WHERE level>0 AND events<>'[]' ORDER BY name COLLATE NOCASE")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    let all = names.len() as i64 == db.query_row("SELECT count(*) FROM connections WHERE events<>'[]'", [], |r| r.get::<_, i64>(0))?;
    Ok((names, all))
}
/// Titles that media servers still have to look at, by connection. As upstream, they are forgotten when
/// Slayarr stops.
#[derive(Default)]
pub struct Waiting(HashMap<i64, (Instant, Vec<servers::Update>)>);
/// Events of one import follow each other within this time.
const QUIET: Duration = Duration::from_secs(2);
impl Waiting {
    fn add(&mut self, id: i64, notice: &Value, info: Value) {
        let (due, all) = self.0.entry(id).or_insert_with(|| (Instant::now(), vec![]));
        *due = Instant::now() + QUIET;
        let (tv, media) = (notice["tv"] == true, &notice["media"]);
        match all.iter_mut().find(|u| u.tv == tv && u.media["id"] == media["id"]) {
            Some(one) => {
                one.media = media.clone();
                if !one.info.contains(&info) {
                    one.info.push(info);
                }
            }
            None => all.push(servers::Update { tv, media: media.clone(), info: vec![info] }),
        }
    }
    fn update(&mut self, db: &Connection) -> Result<()> {
        let ready: Vec<i64> = self.0.iter().filter(|(_, (due, _))| *due <= Instant::now()).map(|(id, _)| *id).collect();
        for id in ready {
            let Some((_, all)) = self.0.remove(&id) else { continue };
            let Ok(row) = one(db, id) else { continue };
            let Err(e) = (row.kind.update)(&row.settings(), &all) else { continue };
            if let Some(pause) = e.downcast_ref::<outbound::Cooling>().map(|c| c.0).filter(|s| *s <= 900) {
                self.0.insert(id, (Instant::now() + Duration::from_secs(pause.max(1) as u64), all));
                continue;
            }
            db.execute("INSERT INTO events(note) VALUES(?)", [format!("Unable to update the library of {}. {}", row.name, explained(e))])?;
        }
        Ok(())
    }
}
/// Delivers the oldest notice that is due. False when none is.
pub fn deliver(db: &Connection, waiting: &mut Waiting) -> Result<bool> {
    let next: Option<(i64, String, i64)> = db
        .query_row("DELETE FROM notices WHERE id=(SELECT id FROM notices WHERE due<=unixepoch() ORDER BY id LIMIT 1) RETURNING connection,body,stamp", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((id, body, stamp)) = next else { return Ok(false) };
    let Ok(mut row) = one(db, id) else { return Ok(true) };
    let mut notice: Value = serde_json::from_str(&body)?;
    // These have a place of their own for a link. In the others it follows the text.
    if let Some(url) = notice["request"]["url"].as_str().filter(|_| !["Webhook", "CustomScript", "Notifiarr", "Discord", "Slack"].contains(&row.kind.name)) {
        notice["message"] = json!(format!("{}\n{url}", messages::message(&notice)));
    }
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    if row.trouble.until.is_some_and(|t| t > now) {
        return Ok(true);
    }
    match renew(db, &mut row).and_then(|_| (row.kind.send)(&row.settings(), &notice)) {
        Ok(()) => {
            record(db, id, Ok(()))?;
            if let Some(info) = (row.kind.refresh)(&row.settings(), &notice) {
                waiting.add(id, &notice, info);
            }
        }
        // Another request to the same address failed a moment ago. Wait for that pause to end.
        Err(e) if e.downcast_ref::<outbound::Cooling>().is_some_and(|_| now - stamp < 3600) => {
            let wait = e.downcast_ref::<outbound::Cooling>().map_or(1, |c| c.0.clamp(1, 900));
            db.execute("INSERT INTO notices(connection,body,stamp,due) VALUES(?,?,?,unixepoch()+?)", params![id, body, stamp, wait])?;
        }
        Err(e) => {
            record(db, id, Err(0))?;
            let event = notice["event"].as_str().unwrap_or_default();
            db.execute("INSERT INTO events(note) VALUES(?)", [format!("Unable to send the {event} notification to {}. {}", row.name, explained(e))])?;
        }
    }
    Ok(true)
}
pub fn start() -> Result<std::thread::JoinHandle<()>> {
    let db = open()?;
    std::sync::LazyLock::force(&STARTED);
    notices::updated(&db)?;
    Ok(std::thread::spawn(move || {
        let mut known = HashMap::new();
        let mut checked = Instant::now();
        let mut waiting = Waiting::default();
        while running() {
            match deliver(&db, &mut waiting).and_then(|more| if more { Ok(true) } else { waiting.update(&db).map(|_| false) }) {
                Ok(true) => continue,
                Ok(false) => (),
                Err(e) => logs::trouble(&db, &format!("Delivering notifications failed. {e}")),
            }
            // Problems during the first minutes are often only the rest of the computer starting.
            if uptime() > 900 && checked.elapsed().as_secs() >= 60 {
                checked = Instant::now();
                let looked = compat::checks(&db).and_then(|found| notices::health(&db, &mut known, &found));
                if let Err(e) = looked {
                    logs::trouble(&db, &format!("The health check for notifications failed. {e}"));
                }
            }
            std::thread::park_timeout(Duration::from_millis(500));
        }
    }))
}
/// Turns the single webhook of version 7 into a connection.
pub fn convert(db: &Connection) -> Result<()> {
    let url = catalog::option(db, "webhook")?;
    if !url.is_empty() {
        let name = catalog::option(db, "webhook_name")?;
        let mut events = vec![];
        if catalog::option(db, "hook_grab")? != "0" {
            events.push("grab");
        }
        if catalog::option(db, "hook_import")? != "0" {
            events.extend(["download", "upgrade"]);
        }
        db.execute(
            "INSERT INTO connections(name,kind,settings,events) VALUES(?,'Webhook',?,?)",
            params![if name.is_empty() { "Webhook" } else { &name }, json!({"url":url}).to_string(), json!(events).to_string()],
        )?;
    }
    db.execute_batch("DELETE FROM options WHERE name IN ('webhook','webhook_name','hook_grab','hook_import')")?;
    Ok(())
}
