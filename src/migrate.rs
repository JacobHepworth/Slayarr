//! Takes in backups of Radarr and Sonarr, and running ones through `originals`. Its settings go through the same checks as those another program sends.
use super::*;
use rusqlite::types::ValueRef;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// What differs between the two.
pub struct App {
    pub tv: bool,
    key: &'static str,
    pub name: &'static str,
    files: &'static [&'static str],
    /// The number of its database. Older versions keep some settings in other tables.
    oldest: i64,
    /// The same of a running one, whose API changed less.
    pub served: i64,
    pub titles: &'static str,
    folder: &'static str,
    pub exclusions: (&'static str, &'static str, &'static str),
}
pub const RADARR: App = App {
    tv: false,
    key: "radarr",
    name: "Radarr",
    files: &["radarr.db"],
    oldest: 229,
    served: 229,
    titles: "Movies",
    folder: "media/Movies",
    exclusions: ("ImportExclusions", "exclusions", "tmdbId"),
};
pub const SONARR: App = App {
    tv: true,
    key: "sonarr",
    name: "Sonarr",
    files: &["sonarr.db", "nzbdrone.db"],
    // The last that renamed a table or changed how one is written. What came later is filled in.
    oldest: 162,
    served: 0,
    titles: "Series",
    folder: "media/Series",
    exclusions: ("ImportListExclusions", "importlistexclusion", "tvdbId"),
};
/// The databases of Sonarr that were the first with TMDB IDs, with size limits in profiles, and without language profiles.
const IDS: i64 = 206;
const SIZES: i64 = 207;
const NO_LANGUAGE_PROFILES: i64 = 175;
/// Columns that hold JSON.
const PACKED: [&str; 15] = [
    "tags", "items", "formatItems", "specifications", "settings", "quality", "languages", "required", "ignored", "data", "filters", "indexerIds", "seasons", "episodeIds",
    "excludedTags",
];
/// Columns nobody needs here. Descriptions are TMDB's and come from there.
pub const UNUSED: [&str; 8] = ["mediaInfo", "overview", "images", "recommendations", "ratings", "genres", "keywords", "addOptions"];
/// The spelling of choices that upstream stores in small letters.
const SPELLED: [&str; 8] = ["preferAndUpgrade", "doNotUpgrade", "doNotPrefer", "logOnly", "keepAndUnmonitor", "removeAndKeep", "removeAndDelete", "keepAndTag"];



