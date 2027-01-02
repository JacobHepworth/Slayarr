//! Library Import: titles for the folders that a library already has. Each folder becomes one film or
//! series of TMDB, and its files stay where they are.
use super::*;
use rusqlite::OptionalExtension;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::LazyLock,
};

/// '0' is the character after '/', so this range covers everything inside the folder.
fn inside(folder: &str) -> [String; 2] {
    [format!("{folder}/"), format!("{folder}0")]
}
fn text(path: &Path) -> Result<&str> {
    path.to_str().context("Unsupported folder name")
}
/// Folders that hold titles of this library, or of both.
fn roots(db: &Connection, kind: &str) -> Result<Vec<PathBuf>> {
    let mut found = vec![PathBuf::from(if kind == "movie" { "media/Movies" } else { "media/Series" })];
    let mut st = db.prepare_cached("SELECT path FROM managed_roots WHERE kind=? AND id<>1 ORDER BY path")?;
    for path in st.query_map([kind], |r| r.get::<_, String>(0))? {
        found.push(path?.into());
    }
    if roots::Shelves::load(db)?.whole() {
        found.push("media".into());
    }
    let mut seen = HashSet::new();
    found.retain(|path| path.is_dir() && seen.insert(path.clone()));
    Ok(found)
}
/// Folders that hold titles of any library, and so are never a title themselves.
fn shelves(db: &Connection) -> Result<Vec<PathBuf>> {
    let mut all = vec![PathBuf::from("media/Movies"), PathBuf::from("media/Series")];
    let mut st = db.prepare_cached("SELECT path FROM managed_roots")?;
    for path in st.query_map([], |r| r.get::<_, String>(0))? {
        all.push(path?.into());
    }
    Ok(all)
}
/// The folders in a root that belong to no title of TMDB yet. Titles that a scan only named after their
/// files do not count.
fn unmapped(db: &Connection, kind: &str, root: &Path) -> Result<Vec<PathBuf>> {
    let shelves = shelves(db)?;
    // A folder format may put titles inside further folders.
    let format = folders::pattern(db, if kind == "movie" { "movie_folder" } else { "series_folder" })?;
    let mut found = vec![root.to_owned()];
    for _ in 0..=format.matches(['/', '\\']).count() {
        let mut below = vec![];
        for folder in found {
            let entries = match std::fs::read_dir(&folder) {
                Err(_) if folder != root => continue,
                entries => entries?,
            };
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                if entry.file_type()?.is_dir()
                    && !files::system(&path)
                    && path.to_str().is_some_and(|name| files::scoped(name).is_ok())
                    && !shelves.iter().any(|shelf| shelf.starts_with(&path))
                {
                    below.push(path);
                }
            }
        }
        found = below;
    }
    let mut taken = db.prepare_cached("SELECT 1 FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE m.path>=?1 AND m.path<?2 AND (m.kind='movie' AND d.provider='tmdb' OR d.series IN (SELECT series FROM shows))
        UNION ALL SELECT 1 FROM films f JOIN details d ON d.media_id=f.media_id AND d.provider='tmdb' WHERE f.folder=?3
        UNION ALL SELECT 1 FROM series_folders p JOIN shows s ON s.series=p.series WHERE p.path=?3")?;
    let mut out = vec![];
    for path in found {
        let name = text(&path)?;
        let [from, to] = inside(name);
        if !taken.exists(params![from, to, name])? {
            out.push(path);
        }
    }
    out.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    Ok(out)
}
fn plain(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}
/// What the name of a folder says: an ID with its site, the title and the year.
struct Named {
    id: Option<(String, String)>,
    title: String,
    year: Option<String>,
}
fn named(kind: &str, name: &str) -> Named {
    static ID: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)[\[({](tmdb|imdb|tvdb)(?:id)?[-=: ]((?:tt)?\d+)[\])}]").unwrap());
    static YEAR: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[\s._]*[\[(]?((?:19|20)\d\d)[\])]?\s*$").unwrap());
    let tv = kind == "series";
    let id = ID.captures(name).map(|c| (c[1].to_lowercase(), c[2].to_owned()));
    let bare = ID.replace_all(name, "").trim().to_owned();
    let bare = match (tv, episode::read(&bare)) {
        (true, Some(info)) if info.sure && !info.title.is_empty() => info.title,
        (true, _) => bare,
        (false, _) => library::film(&bare),
    };
    // A title that is only a year keeps it.
    let year = YEAR.captures(&bare).filter(|c| c.get(0).unwrap().start() > 0).map(|c| c[1].to_owned());
    let title = match &year {
        Some(_) => YEAR.replace(&bare, "").into_owned(),
        None => bare,
    };
    let title = if title.contains(' ') { title } else { title.replace(['.', '_'], " ") };
    Named { id, title, year }
}
/// The titles of TMDB in the library, to recognise further folders of them without asking TMDB.
struct Owned {
    ids: HashSet<i64>,
    names: HashSet<String>,
}
impl Owned {
    fn new(db: &Connection, kind: &str) -> Result<Self> {
        let mut st = db.prepare_cached(if kind == "series" {
            "SELECT tmdb,name||' '||substr(premiered,1,4) FROM shows"
        } else {
            "SELECT d.external_id,m.title FROM media m JOIN details d ON d.media_id=m.id WHERE m.kind='movie' AND d.provider='tmdb' AND d.series IS NULL AND d.external_id IS NOT NULL"
        })?;
        let mut own = Self { ids: HashSet::new(), names: HashSet::new() };
        for row in st.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))? {
            let (id, name) = row?;
            own.ids.insert(id);
            own.names.insert(plain(&name));
        }
        Ok(own)
    }
    /// A name without an ID or a year may mean another title, so it does not count.
    fn holds(&self, kind: &str, path: &Path) -> bool {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return false };
        let found = named(kind, name);
        match (&found.id, &found.year) {
            (Some((site, id)), _) if site == "tmdb" => id.parse().is_ok_and(|id| self.ids.contains(&id)),
            (_, Some(year)) => self.names.contains(&plain(&format!("{} {year}", found.title))),
            _ => false,
        }
    }
}
/// The folders to import, 50 at a time, because counting the videos in all of them could take long. Further
/// folders of titles that the library has are only counted, unless `every` asks for them.
pub fn list(db: &Connection, kind: &str, root: &str, skip: &str, every: bool) -> Result<Value> {
    ensure!(matches!(kind, "movie" | "series"), "Choose movies or series");
    let owned = Owned::new(db, kind)?;
    if root.is_empty() {
        let mut out = vec![];
        for root in roots(db, kind)? {
            let all = unmapped(db, kind, &root)?;
            let added = all.iter().filter(|path| owned.holds(kind, path)).count();
            out.push(json!({"path":root,"folders":all.len()-added,"added":added}));
        }
        return Ok(json!({"roots":out}));
    }
    let root = files::scoped(root)?;
    ensure!(root.starts_with("media") && root.is_dir(), "Choose a folder inside media");
    let mut out = vec![];
    let skip: usize = if skip.is_empty() { 0 } else { skip.parse()? };
    let (added, mut all): (Vec<_>, Vec<_>) = unmapped(db, kind, &root)?.into_iter().map(|path| (owned.holds(kind, &path), path)).partition(|(added, _)| *added);
    let hidden = if every { 0 } else { added.len() };
    if every {
        all.extend(added);
        all.sort_by_cached_key(|(_, path)| path.to_string_lossy().to_lowercase());
    }
    for (added, path) in all.iter().skip(skip).take(50) {
        let mut videos = vec![];
        files::media_files(path, path, &mut videos);
        out.push(json!({"name":path.file_name().and_then(|s| s.to_str()),"path":path,"files":videos.len(),"added":added}));
    }
    Ok(json!({"folders":out,"total":all.len(),"hidden":hidden}))
}

