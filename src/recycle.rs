//! A recovery name in the same folder keeps each operation on one volume.
//! The original filename stays visible even if a process exits before SQLite commits.
use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn recovery(path: &Path, id: i64) -> Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Missing video name")?;
    let saved = format!("{name}.slayarr-{id}.removed");
    ensure!(
        saved.encode_utf16().count() <= 255,
        "Filename too long to recycle safely"
    );
    Ok(path.with_file_name(saved))
}

pub fn relocate(src: &Path, dst: &Path) -> Result<()> {
    import::safe(src)?;
    ensure!(
        src.is_file() && src.parent() == dst.parent(),
        "Invalid recovery path"
    );
    // Hard-link creation is exclusive, including when a replacement appears concurrently.
    fs::hard_link(src, dst)
        .context("Cannot create recovery link. Check for conflicts and hard-link support.")?;
    fs::remove_file(src).context("Both filenames retained. Check the folder before retrying.")?;
    Ok(())
}

/// Move a file aside because a better one is taking its place. The title stays monitored.
pub fn replace(tx: &Connection, kind: &str, raw: &str) -> Result<(PathBuf, PathBuf)> {
    let path = Path::new(raw).to_owned();
    if path.starts_with("media") {
        files::scoped(raw)?;
    }
    tx.execute("INSERT INTO recycled_files(path,kind,quality,body) SELECT ?1,?2,f.quality,f.body FROM (SELECT 1) LEFT JOIN file_attributes f ON f.path=?1",params![raw,kind])?;
    let saved = recovery(&path, tx.last_insert_rowid())?;
    tx.execute("DELETE FROM file_attributes WHERE path=?", [raw])?;
    relocate(&path, &saved)?;
    Ok((path, saved))
}

/// The files with these numbers. A file with several episodes goes as a whole.
pub fn selection(db: &Connection, kind: &str, ids: &[i64]) -> Result<Vec<String>> {
    ensure!(!ids.is_empty() && ids.len() <= 500, "Select 1 to 500 files");
    let mut requested = std::collections::HashSet::new();
    let mut paths = std::collections::BTreeSet::new();
    let mut find =
        db.prepare_cached("SELECT path FROM media WHERE id=? AND kind=? AND path IS NOT NULL")?;
    for id in ids {
        ensure!(requested.insert(*id), "Duplicate file ID");
        let path: String = find
            .query_row(params![id, kind], |r| r.get(0))
            .context("Unknown file in this library")?;
        paths.insert(path);
    }
    Ok(paths.into_iter().collect())
}

