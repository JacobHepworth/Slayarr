//! Additional roots are existing child folders of the application media directory.
//! Unregistering a root never removes a file or directory.
use super::*;
use rusqlite::OptionalExtension;
use std::path::{Path, PathBuf};
fn child(raw: &str) -> Result<PathBuf> {
    let path = files::scoped(raw)?;
    ensure!(
        path.starts_with("media") && path != Path::new("media") && path.is_dir(),
        "Select an existing directory under media"
    );
    Ok(path)
}
/// The folder that titles of a kind go to until the person has folders of their own.
pub fn usual(kind: &str) -> &'static str {
    if kind == "movie" { "media/Movies" } else { "media/Series" }
}
fn own(db: &Connection, kind: &str) -> Result<Vec<(i64, String)>> {
    Ok(db
        .prepare_cached("SELECT id,path FROM managed_roots WHERE kind=? AND id<>1 ORDER BY id")?
        .query_map([kind], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
fn dropped(kind: &str) -> String {
    format!("no_usual_{kind}")
}
fn drop_usual(db: &Connection, kind: &str) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,'1')", [dropped(kind)])?;
    Ok(())
}
/// The root folders of a library. The usual one has the ID 1. Once the person has others, it is one of them only while it
/// exists or titles were given to it. A folder for anime says nothing about other series.
pub fn of(db: &Connection, kind: &str) -> Result<Vec<(i64, String)>> {
    let mut all = own(db, kind)?;
    let usual = usual(kind);
    if all.iter().any(|(_, path)| path == usual) {
        return Ok(all);
    }
    if all.iter().all(|(_, path)| anime::named(path)) || held(db, kind)? || Path::new(usual).is_dir() && catalog::option(db, &dropped(kind))? != "1" {
        all.insert(0, (1, usual.into()));
    }
    Ok(all)
}
/// Whether titles were given to the usual folder.
fn held(db: &Connection, kind: &str) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM root_assignment WHERE root=1 AND kind=?")?.exists([kind])?)
}
/// Whether a folder has a usual name for films or for series.
pub fn named(path: &str, kind: &str) -> bool {
    let names: &[&str] = if kind == "movie" { &["movies", "movie", "films", "film"] } else { &["series", "tv", "tv series", "tv shows", "tvshows", "shows"] };
    path.rsplit(['/', '\\']).next().is_some_and(|name| names.iter().any(|n| name.eq_ignore_ascii_case(n)))
}
/// Where titles go that nobody chose a root for: the usual folder, or else the person's own that fits best.
fn first(db: &Connection, kind: &str) -> Result<(i64, String)> {
    let all = of(db, kind)?;
    let other = || all.iter().filter(|(_, path)| !anime::named(path));
    let best = all.iter().find(|(_, path)| path == usual(kind)).or_else(|| other().find(|(_, path)| named(path, kind))).or_else(|| other().next());
    Ok(best.cloned().unwrap_or((1, usual(kind).into())))
}
pub fn default(db: &Connection, kind: &str) -> Result<PathBuf> {
    Ok(first(db, kind)?.1.into())
}
fn vacant(path: &str) -> bool {
    std::fs::read_dir(path).map_or(true, |mut all| all.next().is_none())
}
/// Once, titles without a chosen root always went to the usual folders, even beside the person's own. Decides
/// once which of them are really in use. Titles that were only meant to go there, and have no files, follow.
pub fn settle(db: &Connection) -> Result<()> {
    if catalog::option(db, "roots_settled")? == "1" {
        return Ok(());
    }
    for kind in ["movie", "series"] {
        let (own, usual) = (own(db, kind)?, usual(kind));
        if own.iter().all(|(_, path)| anime::named(path)) || own.iter().any(|(_, path)| path == usual) {
            continue;
        }
        let mut files = db.prepare_cached("SELECT count(*) FROM media WHERE path>=?1||'/' AND path<?1||'0'")?;
        let mut count = |path: &str| files.query_row([path], |r| r.get::<_, i64>(0));
        let here = count(usual)?;
        let there = own.iter().map(|(_, path)| count(path)).sum::<rusqlite::Result<i64>>()?;
        if !vacant(usual) && here >= there {
            continue;
        }
        drop_usual(db, kind)?;
        let sql = if kind == "movie" {
            "SELECT folder FROM films f WHERE folder>=?1||'/' AND folder<?1||'0' AND NOT EXISTS(SELECT 1 FROM media WHERE id=f.media_id AND path IS NOT NULL)"
        } else {
            "SELECT path FROM series_folders f WHERE path>=?1||'/' AND path<?1||'0' AND NOT EXISTS(SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=f.series AND m.path IS NOT NULL)"
        };
        let empty: Vec<String> = db.prepare(sql)?.query_map([usual], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for folder in empty.iter().filter(|folder| vacant(folder)) {
            db.execute(if kind == "movie" { "DELETE FROM films WHERE folder=?" } else { "UPDATE series_folders SET path=NULL WHERE path=?" }, [folder])?;
        }
    }
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('roots_settled','1')", [])?;
    Ok(())
}
/// The folders in which new titles are looked for: the usual two and those the person registered. Only
/// without any of the person's own, all of media counts, as it may hold titles directly.
pub struct Shelves(Vec<PathBuf>);
impl Shelves {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut all: Vec<PathBuf> = db
            .prepare_cached("SELECT path FROM managed_roots WHERE id<>1")?
            .query_map([], |r| Ok(r.get::<_, String>(0)?.into()))?
            .collect::<rusqlite::Result<_>>()?;
        if all.is_empty() {
            all.push("media".into());
        }
        all.extend(["media/Movies".into(), "media/Series".into()]);
        Ok(Self(all))
    }
    /// Whether a folder is in one of them, or one of them in it.
    pub fn near(&self, path: &Path) -> bool {
        self.0.iter().any(|root| path.starts_with(root) || root.starts_with(path))
    }
    /// Whether all of media counts.
    pub fn whole(&self) -> bool {
        self.0.iter().any(|root| root == Path::new("media"))
    }
    /// Playlists are mostly music, so they need a folder that is meant for titles.
    pub fn hold(&self, path: &Path) -> bool {
        let playlist = path.extension().and_then(|e| e.to_str()).is_some_and(|e| ["m3u", "wpl", "asx"].iter().any(|p| e.eq_ignore_ascii_case(p)));
        self.0.iter().any(|root| path.starts_with(root) && !(playlist && root == Path::new("media")))
    }
}
/// Where the free space of a root is read. The usual folder is only made when its first title arrives.
fn measured(id: i64, raw: &str) -> &str {
    if id == 1 && !Path::new(raw).exists() { "media" } else { raw }
}
fn resource(id: i64, raw: &str, version: &str, space: &Value) -> Result<Value> {
    let shown = raw;
    let raw = measured(id, raw);
    let accessible = files::scoped(raw)
        .is_ok_and(|p| p.starts_with("media") && p.is_dir() && std::fs::read_dir(p).is_ok());
    let mut row = json!({"id":id,"path":std::env::current_dir()?.join(shown).to_string_lossy(),"accessible":accessible});
    if accessible {
        if let Some(n) = space["freeSpace"].as_u64() {
            row["freeSpace"] = json!(n);
        }
        if version == "v5" {
            row["isEmpty"] = json!(raw != shown || std::fs::read_dir(raw)?.next().is_none());
            if let Some(n) = space["totalSpace"].as_u64() {
                row["totalSpace"] = json!(n);
            }
        }
    }
    Ok(row)
}
pub fn list(db: &Connection, kind: &str, version: &str) -> Result<Value> {
    listing(db, kind, version, false)
}
pub fn listing(db: &Connection, kind: &str, version: &str, full: bool) -> Result<Value> {
    let mut rows = vec![];
    for (id, path) in of(db, kind)? {
        let disk = integration::disk_at(measured(id, &path)).unwrap_or_default();
        let mut row = resource(id, &path, version, &disk[0])?;
        if full && row["accessible"] == true && Path::new(&path).is_dir() {
            match unmapped(db, &path) {
                Ok(folders) => row["unmappedFolders"] = folders,
                Err(_) => row["accessible"] = json!(false),
            }
            if kind == "series"
                && let Some(n) = disk[0]["totalSpace"].as_u64()
            {
                row["totalSpace"] = json!(n);
            }
        }
        rows.push(row);
    }
    Ok(Value::Array(rows))
}
pub fn write(
    db: &mut Connection,
    app: &str,
    version: &str,
    method: &Method,
    tail: &[&str],
    body: &Value,
) -> Result<(Value, u16)> {
    let kind = if app == "radarr" { "movie" } else { "series" };
    match (method, tail) {
        (Method::Post, []) => {
            let folder = child(body["path"].as_str().context("Provide a folder")?)?;
            let path = folder
                .to_str()
                .context("Invalid directory")?
                .replace('\\', "/");
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let mut row = resource(
                0,
                &path,
                version,
                &integration::disk_at(&path).unwrap_or_default()[0],
            )?;
            ensure!(row["accessible"] == true, "Unavailable root");
            tx.execute(
                "INSERT INTO managed_roots(kind,path) VALUES(?,?)",
                params![kind, path],
            )?;
            row["id"] = json!(tx.last_insert_rowid());
            tx.commit()?;
            Ok((
                row,
                if app == "sonarr" && version == "v3" {
                    200
                } else {
                    201
                },
            ))
        }
        (Method::Delete, [key]) => {
            let id = key.parse::<i64>()?;
            let own = own(db, kind)?;
            let others = own.iter().any(|(n, _)| *n != id);
            if id == 1 {
                ensure!(others, "Add another root folder first");
                ensure!(!held(db, kind)?, "Unknown root or still assigned to a title");
                drop_usual(db, kind)?;
                return Ok((Value::Null, if version == "v5" { 204 } else { 200 }));
            }
            ensure!(db.execute("DELETE FROM managed_roots WHERE id=?1 AND kind=?2 AND NOT EXISTS(SELECT 1 FROM root_assignment WHERE root=?1)",params![id,kind])?==1,"Unknown root or still assigned to a title");
            if others && own.iter().any(|(n, path)| *n == id && path == usual(kind)) {
                drop_usual(db, kind)?;
            }
            Ok((Value::Null, if version == "v5" { 204 } else { 200 }))
        }
        _ => bail!("Unsupported root action"),
    }
}