/// How much two names have in common, from 0 to 1000, by their pairs of letters.
fn likeness(a: &str, b: &str) -> usize {
    let pairs = |s: &str| s.chars().collect::<Vec<_>>().windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>();
    let (a, mut b) = (pairs(a), pairs(b));
    let all = a.len() + b.len();
    let shared = a.iter().filter(|pair| b.iter().position(|other| other == *pair).map(|n| b.swap_remove(n)).is_some()).count();
    (2000 * shared).checked_div(all).unwrap_or(0)
}
/// The titles that a name may mean, the closest first, and whether that one is beyond doubt.
pub fn matches(db: &Connection, source: &impl tmdb::Source, kind: &str, name: &str) -> Result<Value> {
    ensure!(matches!(kind, "movie" | "series"), "Choose movies or series");
    let tv = kind == "series";
    let Named { id, title, year } = named(kind, name);
    let id = match id {
        Some((site, number)) if site == "tmdb" => number.parse().ok(),
        Some((site, number)) => tmdb::elsewhere(source, &site, &number, tv)?,
        None => None,
    };
    let query = match id {
        Some(id) => format!("tmdb:{id}"),
        None => title.trim().to_owned(),
    };
    let mut results = tmdb::lookup(source, kind, &query)?;
    // TMDB finds nothing when one word is not part of the title, so the last words go one by one.
    let mut words: Vec<_> = query.split_whitespace().collect();
    for _ in 0..2 {
        if id.is_some() || words.len() < 2 || results.as_array().is_some_and(|r| !r.is_empty()) {
            break;
        }
        words.pop();
        results = tmdb::lookup(source, kind, &words.join(" "))?;
    }
    let mut known = db.prepare_cached(if tv {
        "SELECT 1 FROM shows WHERE tmdb=?"
    } else {
        "SELECT 1 FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?"
    })?;
    let mut file = db.prepare_cached("SELECT m.path FROM media m JOIN details d ON d.media_id=m.id WHERE d.provider='tmdb' AND d.series IS NULL AND d.external_id=?")?;
    let mut rows = vec![];
    for mut row in results.as_array_mut().map(std::mem::take).unwrap_or_default() {
        let number = row["id"].as_i64();
        row["library"] = json!(known.exists([number])?);
        if !tv {
            let path: Option<Option<String>> = file.query_row([number], |r| r.get(0)).optional()?;
            row["held"] = json!(path.flatten().is_some_and(|p| Path::new(&p).is_file()));
        }
        let when = row["air"].as_str().and_then(|d| d.get(..4)).unwrap_or_default().to_owned();
        let own = row["title"].as_str().unwrap_or_default();
        let own = plain(if tv { own } else { own.strip_suffix(&format!(" {when}")).unwrap_or(own) });
        let fit = (own == plain(&title), year.as_ref().is_none_or(|y| *y == when), likeness(&own, &plain(&title)));
        rows.push((fit, row));
    }
    rows.sort_by_key(|(fit, _)| std::cmp::Reverse(*fit));
    let exact = rows.iter().filter(|(fit, _)| fit.0 && fit.1).count();
    let pick = (!rows.is_empty()).then_some(0);
    let sure = pick.is_some() && (id.is_some() || exact == 1);
    Ok(json!({"results":rows.into_iter().map(|r| r.1).collect::<Vec<_>>(),"pick":pick,"sure":sure}))
}

