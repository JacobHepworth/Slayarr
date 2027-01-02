//! Only the two application-managed trees are read or changed. Any folder can be listed when choosing a path.
//! Remote paths are strings, never filesystem roots.
use super::*;
use rusqlite::OptionalExtension;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};

/// What upstream takes for a video. Only Radarr has mk3d.
pub const VIDEOS: [&str; 46] = [
    "mp4", "mkv", "mov", "m4v", "avi", "webm", "ts", "3gp", "asf", "asx", "avc", "bin", "bivx", "dat", "divx", "dv", "fli", "flv", "ifo", "img",
    "iso", "m2ts", "m2v", "m3u", "mk3d", "mpeg", "mpg", "nrg", "nsv", "nuv", "ogm", "ogv", "pva", "qt", "rm", "rmvb", "strm", "svq3", "ty", "viv",
    "vob", "vp3", "wmv", "wpl", "wtv", "xvid",
];
pub fn video(p: &Path) -> bool {
    VIDEOS.contains(&ext(p).as_str())
}
/// The name of a video without its ending.
pub fn bare(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() && video(Path::new(name)) => stem,
        _ => name,
    }
}
fn ext(p: &Path) -> String {
    p.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
/// The names of every file in a folder, or the file itself. Nothing when it is gone.
pub fn names(path: &Path, out: &mut Vec<String>) -> Result<()> {
    let Ok(kind) = path.symlink_metadata() else {
        return Ok(());
    };
    if kind.is_dir() {
        for entry in fs::read_dir(path)? {
            names(&entry?.path(), out)?;
        }
    } else if let Some(name) = path.file_name() {
        ensure!(out.len() < 100_000, "Too many files in {}", path.display());
        out.push(name.to_string_lossy().into_owned());
    }
    Ok(())
}
/// Kinds of files that an indexer's Fail Downloads setting names.
pub const EXECUTABLE: i64 = 0;
pub const DANGEROUS: i64 = 1;
pub const REJECTED: i64 = 2;
/// The extensions of one of these kinds among some names, each as first written. `chosen` lists the person's own.
pub fn flagged<'a>(names: impl Iterator<Item = &'a str>, kind: i64, chosen: &str) -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for name in names {
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
        let Some(ext) = name.rfind('.').map(|at| &name[at + 1..]).filter(|e| !e.trim().is_empty()) else {
            continue;
        };
        let low = ext.to_ascii_lowercase();
        let hit = match kind {
            DANGEROUS => matches!(low.as_str(), "arj" | "lnk" | "lzh" | "ps1" | "scr" | "vbs" | "zipx"),
            EXECUTABLE => matches!(low.as_str(), "bat" | "cmd" | "exe" | "sh"),
            _ => chosen.split(',').any(|e| e.trim_matches([' ', '.']).eq_ignore_ascii_case(ext)),
        };
        if hit && !found.iter().any(|f| f[1..].eq_ignore_ascii_case(ext)) {
            found.push(format!(".{ext}"));
        }
    }
    found
}
/// A video or one of the files that go with it.
pub fn library_file(p: &Path) -> bool {
    video(p) || related(p).is_some()
}
pub fn subtitle(p: &Path) -> bool {
    extra_type(&ext(p)) == Some("subtitle")
}
/// What a file beside a video is. Any type counts, except files that are still being written.
pub(crate) fn related(p: &Path) -> Option<&'static str> {
    let ext = ext(p);
    extra_type(&ext).or_else(|| {
        (!ext.is_empty()
            && !video(p)
            && !matches!(ext.as_str(), "partial" | "part" | "removed" | "aria2" | "!qb" | "tmp"))
        .then_some("other")
    })
}
pub(crate) fn extra_type(extension: &str) -> Option<&'static str> {
    match extension {
        "srt" | "vtt" | "ass" | "ssa" | "sub" | "idx" | "smi" | "sup" | "aqt" | "jss" | "psb"
        | "rt" | "txt" | "utf" | "utf8" | "utf-8" => Some("subtitle"),
        "nfo" | "xml" | "jpg" | "jpeg" | "png" | "webp" => Some("metadata"),
        "chapters" => Some("other"),
        _ => None,
    }
}
pub(crate) fn component(part: &str) -> Result<()> {
    ensure!(
        !part.is_empty()
            && !part.ends_with([' ', '.'])
            && !part.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            && !part.chars().any(char::is_control),
        "Invalid path component"
    );
    let base = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    ensure!(
        !matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !(base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit()),
        "Reserved filename"
    );
    Ok(())
}
/// Names of downloaded files are kept from this folder on, and those anywhere else in full. It used to be
/// the only place for downloads, and older installations may still have it.
const OLD_DOWNLOADS: &str = "inbox";
pub fn downloads() -> &'static Path {
    Path::new(OLD_DOWNLOADS)
}
/// A file or folder that a download client or a person may name: in the library, or anywhere in the container that
/// neither the system nor Slayarr's own data is in.
pub fn located(raw: &str) -> Result<PathBuf> {
    let (path, cwd) = (Path::new(raw), std::env::current_dir()?);
    if !path.is_absolute() || path.starts_with(&cwd) {
        return scoped(raw);
    }
    let mut out = PathBuf::from("/");
    for part in path.components().skip(1) {
        let Component::Normal(name) = part else { bail!("Only child paths are allowed") };
        component(name.to_str().context("Unsupported filename")?)?;
        out.push(name);
        import::safe(&out)?;
    }
    let first = out.components().nth(1).context("Choose a folder below /")?;
    const CLOSED: [&str; 12] = ["bin", "boot", "dev", "etc", "lib", "lib64", "proc", "root", "run", "sbin", "sys", "usr"];
    ensure!(!CLOSED.iter().any(|name| first.as_os_str() == *name) && !cwd.starts_with(&out), "{} is a system folder", out.display());
    Ok(out)
}
pub fn scoped(raw: &str) -> Result<PathBuf> {
    let request = Path::new(raw);
    let cwd = std::env::current_dir()?;
    let relative = if request.is_absolute() {
        request
            .strip_prefix(&cwd)
            .context("Choose an application folder")?
    } else {
        request
    };
    let mut parts = relative.components();
    let first = parts.next().context("Missing folder")?;
    ensure!(
        first == Component::Normal("media".as_ref())
            || first == Component::Normal(OLD_DOWNLOADS.as_ref()),
        "Choose a folder inside media"
    );
    let mut p = PathBuf::from(first.as_os_str());
    import::safe(&p)?;
    for part in parts {
        let Component::Normal(v) = part else {
            bail!("Only child paths are allowed")
        };
        component(v.to_str().context("Unsupported filename")?)?;
        p.push(v);
        import::safe(&p)?;
    }
    Ok(p)
}
fn display(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}
/// Folders that belong to an operating system or a NAS, not to the person.
const SYSTEM: [&str; 20] = [
    "boot", "bootmgr", "cache", "msocache", "recovery", "$recycle.bin", "recycler",
    "system volume information", "temporary internet files", "windows", ".fseventd", ".spotlight",
    ".trashes", ".vol", "cachedmessages", "caches", "trash", ".@__thumb", "@eadir", "#recycle",
];
/// Whether a folder is hidden or belongs to a system.
pub fn system(folder: &Path) -> bool {
    let name = folder.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name.starts_with('.') || SYSTEM.contains(&name.as_str())
}
/// Whether a scan of the library passes a folder by: hidden ones, recycle bins and those of a NAS or media server.
pub fn passed_by(folder: &Path) -> bool {
    let name = folder.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name.starts_with('.')
        || matches!(
            name.as_str(),
            "@eadir" | "plex versions" | "#recycle" | "$recycle.bin" | "recycler" | "system volume information" | "lost+found"
        )
}
pub fn media_files(base: &Path, folder: &Path, out: &mut Vec<Value>) {
    let Ok(found) = fs::read_dir(folder) else {
        return;
    };
    let mut found: Vec<_> = found.flatten().collect();
    found.sort_by_key(|e| e.file_name());
    for entry in found {
        let p = entry.path();
        // A linked folder could lead back here.
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            media_files(base, &p, out)
        } else if video(&p) && p.is_file() {
            out.push(json!({"path":display(&p),"relativePath":display(p.strip_prefix(base).unwrap_or(&p)),"name":entry.file_name().to_string_lossy()}))
        }
    }
}
/// Any folder the container can see may be looked at when choosing a path. Nothing is opened or
/// changed here, and the paths that Slayarr accepts are still limited to its own two folders.
pub fn browse(db: &Connection, route: &str, f: &Fields) -> Result<Value> {
    let input = f.get("path").map_or("", |s| s.trim());
    let flag = |name: &str| f.get(name).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let mut base = std::env::current_dir()?;
    if route == "filesystem/type" {
        return Ok(json!({"type":if base.join(input).is_file(){"file"}else{"folder"}}));
    }
    if route == "filesystem/mediafiles" {
        let mut files = vec![];
        if !input.is_empty() {
            base.push(input);
            media_files(&base, &base, &mut files);
        }
        return Ok(Value::Array(files));
    }
    let input = if input.is_empty() { "/" } else { input };
    let folder = if flag("allowFoldersWithoutTrailingSlashes") && base.join(input).is_dir() {
        input
    } else {
        match input.rfind('/') {
            Some(end) => &input[..=end],
            None => return Ok(json!({"parent":null,"directories":[],"files":[]})),
        }
    };
    for part in Path::new(folder).components() {
        match part {
            Component::ParentDir => {
                base.pop();
            }
            Component::CurDir => (),
            part => base.push(part),
        }
    }
    let slashed = |p: &Path| format!("{}/", display(p).trim_end_matches('/'));
    let (mut dirs, mut files) = (vec![], vec![]);
    let mut stamp = db.prepare_cached("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?,'unixepoch')")?;
    let mut found: Vec<_> = fs::read_dir(&base).into_iter().flatten().flatten().collect();
    found.sort_by_cached_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for entry in found {
        let p = entry.path();
        let Ok(m) = p.metadata() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let date: Option<String> = match m.modified() {
            Ok(time) => stamp.query_row(
                [time.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()],
                |r| r.get(0),
            )?,
            Err(_) => None,
        };
        if m.is_dir() {
            if !SYSTEM.contains(&name.to_lowercase().as_str()) {
                dirs.push(json!({"type":"folder","name":name,"path":slashed(&p),"extension":null,"size":0,"lastModified":date}));
            }
        } else if m.is_file() && flag("includeFiles") {
            let extension = p.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
            files.push(json!({"type":"file","name":name,"path":display(&p),"extension":extension,"size":m.len(),"lastModified":date}));
        }
    }
    Ok(json!({"parent":base.parent().map(slashed),"directories":dirs,"files":files}))
}
pub fn register_extra(db: &Connection, index: &resolve::Index, owners: &library::Owners, p: &Path) -> Result<()> {
    let suffix = ext(p);
    let Some(kind) = related(p) else {
        return Ok(());
    };
    // The database can't hold a name that is not Unicode.
    if p.to_str().is_none() {
        return Ok(());
    }
    let mut name = p
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Unsupported filename")?;
    let mut tags = Vec::new();
    let mut owner = owners.beside(&p.with_file_name(name));
    while owner.is_none()
        && let Some((stem, tag)) = name.rsplit_once('.')
    {
        let tag = tag.to_ascii_lowercase();
        if matches!(
            tag.as_str(),
            "forced" | "foreign" | "sdh" | "psdh" | "cc" | "default" | "poster" | "fanart" | "thumb" | "trailer"
        ) {
            name = stem;
        } else if (2..=3).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_alphabetic()) {
            tags.push(tag);
            name = stem;
        } else if tag.len() < 4
            && tag.bytes().all(|b| b.is_ascii_digit())
            && VIDEOS.iter().any(|e| p.with_file_name(format!("{stem}.{e}")).is_file())
        {
            // The number of a copy, when a video has several subtitles in one language.
            name = stem;
        } else {
            break;
        }
        owner = owners.beside(&p.with_file_name(name));
    }
    let key = match owner {
        Some(key) => key,
        None => match index.file(db, &p.with_file_name(name).to_string_lossy(), false)? {
            Some((kind_of, titles)) => library::key(&titles[0], kind_of),
            None => return Ok(()),
        },
    };
    db.prepare_cached("INSERT OR IGNORE INTO seen_extra VALUES(?,?,?,?,?,?)")?
        .execute(params![
            key,
            p.to_string_lossy(),
            p.parent().unwrap().to_string_lossy(),
            suffix,
            kind,
            json!(tags).to_string()
        ])?;
    Ok(())
}
pub fn reconcile_extras(db: &Connection) -> Result<()> {
    let last: i64 = db.query_row("SELECT coalesce(max(id),0) FROM extras", [], |r| r.get(0))?;
    db.execute_batch(include_str!("extras.sql"))?;
    let new = db
        .prepare_cached("SELECT kind,count(*) FROM extras WHERE id>? GROUP BY kind ORDER BY kind")?
        .query_map([last], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (kind, n) in new {
        logs::add(db, &format!("Found {n} new {kind} file{} in the library", if n == 1 { "" } else { "s" }))?;
    }
    Ok(())
}
pub fn extras(db: &Connection, mid: i64) -> Result<Value> {
    let mut st = db.prepare_cached(
        "SELECT id,path,extension,kind,tags FROM extras WHERE media_id=? ORDER BY path",
    )?;
    let mut data = vec![];
    let mut rows = st.query([mid])?;
    while let Some(r) = rows.next()? {
        let p = PathBuf::from(r.get::<_, String>(1)?);
        let tags: Value = serde_json::from_str(&r.get::<_, String>(4)?)?;
        data.push(json!({"id":r.get::<_,i64>(0)?,"movieId":mid,"movieFileId":mid,
        "relativePath":display(p.strip_prefix("media").unwrap_or(&p)),"title":p.file_name().unwrap().to_string_lossy(),
        "extension":format!(".{}",r.get::<_,String>(2)?),"type":r.get::<_,String>(3)?,"languageTags":tags}));
    }
    Ok(Value::Array(data))
}
fn remote_path(s: &str) -> Result<String> {
    let p = s.trim().replace('\\', "/");
    ensure!(
        p.starts_with('/')
            || p.as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphabetic())
                && p.get(1..3) == Some(":/"),
        "Provide an absolute remote path"
    );
    ensure!(
        !p.chars().any(char::is_control) && !p.split('/').any(|v| matches!(v, ".." | ".")),
        "Invalid remote path"
    );
    ensure!(!p.trim_matches('/').is_empty(), "Choose a remote subfolder");
    let clean = p.trim_end_matches('/');
    ensure!(!clean.ends_with(':'), "Choose a remote subfolder");
    Ok(clean.to_owned())
}
pub fn mappings(db: &Connection) -> Result<Value> {
    catalog::json_rows(
        db,
        "SELECT json_object('id',id,'host',host,'remotePath',remote,'localPath',local) FROM path_mappings ORDER BY host,length(remote) DESC",
    )
}
pub fn save_mapping(
    db: &Connection,
    id: Option<i64>,
    host: &str,
    remote: &str,
    local: &str,
) -> Result<Value> {
    let host = host.trim().to_ascii_lowercase();
    ensure!(
        !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-:[]".contains(&b)),
        "Enter a client host name"
    );
    let remote = remote_path(remote)?;
    if remote.as_bytes().get(1) == Some(&b':') {
        ensure!(
            !db.prepare_cached(
                "SELECT 1 FROM path_mappings WHERE host=? AND remote=? COLLATE NOCASE AND id<>?"
            )?
            .exists(params![host, remote, id.unwrap_or(0)])?,
            "Duplicate drive mapping"
        );
    }
    let folder = located(local).map_err(|_| anyhow::anyhow!("{local} does not exist here, or can't be used for downloads"))?;
    ensure!(folder.is_dir(), "{} does not exist", folder.display());
    ensure!(!roots::Shelves::load(db)?.near(&folder), "{} is a library folder. Choose the folder of finished downloads", folder.display());
    let local = display(&folder);
    let id = if let Some(id) = id {
        ensure!(
            db.execute(
                "UPDATE path_mappings SET host=?,remote=?,local=? WHERE id=?",
                params![host, remote, local, id]
            )? == 1,
            "Missing mapping"
        );
        id
    } else {
        db.execute(
            "INSERT INTO path_mappings(host,remote,local) VALUES(?,?,?)",
            params![host, remote, local],
        )?;
        db.last_insert_rowid()
    };
    Ok(json!({"id":id,"host":host,"remotePath":remote,"localPath":local}))
}
pub fn mapped(db: &Connection, host: &str, path: &str) -> Result<String> {
    let remote = remote_path(path)?;
    let result:Option<(String,String)>=db.query_row("SELECT remote,local FROM path_mappings WHERE host=?1 COLLATE NOCASE AND (remote=?2 OR remote||'/'=substr(?2,1,length(remote)+1) OR (substr(?2,2,2)=':/' AND (remote=?2 COLLATE NOCASE OR remote||'/'=substr(?2,1,length(remote)+1) COLLATE NOCASE))) ORDER BY length(remote) DESC,remote=?2 DESC,id LIMIT 1",params![host.trim(),remote],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let Some((prefix, local)) = result else {
        // A client that sees the files under the same path as Slayarr needs no mapping.
        let own = path.trim();
        ensure!(own.starts_with('/'), "No mapping matches this host and path");
        return match located(own) {
            Ok(own) => arrived(db, &own),
            Err(_) => bail!("No mapping matches this host and path"),
        };
    };
    let normalized = path.trim().replace('\\', "/");
    let mut dest = located(&local)?;
    for part in normalized[prefix.len()..]
        .split('/')
        .filter(|v| !v.is_empty())
    {
        component(part)?;
        dest.push(part);
        import::safe(&dest)?;
    }
    arrived(db, &dest)
}
/// The name of a finished download here. What is in a library folder belongs to the library.
fn arrived(db: &Connection, path: &Path) -> Result<String> {
    if let Ok(name) = path.strip_prefix(OLD_DOWNLOADS) {
        return Ok(name.to_string_lossy().into_owned());
    }
    ensure!(!roots::Shelves::load(db)?.near(path), "{} is a library folder", path.display());
    Ok(std::env::current_dir()?.join(path).to_string_lossy().into_owned())
}
