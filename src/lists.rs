//! Import lists: which titles come to the library by themselves, and with what settings. Films and series
//! have separate lists. A sync reads every list that is due, remembers its titles and queues the new ones.
//! Queued titles are added one after another, so that a long list can't hold up anything else.
use super::*;
use fields::{Settings, Trouble};
use list_kinds::{Item, Kind, Reach};
use rusqlite::OptionalExtension;
use std::sync::Mutex;
use std::time::Instant;
use tmdb::Source;

const MONITOR: [&str; 13] = ["all", "future", "missing", "existing", "firstSeason", "lastSeason", "latestSeason", "pilot", "recent", "monitorSpecials", "unmonitorSpecials", "none", "skip"];
/// Settings that every list of an application has besides those of its type: name, usual value, choices.
type Choice = (&'static str, &'static str, &'static [&'static str]);
const FILMS: [Choice; 7] = [
    ("enabled", "false", &[]),
    ("enableAuto", "true", &[]),
    ("monitor", "\"movieOnly\"", &["movieOnly", "movieAndCollection", "none"]),
    ("rootFolderPath", "\"\"", &[]),
    ("qualityProfileId", "1080", &[]),
    ("searchOnAdd", "false", &[]),
    ("minimumAvailability", "\"released\"", &["tba", "announced", "inCinemas", "released"]),
];
const SERIES: [Choice; 9] = [
    ("enableAutomaticAdd", "false", &[]),
    ("searchForMissingEpisodes", "false", &[]),
    ("shouldMonitor", "\"all\"", &MONITOR),
    ("monitorNewItems", "\"all\"", &["all", "none"]),
    ("rootFolderPath", "\"\"", &[]),
    ("qualityProfileId", "1080", &[]),
    ("seriesType", "\"standard\"", &["standard", "daily", "anime"]),
    ("seasonFolder", "true", &[]),
    ("tagExisting", "\"none\"", &["none", "add", "sync"]),
];
fn choices(tv: bool) -> &'static [Choice] {
    if tv { &SERIES } else { &FILMS }
}
fn usual(tv: bool) -> Value {
    choices(tv).iter().map(|(name, value, _)| ((*name).to_owned(), serde_json::from_str(value).unwrap_or_default())).collect::<serde_json::Map<_, _>>().into()
}

struct List {
    id: i64,
    name: String,
    kind: &'static Kind,
    settings: Value,
    options: Value,
    tags: Vec<i64>,
    /// When it was last read completely.
    synced: Option<i64>,
    trouble: Trouble,
}
impl List {
    fn tv(&self) -> bool {
        self.kind.app == "sonarr"
    }
    fn settings(&self) -> Settings<'_> {
        Settings { fields: self.kind.fields, stored: &self.settings }
    }
    fn enabled(&self) -> bool {
        self.options[choices(self.tv())[0].0] == true
    }
    fn paused(&self, now: i64) -> bool {
        self.trouble.until.is_some_and(|t| t > now)
    }
    fn due(&self, now: i64) -> bool {
        self.enabled() && !self.paused(now) && self.synced.is_none_or(|t| t + self.kind.minutes * 60 <= now)
    }
}
fn load(db: &Connection, app: &str, id: Option<i64>) -> Result<Vec<List>> {
    let mut found = db.prepare_cached("SELECT id,name,app,kind,settings,options,tags,synced,level,failed,paused FROM lists WHERE (?1='' OR app=?1) AND (?2 IS NULL OR id=?2) ORDER BY id")?;
    let mut rows = found.query(params![app, id])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let kind = list_kinds::kind(&r.get::<_, String>(2)?, &r.get::<_, String>(3)?)?;
        let mut options = usual(kind.app == "sonarr");
        for (key, value) in serde_json::from_str::<serde_json::Map<String, Value>>(&r.get::<_, String>(5)?)? {
            options[key] = value;
        }
        out.push(List {
            id: r.get(0)?,
            name: r.get(1)?,
            kind,
            settings: serde_json::from_str(&r.get::<_, String>(4)?)?,
            options,
            tags: serde_json::from_str(&r.get::<_, String>(6)?)?,
            synced: r.get(7)?,
            trouble: Trouble { level: r.get(8)?, first: r.get(9)?, until: r.get(10)? },
        });
    }
    Ok(out)
}
fn one(db: &Connection, app: &str, id: i64) -> Result<List> {
    load(db, app, Some(id))?.pop().context("Unknown import list")
}
fn now(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT unixepoch()", [], |r| r.get(0))?)
}
fn note(db: &Connection, text: &str) -> Result<()> {
    db.execute("INSERT INTO events(note) VALUES(?)", [text])?;
    Ok(())
}