/// Take titles out of the library that a scan named after this file, or files in this folder. The files stay,
/// and the next scan gives them to their new title. Returns the tags they had.
fn forget(db: &Connection, folder: &str) -> Result<Vec<i64>> {
    let [from, to] = inside(folder);
    let mut found: Vec<(String, i64)> = db
        .prepare("SELECT 'movie',m.id FROM media m LEFT JOIN details d ON d.media_id=m.id LEFT JOIN films f ON f.media_id=m.id WHERE m.kind='movie' AND (m.path>=?1 AND m.path<?2 OR m.path=?3 OR f.folder=?3) AND d.provider IS NOT 'tmdb'
            UNION SELECT 'series',a.id FROM api_ids a WHERE a.domain='series' AND NOT EXISTS(SELECT 1 FROM shows WHERE series=a.label) AND (
             EXISTS(SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=a.label COLLATE NOCASE AND (m.path>=?1 AND m.path<?2 OR m.path=?3))
             OR EXISTS(SELECT 1 FROM series_folders WHERE series=a.label AND path=?3))")?
        .query_map(params![from, to, folder], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    found.sort();
    let mut kept = vec![];
    for (kind, id) in found {
        let own = if kind == "movie" {
            "SELECT tags FROM media WHERE id=?"
        } else {
            "SELECT DISTINCT m.tags FROM media m JOIN details d ON d.media_id=m.id JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE a.id=?"
        };
        for old in db.prepare_cached(own)?.query_map([id], |r| r.get::<_, String>(0))? {
            kept.extend(tags::read(&old?));
        }
        let hidden = db.prepare("SELECT key FROM ignored_files")?.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
        collection::remove(db, &kind, id, false, false)?;
        // Only a person's own removals hide files.
        db.execute("DELETE FROM ignored_files WHERE key NOT IN (SELECT value FROM json_each(?))", [json!(hidden).to_string()])?;
    }
    db.execute("DELETE FROM ignored_files WHERE path>=?1 AND path<?2 OR path=?3", params![from, to, folder])?;
    kept.sort();
    kept.dedup();
    Ok(kept)
}
/// Add the film or series that a folder holds. The next scan finds its files.
pub fn import(db: &mut Connection, source: &impl tmdb::Source, f: &Fields) -> Result<String> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or_default();
    let kind = get("kind");
    ensure!(matches!(kind, "movie" | "series"), "Choose movies or series");
    let path = folders::chosen(db, get("path"))?;
    ensure!(path.is_dir() && files::scoped(text(&path)?).is_ok(), "This folder does not exist");
    ensure!(!shelves(db)?.iter().any(|shelf| shelf.starts_with(&path)), "Choose the folder of one title");
    let folder = text(&path)?.to_owned();
    Ok(format!("Added {}", add(db, source, f, Some(&folder), std::slice::from_ref(&folder))?))
}
/// Add a title, in this folder or in the usual place. What a scan named after these files or folders makes way.
fn add(db: &mut Connection, source: &impl tmdb::Source, f: &Fields, folder: Option<&str>, stale: &[String]) -> Result<String> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or_default();
    let kind = get("kind");
    let tv = kind == "series";
    let monitor = get("monitor");
    tags::check(get("tags"))?;
    let mut item = json!({
        "tmdbId": get("id").parse::<i64>().context("Choose a title")?,
        "qualityProfileId": get("target").parse::<i64>().context("Choose a quality profile")?,
        "monitored": tv || monitor != "none",
    });
    if let Some(folder) = folder {
        item["path"] = json!(folder);
    }
    let mut root = db.prepare_cached("SELECT path FROM managed_roots WHERE kind=? AND id<>1 ORDER BY length(path) DESC")?;
    for own in root.query_map([kind], |r| r.get::<_, String>(0))? {
        let own = own?;
        if folder.is_some_and(|path| Path::new(path).starts_with(&own)) {
            item["rootFolderPath"] = json!(own);
            break;
        }
    }
    drop(root);
    if tv {
        // Without a choice, TMDB says what it is, and a series without a folder goes where its kind does.
        let kind = match get("type") {
            "" => anime::look(db, source, get("id").parse()?)?,
            chosen => chosen,
        };
        item["seriesType"] = json!(kind);
        if kind == "anime"
            && folder.is_none()
            && let Some((_, path)) = requests::place(db, kind)?.1
        {
            item["rootFolderPath"] = json!(path);
        }
        item["seasonFolder"] = json!(get("seasons") != "0");
        item["addOptions"] = json!({"monitor":if monitor.is_empty() { "all" } else { monitor }});
    } else if !get("minimum").is_empty() {
        item["minimumAvailability"] = json!(get("minimum"));
    }
    let (app, version) = if tv { ("sonarr", "v3") } else { ("radarr", "v3") };
    let tags = std::cell::RefCell::new(vec![]);
    let added = tmdb::batch_after(db, source, app, version, &json!([item]), |tx| {
        for name in stale {
            tags.borrow_mut().extend(forget(tx, name)?);
        }
        Ok(())
    })
    .map_err(|e| anyhow::anyhow!("{}", e.root_cause()))?;
    let id = added[0]["id"].as_i64().context("The title was not added")?;
    let mut kept = tags.into_inner();
    kept.extend(tags::read(&tags::typed(db, get("tags"))?));
    if !kept.is_empty() {
        let mids: Vec<i64> = db
            .prepare_cached(if tv { "SELECT d.media_id FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE a.id=?" } else { "SELECT id FROM media WHERE id=?" })?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let kept = tags::store(kept);
        for mid in mids {
            tags::edit(db, mid, "add", &kept)?;
        }
    }
    Ok(added[0]["title"].as_str().unwrap_or_default().to_owned())
}
/// The name of a title of TMDB in this library.
fn known(db: &Connection, tv: bool, id: i64) -> Result<Option<String>> {
    if tv {
        return Ok(db.prepare_cached("SELECT series FROM shows WHERE tmdb=?")?.query_row([id], |r| r.get(0)).optional()?);
    }
    let mid = db.prepare_cached("SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?")?.query_row([id], |r| r.get(0)).optional()?;
    mid.map(|mid| library::label(db, mid)).transpose()
}
/// Import files as a film or series of TMDB, which is added first if it is new. Files that a title already has
/// are only replaced when a person asked for it.
pub fn auto(db: &mut Connection, source: &impl tmdb::Source, base: &Path, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or_default();
    ensure!(matches!(get("kind"), "movie" | "series"), "Choose movies or series");
    let tv = get("kind") == "series";
    let id: i64 = get("id").parse().context("Choose a title")?;
    let mut files: Vec<Value> = serde_json::from_str(get("files"))?;
    ensure!(!files.is_empty() && (tv || files.len() == 1), "Select files first");
    let media = base == Path::new("media");
    let mut stale = vec![];
    for item in &files {
        let path = files::located(base.join(item["file"].as_str().context("Provide a file")?).to_str().context("Unsupported filename")?)?;
        ensure!(path.starts_with("media") == media && path.is_file(), "This file does not exist");
        if media {
            stale.push(text(&path)?.to_owned());
        }
    }
    let mut notes = vec![];
    if probe::enabled(db)? {
        let mut seen = vec![];
        for item in files {
            let file = item["file"].as_str().unwrap_or_default().to_owned();
            if matches!(probe::read(db, &base.join(&file))?, probe::Reading::Info(info) if !probe::pictures(&info)) {
                notes.push(format!("{file} was not imported. It has only sound"));
                stale.retain(|path| *path != format!("{}/{file}", base.display()));
            } else {
                seen.push(item);
            }
        }
        files = seen;
        if files.is_empty() {
            return Ok(json!({"title":"","imported":0,"notes":notes}));
        }
    }
    if known(db, tv, id)?.is_some() {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for name in &stale {
            forget(&tx, name)?;
        }
        tx.commit()?;
    } else if media && !get("path").is_empty() {
        import(db, source, f)?;
    } else {
        add(db, source, f, None, &stale)?;
    }
    let title = known(db, tv, id)?.context("The title was not added")?;
    let kind = if tv { "episode" } else { "movie" };
    let mut kept = vec![];
    for mut item in files.drain(..) {
        let own = if tv { format!("{title} {}", item["code"].as_str().context("Provide episode numbers")?) } else { title.clone() };
        let file = item["file"].as_str().unwrap_or_default().to_owned();
        if get("replace") != "1" && import::held(db, kind, &own, &base.join(&file))? {
            notes.push(format!("{file} was not imported. {own} already has a file"));
            continue;
        }
        item["kind"] = json!(kind);
        item["title"] = json!(own);
        kept.push(item);
    }
    let mut imported = 0;
    if !kept.is_empty() {
        let (done, more) = import::each(db, base, Path::new("media"), &kept, get("mode"), get("extras") == "1")?;
        imported = done;
        notes.extend(more);
    }
    Ok(json!({"title":title,"imported":imported,"notes":notes}))
}
