//! What a file's name and details say about it, kept in the database so that the lists needn't work it out on every
//! visit. Triggers in `schema.sql` drop a row when anything it was read from changes, and it only counts while the
//! file has the same size and date. Decisions about releases and files are never taken from it.
use super::*;
use formats::Subject;
use rusqlite::OptionalExtension;
use std::time::Instant;

/// How long nothing may have changed before the missing rows are filled in, so that a scan or import isn't slowed.
const QUIET: Duration = Duration::from_secs(2);
const BATCH: usize = 100;

fn stamp(path: &str) -> String {
    probe::stamp(std::path::Path::new(path)).unwrap_or_default()
}
/// `Subject::file`, from the database when what it kept still holds. Reading never writes.
pub fn listed(db: &Connection, mid: i64, path: &str, quality: i64, tv: bool) -> Result<Subject> {
    let kept: Option<(String, String)> = db
        .prepare_cached("SELECT stamp,body FROM file_subjects WHERE media_id=? AND path=? AND quality=?")?
        .query_row(params![mid, path, quality], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if let Some((old, body)) = kept
        && old == stamp(path)
        && let Some(subject) = serde_json::from_str(&body).ok().and_then(|v| Subject::unpack(&v))
        && subject.tv == tv
    {
        return Ok(subject);
    }
    Subject::file(db, mid, path, quality, tv)
}
/// Work out some of the rows that are missing. Reading and writing happen in one transaction, so nothing can
/// change in between.
fn fill(db: &Connection) -> Result<usize> {
    let tx = writing(db)?;
    let missing = tx
        .prepare_cached("SELECT m.id,m.path,m.quality,m.kind='episode' FROM media m WHERE m.path IS NOT NULL AND NOT EXISTS(SELECT 1 FROM file_subjects s WHERE s.media_id=m.id AND s.path=m.path AND s.quality=m.quality) LIMIT ?")?
        .query_map([BATCH], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, bool>(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (mid, path, quality, tv) in &missing {
        let before = stamp(path);
        // One that can't be read is left to whoever asks for it, who is told why.
        let body = Subject::file(&tx, *mid, path, *quality, *tv).map(|s| s.pack().to_string()).unwrap_or_default();
        tx.prepare_cached("INSERT OR REPLACE INTO file_subjects(media_id,path,quality,stamp,body) VALUES(?,?,?,?,?)")?
            .execute(params![mid, path, quality, before, body])?;
    }
    tx.commit()?;
    Ok(missing.len())
}
/// Another version may read names differently.
pub fn upgraded(db: &Connection) -> Result<()> {
    if catalog::option(db, "file_subjects_version")? != env!("CARGO_PKG_VERSION") {
        db.execute("DELETE FROM file_subjects", [])?;
        db.execute("INSERT INTO options(name,value) VALUES('file_subjects_version',?1) ON CONFLICT(name) DO UPDATE SET value=?1", [env!("CARGO_PKG_VERSION")])?;
    }
    Ok(())
}
pub fn start() -> Result<std::thread::JoinHandle<()>> {
    let db = open()?;
    Ok(std::thread::spawn(move || {
        let (mut seen, mut changed, mut more) = (None, Instant::now(), true);
        while running() {
            let version: Option<i64> = db.query_row("PRAGMA data_version", [], |r| r.get(0)).ok();
            if version != seen {
                (seen, changed, more) = (version, Instant::now(), true);
            }
            // A file, title or setting that changed may make an item's naming standard or abnormal.
            if let Err(e) = naming::settle(&db) {
                logs::trouble(&db, &format!("Comparing file names with the naming settings failed. {e}"));
                std::thread::sleep(Duration::from_secs(1));
            }
            if more && changed.elapsed() >= QUIET {
                more = match fill(&db) {
                    Ok(n) => n == BATCH,
                    Err(e) => {
                        logs::trouble(&db, &format!("Reading the details of library files failed. {e}"));
                        false
                    }
                };
            }
            std::thread::sleep(Duration::from_millis(if more && changed.elapsed() >= QUIET { 20 } else { 250 }));
        }
    }))
}