/// The language that series get unless their list has one of its own.
fn spoken(db: &Connection) -> Result<i64> {
    Ok(preferences::info_language(db, true)?.max(1))
}
fn resource(kind: &'static Kind, list: Option<&List>, language: i64) -> Value {
    let tv = kind.app == "sonarr";
    let mut out = list.map_or_else(|| usual(tv), |l| l.options.clone());
    if tv && out["language"].is_null() {
        out["language"] = languages::lang(language);
    }
    let more = json!({"name":list.map_or("", |l| &l.name),"fields":fields::schema(kind.fields, list.map_or(&Value::Null, |l| &l.settings), kind.app),"implementationName":kind.title,"implementation":kind.name,
        "configContract":format!("{}Settings", kind.name.strip_suffix("Import").unwrap_or(kind.name)),"infoLink":format!("https://wiki.servarr.com/{}/supported#{}", kind.app, kind.name.to_ascii_lowercase()),
        "tags":list.map_or(&[][..], |l| &l.tags),"listType":kind.group.0,"listOrder":kind.group.1,"minRefreshInterval":clock(kind.minutes)});
    for (key, value) in more.as_object().into_iter().flatten() {
        out[key] = value.clone();
    }
    match list {
        Some(l) => out["id"] = json!(l.id),
        None => {
            out["presets"] = kind.presets.iter().map(|(name, settings)| {
                let mut one = out.clone();
                one["name"] = json!(name);
                one["fields"] = fields::schema(kind.fields, &serde_json::from_str(settings).unwrap_or_default(), kind.app);
                one
            }).collect();
        }
    }
    out
}
fn clock(minutes: i64) -> String {
    match minutes / 1440 {
        0 => format!("{:02}:{:02}:00", minutes / 60, minutes % 60),
        days => format!("{days}.{:02}:{:02}:00", minutes % 1440 / 60, minutes % 60),
    }
}
pub fn list(db: &Connection, app: &str) -> Result<Value> {
    let language = spoken(db)?;
    Ok(load(db, app, None)?.iter().map(|l| resource(l.kind, Some(l), language)).collect())
}
pub fn schema(db: &Connection, app: &str) -> Result<Value> {
    let language = spoken(db)?;
    let mut all: Vec<_> = list_kinds::kinds().filter(|k| app.is_empty() || k.app == app).collect();
    all.sort_by_key(|k| (k.group.1, k.title.to_lowercase()));
    Ok(all.into_iter().map(|k| resource(k, None, language)).collect())
}
/// What the list would be after a request, without storing it.
fn proposed(db: &Connection, app: &str, body: &Value, id: Option<i64>) -> Result<List> {
    ensure!(body.is_object(), "Expected provider configuration");
    let mut list = match id {
        Some(id) => one(db, app, id)?,
        None => {
            let kind = list_kinds::kind(app, body["implementation"].as_str().context("Choose a list type")?)?;
            List { id: 0, name: String::new(), kind, settings: json!({}), options: usual(kind.app == "sonarr"), tags: vec![], synced: None, trouble: Trouble { level: 0, first: None, until: None } }
        }
    };
    ensure!(body.get("implementation").is_none_or(|i| i.is_null() || i == list.kind.name), "List type mismatch");
    list.settings = fields::merge(list.kind.fields, &list.settings, body, list.kind.app)?;
    if let Some(name) = body.get("name") {
        list.name = name.as_str().unwrap_or_default().trim().to_owned();
    }
    if let Some(tags) = body.get("tags").filter(|t| !t.is_null()) {
        list.tags = serde_json::from_value(tags.clone()).context("Expected tag IDs")?;
    }
    for (name, value, allowed) in choices(list.tv()) {
        let Some(sent) = body.get(*name).filter(|v| !v.is_null()) else { continue };
        list.options[*name] = if !allowed.is_empty() {
            let word = sent.as_str().unwrap_or_default();
            json!(allowed.iter().find(|a| a.eq_ignore_ascii_case(word)).with_context(|| format!("{name} is not valid"))?)
        } else {
            let usual: Value = serde_json::from_str(value)?;
            ensure!(std::mem::discriminant(&usual) == std::mem::discriminant(sent), "{name} is not valid");
            sent.clone()
        };
    }
    if let Some(language) = if list.tv() { series::asked_language(body)? } else { None }
        // A client that sends back what it read has chosen nothing.
        && (id.is_none() || !list.options["language"].is_null() || language != spoken(db)?)
    {
        list.options["language"] = languages::lang(language);
    }
    Ok(list)
}
fn check(list: &List) -> Result<()> {
    fields::complete(list.kind.fields, &list.settings)?;
    (list.kind.check)(&list.settings())
}
fn renew(db: &Connection, list: &mut List) -> Result<()> {
    match list.kind.account {
        Some(service) => service.renew(db, "lists", list.id, list.kind.fields, &mut list.settings),
        None => Ok(()),
    }
}
fn test(db: &Connection, list: &mut List) -> Result<()> {
    check(list)?;
    if let Some(url) = (list.kind.address)(&list.settings()) {
        outbound::settings_saved(&url)?;
    }
    renew(db, list)?;
    let source = tmdb::Tmdb::new(db);
    let reach = Reach { source: source.as_ref().map(|s| s as &dyn Source).map_err(|e| anyhow::anyhow!("{e}")), first: true, since: None };
    let found = (list.kind.fetch)(&list.settings(), &reach).context("Unable to read this list")?;
    ensure!(list.kind.empty || found.iter().any(named), "No results were returned by this list. Check its settings.");
    Ok(())
}
fn act(db: &Connection, list: &List, name: &str, query: &Fields) -> Result<Value> {
    if let Some(url) = (list.kind.address)(&list.settings()).filter(|u| fields::url("", u).is_ok()) {
        outbound::settings_saved(&url)?;
    }
    let source = tmdb::Tmdb::new(db);
    let reach = Reach { source: source.as_ref().map(|s| s as &dyn Source).map_err(|e| anyhow::anyhow!("{e}")), first: false, since: None };
    (list.kind.action)(&list.settings(), name, query, &reach).map_err(explained)
}
fn named(item: &Item) -> bool {
    item.tmdb > 0 || item.tvdb > 0 || !item.imdb.is_empty() || !item.title.is_empty()
}
fn explained(e: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("{}", logs::redact(&format!("{e:#}")))
}
fn valid(db: &Connection, list: &List) -> Result<()> {
    ensure!(!list.name.is_empty() && list.name.len() <= 120, "Enter a name");
    ensure!(!db.prepare("SELECT 1 FROM lists WHERE app=? AND name=? COLLATE NOCASE AND id<>?")?.exists(params![list.kind.app, list.name, list.id])?, "Name should be unique");
    tags::chosen(db, &json!(list.tags))?;
    quality::known(db, list.options["qualityProfileId"].as_i64().context("Choose a quality profile")?)?;
    ensure!(roots::selected(db, media(list.tv()), &list.options).is_ok(), "Choose an existing root folder");
    Ok(())
}
fn media(tv: bool) -> &'static str {
    if tv { "series" } else { "movie" }
}
/// `force` stores the list without trying it first.
fn save(db: &mut Connection, app: &str, body: &Value, id: Option<i64>, force: bool) -> Result<i64> {
    let mut list = proposed(db, app, body, id)?;
    valid(db, &list)?;
    let before = id.map(|id| one(db, app, id)).transpose()?;
    let other = before.as_ref().is_some_and(|b| b.settings != list.settings);
    let changed = before.is_none_or(|b| b.name != list.name || b.settings != list.settings || b.options != list.options || b.tags != list.tags);
    if list.enabled() {
        check(&list)?;
        if !force && changed {
            test(db, &mut list).map_err(explained)?;
        }
    }
    let id = store(db, &list)?;
    if other {
        // What was read with the old settings says nothing about the new ones.
        db.execute("UPDATE lists SET synced=NULL WHERE id=?", [id])?;
    }
    if !force && changed && list.enabled() {
        record(db, id, Ok(()))?;
    }
    if list.enabled() {
        // Upstream reads a list as soon as it is saved.
        let _ = commands::request(db, app, &json!({"name":"ImportListSync","definitionId":id}));
    }
    Ok(id)
}
fn store(db: &Connection, list: &List) -> Result<i64> {
    let (settings, options, tags) = (list.settings.to_string(), list.options.to_string(), json!(list.tags).to_string());
    if list.id > 0 {
        db.execute("UPDATE lists SET name=?,settings=?,options=?,tags=? WHERE id=?", params![list.name, settings, options, tags, list.id])?;
        return Ok(list.id);
    }
    db.execute("INSERT INTO lists(app,name,kind,settings,options,tags) VALUES(?,?,?,?,?,?)", params![list.kind.app, list.name, list.kind.name, settings, options, tags])?;
    Ok(db.last_insert_rowid())
}
fn remove(db: &mut Connection, app: &str, id: i64) -> Result<()> {
    let list = one(db, app, id)?;
    db.execute("DELETE FROM lists WHERE id=?", [id])?;
    if list.tv() { clean_series(db) } else { Ok(()) }
}
/// Changes that apply to several lists at once.
fn edit(db: &mut Connection, app: &str, body: &Value) -> Result<Vec<Value>> {
    let ids: Vec<i64> = serde_json::from_value(body["ids"].clone()).context("Expected list IDs")?;
    ensure!(!ids.is_empty() && ids.len() <= 1000, "Select 1 to 1000 lists");
    let mut change = json!({});
    for key in ["enabled", "enableAuto", "enableAutomaticAdd", "rootFolderPath", "qualityProfileId", "minimumAvailability", "language", "tagExisting"] {
        if let Some(value) = body.get(key) {
            change[key] = value.clone();
        }
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for id in &ids {
        let mut list = proposed(&tx, app, &change, Some(*id))?;
        if let Some(tags) = body.get("tags").filter(|t| !t.is_null()) {
            let tags: Vec<i64> = serde_json::from_value(tags.clone()).context("Expected tag IDs")?;
            match body["applyTags"].as_str().unwrap_or("add") {
                "remove" => list.tags.retain(|t| !tags.contains(t)),
                "replace" => list.tags = tags,
                _ => list.tags.extend(tags.iter().filter(|t| !list.tags.contains(t)).copied().collect::<Vec<_>>()),
            }
        }
        valid(&tx, &list)?;
        store(&tx, &list)?;
    }
    tx.commit()?;
    ids.iter().map(|id| resource_of(db, app, *id)).collect()
}
fn resource_of(db: &Connection, app: &str, id: i64) -> Result<Value> {
    let list = one(db, app, id)?;
    Ok(resource(list.kind, Some(&list), spoken(db)?))
}
pub fn write(db: &mut Connection, method: &Method, app: &str, version: &str, tail: &[&str], url: &str, body: &Value) -> Result<(Value, u16)> {
    let query: Fields = form_urlencoded::parse(url.split_once('?').map_or("", |v| v.1).as_bytes()).into_owned().collect();
    let force = query.get("forceSave").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let modern = app == "radarr" || version == "v5";
    let gone = || if version == "v5" { (Value::Null, 204) } else { (json!({}), 200) };
    let id = |s: &str| s.parse::<i64>().context("Invalid list ID");
    match (method, tail) {
        (Method::Post, []) => {
            let id = save(db, app, body, None, force)?;
            Ok((resource_of(db, app, id)?, 201))
        }
        (Method::Put, ["bulk"]) => {
            let rows = edit(db, app, body)?;
            Ok((json!(rows), if modern { 200 } else { 202 }))
        }
        (Method::Put, [n]) => {
            let id = save(db, app, body, Some(id(n)?), force)?;
            Ok((resource_of(db, app, id)?, 202))
        }
        (Method::Delete, ["bulk"]) => {
            let ids: Vec<i64> = serde_json::from_value(body["ids"].clone()).context("Expected list IDs")?;
            for id in ids {
                remove(db, app, id)?;
            }
            Ok(gone())
        }
        (Method::Delete, [n]) => {
            remove(db, app, id(n)?)?;
            Ok(gone())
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
            for list in load(db, app, None)?.iter_mut().filter(|l| l.enabled() && check(l).is_ok()) {
                let result = test(db, list);
                record(db, list.id, result.as_ref().map(|_| ()).map_err(|_| 0))?;
                let failures: Vec<_> = result.err().map(|e| json!({"propertyName":"","errorMessage":explained(e).to_string()})).into_iter().collect();
                all.push(json!({"id":list.id,"isValid":failures.is_empty(),"validationFailures":failures}));
            }
            let failed = all.iter().any(|r| r["isValid"] == false);
            Ok((Value::Array(all), if failed { 400 } else { 200 }))
        }
        (Method::Post, ["action", name]) => {
            // Choices that come from Slayarr itself need no list.
            if matches!(*name, "getProfiles" | "getLanguageProfiles" | "getTags" | "getRootFolders") && body.get("implementation").is_none_or(Value::is_null) {
                return Ok((providers::action(db, app, "importlist", name, body)?, 200));
            }
            let list = proposed(db, app, body, body["id"].as_i64().filter(|n| *n > 0))?;
            Ok((act(db, &list, name, &query)?, 200))
        }
        _ => bail!("Unsupported import list action"),
    }
}
/// The web page's own calls.
pub fn ui(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let id = || get("id").parse::<i64>().ok().filter(|n| *n > 0);
    Ok(match path {
        "lists" => {
            // The settings of the lists come from the APIs. This is what else the page shows.
            let mut rows = vec![];
            for list in load(db, "", None)? {
                let mut row = json!({"id":list.id,"app":list.kind.app});
                (row["synced"], row["paused"]) = db.query_row("SELECT datetime(synced,'unixepoch'),iif(paused>unixepoch(),datetime(paused,'unixepoch'),NULL) FROM lists WHERE id=?", [list.id], |r| Ok((r.get::<_, Option<String>>(0)?.into(), r.get::<_, Option<String>>(1)?.into())))?;
                row["titles"] = json!(db.query_row("SELECT count(*) FROM list_titles WHERE list=?", [list.id], |r| r.get::<_, i64>(0))?);
                rows.push(row);
            }
            json!({"lists":rows,"waiting":db.query_row("SELECT count(*) FROM list_waiting", [], |r| r.get::<_, i64>(0))?})
        }
        "list-sync" => {
            let id = id().context("Unknown import list")?;
            one(db, "", id)?;
            commands::request(db, "radarr", &json!({"name":"ImportListSync","definitionId":id}))?;
            json!({"message":"Sync started. Follow it in System → Tasks."})
        }
        _ => bail!("Unknown import list action"),
    })
}
/// The error side holds the seconds the service asked to be left alone.
fn record(db: &Connection, id: i64, result: std::result::Result<(), i64>) -> Result<()> {
    let Ok(list) = one(db, "", id) else { return Ok(()) };
    let mut trouble = list.trouble;
    match result {
        Ok(()) if !trouble.success() => return Ok(()),
        Ok(()) => (),
        Err(wait) => {
            let now = now(db)?;
            trouble.failure(now, now - connections::uptime(), 0, 9, wait);
        }
    }
    db.execute("UPDATE lists SET level=?,failed=?,paused=? WHERE id=?", params![trouble.level, trouble.first, trouble.until, id])?;
    Ok(())
}
/// Lists that are paused, whether that is all of them, and lists whose folder is gone.
pub fn health(db: &Connection) -> Result<(Vec<String>, bool, Vec<String>)> {
    let (now, all) = (now(db)?, load(db, "", None)?);
    let on: Vec<_> = all.iter().filter(|l| l.enabled()).collect();
    let paused: Vec<_> = on.iter().filter(|l| l.paused(now)).map(|l| l.name.clone()).collect();
    let lost = all.iter().filter(|l| roots::selected(db, media(l.tv()), &l.options).is_err());
    let every = paused.len() == on.len();
    Ok((paused, every, lost.map(|l| format!("{} ({})", l.options["rootFolderPath"].as_str().unwrap_or_default(), l.name)).collect()))
}

/// Whether a list or a monitored collection is due, or a title waits to be added.
pub fn due(db: &Connection) -> Result<bool> {
    let now = now(db)?;
    Ok(!catalog::option(db, "tmdb")?.is_empty()
        && (db.prepare("SELECT 1 FROM list_waiting UNION ALL SELECT 1 FROM import_lists WHERE enabled=1 AND due<=unixepoch()")?.exists([])? || load(db, "", None)?.iter().any(|l| l.due(now))))
}
static LOCK: Mutex<()> = Mutex::new(());
pub const SHORT: Duration = Duration::from_secs(60);
/// Reads every list that is due, or only the given one whether it is due or not, and then adds titles
/// for as long as `budget` allows. Titles that are left over wait for the next run.
pub fn sync(db: &mut Connection, source: &impl Source, only: Option<i64>, budget: Duration) -> Result<String> {
    // A command waits for its turn. A short run in between other work does not.
    let _guard = match LOCK.try_lock() {
        Ok(guard) => guard,
        Err(_) if budget <= SHORT => return Ok("Lists are already syncing".into()),
        Err(_) => LOCK.lock().map_err(|_| anyhow::anyhow!("List sync interrupted"))?,
    };
    let started = Instant::now();
    let mut read = 0;
    for app in ["radarr", "sonarr"] {
        read += round(db, source, app, only)?;
    }
    if only.is_none() {
        read += collections(db, source)?;
    }
    let added = add_all(db, source, started, budget)?;
    Ok(format!("Read {read} lists. Added {added} titles."))
}
/// Looks only at the collections that are due and adds their films.
pub fn follow(db: &mut Connection, source: &impl Source) -> Result<()> {
    let _guard = LOCK.lock().map_err(|_| anyhow::anyhow!("List sync interrupted"))?;
    collections(db, source)?;
    add_all(db, source, Instant::now(), Duration::from_secs(3600))?;
    Ok(())
}
fn add_all(db: &mut Connection, source: &impl Source, started: Instant, budget: Duration) -> Result<usize> {
    let mut added = 0;
    while started.elapsed() < budget && running() {
        match add(db, source)? {
            Some(n) => added += n,
            None => break,
        }
    }
    Ok(added)
}
fn round(db: &mut Connection, source: &impl Source, app: &str, only: Option<i64>) -> Result<usize> {
    let mut failed = false;
    if app == "sonarr" {
        // Series can be excluded by an ID that only TMDB can translate.
        exclusions::settle(db, source)?;
    }
    let mut found: Vec<(List, Vec<Item>)> = vec![];
    for mut list in load(db, app, only)? {
        let now = now(db)?;
        if !list.enabled() || only.is_none() && !list.due(now) || check(&list).is_err() {
            failed |= list.enabled() && list.paused(now);
            continue;
        }
        let reach = Reach { source: Ok(source), first: false, since: list.synced };
        let read = renew(db, &mut list).and_then(|_| (list.kind.fetch)(&list.settings(), &reach)).and_then(|items| identified(db, source, list.tv(), items));
        match read {
            Ok(items) => {
                remember(db, &list, &items)?;
                record(db, list.id, Ok(()))?;
                found.push((list, items));
            }
            Err(e) if e.is::<list_kinds::Unchanged>() => {
                record(db, list.id, Ok(()))?;
                db.execute("UPDATE lists SET synced=unixepoch() WHERE id=?", [list.id])?;
            }
            Err(e) => {
                failed = true;
                record(db, list.id, Err(e.downcast_ref::<outbound::Cooling>().map_or(0, |c| c.0)))?;
                note(db, &format!("Unable to read the import list {}. {}", list.name, explained(e)))?;
            }
        }
    }
    let tv = app == "sonarr";
    if !tv && only.is_none() && !failed && !found.is_empty() {
        list_sync::clean_films(db)?;
    }
    queue(db, tv, &found)?;
    if tv {
        untag(db)?;
        clean_series(db)?;
    }
    Ok(found.len())
}
/// Finds the TMDB ID of every title that a list identifies in another way. Those TMDB doesn't know are left out.
fn identified(db: &Connection, source: &impl Source, tv: bool, items: Vec<Item>) -> Result<Vec<Item>> {
    let mut out: Vec<Item> = vec![];
    let mut seen = std::collections::HashSet::new();
    for mut item in items.into_iter().filter(named) {
        let ids = [("tvdb", if item.tvdb > 0 { item.tvdb.to_string() } else { String::new() }), ("imdb", item.imdb.clone())];
        for (name, id) in ids.iter().filter(|(name, id)| !id.is_empty() && (tv || *name == "imdb")) {
            if item.tmdb <= 0 {
                find(db, source, tv, name, id, &mut item)?;
            }
        }
        if item.tmdb <= 0 && !tv && !item.title.is_empty() {
            search(db, source, &mut item)?;
        }
        if item.tmdb <= 0 && item.anime {
            search_anime(db, source, &mut item)?;
        }
        if item.tmdb > 0 && seen.insert(item.tmdb) {
            out.push(item);
        }
    }
    Ok(out)
}
fn known(db: &Connection, tv: bool, name: &str, id: &str) -> Result<Option<i64>> {
    Ok(db.prepare_cached("SELECT tmdb FROM list_ids WHERE kind=? AND source=? AND id=?")?.query_row(params![media(tv), name, id], |r| r.get(0)).optional()?)
}
fn learn(db: &Connection, tv: bool, name: &str, id: &str, tmdb: i64) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO list_ids(kind,source,id,tmdb) VALUES(?,?,?,?)")?.execute(params![media(tv), name, id, tmdb])?;
    Ok(())
}
fn take(item: &mut Item, found: Item) {
    item.tmdb = found.tmdb;
    if item.title.is_empty() {
        item.title = found.title;
    }
    if item.year == 0 {
        item.year = found.year;
    }
    item.details = found.details;
    item.about = found.about;
}
fn find(db: &Connection, source: &impl Source, tv: bool, name: &str, id: &str, item: &mut Item) -> Result<()> {
    if let Some(tmdb) = known(db, tv, name, id)? {
        item.tmdb = tmdb;
        return Ok(());
    }
    ensure!(id.len() < 20 && id.bytes().all(|b| b.is_ascii_alphanumeric()), "The list holds an invalid ID");
    let data = source.get(&format!("find/{id}?external_source={name}_id"), None)?;
    let row = &data[if tv { "tv_results" } else { "movie_results" }][0];
    if let Some(found) = list_kinds::described(row, tv) {
        learn(db, tv, name, id, found.tmdb)?;
        take(item, found);
    }
    Ok(())
}
/// The film TMDB finds first for a title, and only when the year agrees within one.
fn search(db: &Connection, source: &impl Source, item: &mut Item) -> Result<()> {
    let key = format!("{} {}", item.title.to_lowercase(), item.year);
    if let Some(tmdb) = known(db, false, "title", &key)? {
        item.tmdb = tmdb;
        return Ok(());
    }
    let data = source.get(&if item.year > 0 { format!("search/movie?year={}", item.year) } else { "search/movie".into() }, Some(&item.title))?;
    let mut rows = data["results"].as_array().into_iter().flatten().filter_map(|row| list_kinds::described(row, false));
    if let Some(found) = rows.find(|f| item.year == 0 || (f.year - item.year).abs() <= 1) {
        learn(db, false, "title", &key, found.tmdb)?;
        take(item, found);
    }
    Ok(())
}
/// The animated series TMDB finds first for a title, when its first year agrees within one. Upstream asks
/// Sonarr's own server which series an AniList ID means. Later seasons have IDs of their
/// own there and are left out.
fn search_anime(db: &Connection, source: &impl Source, item: &mut Item) -> Result<()> {
    if item.title.is_empty() {
        return Ok(());
    }
    let key = format!("{} {}", item.title.to_lowercase(), item.year);
    if let Some(tmdb) = known(db, true, "title", &key)? {
        item.tmdb = tmdb;
        return Ok(());
    }
    let data = source.get("search/tv", Some(&item.title))?;
    let animated = |row: &&Value| row["genre_ids"].as_array().is_some_and(|g| g.contains(&json!(16)));
    let same = |row: &&Value| ["name", "original_name"].iter().any(|k| row[k].as_str().is_some_and(|n| n.to_lowercase() == item.title.to_lowercase()));
    let agrees = |row: &&Value| match list_kinds::described(row, true) {
        Some(f) if item.year > 0 => (f.year - item.year).abs() <= 1,
        _ => same(row),
    };
    let found = data["results"].as_array().into_iter().flatten().filter(animated).find(agrees).and_then(|row| list_kinds::described(row, true));
    if let Some(found) = found {
        learn(db, true, "title", &key, found.tmdb)?;
        take(item, found);
    }
    Ok(())
}
/// Keep what a list says about a film, for Discover.
pub fn catalogue(db: &Connection, item: &Item) -> Result<()> {
    let [air, summary, poster] = item.details.clone().unwrap_or_else(|| [if item.year > 0 { format!("{}-01-01", item.year) } else { String::new() }, String::new(), String::new()]);
    db.prepare_cached("INSERT INTO list_movie_catalog(tmdb,title,air,summary,poster) VALUES(?,?,?,?,?) ON CONFLICT(tmdb) DO UPDATE SET title=iif(excluded.title='',title,excluded.title),air=iif(excluded.air='',air,excluded.air),summary=iif(excluded.summary='',summary,excluded.summary),poster=iif(excluded.poster='',poster,excluded.poster)")?
        .execute(params![item.tmdb, item.title, air, summary, poster])?;
    if item.details.is_some() {
        db.prepare_cached("INSERT INTO list_fetched(tmdb,fetched) VALUES(?,unixepoch()) ON CONFLICT(tmdb) DO UPDATE SET fetched=excluded.fetched")?.execute([item.tmdb])?;
        let mut about = item.about.clone();
        // The catalogue has these already.
        if let Some(about) = about.as_object_mut() {
            about.retain(|key, _| key != "summary" && key != "poster");
        }
        db.prepare_cached("INSERT OR REPLACE INTO list_facts(tmdb,body) VALUES(?,?)")?.execute(params![item.tmdb, about.to_string()])?;
    }
    Ok(())
}
/// The lists of one application that are switched on.
pub fn active(db: &Connection, app: &str) -> Result<Vec<i64>> {
    Ok(load(db, app, None)?.iter().filter(|l| l.enabled()).map(|l| l.id).collect())
}
fn remember(db: &mut Connection, list: &List, items: &[Item]) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let had: Vec<i64> = tx.prepare_cached("SELECT tmdb FROM list_titles WHERE list=?")?.query_map([list.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let removed = had.iter().any(|id| !items.iter().any(|i| i.tmdb == *id));
    tx.execute("DELETE FROM list_titles WHERE list=?", [list.id])?;
    for item in items {
        tx.prepare_cached("INSERT OR IGNORE INTO list_titles(list,tmdb) VALUES(?,?)")?.execute([list.id, item.tmdb])?;
        if list.tv() {
            continue;
        }
        catalogue(&tx, item)?;
    }
    tx.execute("UPDATE lists SET synced=unixepoch(),removed=max(removed,?) WHERE id=?", params![removed, list.id])?;
    tx.commit()?;
    Ok(())
}
/// Whether the library has the title already.
fn owned(db: &Connection, tv: bool, tmdb: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM refresh_queue WHERE kind=? AND tmdb=?")?.exists(params![media(tv), tmdb])?)
}
fn excluded(db: &Connection, tv: bool, tmdb: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM exclusions WHERE kind=? AND tmdb=?")?.exists(params![media(tv), tmdb])?)
}
/// Queues the new titles. When several lists name one, the first list decides, and a series also gets the
/// tags of the others. Series that are in the library may get the tags of the list.
fn queue(db: &mut Connection, tv: bool, found: &[(List, Vec<Item>)]) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut added: Vec<(i64, Value)> = vec![];
    let mut place: HashMap<i64, usize> = HashMap::new();
    for (list, items) in found {
        let o = &list.options;
        if !tv && o["enableAuto"] != true {
            continue;
        }
        for item in items {
            if excluded(&tx, tv, item.tmdb)? {
                continue;
            }
            if owned(&tx, tv, item.tmdb)? {
                if tv && o["tagExisting"] != "none" && !list.tags.is_empty() {
                    let name: Option<String> = tx.prepare_cached("SELECT series FROM shows WHERE tmdb=?")?.query_row([item.tmdb], |r| r.get(0)).optional()?;
                    if let Some(name) = name {
                        tags::edit_series(&tx, &name, "add", &list.tags)?;
                    }
                }
                continue;
            }
            if let Some(body) = place.get(&item.tmdb).map(|i| &mut added[*i].1) {
                if tv {
                    body["tags"] = serde_json::from_str(&tags::changed(&tags::read(&body["tags"].to_string()), "add", &list.tags)?)?;
                }
                continue;
            }
            let mut body = json!({"tmdbId":item.tmdb,"title":item.title,"qualityProfileId":o["qualityProfileId"],"rootFolderPath":o["rootFolderPath"],"tags":list.tags});
            if tv {
                let monitor = if item.seasons.is_empty() { o["shouldMonitor"].as_str().unwrap_or("all") } else { "skip" };
                body["monitored"] = json!(o["shouldMonitor"] != "none");
                body["seriesType"] = o["seriesType"].clone();
                body["seasonFolder"] = o["seasonFolder"].clone();
                body["language"] = o["language"].clone();
                body["monitorNewItems"] = o["monitorNewItems"].clone();
                body["seasons"] = item.seasons.iter().map(|(n, on)| json!({"seasonNumber":n,"monitored":on})).collect();

                body["addOptions"] = json!({"addMethod":"list","monitor":monitor,"search":o["searchForMissingEpisodes"]});
            } else {
                let on = o["monitor"] != "none";
                body["monitored"] = json!(on);
                body["minimumAvailability"] = o["minimumAvailability"].clone();
                body["addOptions"] = json!({"addMethod":"list","collection":o["monitor"] == "movieAndCollection","search":on && o["searchOnAdd"] == true});
            }
            place.insert(item.tmdb, added.len());
            added.push((item.tmdb, body));
        }
    }
    for (tmdb, body) in added {
        tx.prepare_cached("INSERT OR REPLACE INTO list_waiting(kind,tmdb,body) VALUES(?,?,?)")?.execute(params![media(tv), tmdb, body.to_string()])?;
    }
    tx.commit()?;
    Ok(())
}
/// Queues new films of monitored collections, once a day.
fn collections(db: &mut Connection, source: &impl Source) -> Result<usize> {
    let rows = db
        .prepare("SELECT l.id,l.remote,l.target,l.name,coalesce((SELECT minimum FROM list_availability WHERE list=l.id),'released'),coalesce(c.root,''),coalesce(c.search,0),coalesce(c.tags,'[]') FROM import_lists l LEFT JOIN collection_choices c ON c.tmdb=l.remote WHERE l.source='collection' AND l.enabled=1 AND l.due<=unixepoch() ORDER BY l.due,l.id")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, bool>(6)?, r.get::<_, String>(7)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let today: String = db.query_row("SELECT date('now')", [], |r| r.get(0))?;
    let mut read = 0;
    for (id, remote, target, name, minimum, root, search, tags) in rows {
        let data = match tmdb::discover(db, source, "collection", remote, 1) {
            Ok(data) => data,
            Err(e) => {
                db.execute("UPDATE import_lists SET due=unixepoch()+3600 WHERE id=?", [id])?;
                note(db, &format!("Unable to read the collection {name}. {}", explained(e)))?;
                continue;
            }
        };
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for film in data["items"].as_array().into_iter().flatten().filter(|i| i["added"] == false && i["excluded"] == false) {
            // A film that is only announced waits until it is out.
            if film["air"].as_str().is_none_or(|air| air.is_empty() || air > today.as_str()) {
                continue;
            }
            let body = json!({"tmdbId":film["id"],"title":film["title"],"qualityProfileId":target,"minimumAvailability":minimum,"monitored":true,"rootFolderPath":root,"tags":tags::read(&tags),"addOptions":{"addMethod":"collection","search":search}});
            tx.prepare_cached("INSERT OR IGNORE INTO list_waiting(kind,tmdb,body) VALUES('movie',?,?)")?.execute(params![film["id"].as_i64(), body.to_string()])?;
        }
        tx.execute("UPDATE import_lists SET due=unixepoch()+86400 WHERE id=?", [id])?;
        tx.commit()?;
        read += 1;
    }
    Ok(read)
}
/// Adds the title that has waited longest. None when nothing waits or TMDB has to be left alone.
fn add(db: &mut Connection, source: &impl Source) -> Result<Option<usize>> {
    let next: Option<(i64, String, i64, String)> =
        db.query_row("SELECT rowid,kind,tmdb,body FROM list_waiting ORDER BY rowid LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?;
    let Some((row, kind, tmdb, body)) = next else { return Ok(None) };
    let (tv, body) = (kind == "series", serde_json::from_str::<Value>(&body)?);
    let mut n = 0;
    if !owned(db, tv, tmdb)? && !excluded(db, tv, tmdb)? {
        match complete(db, source, tv, tmdb, &body) {
            Ok(()) => n = 1,
            Err(_) if outbound::remaining().unwrap_or(1) > 0 || outbound::tmdb_paused().unwrap_or(true) => return Ok(None),
            Err(e) => note(db, &format!("Did not add {} (TMDB {tmdb}): {}", body["title"].as_str().unwrap_or_default(), explained(e)))?,
        }
    }
    db.execute("DELETE FROM list_waiting WHERE rowid=?", [row])?;
    if n == 1 && body["addOptions"]["search"] == true {
        // The search can fail without undoing anything.
        let found = if tv {
            let name: String = db.query_row("SELECT series FROM shows WHERE tmdb=?", [tmdb], |r| r.get(0))?;
            automation::search_series(db, &name, None)
        } else {
            let wanted: Vec<i64> = db
                .prepare("SELECT d.media_id FROM details d JOIN wantable w ON w.id=d.media_id WHERE d.provider='tmdb' AND d.series IS NULL AND d.external_id=?")?
                .query_map([tmdb], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            automation::search_chosen(db, &wanted)
        };
        if let Err(e) = found {
            note(db, &format!("The search for a title from a list failed. {}", explained(e)))?;
        }
    }
    Ok(Some(n))
}
fn complete(db: &Connection, source: &impl Source, tv: bool, tmdb: i64, body: &Value) -> Result<()> {
    // Upstream passes over a film that is in the library without a TMDB link, or whose folder is taken.
    tmdb::add_in_root(db, source, tv, body, "")?;
    if !tv {
        if body["addOptions"]["collection"] == true {
            collection::follow(db, tmdb, body)?;
        }
        return Ok(());
    }
    let name: String = db.query_row("SELECT series FROM shows WHERE tmdb=?", [tmdb], |r| r.get(0))?;
    resolve::set_kind(db, &name, body["seriesType"].as_str().unwrap_or("standard"))
}
/// Takes the tags of "sync" lists from series that no list with that tag names any more. Only tags whose
/// lists have all been read count.
fn untag(db: &Connection) -> Result<()> {
    let now = now(db)?;
    let all: Vec<_> = load(db, "sonarr", None)?.into_iter().filter(List::enabled).collect();
    let mut tags: Vec<i64> = all.iter().filter(|l| l.options["tagExisting"] == "sync").flat_map(|l| l.tags.clone()).collect();
    tags.sort_unstable();
    tags.dedup();
    for tag in tags {
        let with: Vec<_> = all.iter().filter(|l| l.tags.contains(&tag)).collect();
        if with.iter().any(|l| l.synced.is_none() || l.paused(now)) {
            continue;
        }
        let ids = json!(with.iter().map(|l| l.id).collect::<Vec<_>>()).to_string();
        let gone = db
            .prepare_cached("SELECT series FROM shows WHERE tmdb NOT IN(SELECT tmdb FROM list_titles WHERE list IN(SELECT value FROM json_each(?)))")?
            .query_map([ids], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for name in gone {
            tags::edit_series(db, &name, "remove", &[tag])?;
        }
    }
    Ok(())
}
/// Handles series that left the lists, once every enabled list has been read and one of them lost a title.
fn clean_series(db: &mut Connection) -> Result<()> {
    let now = now(db)?;
    let all: Vec<_> = load(db, "sonarr", None)?.into_iter().filter(List::enabled).collect();
    if all.iter().any(|l| l.synced.is_none() || l.paused(now)) || !db.prepare("SELECT 1 FROM lists WHERE app='sonarr' AND removed=1")?.exists([])? {
        return Ok(());
    }
    if list_sync::clean_series(db)? {
        db.execute("UPDATE lists SET removed=0 WHERE app='sonarr'", [])?;
    }
    Ok(())
}
/// Lists of version 7 held films and series together. Each becomes one list for films and one for series.
pub fn convert(db: &Connection) -> Result<()> {
    let old = db
        .prepare("SELECT name,remote,target,enabled,coalesce((SELECT minimum FROM list_availability WHERE list=id),'released') FROM import_lists WHERE source='list'")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, bool>(3)?, r.get::<_, String>(4)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (name, remote, target, enabled, minimum) in old {
        for (app, kind, id, options) in [
            ("radarr", "TMDbListImport", json!(remote.to_string()), json!({"enabled":enabled,"qualityProfileId":target,"minimumAvailability":minimum})),
            ("sonarr", "TmdbListImport", json!(remote), json!({"enableAutomaticAdd":enabled,"qualityProfileId":target})),
        ] {
            db.execute("INSERT INTO lists(app,name,kind,settings,options) VALUES(?,?,?,?,?)", params![app, name, kind, json!({"listId":id}).to_string(), options.to_string()])?;
        }
    }
    db.execute("DELETE FROM import_lists WHERE source='list'", [])?;
    Ok(())
}
