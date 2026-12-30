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
fn resource(id: i64, raw: &str, version: &str, space: &Value) -> Result<Value> {
    let accessible = files::scoped(raw)
        .is_ok_and(|p| p.starts_with("media") && p.is_dir() && std::fs::read_dir(p).is_ok());
    let mut row = json!({"id":id,"path":std::env::current_dir()?.join(raw).to_string_lossy(),"accessible":accessible});
    if accessible {
        if let Some(n) = space["freeSpace"].as_u64() {
            row["freeSpace"] = json!(n);
        }
        if version == "v5" {
            row["isEmpty"] = json!(std::fs::read_dir(raw)?.next().is_none());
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
    let mut stmt = db.prepare_cached(
        "SELECT id,path FROM managed_roots WHERE kind IN ('shared',?) ORDER BY id",
    )?;
    let roots = stmt
        .query_map([kind], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut rows = vec![];
    for (id, path) in roots {
        let disk = integration::disk_at(&path).unwrap_or_default();
        let mut row = resource(id, &path, version, &disk[0])?;
        if full && row["accessible"] == true {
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
            ensure!(id > 1, "The built-in media root cannot be removed");
            ensure!(db.execute("DELETE FROM managed_roots WHERE id=?1 AND kind=?2 AND NOT EXISTS(SELECT 1 FROM root_assignment WHERE root=?1)",params![id,kind])?==1,"Unknown root or still assigned to a title");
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
    let own = Path::new(if kind == "movie" {
        "media/Movies"
    } else {
        "media/Series"
    });
    if raw.is_empty()
        || path == base
        || path == Path::new("media")
        || path == own
        || path == cwd.join(own)
    {
        return Ok(None);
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
    if let Some(root) = selected(db, kind, item)? {
        db.execute(
            "INSERT INTO root_assignment(kind,tmdb,root) VALUES(?,?,?)",
            params![kind, id, root],
        )?;
    }
    Ok(())
}
/// The media folder chosen for a film or series, unless it uses the usual one.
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
        .prepare_cached("SELECT r.path FROM root_assignment a JOIN managed_roots r ON r.id=a.root AND r.kind=a.kind WHERE a.kind='movie' AND a.tmdb=(SELECT external_id FROM details WHERE media_id=?1 AND provider='tmdb' AND series IS NULL) OR a.kind='series' AND a.tmdb=(SELECT tmdb FROM shows WHERE series=?2)")?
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
    let mut st = db.prepare_cached(
        "SELECT id,path FROM managed_roots WHERE kind='shared' OR kind=? OR ?='' ORDER BY id",
    )?;
    let mut rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for pair in st.query_map([kind, kind], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })? {
        let (id, raw) = pair?;
        if !seen.insert(raw.to_lowercase()) {
            continue;
        }
        let Ok(space) = integration::disk_at(&raw) else {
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