pub fn remove(
    db: &mut Connection,
    kind: &str,
    version: &str,
    op: &str,
    v: &Value,
) -> Result<(Value, u16)> {
    let ids = if op == "bulk" {
        v[if kind == "movie" {
            "movieFileIds"
        } else {
            "episodeFileIds"
        }]
        .as_array()
        .context("Select files")?
        .iter()
        .map(|v| v.as_i64().context("Invalid file ID"))
        .collect::<Result<Vec<_>>>()?
    } else {
        vec![op.parse()?]
    };
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut moves = Vec::new();
    for raw in selection(&tx, kind, &ids)? {
        ensure!(files::video(Path::new(&raw)), "Only managed videos can be recycled");
        let there = !absent(Path::new(&raw));
        if !there {
            let root = folders::root_of(&tx, Path::new("media"), Path::new(&raw))?;
            if !fs::read_dir(&root).is_ok_and(|mut all| all.any(|e| e.is_ok_and(|e| e.path().is_dir()))) {
                return Err(Status(409, format!("The root folder {} is missing or empty. Reconnect its drive before deleting files.", root.display())).into());
            }
        }
        let gone = notices::before_removal(&tx, &raw);
        if let Some(facts) = history::facts(&tx, &raw)? {
            facts.deleted(&tx, "Manual")?;
        }
        // A file that is already gone only leaves the library.
        if there {
            ensure!(files::scoped(&raw)?.is_file(), "Only managed videos can be recycled");
            moves.push(plan(&tx, kind, &raw)?);
        } else {
            tx.execute("DELETE FROM file_attributes WHERE path=?", [&raw])?;
        }
        for extra in extras::beside(&tx, &raw)? {
            if !absent(Path::new(&extra)) {
                moves.push(plan(&tx, kind, &extra)?);
            }
            tx.execute("DELETE FROM extras WHERE path=?", [&extra])?;
            logs::add(&tx, &format!("Recycled {extra}"))?;
        }
        tx.execute("UPDATE media SET monitored=0 WHERE path=? AND EXISTS(SELECT 1 FROM options WHERE name='unmonitor_'||media.kind AND value='1')",[&raw])?;
        tx.execute("UPDATE media SET path=NULL,quality=-1 WHERE path=?",[&raw])?;
        if let Some(gone) = gone {
            notices::removed(&tx, &gone, "manual");
        }
        logs::add(&tx, &if there { format!("Recycled {raw}") } else { format!("Removed {raw} from the library, because the file is gone") })?;
    }
    finish(tx, &moves)?;
    Ok((Value::Null, if version == "v5" { 204 } else { 200 }))
}
/// Recycle every episode file of a series.
pub fn series(db: &mut Connection, name: &str) -> Result<usize> {
    let files = db
        .prepare("SELECT group_concat(m.id) FROM media m JOIN details d ON d.media_id=m.id WHERE d.series=? COLLATE NOCASE AND m.path IS NOT NULL GROUP BY m.path ORDER BY min(d.season),min(d.episode)")?
        .query_map([name], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for ids in &files {
        let ids = ids.split(',').map(str::parse::<i64>).collect::<Result<Vec<_>, _>>()?;
        remove(db, "episode", "v3", "bulk", &json!({"episodeFileIds":ids}))?;
    }
    Ok(files.len())
}
/// Delete for good what was recycled longer ago than the chosen number of days. Zero keeps everything.
pub fn clean(db: &mut Connection) -> Result<usize> {
    let days = preferences::whole(db, "recycle_days")?;
    if days < 1 {
        return Ok(0);
    }
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    let old = db
        .prepare("SELECT id,path FROM recycled_files WHERE stamp<datetime('now',?)")?
        .query_map([format!("-{days} days")], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (mut deleted, mut failure) = (0, None);
    for (id, raw) in &old {
        let saved = recovery(Path::new(raw), *id)?;
        if absent(&saved) {
            // An empty root folder may be a drive that is not connected.
            let root = folders::root_of(db, Path::new("media"), Path::new(raw))?;
            if fs::read_dir(root).is_ok_and(|mut all| all.next().is_some()) {
                db.execute("DELETE FROM recycled_files WHERE id=?", [id])?;
            }
            continue;
        }
        let done = files::scoped(saved.to_str().context("Invalid recovery filename")?).and_then(|path| Ok(fs::remove_file(path)?));
        match done {
            Ok(()) => {
                db.execute("DELETE FROM recycled_files WHERE id=?", [id])?;
                deleted += 1;
            }
            Err(e) => failure = Some(e.context(format!("Could not delete {}", saved.display()))),
        }
    }
    if deleted > 0 {
        logs::add(db, &format!("Deleted {deleted} files that were recycled more than {days} days ago"))?;
    }
    failure.map_or(Ok(deleted), Err)
}
/// Whether nothing has this name. False when that can't be told.
fn absent(path: &Path) -> bool {
    path.symlink_metadata().is_err_and(|e| matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory))
}
/// A file and the recovery name it gets.
pub type Aside = (PathBuf, PathBuf);
/// Record that a library file is recycled. `finish` renames it.
pub fn plan(tx: &Connection, kind: &str, raw: &str) -> Result<Aside> {
    let path = files::scoped(raw)?;
    ensure!(path.starts_with("media"), "Only managed files can be recycled");
    tx.execute("INSERT INTO recycled_files(path,kind,quality,body) SELECT ?1,?2,f.quality,f.body FROM (SELECT 1) LEFT JOIN file_attributes f ON f.path=?1",params![raw,kind])?;
    let saved = recovery(&path, tx.last_insert_rowid())?;
    tx.execute("DELETE FROM file_attributes WHERE path=?", [raw])?;
    Ok((path, saved))
}
/// Rename the planned files and save, or undo both.
pub fn finish(tx: rusqlite::Transaction, moves: &[Aside]) -> Result<()> {
    let mut completed = 0;
    let result = (|| -> Result<()> {
        for (path, saved) in moves {
            relocate(path, saved)?;
            completed += 1;
        }
        tx.commit()?;
        Ok(())
    })();
    if let Err(err) = result {
        let mut interrupted = false;
        for (path, saved) in moves[..completed].iter().rev() {
            if relocate(saved, path).is_err() {
                interrupted = true
            }
        }
        ensure!(
            !interrupted,
            "Some files retain .removed recovery names. Review the affected folders before scanning."
        );
        return Err(err);
    }
    Ok(())
}

pub fn restore(db: &mut Connection, id: i64) -> Result<()> {
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let raw: String = tx
        .query_row("SELECT path FROM recycled_files WHERE id=?", [id], |r| {
            r.get(0)
        })
        .context("Unknown recycled file")?;
    let original = Path::new(&raw);
    let saved = files::scoped(
        recovery(original, id)?
            .to_str()
            .context("Invalid recovery filename")?,
    )?;
    let target = saved.with_file_name(original.file_name().context("Missing file name")?);
    ensure!(
        saved.starts_with("media") && files::library_file(&target),
        "Invalid recovery path"
    );
    tx.execute("INSERT OR REPLACE INTO file_attributes(path,quality,body) SELECT path,quality,body FROM recycled_files WHERE id=? AND body IS NOT NULL",[id])?;
    tx.execute("DELETE FROM recycled_files WHERE id=?", [id])?;
    logs::add(&tx, &format!("Restored {raw} from the recycle bin"))?;
    relocate(&saved, &target)?;
    if let Err(e) = tx.commit() {
        relocate(&target, &saved).context("Restored file needs a manual rescan")?;
        return Err(e.into());
    }
    Ok(())
}
