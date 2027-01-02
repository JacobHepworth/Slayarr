//! Edit or remove several titles at once, and move their folders to another root.
use super::*;
use rusqlite::{OptionalExtension, TransactionBehavior};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

fn series_name(db: &Connection, id: i64) -> Result<String> {
    db.query_row("SELECT label FROM api_ids WHERE domain='series' AND id=?", [id], |r| r.get(0))
        .context("Unknown series")
}
fn film_title(db: &Connection, id: i64) -> Result<String> {
    db.query_row("SELECT title FROM media WHERE id=? AND kind='movie'", [id], |r| r.get(0))
        .context("Unknown movie")
}
fn text(path: &Path) -> Result<&str> {
    path.to_str().context("Unsupported folder name")
}
fn folder_of(db: &Connection, tv: bool, id: i64) -> Result<PathBuf> {
    let base = Path::new("media");
    if tv {
        folders::series(db, base, &series_name(db, id)?)
    } else {
        folders::film(db, base, Some(id), &film_title(db, id)?)
    }
}
/// Remember a title's folder, and its root for a title that is linked to TMDB.
fn keep(db: &Connection, tv: bool, id: i64, folder: &Path) -> Result<()> {
    let tmdb: Option<i64> = if tv {
        let name = series_name(db, id)?;
        folders::keep_series(db, &name, folder)?;
        db.query_row("SELECT tmdb FROM shows WHERE series=?", [name], |r| r.get(0)).optional()?
    } else {
        folders::keep_film(db, id, folder)?;
        db.query_row("SELECT external_id FROM details WHERE media_id=? AND provider='tmdb'", [id], |r| r.get(0))
            .optional()?
            .flatten()
    };
    let Some(tmdb) = tmdb else { return Ok(()) };
    let kind = if tv { "series" } else { "movie" };
    let root = folders::root_of(db, Path::new("media"), folder)?;
    db.execute("DELETE FROM root_assignment WHERE kind=? AND tmdb=?", params![kind, tmdb])?;
    db.execute(
        "INSERT INTO root_assignment(kind,tmdb,root) SELECT ?1,?2,root FROM (SELECT coalesce((SELECT id FROM managed_roots WHERE kind=?1 AND path=?3),iif(?3=?4,1,NULL)) root) WHERE root IS NOT NULL",
        params![kind, tmdb, text(&root)?, roots::usual(kind)],
    )?;
    Ok(())
}
fn moving(db: &Connection, id: i64) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM commands c JOIN command_inputs i ON i.command=c.id JOIN json_each(i.body) j WHERE c.status IN ('queued','started') AND c.name IN ('MoveSeries','BulkMoveSeries') AND json_extract(j.value,'$.id')=?")?
        .exists([id])?)
}
/// Give a title another folder. Returns the move to queue when its files should follow.
/// A film changes its path at once. A series does so when its files have arrived.
pub fn assign(db: &Connection, tv: bool, id: i64, to: &Path, files: bool) -> Result<Option<Value>> {
    if tv && moving(db, id)? {
        return Ok(None);
    }
    let from = folder_of(db, tv, id)?;
    keep(db, tv, id, to)?;
    if !files || from == to {
        return Ok(None);
    }
    if tv {
        keep(db, tv, id, &from)?;
    }
    Ok(Some(json!({"id":id,"from":text(&from)?,"to":text(to)?})))
}
/// The folder a title gets below another root. A move also renames it to the current format.
fn below(db: &Connection, tv: bool, id: i64, root: &Path, files: bool) -> Result<PathBuf> {
    Ok(root.join(if !files {
        let from = folder_of(db, tv, id)?;
        from.strip_prefix(folders::root_of(db, Path::new("media"), &from)?)?.to_owned()
    } else if tv {
        folders::new_series(db, &series_name(db, id)?)?.into()
    } else {
        folders::new_film(db, Some(id), &film_title(db, id)?)?.into()
    }))
}
pub fn ids(tv: bool, body: &Value) -> Result<Vec<i64>> {
    body[if tv { "seriesIds" } else { "movieIds" }]
        .as_array()
        .context("Provide IDs")?
        .iter()
        .map(|id| id.as_i64().context("Invalid library ID"))
        .collect()
}
pub fn edit(db: &mut Connection, app: &str, version: &str, body: &Value) -> Result<(Value, u16)> {
    let tv = app == "sonarr";
    let kind = if tv { "series" } else { "movie" };
    let ids = ids(tv, body)?;
    for (key, value) in body.as_object().context("Invalid editor input")? {
        ensure!(
            matches!(
                key.as_str(),
                "monitored" | "qualityProfileId" | "rootFolderPath" | "moveFiles" | "tags" | "applyTags"
                    // These belong to the delete request, which shares this shape.
                    | "deleteFiles" | "addImportExclusion" | "addImportListExclusion"
            ) || key == if tv { "seriesIds" } else { "movieIds" }
                || tv && matches!(key.as_str(), "seriesType" | "seasonFolder" | "monitorNewItems" | "language")
                || !tv && key == "minimumAvailability"
                || value.is_null(),
            "Unsupported field {key}"
        );
    }
    let flag = |key: &str| -> Result<Option<bool>> {
        let v = &body[key];
        if v.is_null() { Ok(None) } else { v.as_bool().map(Some).with_context(|| format!("Invalid {key} value")) }
    };
    let monitored = flag("monitored")?;
    let season_folder = flag("seasonFolder")?;
    let new_items = series::new_items(&body["monitorNewItems"])?;
    let language = if tv { series::asked_language(body)? } else { None };
    let files = flag("moveFiles")?.unwrap_or(false);
    let profile = match &body["qualityProfileId"] {
        Value::Null => None,
        v => Some(v.as_i64().context("Invalid quality profile")?),
    };
    let change = match &body["applyTags"] {
        Value::Null => "add".to_owned(),
        v => v.as_str().context("Choose to add, remove or replace tags")?.to_ascii_lowercase(),
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(profile) = profile {
        quality::known(&tx, profile)?;
    }
    let tags = match &body["tags"] {
        Value::Null => None,
        v => Some(tags::chosen(&tx, v)?),
    };
    let root = match body["rootFolderPath"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(_) => Some(match roots::selected(&tx, kind, body)? {
            Some(1) => roots::usual(kind).into(),
            Some(id) => tx.query_row("SELECT path FROM managed_roots WHERE id=?", [id], |r| r.get::<_, String>(0))?.into(),
            None => roots::default(&tx, kind)?,
        }),
    };
    let mut moves = vec![];
    for &id in &ids {
        // Every episode carries the tags of its series, so changing one changes all.
        let member = if tv {
            let name = series_name(&tx, id)?;
            if let Some(profile) = profile {
                collection::assign_series(&tx, &name, profile)?;
            }
            if let Some(kind) = body["seriesType"].as_str() {
                resolve::set_kind(&tx, &name, kind)?;
            }
            if let Some(on) = season_folder {
                folders::set_seasons(&tx, &name, on)?;
            }
            if let Some(on) = monitored {
                series::monitor(&tx, &name, on)?;
            }
            if let Some(on) = new_items {
                series::follow(&tx, &name, on)?;
            }
            // As upstream, the next refresh on schedule brings the texts.
            if let Some(language) = language {
                series::speak(&tx, &name, language)?;
            }
            tx.query_row("SELECT media_id FROM details WHERE series=? COLLATE NOCASE LIMIT 1", [&name], |r| r.get(0))
                .optional()?
        } else {
            film_title(&tx, id)?;
            tx.execute("UPDATE media SET monitored=coalesce(?,monitored) WHERE id=?", params![monitored, id])?;
            if let Some(profile) = profile {
                quality::assign(&tx, id, profile)?;
            }
            availability::set(&tx, id, &body["minimumAvailability"])?;
            Some(id)
        };
        if let (Some(tags), Some(member)) = (&tags, member) {
            tags::edit(&tx, member, &change, tags)?;
        }
        if let Some(root) = &root {
            moves.extend(assign(&tx, tv, id, &below(&tx, tv, id, root, files)?, files)?);
        }
    }
    if !moves.is_empty() {
        commands::insert(&tx, if tv { "BulkMoveSeries" } else { "BulkMoveMovie" }, "normal", Some(json!(moves)))?;
    }
    let mut out = vec![];
    for id in &ids {
        out.push(compat::read(&tx, &format!("/{app}/api/{version}/{kind}/{id}"))?);
    }
    tx.execute("INSERT INTO events(note) VALUES(?)", [format!("Edited {} {kind} entries", ids.len())])?;
    tx.commit()?;
    commands::wake();
    Ok((json!(out), if tv && version == "v3" { 202 } else { 200 }))
}

/// What a move did, so that it can be taken back.
#[derive(Default)]
struct Trail {
    renamed: Vec<(PathBuf, PathBuf)>,
    made: Vec<PathBuf>,
    recycled: Vec<(i64, PathBuf, PathBuf)>,
}
impl Trail {
    fn undo(self, db: &Connection) -> bool {
        let mut complete = true;
        for (from, to) in self.renamed.iter().rev() {
            complete &= !from.exists() && (fs::rename(to, from).is_ok() || carry(db, to, from).is_ok());
        }
        for (id, path, saved) in self.recycled.iter().rev() {
            complete &= recycle::relocate(saved, path).is_ok()
                && db.execute("DELETE FROM recycled_files WHERE id=?", [id]).is_ok();
        }
        folders::discard(&self.made) && complete
    }
}
/// Move one file, copying it when the folders are on different disks.
fn carry(db: &Connection, from: &Path, to: &Path) -> Result<()> {
    ensure!(!to.try_exists()?, "Destination already exists");
    let stage = to.with_file_name(".slayarr-move.partial");
    let placed = import::place(db, from, &stage, false).and_then(|_| Ok(fs::rename(&stage, to)?));
    if placed.is_err() {
        let _ = fs::remove_file(&stage);
    }
    placed?;
    if let Err(e) = fs::remove_file(from) {
        fs::remove_file(to)?;
        return Err(e.into());
    }
    Ok(())
}
/// Every folder and file below a folder. Anything else, such as a link, stops the move.
fn contents(folder: &Path, dirs: &mut Vec<PathBuf>, files: &mut Vec<PathBuf>) -> Result<()> {
    dirs.push(folder.to_owned());
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            contents(&entry.path(), dirs, files)?;
        } else {
            ensure!(kind.is_file(), "{} is not a regular file", entry.path().display());
            files.push(entry.path());
        }
    }
    Ok(())
}
fn transfer(db: &Connection, tv: bool, from: &Path, to: &Path, trail: &mut Trail) -> Result<()> {
    let make = |folder: &Path, trail: &mut Trail| -> Result<()> {
        let missing = folders::missing(folder)?;
        folders::create(&missing)?;
        attributes::permit(db, missing.iter().map(PathBuf::as_path))?;
        trail.made.extend(missing);
        files::scoped(text(folder)?)?;
        Ok(())
    };
    make(to.parent().context("Missing destination")?, trail)?;
    if !to.try_exists()? {
        match fs::rename(from, to) {
            Ok(()) => {
                trail.renamed.push((from.to_owned(), to.to_owned()));
                return Ok(());
            }
            Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => (),
            Err(e) => return Err(e.into()),
        }
    } else {
        let (a, b) = (from.metadata()?, to.metadata()?);
        if (a.dev(), a.ino()) == (b.dev(), b.ino()) {
            // Two spellings of one folder on a disk that ignores case.
            let aside = PathBuf::from(format!("{}.backup~", text(from)?));
            ensure!(!aside.exists(), "{} is in the way", aside.display());
            fs::rename(from, &aside)?;
            if let Err(e) = fs::rename(&aside, to) {
                fs::rename(&aside, from)?;
                return Err(e.into());
            }
            trail.renamed.push((from.to_owned(), to.to_owned()));
            return Ok(());
        }
    }
    let (mut dirs, mut found) = (vec![], vec![]);
    contents(from, &mut dirs, &mut found)?;
    for dir in &dirs {
        make(&to.join(dir.strip_prefix(from)?), trail)?;
    }
    for file in &found {
        let target = to.join(file.strip_prefix(from)?);
        if target.try_exists()? {
            // Upstream overwrites it. Here it stays restorable, like any other replaced file.
            let (path, saved) = recycle::replace(db, if tv { "episode" } else { "movie" }, text(&target)?)?;
            trail.recycled.push((db.last_insert_rowid(), path, saved));
        }
        carry(db, file, &target)?;
        trail.renamed.push((file.clone(), target));
    }
    Ok(())
}
/// Every stored path below one folder now lies below another.
fn repath(db: &Connection, from: &Path, to: &Path) -> Result<()> {
    let (from, to) = (text(from)?, text(to)?);
    for (table, column) in [
        ("file_times", "path"),
        ("media", "path"),
        ("extras", "path"),
        ("file_attributes", "path"),
        ("media_info", "path"),
        ("passed_over", "path"),
        ("imported", "destination"),
        ("ignored_files", "path"),
        ("recycled_files", "path"),
        ("films", "folder"),
        ("series_folders", "path"),
    ] {
        // Records of a file that was just replaced give way.
        let replace = if matches!(table, "extras" | "file_attributes" | "file_times" | "media_info" | "passed_over") { "OR REPLACE " } else { "" };
        db.execute(
            &format!("UPDATE {replace}{table} SET {column}=?2||substr({column},length(?1)+1) WHERE {column}>=?1||'/' AND {column}<?1||'0'"),
            [from, to],
        )?;
    }
    Ok(())
}
/// The folder a title gets below a root folder.
pub fn folder_name(db: &Connection, tv: bool, id: i64) -> Result<String> {
    if tv {
        folders::new_series(db, &series_name(db, id)?)
    } else {
        folders::new_film(db, Some(id), &film_title(db, id)?)
    }
}
/// A move that a client asked for. Only a title's folder moves, never a whole root folder.
pub fn journey(db: &Connection, tv: bool, id: i64, from: &str, to: &Path) -> Result<Value> {
    if tv {
        series_name(db, id)?;
    } else {
        film_title(db, id)?;
    }
    let (from, to) = (folders::chosen(db, from)?, folders::chosen(db, text(to)?)?);
    Ok(json!({"id":id,"from":from,"to":to}))
}
/// Returns false when there was no folder to move.
fn relocate(db: &mut Connection, tv: bool, id: i64, from: &Path, to: &Path) -> Result<bool> {
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    if !from.is_dir() {
        if tv {
            keep(db, tv, id, to)?;
        }
        return Ok(false);
    }
    files::scoped(text(from)?)?;
    ensure!(to.starts_with("media") && !to.starts_with(from), "Choose a folder outside the current one");
    let mut trail = Trail::default();
    let result = transfer(db, tv, from, to, &mut trail).and_then(|()| {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        repath(&tx, from, to)?;
        keep(&tx, tv, id, to)?;
        tx.commit()?;
        Ok(())
    });
    if let Err(e) = result {
        ensure!(trail.undo(db), "Some files are left in {}. {e}", to.display());
        return Err(e);
    }
    if from.is_dir() {
        let (mut dirs, mut left) = (vec![], vec![]);
        contents(from, &mut dirs, &mut left)?;
        for dir in dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
    Ok(true)
}
/// The queued part of a move. One title that fails does not stop the others.
pub fn run(db: &mut Connection, tv: bool, moves: &Value) -> Result<String> {
    let list = moves.as_array().context("Missing titles to move")?;
    let (mut done, mut notes) = (0, vec![]);
    for item in list {
        let id = item["id"].as_i64().context("Missing title")?;
        let path = |key: &str| item[key].as_str().map(Path::new).context("Missing folder");
        let (from, to) = (path("from")?, path("to")?);
        match relocate(db, tv, id, from, to) {
            Ok(true) => {
                done += 1;
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("Moved {} to {}", from.display(), to.display())])?;
            }
            Ok(false) => notes.push(format!("{} does not exist, so nothing was moved", from.display())),
            Err(e) => {
                // The title may have been removed in the meantime.
                let kept = tv || keep(db, tv, id, from).is_ok();
                notes.push(format!(
                    "Unable to move {} to {}{}. Try moving files manually. {e:#}",
                    from.display(),
                    to.display(),
                    if kept { "" } else { " or keep its old path" }
                ));
            }
        }
    }
    notes.insert(0, format!("Moved {done} of {} folders", list.len()));
    Ok(notes.join(". "))
}