pub fn selected(db: &Connection, kind: &str, item: &Value) -> Result<Option<i64>> {
    let raw = item
        .get("rootFolderPath")
        .map(|s| s.as_str().context("Invalid root path"))
        .transpose()?
        .unwrap_or_default()
        .replace('\\', "/");
    let path = Path::new(&raw);
    let cwd = std::env::current_dir()?;
    let base = cwd.join("media");
    // Other programs may still know the whole media folder, which once stood for the usual one.
    if raw.is_empty() || path == base || path == Path::new("media") {
        return Ok(None);
    }
    let usual = usual(kind);
    if path == Path::new(usual) || path == cwd.join(usual) {
        return Ok(Some(own(db, kind)?.into_iter().find(|(_, path)| path == usual).map_or(1, |(id, _)| id)));
    }
    let folder = child(&raw)?;
    let name = folder
        .to_str()
        .context("Invalid directory")?
        .replace('\\', "/");
    let id = db
        .query_row(
            "SELECT id FROM managed_roots WHERE kind=? AND path=?",
            params![kind, name],
            |r| r.get(0),
        )
        .context("Register this folder first")?;
    Ok(Some(id))
}
pub fn assign(db: &Connection, kind: &str, id: i64, item: &Value) -> Result<()> {
    // Kept even without a choice, so that a folder that is registered later moves nothing.
    let root = match selected(db, kind, item)? {
        Some(root) => root,
        None => first(db, kind)?.0,
    };
    db.execute("INSERT INTO root_assignment(kind,tmdb,root) VALUES(?,?,?)", params![kind, id, root])?;
    Ok(())
}
/// The media folder chosen for a film or series. Titles that an older version added may have none.
pub fn destination(
    db: &Connection,
    base: &Path,
    film: Option<i64>,
    series: Option<&str>,
) -> Result<Option<PathBuf>> {
    if base != Path::new("media") {
        return Ok(None);
    }
    let path = db
        .prepare_cached("SELECT iif(a.root=1,iif(a.kind='movie','media/Movies','media/Series'),r.path) FROM root_assignment a JOIN managed_roots r ON r.id=a.root AND r.kind IN(a.kind,'shared') WHERE a.kind='movie' AND a.tmdb=(SELECT external_id FROM details WHERE media_id=?1 AND provider='tmdb' AND series IS NULL) OR a.kind='series' AND a.tmdb=(SELECT tmdb FROM shows WHERE series=?2)")?
        .query_row(params![film, series], |r| r.get::<_, String>(0))
        .optional()?;
    Ok(path.map(PathBuf::from))
}