pub fn is(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}
/// A database of the originals, opened for reading only. The copy on disk goes when this does.
struct Backup {
    app: &'static App,
    db: Connection,
    file: PathBuf,
}
impl Drop for Backup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}
/// Rows by the name of their table.
pub type Tables = HashMap<&'static str, Vec<Value>>;
/// Where titles and settings come from.
enum Source {
    Backup(Backup),
    Server(&'static App, Tables),
}
impl Source {
    fn app(&self) -> &'static App {
        match self {
            Self::Backup(b) => b.app,
            Self::Server(app, _) => app,
        }
    }
    fn version(&self) -> Result<i64> {
        Ok(self.rows("VersionInfo")?.iter().filter_map(|r| r["version"].as_i64()).max().unwrap_or(0))
    }
    /// Whether this is a Sonarr from before this version of its database.
    fn before(&self, version: i64) -> Result<bool> {
        Ok(self.app().tv && self.version()? < version)
    }
    fn rows(&self, table: &str) -> Result<Vec<Value>> {
        match self {
            Self::Backup(b) => b.rows(table),
            Self::Server(_, all) => Ok(all.get(table).cloned().unwrap_or_default()),
        }
    }
}
fn camel(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default()
}
fn camels(v: Value) -> Value {
    match v {
        Value::Object(all) => all.into_iter().map(|(k, v)| (camel(&k), camels(v))).collect::<serde_json::Map<_, _>>().into(),
        Value::Array(all) => all.into_iter().map(camels).collect(),
        v => v,
    }
}
impl Backup {
    fn open(bytes: &[u8]) -> Result<Self> {
        ensure!(is(bytes), "Choose a backup of Radarr or Sonarr, which is a zip file");
        let names = [RADARR.files, SONARR.files].concat();
        let (name, data) = zip::find(bytes, &names)?.context("This file has no Radarr or Sonarr database in it")?;
        let app = if RADARR.files.contains(&name.as_str()) { &RADARR } else { &SONARR };
        ensure!(data.starts_with(b"SQLite format 3\0"), "This backup has no SQLite database. One made with PostgreSQL can't be read");
        let file = std::env::current_dir()?.join(format!("incoming-{}.tmp", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        std::fs::write(&file, data)?;
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI;
        // Nothing else changes this file, so it needs no journal beside it.
        let opened = Connection::open_with_flags(format!("file:{}?immutable=1", file.display().to_string().replace('%', "%25").replace('?', "%3f").replace('#', "%23")), flags);
        let backup = match opened {
            Ok(db) => Self { app, db, file },
            Err(e) => {
                let _ = std::fs::remove_file(&file);
                return Err(e.into());
            }
        };
        backup.db.execute_batch("PRAGMA trusted_schema=OFF")?;
        ensure!(backup.has(app.titles)? && backup.has("VersionInfo")?, "This file has no {} database in it", app.name);
        let version: i64 = backup.db.query_row("SELECT max(Version) FROM VersionInfo", [], |r| r.get(0))?;
        ensure!(version >= app.oldest, "This backup is of an old {0}. Update {0} and make a new backup", app.name);
        Ok(backup)
    }
    fn has(&self, table: &str) -> Result<bool> {
        Ok(self.db.prepare_cached("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?")?.exists([table])?)
    }
    /// Every row of a table, with names and values as in upstream's API. A table that is not there is empty.
    fn rows(&self, table: &str) -> Result<Vec<Value>> {
        if !self.has(table)? {
            return Ok(vec![]);
        }
        let mut st = self.db.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY 1"))?;
        let names: Vec<String> = st.column_names().into_iter().map(camel).collect();
        let mut rows = st.query([])?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let mut row = serde_json::Map::new();
            for (i, name) in names.iter().enumerate().filter(|(_, n)| !UNUSED.contains(&n.as_str())) {
                let value = match r.get_ref(i)? {
                    ValueRef::Null => continue,
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Real(n) => json!(n),
                    ValueRef::Text(t) | ValueRef::Blob(t) => {
                        let text = String::from_utf8_lossy(t);
                        PACKED
                            .contains(&name.as_str())
                            .then(|| serde_json::from_str(&text).ok().map(camels))
                            .flatten()
                            .unwrap_or_else(|| json!(text))
                    }
                };
                row.insert(name.clone(), value);
            }
            out.push(row.into());
        }
        Ok(out)
    }
}
/// One way to write a folder of any system.
fn plain(path: &str) -> String {
    let path = path.replace('\\', "/");
    let short = path.trim_end_matches('/');
    if short.is_empty() { path } else { short.to_owned() }
}
fn word<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}
fn on(v: &Value, name: &str) -> bool {
    v[name] == true || v[name].as_i64().is_some_and(|n| n != 0)
}
fn when(db: &Connection, v: &Value) -> Result<Option<i64>> {
    // SQLite reads up to three decimals of a second well, and upstream writes more.
    let text = v.as_str().unwrap_or_default();
    Ok(db.prepare_cached("SELECT unixepoch(?)")?.query_row([text.trim_end_matches('Z').split('.').next()], |r| r.get(0))?)
}
/// The root folder of a title, which is the folder above it when it is in none of the known ones.
fn root_of(path: &str, roots: &[String]) -> String {
    roots
        .iter()
        .filter(|r| path.strip_prefix(r.as_str()).is_some_and(|rest| rest.starts_with('/')))
        .max_by_key(|r| r.len())
        .cloned()
        .unwrap_or_else(|| path.rsplit_once('/').map_or(String::new(), |p| p.0.to_owned()))
}
/// The folder of Slayarr that most likely is this one. Only for other programs that restore a backup, because nobody can be asked then.
fn likely(app: &App, root: &str) -> Result<String> {
    if let Ok(own) = Path::new(root).strip_prefix(std::env::current_dir()?)
        && own.starts_with("media")
        && own.is_dir()
    {
        return Ok(plain(&own.to_string_lossy()));
    }
    let last = root.rsplit('/').next().unwrap_or_default();
    for entry in std::fs::read_dir("media").into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case(last) && entry.path().is_dir() {
            return Ok(format!("media/{name}"));
        }
    }
    Ok(app.folder.into())
}
/// A folder of Slayarr as the APIs write it.
fn whole(folder: &str) -> Result<String> {
    Ok(plain(&std::env::current_dir()?.join(folder).to_string_lossy()))
}
fn known_roots(backup: &Source) -> Result<Vec<String>> {
    Ok(backup.rows("RootFolders")?.iter().map(|r| plain(word(r, "path"))).collect())
}
/// The root folders in use, with the number of titles in each.
fn roots_in(backup: &Source, known: &[String]) -> Result<BTreeMap<String, i64>> {
    let mut out: BTreeMap<_, _> = known.iter().map(|r| (r.clone(), 0)).collect();
    for row in backup.rows(backup.app().titles)? {
        *out.entry(root_of(&plain(word(&row, "path")), known)).or_default() += 1;
    }
    Ok(out)
}
/// A folder of Slayarr that holds titles of a root folder, and the tags they get.
struct Home {
    folder: String,
    labels: String,
    tags: Vec<i64>,
}
/// What the person chose for a root folder: one folder, or a list of `{"folder","tags"}`.
fn homes(app: &App, root: &str, titles: i64, chosen: Option<&String>) -> Result<Vec<Home>> {
    let given: Vec<(String, String)> = match chosen.map(|s| s.trim()) {
        None => {
            let folder = likely(app, root)?;
            // The usual folder is otherwise made when the first title arrives.
            if folder == app.folder {
                std::fs::create_dir_all(&folder)?;
            }
            vec![(folder, String::new())]
        }
        Some(list) if list.starts_with('[') => {
            let list: Vec<Value> = serde_json::from_str(list).context("Invalid list of folders")?;
            list.iter().map(|v| (word(v, "folder").trim().to_owned(), word(v, "tags").to_owned())).collect()
        }
        Some(folder) => vec![(folder.to_owned(), String::new())],
    };
    let mut out: Vec<Home> = vec![];
    for (chosen, labels) in given.into_iter().filter(|(folder, _)| !folder.is_empty()) {
        ensure!(Path::new(&chosen).is_dir(), "There is no folder {chosen}. Choose a folder inside media");
        let folder = files::scoped(&chosen).with_context(|| format!("{chosen} can't be used. Choose a folder inside media"))?;
        ensure!(folder.starts_with("media"), "{chosen} can't be used. Choose a folder inside media");
        tags::check(&labels)?;
        let folder = plain(&folder.to_string_lossy());
        ensure!(out.iter().all(|h| h.folder != folder), "{folder} is chosen twice for {root}");
        out.push(Home { folder, labels, tags: vec![] });
    }
    ensure!(titles == 0 || !out.is_empty(), "Choose a folder for {root}");
    Ok(out)
}
fn look(backup: &Source) -> Result<Value> {
    let known = known_roots(backup)?;
    let roots = roots_in(backup, &known)?;
    let rows = roots.iter().map(|(path, n)| json!({"path":path,"titles":n})).collect::<Vec<_>>();
    let unknown: Vec<Value> = if backup.app().tv {
        backup.rows("Series")?.into_iter().filter(|r| r["tmdbId"].as_i64().unwrap_or(0) <= 0).map(|r| r["title"].clone()).collect()
    } else {
        vec![]
    };
    let mut out = json!({"app":backup.app().key,"titles":roots.values().sum::<i64>(),"unknown":unknown,"roots":rows});
    if backup.before(IDS)? {
        // It knows no TMDB ID at all, so the import looks them up.
        out["unknown"] = json!([]);
        out["lookups"] = json!(unknown.len());
    }
    Ok(out)
}
/// `f` names the folders in Slayarr for each root folder of the backup, as `homes` reads them. With "look" nothing is changed.
pub fn run(db: &mut Connection, bytes: &[u8], f: &Fields) -> Result<Value> {
    let backup = Source::Backup(Backup::open(bytes)?);
    if f.contains_key("look") {
        return look(&backup);
    }
    headway::follow(|| {
        let app = backup.app();
        let count = |table: &str| Ok::<_, anyhow::Error>(backup.rows(table)?.len() as f64);
        headway::expect(headway::SETTINGS + count(app.titles)? * weight(app) + (count("History")? + count("Blocklist")?) * headway::PAST);
        take(db, backup, f)
    })
}
/// The same with a running server. `f` also has its address and key, which are not kept.
pub fn server(db: &mut Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    let fetch = |whole| originals::fetch(get("address"), get("key"), whole).map(|(app, tables)| Source::Server(app, tables));
    if f.contains_key("look") {
        return look(&fetch(false)?);
    }
    headway::follow(|| take(db, fetch(true)?, f))
}
/// Keeps how an indexer or download client was switched on that waits for its password or key, for the page that asks for it.
fn remember(db: &Connection, app: &App, resource: &str, name: &str, used: &[&str]) -> Result<()> {
    let kind = if app.tv { "series" } else { "movie" };
    let mut all: Vec<Value> = serde_json::from_str(&catalog::option(db, "import_waiting")?).unwrap_or_default();
    all.retain(|w| !(w["list"] == resource && w["kind"] == kind && word(w, "name").eq_ignore_ascii_case(name)));
    all.push(json!({"list":resource,"kind":kind,"name":name,"on":used}));
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('import_waiting',?)", [Value::Array(all).to_string()])?;
    Ok(())
}
/// How much work one title is.
pub fn weight(app: &App) -> f64 {
    if app.tv { headway::SHOW } else { headway::FILM }
}
fn take(db: &mut Connection, backup: Source, f: &Fields) -> Result<Value> {
    let app = backup.app();
    if backup.before(IDS)? && catalog::option(db, "tmdb")?.is_empty() {
        bail!("This version of Sonarr has no TMDB IDs, so Slayarr has to look them up. Save a TMDB key first, under Settings, Metadata Source, then import again. Nothing was changed");
    }
    let known = known_roots(&backup)?;
    let mut roots = HashMap::new();
    for (root, titles) in roots_in(&backup, &known)? {
        let homes = homes(app, &root, titles, f.get(&root))?;
        if !homes.is_empty() {
            roots.insert(root, homes);
        }
    }
    headway::step("Making a backup of Slayarr");
    maintenance::snapshot(db, "before-restore")?;
    headway::step("Importing settings");
    let mut work = Work { app, backup, known, roots, housed: HashMap::new(), sizes: HashMap::new(), notes: vec![], left: vec![], tags: HashMap::new(), formats: HashMap::new(), profiles: HashMap::new(), clients: HashMap::new(), indexers: HashMap::new(), mids: HashMap::new() };
    work.settings(db)?;
    headway::advance(headway::SETTINGS);
    let done = if app.tv { work.shows(db)? } else { work.films(db)? };
    if !work.left.is_empty() {
        let (n, one) = (work.left.len(), work.left.len() == 1);
        let what = match (app.tv, one) {
            (true, _) => "series",
            (false, true) => "film",
            (false, false) => "films",
        };
        work.notes.insert(0, format!("{n} {what} without a TMDB match {} not imported: {}. Use Library Import to choose the right match and add {}", if one { "was" } else { "were" }, work.left.join(", "), if one { "it" } else { "them" }));
    }
    headway::step("Importing rules");
    work.rules(db)?;
    headway::step("Importing history");
    work.past(db)?;
    headway::step("Finishing");
    commands::insert(db, if app.tv { "RescanSeries" } else { "RescanMovie" }, "normal", None)?;
    // The scheduler tries the same every minute, so a failure here doesn't matter.
    let _ = tmdb::catch_up(db);
    db.execute("INSERT INTO events(note) VALUES(?)", [format!("Imported from {}: {} titles added, {} updated", app.name, done[0], done[1])])?;
    Ok(json!({"app":app.key,"added":done[0],"updated":done[1],"files":done[2],"left":work.left,"notes":work.notes}))
}
struct Work {
    app: &'static App,
    backup: Source,
    known: Vec<String>,
    /// From root folders of the backup to folders of Slayarr.
    roots: HashMap<String, Vec<Home>>,
    /// Which of the folders of its root a title is in, by its path in the backup. The first one if it is not here.
    housed: HashMap<String, usize>,
    /// Size limits by quality, from a Sonarr that has none in its profiles.
    sizes: HashMap<i64, Value>,
    /// What needs the person's attention.
    notes: Vec<String>,
    /// Titles that TMDB doesn't know by their IDs. They are left for Library Import.
    left: Vec<String>,
    // From the IDs of the backup to those of Slayarr.
    tags: HashMap<i64, i64>,
    formats: HashMap<i64, i64>,
    profiles: HashMap<i64, i64>,
    clients: HashMap<i64, i64>,
    indexers: HashMap<i64, i64>,
    mids: HashMap<i64, i64>,
}
/// The API that says the most about a resource.
fn version(app: &App, name: &str) -> &'static str {
    if app.tv && matches!(name.split('/').next(), Some("qualityprofile" | "releaseprofile")) { "v5" } else { "v3" }
}
fn read(db: &Connection, app: &App, name: &str) -> Result<Value> {
    compat::read(db, &format!("/{}/api/{}/{name}", app.key, version(app, name)))
}
/// Save a resource, over the one with this ID if there is one. Returns its ID.
fn send(db: &mut Connection, app: &App, name: &str, id: Option<i64>, mut body: Value) -> Result<i64> {
    if let Some(all) = body.as_object_mut() {
        all.remove("id");
        if let Some(id) = id {
            all.insert("id".into(), json!(id));
        }
    }
    let (method, tail) = match &id {
        Some(id) => (Method::Put, id.to_string()),
        None => (Method::Post, String::new()),
    };
    let tail: Vec<&str> = if tail.is_empty() { vec![] } else { vec![&tail] };
    // A client or indexer may be out of reach now, and its settings are still wanted.
    let done = match name {
        "downloadclient" => providers::write(db, &method, app.key, "v3", &tail, &body, Default::default())?.0,
        "indexer" => indexer::library_write(db, app.key, "v3", &method, &tail, &body, Default::default())?.0,
        _ => integration::write(db, &method, &format!("/{}/api/{}/{name}/{}", app.key, version(app, name), tail.join("/")), body.to_string().as_bytes())?.0,
    };
    id.or_else(|| done["id"].as_i64()).context("Not saved")
}
fn settings_of(v: &Value) -> Vec<Value> {
    let mut out = vec![];
    for (name, value) in v.as_object().into_iter().flatten() {
        match value {
            Value::Object(inner) => out.extend(inner.iter().map(|(k, v)| json!({"name":format!("{name}.{k}"),"value":v}))),
            value => out.push(json!({"name":name,"value":value})),
        }
    }
    out
}
/// Conditions of a custom format or tag rule, as the API writes them.
fn conditions(app: &App, v: &Value) -> Result<Vec<Value>> {
    const COMMON: [&str; 7] = ["order", "implementationName", "implementation", "infoLink", "name", "negate", "required"];
    v.as_array()
        .into_iter()
        .flatten()
        .map(|spec| {
            let body = &spec["body"];
            let mut fields: Vec<Value> = settings_of(body).into_iter().filter(|f| !COMMON.contains(&word(f, "name"))).collect();
            if matches!(word(spec, "type"), "LanguageSpecification" | "OriginalLanguageSpecification") {
                for field in fields.iter_mut().filter(|f| f["name"] == "value") {
                    let id = field["value"].as_i64().and_then(|n| languages::from_app(n, app.tv)).context("it asks for a language that Slayarr does not know")?;
                    field["value"] = json!(id);
                }
            }
            Ok(json!({"name":body["name"],"implementation":spec["type"],"negate":body["negate"] == true,"required":body["required"] == true,"fields":fields}))
        })
        .collect()
}
/// What makes two custom formats the same.
fn format_core(v: &Value) -> Value {
    let specs: Vec<Value> = v["specifications"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let fields: BTreeMap<&str, &Value> = s["fields"].as_array().into_iter().flatten().filter(|f| !f["value"].is_null()).map(|f| (word(f, "name"), &f["value"])).collect();
            json!([s["name"], s["implementation"], s["negate"], s["required"], fields])
        })
        .collect();
    json!([v["includeCustomFormatWhenRenaming"] == true, specs])
}
/// The qualities of one entry of a profile.
fn members(item: &Value) -> Vec<i64> {
    match item["items"].as_array().filter(|a| !a.is_empty()) {
        Some(all) => all.iter().filter_map(|i| i["quality"]["id"].as_i64()).collect(),
        None => item["quality"]["id"].as_i64().into_iter().collect(),
    }
}
/// What makes two quality profiles the same. Groups are known by what is in them.
fn profile_core(v: &Value) -> Value {
    let items: Vec<Value> = v["items"].as_array().into_iter().flatten().map(|i| json!([i["allowed"], members(i)])).collect();
    let cutoff = v["items"].as_array().into_iter().flatten().find(|i| i["id"].as_i64().filter(|n| *n > 0).or_else(|| i["quality"]["id"].as_i64()) == v["cutoff"].as_i64()).map(members);
    let scores: BTreeMap<String, &Value> = v["formatItems"].as_array().into_iter().flatten().filter(|f| f["score"] != 0).map(|f| (f["format"].to_string(), &f["score"])).collect();
    json!([items, cutoff, scores, v["upgradeAllowed"], v["minFormatScore"], v["cutoffFormatScore"], v["minUpgradeFormatScore"], v["language"]["id"]])
}
impl Work {
    fn note(&mut self, what: &str, name: &str, e: anyhow::Error) {
        self.notes.push(format!("{what} {name} was not imported: {e}"));
    }
    fn tags_of(&self, v: &Value) -> Vec<i64> {
        v["tags"].as_array().into_iter().flatten().filter_map(|n| self.tags.get(&n.as_i64()?).copied()).collect()
    }
    /// The folders that a title may be in, and its own path in each of them.
    fn homes(&self, path: &str) -> Result<(&[Home], String)> {
        let root = root_of(path, &self.known);
        let homes = self.roots.get(&root).context("Unknown folder")?;
        Ok((homes, path[root.len()..].trim_matches('/').to_owned()))
    }
    /// Finds out which folder a title is in: the one with the most of its files, or else the first that has its folder.
    fn house(&mut self, path: &str, files: &[String]) -> Result<()> {
        let path = plain(path);
        let (homes, rest) = self.homes(&path)?;
        if homes.len() > 1 {
            let found = |home: &Home| {
                let folder = Path::new(&home.folder).join(&rest);
                (files.iter().filter(|f| folder.join(f).is_file()).count(), folder.is_dir())
            };
            // The last of equals wins, so they are looked at from the end.
            let best = (0..homes.len()).rev().max_by_key(|n| found(&homes[*n])).unwrap_or(0);
            self.housed.insert(path, best);
        }
        Ok(())
    }
    fn home(&self, path: &str) -> Result<(&Home, PathBuf)> {
        let path = plain(path);
        let (homes, rest) = self.homes(&path)?;
        let home = homes.get(self.housed.get(&path).copied().unwrap_or(0)).context("Unknown folder")?;
        Ok((home, Path::new(&home.folder).join(rest)))
    }
    /// Where the folder of a title is in Slayarr.
    fn place(&self, path: &str) -> Result<PathBuf> {
        Ok(self.home(path)?.1)
    }
    /// The tags of a title, with those of the folder it is in.
    fn tags_in(&self, row: &Value) -> Result<String> {
        let home = self.home(word(row, "path"))?.0;
        Ok(tags::store(self.tags_of(row).into_iter().chain(home.tags.iter().copied())))
    }
    /// The folder in which something new for a root folder goes.
    fn root(&self, path: &str) -> Result<String> {
        let to = self.roots.get(&plain(path)).and_then(|all| all.first()).context("No folder was chosen for its root folder")?;
        whole(&to.folder)
    }
    /// Save something with a name of its own. One of the same name with other contents belongs to
    /// something else and stays, and the new one says where it comes from.
    fn named(&self, db: &mut Connection, resource: &str, body: Value, core: fn(&Value) -> Value) -> Result<i64> {
        let all = read(db, self.app, resource)?;
        let name = word(&body, "name").to_owned();
        let other = format!("{name} ({})", self.app.name);
        let find = |name: &str| all.as_array().into_iter().flatten().find(|r| word(r, "name").eq_ignore_ascii_case(name));
        for known in [find(&name), find(&other)].into_iter().flatten() {
            if core(known) == core(&body) {
                return known["id"].as_i64().context("Missing ID");
            }
        }
        let old = find(&other).and_then(|r| r["id"].as_i64());
        let mut body = body;
        if find(&name).is_some() {
            body["name"] = json!(other);
        }
        send(db, self.app, resource, old, body)
    }
    fn settings(&mut self, db: &mut Connection) -> Result<()> {
        for row in self.backup.rows("Tags")? {
            match tags::add(db, word(&row, "label")) {
                Ok(id) => _ = self.tags.insert(row["id"].as_i64().unwrap_or(0), id),
                Err(e) => self.note("Tag", word(&row, "label"), e),
            }
        }
        for home in self.roots.values_mut().flatten() {
            home.tags = tags::read(&tags::typed(db, &home.labels)?);
        }
        if self.backup.before(NO_LANGUAGE_PROFILES)? {
            self.notes.push("This Sonarr has language profiles and preferred words, which were not imported. Custom formats and the audio settings of Slayarr do the same".into());
        }
        if self.backup.before(SIZES)? {
            self.sizes = self.backup.rows("QualityDefinitions")?.into_iter().filter_map(|r| Some((r["quality"].as_i64()?, r))).collect();
        }
        for row in self.backup.rows("CustomFormats")? {
            let saved = conditions(self.app, &row["specifications"]).and_then(|all| {
                let body = json!({"name":row["name"],"includeCustomFormatWhenRenaming":on(&row, "includeCustomFormatWhenRenaming"),"specifications":all});
                self.named(db, "customformat", body, format_core)
            });
            match saved {
                Ok(id) => _ = self.formats.insert(row["id"].as_i64().unwrap_or(0), id),
                Err(e) => self.note("Custom format", word(&row, "name"), e),
            }
        }
        let limits = read(db, self.app, "qualitydefinition")?;
        for row in self.backup.rows("QualityDefinitions")? {
            let Some(old) = limits.as_array().into_iter().flatten().find(|r| r["quality"]["id"] == row["quality"]) else { continue };
            let mut body = old.clone();
            for name in ["title", "minSize", "maxSize", "preferredSize"] {
                body[name] = row[name].clone();
            }
            // Numbers of either kind mean the same.
            let same = ["minSize", "maxSize", "preferredSize"].iter().all(|n| old[*n].as_f64() == body[*n].as_f64()) && old["title"] == body["title"];
            if !same && let Err(e) = send(db, self.app, "qualitydefinition", old["id"].as_i64(), body) {
                self.note("Size limit", word(&row, "title"), e);
            }
        }
        for row in self.backup.rows("QualityProfiles")? {
            let body = self.profile(db, &row)?;
            let saved = self.named(db, "qualityprofile", body.clone(), profile_core).and_then(|id| {
                // Size limits are for series only, so films with the same profile don't notice.
                if self.app.tv {
                    let mut own = read(db, self.app, &format!("qualityprofile/{id}"))?;
                    own["items"] = body["items"].clone();
                    send(db, self.app, "qualityprofile", Some(id), own)?;
                }
                Ok(id)
            });
            match saved {
                Ok(id) => _ = self.profiles.insert(row["id"].as_i64().unwrap_or(0), id),
                Err(e) => self.note("Quality profile", word(&row, "name"), e),
            }
        }
        let mut folders: Vec<String> = self.roots.values().flatten().map(|h| h.folder.clone()).collect();
        folders.sort();
        folders.dedup();
        for folder in folders {
            let path = std::env::current_dir()?.join(&folder);
            // It fails or finds nothing for one that is not registered yet.
            if !roots::selected(db, if self.app.tv { "series" } else { "movie" }, &json!({"rootFolderPath":path.to_string_lossy()})).is_ok_and(|id| id.is_some_and(|id| id != 1))
                && let Err(e) = send(db, self.app, "rootfolder", None, json!({"path":folder}))
            {
                self.note("Root folder", &folder, e);
            }
        }
        self.config(db)?;
        self.servers(db)
    }
    fn profile(&self, db: &Connection, row: &Value) -> Result<Value> {
        fn item(v: &Value, tv: bool, sizes: &HashMap<i64, Value>) -> Value {
            match v["items"].as_array().filter(|a| !a.is_empty()) {
                Some(all) => json!({"id":v["id"],"name":v["name"],"allowed":v["allowed"],"items":all.iter().map(|v| item(v, tv, sizes)).collect::<Vec<_>>()}),
                None => {
                    let id = v["quality"].as_i64().unwrap_or(0);
                    let mut out = json!({"quality":{"id":id,"name":grade::name(id, tv)},"items":[],"allowed":v["allowed"]});
                    for size in ["minSize", "maxSize", "preferredSize"] {
                        if let Some(limit) = v.get(size).or_else(|| sizes.get(&id)?.get(size)).filter(|_| tv) {
                            out[size] = limit.clone();
                        }
                    }
                    out
                }
            }
        }
        let item = |v: &Value| item(v, self.app.tv, &self.sizes);
        let mut schema = read(db, self.app, "qualityprofile/schema")?;
        let mut scores = schema["formatItems"].take();
        for given in row["formatItems"].as_array().into_iter().flatten() {
            let id = given["format"].as_i64().and_then(|n| self.formats.get(&n));
            if let Some(own) = scores.as_array_mut().into_iter().flatten().find(|s| s["format"].as_i64().as_ref() == id) {
                own["score"] = given["score"].clone();
            }
        }
        let mut items: Vec<Value> = row["items"].as_array().into_iter().flatten().map(&item).collect();
        // Qualities that are newer than the backup are not wanted.
        let known: Vec<i64> = items.iter().flat_map(members).collect();
        let fresh = schema["items"].as_array().into_iter().flatten().flat_map(members).filter(|q| !known.contains(q));
        let fresh: Vec<Value> = fresh.map(|q| item(&json!({"quality":q,"allowed":false}))).collect();
        items.splice(0..0, fresh);
        let mut body = json!({"name":row["name"],"cutoff":row["cutoff"],"items":items,"formatItems":scores,"upgradeAllowed":on(row, "upgradeAllowed"),
            "minFormatScore":row["minFormatScore"].as_i64().unwrap_or(0),"cutoffFormatScore":row["cutoffFormatScore"].as_i64().unwrap_or(0),
            "minUpgradeFormatScore":row["minUpgradeFormatScore"].as_i64().unwrap_or(1).max(1)});
        if !self.app.tv
            && let Some(id) = row["language"].as_i64().and_then(|n| languages::from_app(n, false))
        {
            body["language"] = json!({"id":id});
        }
        Ok(body)
    }
    fn config(&mut self, db: &mut Connection) -> Result<()> {
        let mut given: HashMap<String, Value> = self.backup.rows("Config")?.into_iter().map(|r| (word(&r, "key").to_lowercase(), r["value"].clone())).collect();
        // Slayarr has its own language setting, recycle bin and backup folder.
        for own in ["uilanguage", "recyclebin", "backupfolder"] {
            given.remove(own);
        }
        if given.get("proxypassword").is_some_and(|v| v == originals::MASK) {
            given.remove("proxypassword");
            self.notes.push(format!("{} does not give away the password or key of its proxy. Enter it under Settings, General if it is needed", self.app.name));
        }
        let naming: HashMap<String, Value> = self.backup.rows("NamingConfig")?.first().and_then(Value::as_object).into_iter().flatten().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
        for section in ["indexer", "downloadclient", "mediamanagement", "ui", "host", "importlist", "metadata", "naming"] {
            let now = read(db, self.app, &format!("config/{section}"))?;
            for (field, old) in now.as_object().into_iter().flatten().filter(|(k, _)| *k != "id") {
                let from = if section == "naming" { &naming } else { &given };
                let Some(raw) = from.get(&field.to_lowercase()) else { continue };
                let text = raw.as_str().map_or_else(|| raw.to_string(), str::to_owned);
                let value = match old {
                    Value::Bool(_) => json!(matches!(text.to_lowercase().as_str(), "true" | "1")),
                    Value::Number(_) => text.parse::<i64>().map_or_else(|_| raw.clone(), |n| json!(n)),
                    _ if field == "colonReplacementFormat" => json!(["delete", "dash", "spaceDash", "spaceDashSpace", "smart"][raw.as_u64().unwrap_or(0).min(4) as usize]),
                    _ => {
                        let choices = SPELLED.into_iter().chain(preferences::choices(self.app.key, section, field).iter().copied());
                        json!(choices.into_iter().find(|c| c.eq_ignore_ascii_case(&text)).map_or(text.clone(), str::to_owned))
                    }
                };
                if value != *old && let Err(e) = send(db, self.app, &format!("config/{section}"), Some(1), json!({field:value})) {
                    self.note("Setting", field, e);
                }
            }
        }
        Ok(())
    }
    fn servers(&mut self, db: &mut Connection) -> Result<()> {
        let known = read(db, self.app, "remotepathmapping")?;
        for row in self.backup.rows("RemotePathMappings")? {
            let same = |r: &&Value| word(r, "host").eq_ignore_ascii_case(word(&row, "host")) && plain(word(r, "remotePath")) == plain(word(&row, "remotePath"));
            let old = known.as_array().into_iter().flatten().find(same).and_then(|r| r["id"].as_i64());
            if let Err(e) = send(db, self.app, "remotepathmapping", old, row.clone()) {
                self.note("Remote path mapping", word(&row, "remotePath"), e);
            }
        }
        for (table, resource, what) in [("DownloadClients", "downloadclient", "Download client"), ("Indexers", "indexer", "Indexer")] {
            for row in self.backup.rows(table)? {
                match self.server(db, resource, &row) {
                    Ok(id) => {
                        let ids = if resource == "indexer" { &mut self.indexers } else { &mut self.clients };
                        ids.insert(row["id"].as_i64().unwrap_or(0), id);
                    }
                    Err(e) => self.note(what, word(&row, "name"), e),
                }
            }
        }
        Ok(())
    }
    fn server(&mut self, db: &mut Connection, resource: &str, row: &Value) -> Result<i64> {
        let mut body = json!({"name":row["name"],"implementation":row["implementation"],"configContract":row["configContract"],"fields":settings_of(&row["settings"]),"tags":self.tags_of(row)});
        for field in body["fields"].as_array_mut().into_iter().flatten().filter(|f| f["name"] == "multiLanguages") {
            field["value"] = field["value"].as_array().into_iter().flatten().filter_map(|n| languages::from_app(n.as_i64()?, self.app.tv)).collect();
        }
        if let Some(days) = row["seasonSearchMaximumSingleEpisodeAge"].as_i64() {
            body["seasonSearchMaximumSingleEpisodeAge"] = json!(days);
        }
        for name in ["enable", "removeCompletedDownloads", "removeFailedDownloads", "enableRss", "enableAutomaticSearch", "enableInteractiveSearch"] {
            if row.get(name).is_some() {
                body[name] = json!(on(row, name));
            }
        }
        if let Some(priority) = row["priority"].as_i64() {
            body["priority"] = json!(priority);
        }
        if let Some(client) = row["downloadClientId"].as_i64().filter(|n| *n > 0) {
            body["downloadClientId"] = json!(self.clients.get(&client).context("its download client was not imported")?);
        }
        let name = word(row, "name");
        let other = format!("{name} ({})", self.app.name);
        // The API of the originals only says that there is a password or key.
        let hidden: Vec<String> = body["fields"].as_array().into_iter().flatten().filter(|f| f["value"] == originals::MASK).map(|f| word(f, "name").to_owned()).collect();
        let strip = |body: &mut Value| _ = body["fields"].as_array_mut().map(|all| all.retain(|f| f["value"] != originals::MASK));
        let switches: &[&str] = if resource == "indexer" { &["enableRss", "enableAutomaticSearch", "enableInteractiveSearch"] } else { &["enable"] };
        let where_ = if resource == "indexer" { "Indexers" } else { "Download Clients" };
        let used: Vec<&str> = switches.iter().copied().filter(|s| on(&body, s)).collect();
        let wanted = format!("{} does not give away the password or key of {name}. Enter it under Settings, {where_} and enable it there", self.app.name);
        let all = read(db, self.app, resource)?;
        let find = |name: &str| all.as_array().into_iter().flatten().find(|r| word(r, "name").eq_ignore_ascii_case(name));
        // The same server, whatever else was changed about it.
        let at = |v: &Value| -> Vec<Value> {
            ["host", "port", "baseUrl"]
                .iter()
                .map(|key| v["fields"].as_array().into_iter().flatten().find(|f| f["name"] == *key).map_or(Value::Null, |f| f["value"].clone()))
                .map(|v| json!(v.as_str().map_or_else(|| v.to_string(), |s| s.trim_end_matches('/').to_owned())))
                .collect()
        };
        for known in [find(name), find(&other)].into_iter().flatten() {
            if known["implementation"] == body["implementation"] && at(known) == at(&body) {
                if resource == "indexer" && trackers::asked(&body, self.app.tv)?.is_none() {
                    // The address of a plain feed is shared and stays as it is.
                    body.as_object_mut().context("Invalid settings")?.retain(|k, _| k != "fields" && k != "implementation" && k != "configContract");
                }
                body["name"] = known["name"].clone();
                // One that was entered here stays. Without it, whoever switched this on or off knows better.
                let saved = |name: &String| known["fields"].as_array().into_iter().flatten().any(|f| f["name"] == *name && f["value"] == originals::MASK);
                let lacking = !hidden.iter().all(saved);
                if lacking {
                    strip(&mut body);
                    for switch in switches {
                        body[*switch] = known[*switch].clone();
                    }
                }
                // The other library may use this client as well, and has to go on doing so.
                if resource == "downloadclient" {
                    let (old, new) = (tags::read(&known["tags"].to_string()), tags::read(&body["tags"].to_string()));
                    body["tags"] = if old.is_empty() || new.is_empty() { json!([]) } else { json!(old.into_iter().chain(new).collect::<std::collections::BTreeSet<_>>()) };
                    body["enable"] = json!(on(known, "enable") || on(&body, "enable"));
                }
                let id = send(db, self.app, resource, known["id"].as_i64(), body)?;
                if lacking {
                    if !switches.iter().any(|s| on(known, s)) {
                        remember(db, self.app, resource, word(known, "name"), &used)?;
                    }
                    self.notes.push(wanted);
                }
                return Ok(id);
            }
        }
        let taken = resource == "indexer" && db.prepare_cached("SELECT 1 FROM providers WHERE name=? COLLATE NOCASE")?.exists([name])?;
        if taken || find(name).is_some() {
            body["name"] = json!(other);
        }
        if !hidden.is_empty() {
            strip(&mut body);
            for switch in switches {
                body[*switch] = json!(false);
            }
        }
        let kept = word(&body, "name").to_owned();
        let id = send(db, self.app, resource, None, body)?;
        if !hidden.is_empty() {
            remember(db, self.app, resource, &kept, &used)?;
            self.notes.push(wanted);
        }
        Ok(id)
    }
    /// Films added, films updated and files recognised.
    fn films(&mut self, db: &mut Connection) -> Result<[usize; 3]> {
        let about: HashMap<i64, Value> = self.backup.rows("MovieMetadata")?.into_iter().filter_map(|r| Some((r["id"].as_i64()?, r))).collect();
        let mut files: HashMap<i64, Vec<Value>> = HashMap::new();
        for file in self.backup.rows("MovieFiles")? {
            files.entry(file["movieId"].as_i64().unwrap_or(0)).or_default().push(file);
        }
        // Looking for files can be slow, so it happens before anything is locked.
        let mut plans = vec![];
        headway::step("Looking for the files");
        for row in self.backup.rows("Movies")? {
            let id = row["id"].as_i64().unwrap_or(0);
            let Some(info) = row["movieMetadataId"].as_i64().and_then(|n| about.get(&n)) else { continue };
            if info["tmdbId"].as_i64().unwrap_or(0) <= 0 {
                self.left.push(word(info, "title").to_owned());
                continue;
            }
            let mut own = files.remove(&id).unwrap_or_default();
            own.sort_by_key(|f| f["id"] != row["movieFileId"]);
            let mut file = None;
            let names: Vec<String> = own.first().map(|f| plain(word(f, "relativePath"))).into_iter().collect();
            self.house(word(&row, "path"), &names)?;
            if let Some(body) = own.into_iter().next() {
                let path = self.place(word(&row, "path"))?.join(&names[0]);
                if path.is_file() {
                    file = Some((plain(&path.to_string_lossy()), body));
                } else {
                    self.notes.push(format!("The file of {} was not found at {}", word(info, "title"), plain(&path.to_string_lossy())));
                }
            }
            plans.push((id, row, info, file));
        }
        let mut done = [0; 3];
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let all = plans.len();
        for (n, (id, row, info, file)) in plans.into_iter().enumerate() {
            headway::step(format!("Importing films: {} of {all}", n + 1));
            headway::advance(headway::FILM);
            tx.execute_batch("SAVEPOINT film")?;
            match self.film(&tx, &row, info, file.as_ref()) {
                Ok((mid, new, kept)) => {
                    self.mids.insert(id, mid);
                    done[usize::from(!new)] += 1;
                    done[2] += usize::from(kept);
                }
                Err(e) => {
                    tx.execute_batch("ROLLBACK TO film")?;
                    self.note("Film", word(info, "title"), e);
                }
            }
            tx.execute_batch("RELEASE film")?;
        }
        tx.commit()?;
        Ok(done)
    }
    fn film(&self, db: &Connection, row: &Value, info: &Value, file: Option<&(String, Value)>) -> Result<(i64, bool, bool)> {
        use rusqlite::OptionalExtension;
        let tmdb = info["tmdbId"].as_i64().filter(|n| *n > 0).context("it has no TMDB ID")?;
        let year = info["year"].as_i64().filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default();
        let title = format!("{} {year}", word(info, "title")).trim().to_owned();
        let profile = *row["qualityProfileId"].as_i64().and_then(|n| self.profiles.get(&n)).context("its quality profile was not imported")?;
        let folder = folders::chosen(db, &self.place(word(row, "path"))?.to_string_lossy())?;
        let linked: Option<i64> = db
            .prepare_cached("SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?")?
            .query_row([tmdb], |r| r.get(0))
            .optional()?;
        let mid = match linked {
            Some(mid) => mid,
            None => {
                let same: Option<(i64, bool, Option<String>)> = db
                    .prepare_cached("SELECT id,EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb'),path FROM media m WHERE key=?")?
                    .query_row([library::key(&title, "movie")], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .optional()?;
                let mid = match same {
                    // A scan found the very file of this film before.
                    Some((mid, false, Some(path))) if file.is_some_and(|f| f.0 == path) || Path::new(&path).starts_with(&folder) => mid,
                    Some((_, false, _)) => bail!("the library has a title of this name that isn't linked to TMDB. Link it and import again"),
                    other => {
                        let day = |name: &str| word(info, name).get(..10).unwrap_or_default().to_owned();
                        let days = ["inCinemas", "digitalRelease", "physicalRelease"].map(day);
                        let first = days.iter().filter(|d| !d.is_empty()).min().cloned().unwrap_or_default();
                        let mid = catalog::save(db, &title, "movie", profile, &first, other.map(|_| tmdb))?;
                        library::index_alias(db, mid, &title, "movie")?;
                        mid
                    }
                };
                db.prepare_cached("INSERT INTO details(media_id,provider,external_id) VALUES(?,'tmdb',?) ON CONFLICT(media_id) DO UPDATE SET provider='tmdb',external_id=excluded.external_id")?
                    .execute([mid, tmdb])?;
                db.prepare_cached("INSERT OR REPLACE INTO refresh_queue(kind,tmdb,due) VALUES('movie',?,0)")?.execute([tmdb])?;
                mid
            }
        };
        let minimum = ["tba", "announced", "inCinemas", "released"].get(row["minimumAvailability"].as_u64().unwrap_or(3) as usize).unwrap_or(&"released");
        availability::set(db, mid, &json!(minimum))?;
        db.prepare_cached("UPDATE media SET monitored=?,tags=?,target=? WHERE id=?")?
            .execute(params![on(row, "monitored"), self.tags_in(row)?, profile, mid])?;
        db.prepare_cached("UPDATE title_times SET added=coalesce(?,added),searched=coalesce(?,searched) WHERE media_id=?")?
            .execute(params![when(db, &row["added"])?, when(db, &row["lastSearchTime"])?, mid])?;
        // A film that has another file here keeps it, and its folder.
        let now: Option<String> = db.query_row("SELECT path FROM media WHERE id=?", [mid], |r| r.get(0))?;
        if now.is_some_and(|p| Path::new(&p).is_file() && file.is_none_or(|f| f.0 != p) && !Path::new(&p).starts_with(&folder)) {
            return Ok((mid, linked.is_none(), false));
        }
        folders::keep_film(db, mid, &folder)?;
        db.prepare_cached("DELETE FROM root_assignment WHERE kind='movie' AND tmdb=?")?.execute([tmdb])?;
        roots::assign(db, "movie", tmdb, &json!({"rootFolderPath":whole(&self.home(word(row, "path"))?.0.folder)?}))?;
        let Some((path, body)) = file else { return Ok((mid, linked.is_none(), false)) };
        keep_file(db, self.app, &[mid], path, body)?;
        Ok((mid, linked.is_none(), true))
    }
    /// Series added, series updated and files recognised.
    fn shows(&mut self, db: &mut Connection) -> Result<[usize; 3]> {
        let mut episodes: HashMap<i64, Vec<Value>> = HashMap::new();
        for row in self.backup.rows("Episodes")? {
            episodes.entry(row["seriesId"].as_i64().unwrap_or(0)).or_default().push(row);
        }
        let mut files: HashMap<i64, Vec<Value>> = HashMap::new();
        for file in self.backup.rows("EpisodeFiles")? {
            files.entry(file["seriesId"].as_i64().unwrap_or(0)).or_default().push(file);
        }
        // Looking for files can be slow, so it happens before anything is locked.
        let mut plans = vec![];
        headway::step("Looking for the files");
        let rows = self.backup.rows("Series")?;
        for row in &rows {
            let own = files.get(&row["id"].as_i64().unwrap_or(0)).into_iter().flatten();
            self.house(word(row, "path"), &own.map(|f| plain(word(f, "relativePath"))).collect::<Vec<_>>())?;
        }
        for row in self.identify(db, rows)? {
            let id = row["id"].as_i64().unwrap_or(0);
            let (mut found, mut lost) = (HashMap::new(), 0);
            let own = files.remove(&id).unwrap_or_default();
            let place = self.place(word(&row, "path"))?;
            for body in own {
                let path = place.join(plain(word(&body, "relativePath")));
                if path.is_file() {
                    found.insert(body["id"].as_i64().unwrap_or(0), (plain(&path.to_string_lossy()), body));
                } else {
                    lost += 1;
                }
            }
            if lost > 0 {
                let folder = plain(&place.to_string_lossy());
                self.notes.push(format!("{lost} {} of {} not found in {folder}", if lost == 1 { "file" } else { "files" }, [word(&row, "title"), if lost == 1 { " was" } else { " were" }].concat()));
            }
            plans.push((row, episodes.remove(&id).unwrap_or_default(), found));
        }
        let mut done = [0; 3];
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let all = plans.len();
        for (n, (row, episodes, found)) in plans.into_iter().enumerate() {
            headway::step(format!("Importing series: {} of {all}", n + 1));
            headway::advance(headway::SHOW);
            tx.execute_batch("SAVEPOINT show")?;
            match self.show(&tx, &row, &episodes, &found) {
                Ok((mids, new)) => {
                    self.mids.extend(mids);
                    done[usize::from(!new)] += 1;
                    done[2] += found.len();
                }
                Err(e) => {
                    tx.execute_batch("ROLLBACK TO show")?;
                    self.note("Series", word(&row, "title"), e);
                }
            }
            tx.execute_batch("RELEASE show")?;
        }
        tx.commit()?;
        Ok(done)
    }
    /// The series that have a TMDB ID. One without gets that of the library if it is there, and that of TheTVDB's ID if
    /// the Sonarr is from before TMDB IDs. The others are left out.
    fn identify(&mut self, db: &Connection, rows: Vec<Value>) -> Result<Vec<Value>> {
        use rusqlite::OptionalExtension;
        let source = if self.backup.before(IDS)? { Some(tmdb::Tmdb::new(db)?) } else { None };
        let all = rows.len();
        if source.is_some() {
            headway::expect(all as f64 * headway::REQUEST);
        }
        let mut good = vec![];
        let (mut stopped, mut missed) = (None, 0);
        for (n, mut row) in rows.into_iter().enumerate() {
            if source.is_some() {
                headway::step(format!("Looking up series at TMDB: {} of {all}", n + 1));
                headway::advance(headway::REQUEST);
            }
            if row["tmdbId"].as_i64().unwrap_or(0) > 0 {
                good.push(row);
                continue;
            }
            // An import before this one may have asked already, or the person chose the match.
            let place = folders::chosen(db, &self.place(word(&row, "path"))?.to_string_lossy())?;
            let mut found: Option<i64> = db
                .prepare_cached("SELECT s.tmdb FROM series_folders f JOIN shows s ON s.series=f.series COLLATE NOCASE WHERE f.path=?")?
                .query_row([plain(&place.to_string_lossy())], |r| r.get(0))
                .optional()?;
            if found.is_none()
                && let Some(source) = &source
                && let Some(tvdb) = row["tvdbId"].as_i64().filter(|n| *n > 0)
            {
                if stopped.is_none() {
                    match tmdb::elsewhere(source, "tvdb", &tvdb.to_string(), true) {
                        Ok(id) => found = id,
                        Err(e) => stopped = Some(e),
                    }
                }
                // Nobody knows yet whether TMDB has it.
                if stopped.is_some() {
                    missed += 1;
                    headway::advance(headway::SHOW);
                    continue;
                }
            }
            match found {
                Some(id) => {
                    row["tmdbId"] = json!(id);
                    good.push(row);
                }
                None => {
                    self.left.push(word(&row, "title").to_owned());
                    headway::advance(headway::SHOW);
                }
            }
        }
        if let Some(e) = stopped {
            self.notes.push(format!("TMDB stopped answering, so {missed} series were not imported: {e}. Import again later to add them"));
        }
        Ok(good)
    }
    /// Episodes by their ID in the backup, and whether the series is new.
    fn show(&self, db: &Connection, row: &Value, episodes: &[Value], found: &HashMap<i64, (String, Value)>) -> Result<(HashMap<i64, i64>, bool)> {
        use rusqlite::OptionalExtension;
        let title = word(row, "title").trim();
        ensure!(!title.is_empty(), "it has no title");
        let tmdb = row["tmdbId"].as_i64().filter(|n| *n > 0).context("it has no TMDB ID")?;
        let profile = *row["qualityProfileId"].as_i64().and_then(|n| self.profiles.get(&n)).context("its quality profile was not imported")?;
        let folder = folders::chosen(db, &self.place(word(row, "path"))?.to_string_lossy())?;
        let place = plain(&folder.to_string_lossy());
        let linked: Option<String> = db.prepare_cached("SELECT series FROM shows WHERE tmdb=?")?.query_row([tmdb], |r| r.get(0)).optional()?;
        // One that isn't linked yet is certainly the same if it is in the same folder.
        let housed: Option<String> = db.prepare_cached("SELECT series FROM series_folders WHERE path=?")?.query_row([&place], |r| r.get(0)).optional()?;
        let (name, new) = match linked.or(housed.filter(|name| !self.linked(db, name).unwrap_or(true))) {
            Some(name) => (name, false),
            None => {
                let year = row["year"].as_i64().filter(|n| *n > 0).map_or(String::new(), |y| format!(" ({y})"));
                let names = [title.to_owned(), format!("{title}{year}"), format!("{title} (TVDB {})", row["tvdbId"])];
                let mut free = None;
                for name in names {
                    if !db.prepare_cached("SELECT 1 FROM series_names WHERE series=?")?.exists([&name])? {
                        free = Some((name, true));
                        break;
                    }
                    if self.linked(db, &name)? {
                        continue;
                    }
                    let elsewhere = db
                        .prepare_cached("SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? AND (m.path IS NULL OR substr(m.path,1,length(?2)+1)<>?2||'/')")?
                        .exists(params![name, place])?;
                    ensure!(!elsewhere, "the library has a series of this name that isn't linked to TMDB. Link it and import again");
                    // A scan found the files of this very series before.
                    free = Some((name, false));
                    break;
                }
                free.context("its name is taken")?
            }
        };
        let first = word(row, "firstAired").get(..10).unwrap_or_default();
        db.execute("INSERT OR IGNORE INTO shows(tmdb,series,name,premiered,summary,target,specials) VALUES(?,?,?,?,'',?,1)", params![tmdb, name, title, first, profile])?;
        db.execute("INSERT OR IGNORE INTO refresh_queue(kind,tmdb,due) VALUES('series',?,0)", [tmdb])?;
        db.execute("DELETE FROM pending_links WHERE series=? COLLATE NOCASE", [&name])?;
        let mut mids = HashMap::new();
        let mut owners: HashMap<i64, Vec<i64>> = HashMap::new();
        // The choices of episodes only count while their series is monitored.
        if !new {
            series::monitor(db, &name, true)?;
        }
        for episode in episodes {
            let (Some(s), Some(e)) = (episode["seasonNumber"].as_i64().filter(|n| (0..=9999).contains(n)), episode["episodeNumber"].as_i64().filter(|n| (0..=9999).contains(n))) else { continue };
            let known: Option<i64> = db
                .prepare_cached("SELECT media_id FROM details WHERE series=? AND season=? AND episode=?")?
                .query_row(params![name, s, e], |r| r.get(0))
                .optional()?;
            let label = format!("{name} S{s:02}E{e:02}");
            let mid = match known {
                Some(mid) => mid,
                None => {
                    let mid = catalog::save(db, &label, "episode", profile, word(episode, "airDate"), None)?;
                    db.prepare_cached("INSERT INTO details(media_id,series,season,episode) VALUES(?,?,?,?) ON CONFLICT(media_id) DO UPDATE SET series=excluded.series,season=excluded.season,episode=excluded.episode")?
                        .execute(params![mid, name, s, e])?;
                    library::index_alias(db, mid, &label, "episode")?;
                    mid
                }
            };
            db.prepare_cached("UPDATE media SET monitored=? WHERE id=?")?.execute(params![on(episode, "monitored"), mid])?;
            db.prepare_cached("UPDATE title_times SET added=coalesce(?,added),searched=coalesce(?,searched) WHERE media_id=?")?
                .execute(params![when(db, &row["added"])?, when(db, &episode["lastSearchTime"])?, mid])?;
            mids.insert(episode["id"].as_i64().unwrap_or(0), mid);
            if let Some(file) = episode["episodeFileId"].as_i64().filter(|n| *n > 0) {
                owners.entry(file).or_default().push(mid);
            }
        }
        folders::keep_series(db, &name, &folder)?;
        folders::set_seasons(db, &name, on(row, "seasonFolder"))?;
        db.prepare_cached("DELETE FROM root_assignment WHERE kind='series' AND tmdb=?")?.execute([tmdb])?;
        roots::assign(db, "series", tmdb, &json!({"rootFolderPath":whole(&self.home(word(row, "path"))?.0.folder)?}))?;
        resolve::set_kind(db, &name, ["standard", "daily", "anime"].get(row["seriesType"].as_u64().unwrap_or(0) as usize).unwrap_or(&"standard"))?;
        // Sonarr has had a language for each series since version 5.
        if let Some(language) = row["language"].as_i64().and_then(|n| languages::from_app(n, true)).filter(|id| preferences::tmdb_language(*id).is_some()) {
            series::keep_language(db, &name, language, true)?;
        }
        collection::assign_series(db, &name, profile)?;
        db.execute("UPDATE media SET tags=? WHERE id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE)", params![self.tags_in(row)?, name])?;
        for season in row["seasons"].as_array().into_iter().flatten() {
            if let Some(number) = season["seasonNumber"].as_i64() {
                series::note_season(db, &name, number, on(season, "monitored"))?;
            }
        }
        series::follow(db, &name, row["monitorNewItems"].as_i64().unwrap_or(0) == 0)?;
        if let Some(added) = when(db, &row["added"])? {
            db.execute("UPDATE series_choices SET added=? WHERE series=?", params![added, name])?;
        }
        for (id, (path, body)) in found {
            if let Some(mids) = owners.get(id) {
                keep_file(db, self.app, mids, path, body)?;
            }
        }
        series::monitor(db, &name, on(row, "monitored"))?;
        Ok((mids, new))
    }
    fn linked(&self, db: &Connection, name: &str) -> Result<bool> {
        Ok(db.prepare_cached("SELECT 1 FROM shows WHERE series=?")?.exists([name])?)
    }
    /// What refers to the rest: rules, exclusions and collections.
    fn rules(&mut self, db: &mut Connection) -> Result<()> {
        for (table, resource, what) in [("ReleaseProfiles", "releaseprofile", "Release profile"), ("DelayProfiles", "delayprofile", "Delay profile"), ("AutoTagging", "autotagging", "Tag rule"), ("CustomFilters", "customfilter", "Filter")] {
            let mut rows = self.backup.rows(table)?;
            // They are added in the order they apply in.
            rows.sort_by_key(|r| r["order"].as_i64());
            for row in rows {
                if let Err(e) = self.rule(db, resource, &row) {
                    let name = [word(&row, "name"), word(&row, "label")].concat();
                    self.note(what, if name.is_empty() { "without a name" } else { &name }, e);
                }
            }
        }
        let (table, resource, site) = self.app.exclusions;
        let excluded = read(db, self.app, resource)?;
        for row in self.backup.rows(table)? {
            if !excluded.as_array().into_iter().flatten().any(|r| r[site] == row[site])
                && let Err(e) = send(db, self.app, resource, None, row.clone())
            {
                self.note("Exclusion", &[word(&row, "movieTitle"), word(&row, "title")].concat(), e);
            }
        }
        for row in self.backup.rows("Collections")? {
            if let Err(e) = self.collection(db, &row) {
                self.note("Collection", word(&row, "title"), e);
            }
        }
        // Both applications have one writer of each kind. Those that were never used stay as they are.
        let writers = read(db, self.app, "metadata")?;
        for row in self.backup.rows("Metadata")?.iter().filter(|r| on(r, "enable")) {
            let kind = word(row, "implementation");
            let own = writers.as_array().into_iter().flatten().find(|w| w["implementation"] == kind);
            let body = json!({"name":row["name"],"implementation":kind,"enable":true,"fields":settings_of(&row["settings"]),"tags":self.tags_of(row)});
            if let Err(e) = send(db, self.app, "metadata", own.and_then(|w| w["id"].as_i64()), body) {
                self.note("Metadata", word(row, "name"), e);
            }
        }
        for (table, one, many, where_) in [("Notifications", "notification", "notifications", "Notifications"), ("ImportLists", "import list", "import lists", "Import Lists")] {
            match self.backup.rows(table)?.len() {
                0 => (),
                n => self.notes.push(format!("{n} {} not imported. Add {} under {where_}", if n == 1 { format!("{one} was") } else { format!("{many} were") }, if n == 1 { "it" } else { "them" })),
            }
        }
        Ok(())
    }
    fn rule(&self, db: &mut Connection, resource: &str, row: &Value) -> Result<()> {
        let mut body = row.clone();
        body["tags"] = json!(self.tags_of(row));
        for name in ["enabled", "enableUsenet", "enableTorrent", "bypassIfHighestQuality", "bypassIfAboveCustomFormatScore", "removeTagsAutomatically", "airDateRestriction", "allowSeasonPackWithoutAllEpisodesAired"] {
            if row.get(name).is_some() {
                body[name] = json!(on(row, name));
            }
        }
        // Older versions separate the words with commas.
        for name in ["required", "ignored"] {
            if let Some(words) = row[name].as_str() {
                body[name] = json!(words.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>());
            }
        }
        if let Some(n) = row["preferredProtocol"].as_i64() {
            body["preferredProtocol"] = json!(if n == 2 { "torrent" } else { "usenet" });
        }
        if resource == "releaseprofile" {
            let single = row["indexerId"].as_i64();
            let several = row["indexerIds"].as_array().into_iter().flatten().filter_map(Value::as_i64);
            let ids = several.chain(single).filter(|n| *n > 0).map(|n| self.indexers.get(&n).copied().context("its indexer was not imported")).collect::<Result<Vec<_>>>()?;
            if self.app.tv {
                body["indexerIds"] = json!(ids);
                body["excludedTags"] = json!(self.tags_of(&json!({"tags":row["excludedTags"]})));
            } else {
                body["indexerId"] = json!(ids.first().unwrap_or(&0));
            }
        }
        if resource == "autotagging" {
            let mut all = conditions(self.app, &row["specifications"])?;
            for spec in &mut all {
                let kind = word(spec, "implementation").to_owned();
                for field in spec["fields"].as_array_mut().into_iter().flatten().filter(|f| f["name"] == "value") {
                    let id = field["value"].as_i64();
                    field["value"] = match kind.as_str() {
                        "QualityProfileSpecification" => json!(id.and_then(|n| self.profiles.get(&n)).context("its quality profile was not imported")?),
                        "TagSpecification" => json!(id.and_then(|n| self.tags.get(&n)).context("its tag was not imported")?),
                        "RootFolderSpecification" => json!(self.root(word(field, "value"))?),
                        _ => continue,
                    };
                }
            }
            body["specifications"] = json!(all);
        }
        if resource == "delayprofile" {
            body["preferredProtocol"] = json!(["unknown", "usenet", "torrent"].get(row["preferredProtocol"].as_u64().unwrap_or(0) as usize));
        }
        let all = read(db, self.app, resource)?;
        let same = |r: &&Value| match resource {
            "delayprofile" => r["tags"] == body["tags"],
            "customfilter" => r["label"] == body["label"] && r["type"] == body["type"],
            _ if word(&body, "name").is_empty() => ["name", "required", "ignored", "tags"].iter().all(|k| r[*k] == body[*k]),
            _ => r["name"] == body["name"],
        };
        let old = all.as_array().into_iter().flatten().find(same).and_then(|r| r["id"].as_i64());
        send(db, self.app, resource, old, body)?;
        Ok(())
    }
    fn collection(&self, db: &Connection, row: &Value) -> Result<()> {
        let tmdb = row["tmdbId"].as_i64().filter(|n| *n > 0).context("it has no TMDB ID")?;
        let profile = row["qualityProfileId"].as_i64().and_then(|n| self.profiles.get(&n)).context("its quality profile was not imported")?;
        let tx = db.unchecked_transaction()?;
        tx.execute("INSERT INTO import_lists(name,source,remote,target,enabled) VALUES(?,'collection',?,?,?) ON CONFLICT(source,remote) DO UPDATE SET target=excluded.target,enabled=excluded.enabled,page=1,due=0", params![word(row, "title"), tmdb, profile, on(row, "monitored")])?;
        let root = self.root(word(row, "rootFolderPath")).unwrap_or_default();
        tx.execute("INSERT OR REPLACE INTO collection_choices(tmdb,root,search,tags) VALUES(?,?,?,?)", params![tmdb, root, on(row, "searchOnAdd"), tags::store(self.tags_of(row))])?;
        let list = tx.query_row("SELECT id FROM import_lists WHERE source='collection' AND remote=?", [tmdb], |r| r.get(0))?;
        let minimum = ["tba", "announced", "inCinemas", "released"].get(row["minimumAvailability"].as_u64().unwrap_or(3) as usize).unwrap_or(&"released");
        availability::of_list(&tx, list, &json!(minimum))?;
        tx.commit()?;
        Ok(())
    }
    /// The history and the blocklist.
    fn past(&mut self, db: &mut Connection) -> Result<()> {
        let app = self.app;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for row in self.backup.rows("Blocklist")? {
            headway::advance(headway::PAST);
            let given = row["episodeIds"].as_array().into_iter().flatten().chain(row.get("movieId"));
            let mids: Vec<i64> = given.filter_map(|n| self.mids.get(&n.as_i64()?).copied()).collect();
            let Some(mid) = mids.first() else { continue };
            let time = when(&tx, &row["date"])?.unwrap_or(0);
            // The link is not in the backup. This one is only a name for the row.
            let link = format!("{}-blocklist:{mid}:{time}:{}", app.key, word(&row, "sourceTitle"));
            if tx.prepare_cached("INSERT OR IGNORE INTO jobs(title,url,media_id,state) VALUES(?,?,?,'Blocked')")?.execute(params![word(&row, "sourceTitle"), link, mid])? == 0 {
                continue;
            }
            let job = tx.last_insert_rowid();
            for other in &mids {
                tx.execute("INSERT OR IGNORE INTO job_media(job,media_id) VALUES(?,?)", [job, *other])?;
            }
            tx.execute("UPDATE job_history SET stamp=datetime(?,'unixepoch') WHERE job=?", [time, job])?;
            tx.execute("INSERT INTO automation_jobs(job,source,client,bytes) VALUES(?,?,'',?)", params![job, word(&row, "indexer"), row["size"].as_i64().unwrap_or(0)])?;
            torrent::remember(&tx, job, row["torrentInfoHash"].as_str())?;
            tx.execute("INSERT OR REPLACE INTO job_dates(job,published) VALUES(?,?)", params![job, word(&row, "publishedDate")])?;
            tx.execute("INSERT OR REPLACE INTO job_protocol(job,protocol) VALUES(?,?)", params![job, if row["protocol"] == 2 { "torrent" } else { "usenet" }])?;
            tx.execute("INSERT OR REPLACE INTO transfer_state(job,message) VALUES(?,?)", params![job, word(&row, "message")])?;
        }
        for row in self.backup.rows("History")? {
            headway::advance(headway::PAST);
            let state = match (row["eventType"].as_i64(), app.tv) {
                (Some(1), _) => "Sent",
                (Some(3), _) | (Some(2), true) => "Imported",
                (Some(4), _) => "Blocked",
                (Some(6), false) | (Some(5), true) => "Deleted",
                (Some(8), false) | (Some(6), true) => "Renamed",
                (Some(9), false) | (Some(7), true) => "Ignored",
                _ => continue,
            };
            let Some(mid) = row[if app.tv { "episodeId" } else { "movieId" }].as_i64().and_then(|n| self.mids.get(&n)) else { continue };
            let Some(time) = when(&tx, &row["date"])? else { continue };
            let title = word(&row, "sourceTitle");
            // The blocklist holds this failure already.
            if state == "Blocked" && tx.prepare_cached("SELECT 1 FROM jobs WHERE id IN(SELECT job FROM job_media WHERE media_id=?) AND title=? AND state='Blocked'")?.exists(params![mid, title])? {
                continue;
            }
            if tx
                .prepare_cached("SELECT 1 FROM file_history f JOIN job_history h ON h.id=f.id WHERE f.media_id=? AND f.title=? AND h.state=? AND h.stamp=datetime(?,'unixepoch')")?
                .exists(params![mid, title, state, time])?
            {
                continue;
            }
            let body = json!({"quality":quality_of(&row["quality"], app.tv).json(app.tv),"languages":languages_of(app, &row),"data":row["data"],"downloadId":row["downloadId"]});
            tx.prepare_cached("INSERT INTO job_history(state,stamp) VALUES(?,datetime(?,'unixepoch'))")?.execute(params![state, time])?;
            tx.prepare_cached("INSERT INTO file_history(id,media_id,title,body) VALUES(?,?,?,?)")?
                .execute(params![tx.last_insert_rowid(), mid, title, body.to_string()])?;
        }
        tx.commit()?;
        Ok(())
    }
}
fn quality_of(v: &Value, tv: bool) -> grade::Grade {
    let at = &v["revision"];
    grade::Grade {
        quality: v["quality"].as_i64().and_then(|n| grade::accept(n, tv)).unwrap_or(0),
        version: at["version"].as_i64().unwrap_or(1),
        real: at["real"].as_i64().unwrap_or(0),
        repack: at["isRepack"] == true,
        source_named: true,
        resolution_named: true,
    }
}
/// The languages of a file or an event. Older versions have only one.
fn languages_of(app: &App, row: &Value) -> Vec<Value> {
    let all = row["languages"].as_array().map_or(std::slice::from_ref(&row["language"]), Vec::as_slice);
    all.iter().filter_map(|n| languages::from_app(n.as_i64()?, app.tv)).filter(|n| *n >= 0).map(languages::lang).collect()
}
/// Give titles a file, with what the backup knows about it.
fn keep_file(db: &Connection, app: &App, mids: &[i64], path: &str, body: &Value) -> Result<()> {
    let tv = app.tv;
    let grade = quality_of(&body["quality"], tv);
    let mut facts = json!({"indexerFlags":profiles::flags_from_app(body["indexerFlags"].as_u64().unwrap_or(0), tv),
        "revision":{"version":grade.version,"real":grade.real,"isRepack":grade.repack}});
    // Without a known language it is read from the file name.
    let spoken = languages_of(app, body);
    if !spoken.is_empty() {
        facts["languages"] = json!(spoken);
    }
    if let Some(kind) = body["releaseType"].as_u64().filter(|_| tv) {
        facts["releaseType"] = json!(["unknown", "singleEpisode", "multiEpisode", "seasonPack", "multiSeasonPack"].get(kind as usize));
    }
    for name in ["releaseGroup", "sceneName", "edition", "originalFilePath"] {
        if !word(body, name).is_empty() {
            facts[name] = body[name].clone();
        }
    }
    db.prepare_cached("INSERT OR REPLACE INTO file_attributes(path,quality,body) VALUES(?,?,?)")?.execute(params![path, grade.quality, facts.to_string()])?;
    for mid in mids {
        db.prepare_cached("UPDATE media SET path=?,quality=? WHERE id=?")?.execute(params![path, grade.quality, mid])?;
    }
    if let Some(added) = when(db, &body["dateAdded"])? {
        db.prepare_cached("UPDATE file_times SET added=? WHERE path=?")?.execute(params![added, path])?;
    }
    Ok(())
}