/// The web page's bulk edit. Empty choices change nothing.
pub fn ui(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let tv = get("kind") == "series";
    let ids = get("ids")
        .split(',')
        .map(|id| id.parse::<i64>().context("Select titles first"))
        .collect::<Result<Vec<_>>>()?;
    if path == "remove-titles" {
        collection::remove_many(db, if tv { "series" } else { "movie" }, &ids, get("exclude") == "1", get("files") == "1")?;
        return Ok(json!({"message":format!("Removed {} titles", ids.len())}));
    }
    let mut body = json!({});
    body[if tv { "seriesIds" } else { "movieIds" }] = json!(ids);
    for key in ["monitored", "seasonFolder", "moveFiles"] {
        if !get(key).is_empty() {
            body[key] = json!(get(key) == "1");
        }
    }
    for key in ["minimumAvailability", "seriesType", "monitorNewItems", "rootFolderPath"] {
        if !get(key).is_empty() {
            body[key] = json!(get(key));
        }
    }
    if !get("qualityProfileId").is_empty() {
        body["qualityProfileId"] = json!(get("qualityProfileId").parse::<i64>()?);
    }
    if !get("applyTags").is_empty() {
        body["applyTags"] = json!(get("applyTags"));
        body["tags"] = json!(tags::read(&tags::typed(db, get("tags"))?));
    }
    edit(db, if tv { "sonarr" } else { "radarr" }, "v3", &body)?;
    Ok(json!({"message":format!("Updated {} titles", ids.len())}))
}