fn unmapped(db: &Connection, raw: &str) -> Result<Value> {
    let root = files::scoped(raw)?;
    ensure!(root.starts_with("media"), "Invalid root");
    let mut registered = db.prepare_cached("SELECT 1 FROM managed_roots WHERE path=? LIMIT 1")?;
    let mut own = db.prepare_cached("SELECT 1 FROM films WHERE folder=?1 UNION ALL SELECT 1 FROM series_folders WHERE path=?1")?;
    let mut used=db.prepare_cached("SELECT 1 FROM media WHERE path IS NOT NULL AND path COLLATE NOCASE>=? AND path COLLATE NOCASE<? LIMIT 1")?;
    let mut rows = vec![];
    let cwd = std::env::current_dir()?;
    for child in std::fs::read_dir(&root)? {
        let entry = child?;
        let path = entry.path();
        let Some(text) = path.to_str() else { continue };
        if !entry.file_type()?.is_dir() || files::scoped(text).is_err() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with('$') {
            continue;
        }
        let forward = text.replace('\\', "/");
        if registered.exists([&forward])? || own.exists([&forward])? {
            continue;
        }
        let mut found = false;
        for (base, separator) in [(forward.clone(), '/'), (forward.replace('/', "\\"), '\\')] {
            if used.exists([
                format!("{base}{separator}"),
                format!("{base}{}", if separator == '/' { '0' } else { ']' }),
            ])? {
                found = true;
                break;
            }
        }
        if !found {
            rows.push(json!({"name":name,"relativePath":name,"path":cwd.join(&path)}));
        }
    }
    rows.sort_by_cached_key(|v| v["name"].as_str().unwrap().to_lowercase());
    Ok(Value::Array(rows))
}

pub fn disks(db: &Connection, kind: &str) -> Result<Value> {
    let mut all = vec![];
    for one in ["movie", "series"] {
        if kind.is_empty() || kind == one {
            all.extend(of(db, one)?);
        }
    }
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (id, raw) in all {
        if !seen.insert(raw.to_lowercase()) {
            continue;
        }
        let Ok(space) = integration::disk_at(measured(id, &raw)) else {
            continue;
        };
        let Some(mut item) = space.get(0).cloned() else {
            continue;
        };
        item["id"] = json!(id);
        item["path"] = json!(std::env::current_dir()?.join(&raw));
        item["label"] = json!(raw);
        rows.push(item);
    }
    Ok(json!(rows))
}
