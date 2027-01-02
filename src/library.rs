use crate::{episode, files, films, grade::Grade, resolve::Index};
use anyhow::{Result, ensure};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Instant,
};
static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b((?:19|20)\d\d|(?:360|480|540|576|720|1080|2160)p|web-?(?:dl|rip)|bluray|hdtv|sdtv|remux|x26[45])\b").unwrap()
});
/// Slayarr's own file names end with the quality, which must not become part of the title.
static LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i) (?:DVD(?:-R|SCR)?|CAM|TELESYNC|TELECINE|WORKPRINT|REGIONAL|BR-DISK|RAW-HD)(?: Proper)?(?: REAL)?$").unwrap()
});
/// The media type, library title and quality in a name, without looking at the library.
pub fn parse(s: &str) -> (String, String, i64) {
    match episode::read(s).filter(|info| info.sure) {
        Some(info) => {
            let name = match (info.listed.first(), &info.date) {
                (Some(n), _) => info.names(&[*n]).remove(0),
                (None, Some(date)) => format!("{} {date}", info.library_title()),
                (None, None) => format!("{} S{:02}", info.library_title(), info.seasons[0]),
            };
            ("episode".into(), name, crate::grade::read(s, true).quality)
        }
        None => ("movie".into(), film(s), crate::grade::read(s, false).quality),
    }
}
/// A film's title, with its year when the name has one.
pub fn film(s: &str) -> String {
    match films::read(s, true) {
        Some(film) => films::joined(&film.titles()[0], film.year),
        None => film_as_written(s),
    }
}
/// Every title a film's name can stand for. A name that the library itself wrote comes first.
pub fn film_names(s: &str) -> Vec<String> {
    let mut all = vec![film_as_written(s)];
    if let Some(film) = films::read(s, true) {
        for title in film.titles() {
            let name = films::joined(&title, film.year);
            if !all.contains(&name) {
                all.push(name);
            }
        }
    }
    all
}
fn film_as_written(s: &str) -> String {
    let clean = s.replace(['.', '_', '(', ')', '[', ']'], " ");
    let mut name = clean.trim().to_string();
    for m in SPLIT.find_iter(&clean) {
        if m.start() == 0 {
            continue;
        }
        let base = clean[..m.start()].trim_end_matches([' ', '-']);
        let token = m.as_str();
        if token.len() == 4 && token.parse::<u32>().is_ok() {
            name = format!("{base} {token}");
            continue;
        }
        if name == clean.trim() {
            name = base.to_string()
        }
        break;
    }
    if name == clean.trim() {
        name = LABEL.replace(&name, "").into_owned();
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Several episodes may share a file. A name that gives no episode numbers of its own is an error.
pub fn episode_titles(input: &str) -> Result<Vec<String>> {
    let Some(info) = episode::read(input).filter(|info| info.sure) else {
        ensure!(!episode::impossible(input), "Invalid episode range");
        return Ok(vec![film(input)]);
    };
    ensure!(!info.listed.is_empty(), "Name the season and episode");
    ensure!(!info.title.is_empty(), "Missing series name");
    ensure!(info.listed.len() <= 100, "Too many episodes");
    Ok(info.names(&info.listed))
}
pub fn key(s: &str, k: &str) -> String {
    format!(
        "{}|{}",
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        k
    )
}
// Release filenames often replace punctuation that TMDB retains. Do not guess when
// more than one local title could match the same normalized filename.
pub(crate) fn plain(s: &str) -> String {
    s.replace(
        [
            ':', '.', '_', '(', ')', '[', ']', '/', '\\', '?', '*', '"', '|', '<', '>', ',', '!',
        ],
        " ",
    )
    .replace(['\'', '’'], "")
}
pub fn index_alias(db: &Connection, id: i64, title: &str, kind: &str) -> Result<()> {
    let alias = key(&plain(title), kind);
    if alias != key(title, kind) {
        db.prepare_cached("INSERT OR REPLACE INTO alternate_keys VALUES(?,?)")?
            .execute(params![id, alias])?;
    }
    Ok(())
}
/// The key of a film whose title and year another film already uses.
pub fn twin_key(title: &str, tmdb: i64) -> String {
    key(&format!("{title} {{tmdb-{tmdb}}}"), "movie")
}
/// The film that a title names with its TMDB ID, as in "Name 2010 {tmdb-1}", and its key.
pub fn tagged(db: &Connection, title: &str) -> Result<Option<(i64, String)>> {
    let Some((name, id)) = title
        .trim()
        .strip_suffix('}')
        .and_then(|s| s.rsplit_once("{tmdb-"))
        .and_then(|(name, id)| Some((name, id.parse::<i64>().ok()?)))
    else {
        return Ok(None);
    };
    Ok(db
        .prepare_cached("SELECT m.id,m.key FROM details d JOIN media m ON m.id=d.media_id WHERE d.provider='tmdb' AND d.series IS NULL AND d.external_id=?1 AND m.key IN(?2,?3)")?
        .query_row(params![id, key(name, "movie"), twin_key(name, id)], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?)
}
/// How an import names a film: with its ID when others share the title.
pub fn label(db: &Connection, mid: i64) -> Result<String> {
    let (title, id): (String, Option<i64>) = db
        .prepare_cached("SELECT m.title,d.external_id FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' WHERE m.id=?")?
        .query_row([mid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(match id {
        Some(id) if same_film(db, &title)?.len() > 1 => format!("{title} {{tmdb-{id}}}"),
        _ => title,
    })
}
/// Every film that goes by this title and year. More than one means that the name alone cannot tell.
pub fn same_film(db: &Connection, title: &str) -> Result<Vec<i64>> {
    if let Some((mid, _)) = tagged(db, title)? {
        return Ok(vec![mid]);
    }
    let direct = key(title, "movie");
    let stem = direct.trim_end_matches("|movie");
    let find = |sql: &str, by: &[&str]| -> Result<Vec<i64>> {
        Ok(db
            .prepare_cached(sql)?
            .query_map(rusqlite::params_from_iter(by), |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    };
    // '.' is the character after '-', so this range covers every ID.
    let found = find(
        "SELECT id FROM media WHERE key=?1 OR key>=?2 AND key<?3 ORDER BY id",
        &[&direct, &format!("{stem} {{tmdb-"), &format!("{stem} {{tmdb.")],
    )?;
    if !found.is_empty() {
        return Ok(found);
    }
    find(
        "SELECT DISTINCT media_id FROM file_aliases WHERE alias=? ORDER BY media_id",
        &[&key(&plain(title), "movie")],
    )
}
/// The title whose key is this film's, for a scan to find it by.
pub fn identity(db: &Connection, mid: i64) -> Result<String> {
    let (title, own): (String, String) = db
        .prepare_cached("SELECT title,key FROM media WHERE id=?")?
        .query_row([mid], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(match own.strip_suffix("|movie") {
        Some(stem) if own != key(&title, "movie") => stem.to_owned(),
        _ => title,
    })
}
pub fn resolved_key(db: &Connection, title: &str, kind: &str) -> Result<String> {
    if kind == "movie"
        && let Some((_, own)) = tagged(db, title)?
    {
        return Ok(own);
    }
    let direct = key(title, kind);
    let alias = key(&plain(title), kind);
    let resolved=db.prepare_cached("SELECT CASE WHEN count(DISTINCT a.media_id)=1 THEN min(m.key) END FROM file_aliases a JOIN media m ON m.id=a.media_id WHERE a.alias=?1 AND NOT EXISTS(SELECT 1 FROM media WHERE key=?2)")?.query_row(params![alias,direct],|r|r.get::<_,Option<String>>(0))?;
    Ok(resolved.unwrap_or(direct))
}
/// What the person or an import recorded about a file, by path.
type Known = HashMap<String, (Option<i64>, Value)>;
/// What each file of the library is: its kind and the keys and names of its titles, by path.
pub struct Owners(HashMap<String, (&'static str, Vec<(String, String)>)>, HashSet<PathBuf>);
impl Owners {
    fn load(db: &Connection) -> Result<Self> {
        let mut all = HashMap::<String, (&'static str, Vec<(String, String)>)>::new();
        let mut st = db.prepare_cached("SELECT path,kind,key,title FROM media WHERE path IS NOT NULL ORDER BY id")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let kind = if r.get_ref(1)?.as_str()? == "movie" { "movie" } else { "episode" };
            all.entry(r.get(0)?).or_insert((kind, vec![])).1.push((r.get(2)?, r.get(3)?));
        }
        let folders = all.keys().filter_map(|path| Some(Path::new(path).parent()?.to_owned())).collect();
        Ok(Self(all, folders))
    }
    /// Whether the library has a file somewhere in this folder.
    fn inside(&self, folder: &Path) -> bool {
        self.1.iter().any(|own| own.starts_with(folder))
    }
    /// The title of the video that has this path apart from its extension.
    pub fn beside(&self, stem: &Path) -> Option<String> {
        let stem = stem.to_str()?;
        files::VIDEOS.iter().find_map(|e| Some(self.0.get(&format!("{stem}.{e}"))?.1[0].0.clone()))
    }
}
/// When a title has several files, the best quality in its own profile wins, then the latest import.
fn standing(db: &Connection, key: &str, kind: &str, path: &str, grade: Grade) -> Result<i64> {
    let mut place = db.prepare_cached("SELECT position FROM profile_quality WHERE quality=?1 AND profile=coalesce((SELECT target FROM media WHERE key=?2),?3)")?;
    let position = |key: &str, place: &mut rusqlite::CachedStatement| -> Result<i64> {
        Ok(place
            .query_row(
                params![grade.quality, key, crate::quality::DEFAULT],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(-1))
    };
    let title = key.rsplit_once('|').map_or(key, |(title, _)| title);
    let position = position(&resolved_key(db, title, kind)?, &mut place)?;
    let (real, version) = if crate::quality::propers(db)? == crate::quality::Propers::Ignore {
        (0, 0)
    } else {
        (grade.real.min(9), grade.version.min(9))
    };
    let imported: i64 = db
        .prepare_cached("SELECT coalesce(max(rowid),0) FROM imported WHERE destination=?")?
        .query_row([path], |r| r.get(0))?;
    let last = db.prepare_cached("SELECT 1 FROM passed_over WHERE path=?")?.exists([path])?;
    let least = if last { -1_000_000_000_000_000 } else { 0 };
    Ok(least + ((position + 1) * 100 + real * 10 + version) * 1_000_000_000 + imported)
}
/// What a walk through the library knows, and what it leaves out.
struct Walk<'a> {
    db: &'a Connection,
    index: Index,
    known: Known,
    owners: Owners,
    /// Where new titles may be. Nothing says so for a folder that is not the library's own.
    shelves: Option<crate::roots::Shelves>,
    /// Folders that can't be read, so that their titles are not taken for deleted.
    lost: Vec<PathBuf>,
    /// Folders that are never looked into, though the library has files there from before.
    passed: Vec<PathBuf>,
}
impl Walk<'_> {
    /// Whether a file that the library doesn't have may become part of it.
    fn welcome(&self, path: &Path) -> Result<bool> {
        let (Some(shelves), Some(name)) = (&self.shelves, path.to_str()) else { return Ok(true) };
        Ok(shelves.hold(path) || self.index.home(self.db, name)?.is_some())
    }
    /// Whether a new file may fill these titles. As upstream, a scan finds the files of titles that the library
    /// has and adds none itself. Only an import that somebody asked for brings its title along.
    fn expected(&self, path: &str, kind: &str, titles: &[String]) -> Result<bool> {
        if self.shelves.is_none() || self.db.prepare_cached("SELECT 1 FROM imported WHERE destination=?")?.exists([path])? {
            return Ok(true);
        }
        for title in titles {
            if !self.index.has(self.db, kind, title)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
fn walk(root: &Path, all: &mut Walk) -> Result<()> {
    let entries = match fs::read_dir(root).and_then(|all| all.collect::<std::io::Result<Vec<_>>>()) {
        Ok(entries) => entries,
        Err(_) => {
            // Folders that are not for titles are nobody's business.
            if all.owners.inside(root) || all.welcome(&root.join("a.mkv"))? {
                all.lost.push(root.to_owned());
            }
            return Ok(());
        }
    };
    for e in entries {
        let p = e.path();
        if e.file_type()?.is_symlink() {
            continue;
        }
        if e.file_type()?.is_dir() {
            if !files::passed_by(&p) {
                walk(&p, all)?;
            } else if all.owners.inside(&p) {
                all.passed.push(p);
            }
            continue;
        }
        if !files::video(&p) {
            if all.owners.1.contains(root) || all.welcome(&p)? {
                files::register_extra(all.db, &all.index, &all.owners, &p)?;
            }
            continue;
        }
        // The database can't hold a name that is not Unicode.
        let Some(path) = p.to_str() else { continue };
        let (k, titles) = match all.owners.0.get(path) {
            Some((k, titles)) => (*k, titles.clone()),
            None if !all.welcome(&p)? => continue,
            None => match all.index.file(all.db, path, false)? {
                Some((k, titles)) if all.expected(path, k, &titles)? => (k, titles.into_iter().map(|t| (key(&t, k), t)).collect()),
                _ => continue,
            },
        };
        let mut grade = crate::grade::read(
            &p.file_name().unwrap().to_string_lossy(),
            k == "episode",
        );
        let recorded = all.known.get(path);
        if let Some((quality, body)) = recorded {
            grade = grade.recorded(*quality, body);
        }
        if recorded.is_none_or(|(quality, _)| quality.is_none())
            && let Some(info) = crate::probe::known(all.db, path)?
        {
            grade = crate::probe::regrade(&info, grade, k == "episode");
        }
        for (key, t) in titles {
            let rank = standing(all.db, &key, k, path, grade)?;
            all.db.prepare_cached("INSERT INTO seen VALUES(?,?,?,?,?,?) ON CONFLICT(key) DO UPDATE SET quality=excluded.quality,path=excluded.path,rank=excluded.rank WHERE excluded.rank>rank OR (excluded.rank=rank AND excluded.path<path)")?.execute(params![key,k,t,grade.quality,path,rank])?;
        }
    }
    Ok(())
}
pub static FILE_CHANGES: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Library folders that look disconnected: empty or absent on disk while titles still have files there.
/// An unmounted drive looks exactly like this, so those titles must not be treated as deleted.
pub fn offline(db: &Connection, root: &Path) -> Result<Vec<PathBuf>> {
    let mut folders = vec![root.to_path_buf(), root.join("Movies"), root.join("Series")];
    if root == Path::new("media") {
        let mut registered = db.prepare_cached("SELECT path FROM managed_roots")?;
        for path in registered.query_map([], |r| r.get::<_, String>(0))? {
            let path = PathBuf::from(path?);
            if !folders.contains(&path) {
                folders.push(path);
            }
        }
    }
    let mut used =
        db.prepare_cached("SELECT 1 FROM media WHERE path IS NOT NULL AND path>=? AND path<?")?;
    let mut found = vec![];
    for folder in folders {
        if found.iter().any(|lost| folder.starts_with(lost)) {
            continue;
        }
        // '0' is the character after '/', so this range covers everything inside the folder.
        let name = folder.to_string_lossy();
        let empty = fs::read_dir(&folder).map_or(true, |mut entries| entries.next().is_none());
        if empty && used.exists([format!("{name}/"), format!("{name}0")])? {
            found.push(folder);
        }
    }
    Ok(found)
}
/// Carry files in disconnected folders through a scan unchanged.
fn retain(db: &Connection, folders: &[PathBuf]) -> Result<()> {
    for folder in folders {
        let name = folder.to_string_lossy();
        let range = [format!("{name}/"), format!("{name}0")];
        db.execute("INSERT INTO seen SELECT key,kind,title,quality,path,0 FROM media WHERE path>=? AND path<? ON CONFLICT(key) DO NOTHING",params![range[0],range[1]])?;
        let mut extras=db.prepare("SELECT m.key,x.path,x.extension,x.kind,x.tags FROM extras x JOIN media m ON m.id=x.media_id WHERE x.path>=? AND x.path<?")?;
        let mut rows = extras.query(params![range[0], range[1]])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(1)?;
            let parent = Path::new(&path).parent().unwrap_or(folder);
            db.execute(
                "INSERT OR IGNORE INTO seen_extra VALUES(?,?,?,?,?,?)",
                params![
                    row.get::<_, String>(0)?,
                    path,
                    parent.to_string_lossy(),
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?
                ],
            )?;
        }
    }
    Ok(())
}
pub fn warning(folders: &[PathBuf]) -> String {
    let names = folders
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Unexpectedly empty: {names}. Its titles were left unchanged and automation is paused. Reconnect the drive. If you emptied it on purpose, remove those titles from the library."
    )
}
pub fn scan(db: &mut Connection) -> Result<usize> {
    let changes = scan_dir(db, Path::new("media"))?;
    crate::attributes::settle(db)?;
    crate::probe::refresh(db)?;
    Ok(changes)
}
pub fn scan_dir(db: &mut Connection, root: &Path) -> Result<usize> {
    // Walking the folders can take long, so others may write meanwhile. What was read is outdated then,
    // and the scan starts again. The last try keeps the others out.
    for _ in 0..2 {
        match scan_once(db, root, rusqlite::TransactionBehavior::Deferred) {
            Err(e) if e.downcast_ref::<rusqlite::Error>().and_then(|e| e.sqlite_error_code()) == Some(rusqlite::ErrorCode::DatabaseBusy) => (),
            done => return done,
        }
    }
    scan_once(db, root, rusqlite::TransactionBehavior::Immediate)
}
fn scan_once(db: &mut Connection, root: &Path, behavior: rusqlite::TransactionBehavior) -> Result<usize> {
    let _guard = FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    crate::import::safe(root)?;
    ensure!(
        root.canonicalize()?
            .starts_with(std::env::current_dir()?.canonicalize()?),
        "Invalid media folder"
    );
    db.execute_batch("DROP TABLE IF EXISTS temp.seen_extra;
    CREATE TEMP TABLE seen_extra(key TEXT,path TEXT PRIMARY KEY,folder,extension,kind,tags) WITHOUT ROWID;
    DROP TABLE IF EXISTS temp.seen; CREATE TEMP TABLE seen(key TEXT PRIMARY KEY,kind,title,quality,path,rank) WITHOUT ROWID")?;
    let tx = db.transaction_with_behavior(behavior)?;
    let mut known = Known::new();
    {
        let mut st = tx.prepare_cached("SELECT path,quality,body FROM file_attributes")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let body = serde_json::from_str(&r.get::<_, String>(2)?)?;
            known.insert(r.get(0)?, (r.get(1)?, body));
        }
    }
    fs::read_dir(root)?;
    let mut all = Walk {
        db: &tx,
        index: Index::load(&tx)?,
        known,
        owners: Owners::load(&tx)?,
        shelves: if root == Path::new("media") { Some(crate::roots::Shelves::load(&tx)?) } else { None },
        lost: vec![],
        passed: vec![],
    };
    walk(root, &mut all)?;
    let Walk { lost, passed: unvisited, .. } = all;
    tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS remap(old TEXT PRIMARY KEY, new TEXT) WITHOUT ROWID;
DELETE FROM remap;
INSERT INTO remap SELECT a.alias,min(m.key) FROM file_aliases a JOIN media m ON m.id=a.media_id WHERE EXISTS(SELECT 1 FROM seen WHERE key=a.alias) AND NOT EXISTS(SELECT 1 FROM media WHERE key=a.alias) GROUP BY a.alias HAVING count(DISTINCT a.media_id)=1;
INSERT INTO seen SELECT r.new,m.kind,m.title,s.quality,s.path,s.rank FROM remap r JOIN seen s ON s.key=r.old JOIN media m ON m.key=r.new WHERE true ON CONFLICT(key) DO UPDATE SET quality=excluded.quality,path=excluded.path,rank=excluded.rank WHERE excluded.rank>rank;
DELETE FROM seen WHERE key IN(SELECT old FROM remap);
DELETE FROM seen WHERE key IN (SELECT key FROM ignored_files)
 OR (path IN (SELECT path FROM ignored_files) AND NOT EXISTS (SELECT 1 FROM media m WHERE m.key=seen.key));")?;
    let mut disconnected = offline(&tx, root)?;
    let offline = disconnected.len();
    for folder in lost {
        let note = format!("Unable to read {}. What the library knows about it was kept. Check its permissions.", folder.display());
        if !tx.prepare_cached("SELECT 1 FROM events WHERE note=? AND stamp>datetime('now','-1 day')")?.exists([&note])? {
            tx.execute("INSERT INTO events(note) VALUES(?)", [note])?;
        }
        disconnected.push(folder);
    }
    retain(&tx, &disconnected)?;
    // What the library has in a folder that is no longer looked into stays until the file is gone.
    retain(&tx, &unvisited)?;
    for folder in unvisited {
        let name = folder.to_string_lossy();
        let own = tx.prepare("SELECT DISTINCT path FROM seen WHERE path>=? AND path<?")?.query_map([format!("{name}/"), format!("{name}0")], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for path in own {
            if matches!(Path::new(&path).try_exists(), Ok(false)) {
                tx.execute("DELETE FROM seen WHERE path=?", [path])?;
            }
        }
    }
    let passed = tx.prepare("SELECT path FROM passed_over")?.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for path in passed {
        if !Path::new(&path).exists() && !disconnected.iter().any(|folder| Path::new(&path).starts_with(folder)) {
            tx.execute("DELETE FROM passed_over WHERE path=?", [path])?;
        }
    }
    let left = tx
        .prepare("SELECT DISTINCT path FROM media m WHERE path IS NOT NULL AND NOT EXISTS(SELECT 1 FROM seen WHERE seen.key=m.key AND seen.path=m.path)")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for path in left {
        if Path::new(&path).exists() {
            continue;
        }
        if let Some(gone) = crate::notices::before_removal(&tx, &path) {
            crate::notices::removed(&tx, &gone, "missingFromDisk");
        }
        if let Some(facts) = crate::history::facts(&tx, &path)? {
            facts.deleted(&tx, "MissingFromDisk")?;
        }
    }
    tx.execute("UPDATE media SET monitored=0 WHERE path IS NOT NULL AND EXISTS(SELECT 1 FROM options WHERE name='unmonitor_'||media.kind AND value='1') AND NOT EXISTS(SELECT 1 FROM seen WHERE seen.key=media.key)",[])?;
    let mut n=tx.execute("UPDATE media SET path=NULL,quality=-1 WHERE path IS NOT NULL AND NOT EXISTS(SELECT 1 FROM seen WHERE seen.key=media.key)",[])?;
    n+=tx.execute("INSERT INTO media(key,kind,title,quality,path) SELECT key,kind,title,quality,path FROM seen WHERE true ON CONFLICT(key) DO UPDATE SET quality=excluded.quality,path=excluded.path WHERE media.quality<>excluded.quality OR media.path IS NOT excluded.path",[])?;
    tx.execute("DELETE FROM file_attributes WHERE NOT EXISTS(SELECT 1 FROM media WHERE media.path=file_attributes.path)",[])?;
    crate::catalog::index_episodes(&tx)?;
    files::reconcile_extras(&tx)?;
    crate::quality::settle_jobs(&tx)?;
    tx.execute(
        "INSERT INTO events(note) VALUES(?)",
        [if offline == 0 {
            format!("Scan completed with {n} changes")
        } else {
            warning(&disconnected[..offline])
        }],
    )?;
    // Whatever else names depend on is looked at again now and then.
    tx.execute("INSERT OR IGNORE INTO naming_due VALUES(0)", [])?;
    tx.commit()?;
    db.execute_batch("DROP TABLE seen; DROP TABLE seen_extra; PRAGMA optimize;")?;
    Ok(n)
}
pub fn list(db: &Connection, view: &str, prefix: &str, after: &str) -> Result<Value> {
    crate::autotag::settle(db)?;
    let filter = match view {
        "movie" => "kind='movie' AND ",
        "episode" => "kind='episode' AND ",
        "wanted" => "monitored=1 AND unmet=1 AND ",
        "cutoff" => "monitored=1 AND quality>=0 AND unmet=1 AND ",
        "missing" => "monitored=1 AND quality=-1 AND ",
        _ => "",
    };
    let p = prefix.to_lowercase();
    let sql = format!(
        "SELECT id,title,kind,quality,target,monitored,path,key,air,{},unmet FROM media WHERE {filter}key>?1 AND key>=?2 AND key<?3 ORDER BY key LIMIT 51",
        crate::tags::labels("media.tags")
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let rows=stmt.query_map(params![after,p,format!("{p}\u{10ffff}")],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?,"quality":r.get::<_,i64>(3)?,"target":r.get::<_,i64>(4)?,"monitor":r.get::<_,bool>(5)?,"path":r.get::<_,Option<String>>(6)?,"key":r.get::<_,String>(7)?,"air":r.get::<_,String>(8)?,"tag":r.get::<_,String>(9)?,"unmet":r.get::<_,bool>(10)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!(rows))
}
pub fn bench() -> Result<()> {
    let path = format!(
        "work/bench-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_millis()
    );
    ensure!(!Path::new(&path).exists());
    let mut db = Connection::open(&path)?;
    crate::upgrade::install(&db)?;
    let tx = db.transaction()?;
    tx.execute("DELETE FROM media", [])?;
    let start = Instant::now();
    tx.execute_batch("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<500000) INSERT INTO media(kind,title,key,quality) SELECT 'episode',printf('Show %06d',i),printf('show %06d|episode',i),CASE WHEN i%10=0 THEN -1 ELSE 9 END FROM n;")?;
    tx.commit()?;
    println!(
        "500000 inserts with indexes and commit {:?}",
        start.elapsed()
    );
    for v in ["episode", "wanted", "missing"] {
        let mut samples = vec![];
        for i in 0..500 {
            let cursor = format!("show {:06}|episode", i * 990);
            let t = Instant::now();
            let page = list(&db, v, "", &cursor)?;
            samples.push(t.elapsed());
            ensure!(
                page[0]["key"].as_str().unwrap() > cursor.as_str()
                    && page.as_array().unwrap().len() == 51
            );
        }
        samples.sort();
        println!(
            "{v} 51 rows incl JSON value, median {:?}, p95 {:?}",
            samples[250], samples[475]
        );
    }
    for (mode, sql) in [
        (
            "offset",
            "SELECT * FROM media WHERE kind='episode' ORDER BY key LIMIT 51 OFFSET 450000",
        ),
        (
            "cursor",
            "SELECT * FROM media WHERE kind='episode' AND key>'show 450000|episode' ORDER BY key LIMIT 51",
        ),
    ] {
        let mut stmt = db.prepare(sql)?;
        let mut samples = vec![];
        for _ in 0..50 {
            let t = Instant::now();
            let ids = stmt
                .query_map([], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            samples.push(t.elapsed());
            ensure!(ids[0] == 450001 && ids.len() == 51);
        }
        samples.sort();
        println!("Deep page {mode} median {:?}", samples[25]);
    }
    let started = Instant::now();
    db.execute_batch("BEGIN;
    UPDATE media SET kind='movie',key=replace(key,'|episode','|movie') WHERE id>450000;
    INSERT INTO details(media_id,series,season,episode)
    SELECT id,printf('Show %06d',450000+((id-1)/50)*5),1+((id-1)%50)/10,1+(id-1)%10 FROM media WHERE kind='episode';
    COMMIT;PRAGMA optimize;")?;
    println!("Mixed library preparation {:?}", started.elapsed());
    for which in ["Dashboard", "Combined library"] {
        let mut samples = vec![];
        for i in 0..60 {
            let cursor = format!("show {:06}|movie", 450000 + i * 740);
            let start = Instant::now();
            if which == "Dashboard" {
                let d = crate::overview::dashboard(&db)?;
                ensure!(
                    d["movies"] == 50000
                        && d["episodes"] == 450000
                        && d["series"] == 9000
                        && d["missing"] == 50000
                );
            } else {
                let page = crate::overview::browse(&db, "", &cursor, "")?;
                ensure!(
                    page.as_array().unwrap().len() == 51
                        && page
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|v| v["kind"] == "series")
                );
            }
            samples.push(start.elapsed());
        }
        samples.sort();
        println!("{which} median {:?} p95 {:?}", samples[30], samples[57]);
    }
    drop(db);
    fs::remove_file(path)?;
    Ok(())
}
