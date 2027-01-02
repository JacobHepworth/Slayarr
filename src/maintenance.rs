use super::*;
use std::{fs, path::Path};
fn stamp() -> Result<u128> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis())
}
fn allowed(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".db") else {
        return false;
    };
    [
        "backup-",
        "pre-0.3-",
        "pre-schema4-",
        "pre-schema5-",
        "pre-schema6-",
        "scheduled-",
        "before-restore-",
    ]
    .iter()
    .any(|prefix| {
        stem.strip_prefix(prefix)
            .is_some_and(|s| s.len() >= 10 && s.bytes().all(|b| b.is_ascii_digit()))
    })
}
pub fn snapshot(db: &Connection, kind: &str) -> Result<String> {
    let file = format!("{kind}-{}.db", stamp()?);
    ensure!(
        allowed(&file) && !Path::new(&file).exists(),
        "Invalid backup path or name collision"
    );
    if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == upgrade::VERSION {
        tmdb::expire(db)?;
    }
    db.execute("VACUUM INTO ?", [&file])?;
    Ok(file)
}
/// Before a new backup of this kind, delete those older than the retention period. Backups made by hand stay.
pub fn prune(db: &Connection, prefix: &str) -> Result<()> {
    let oldest = stamp()?.saturating_sub(preferences::whole(db, "backup_retention")? as u128 * 86_400_000);
    let _guard = SNAPSHOT_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Snapshot operation interrupted"))?;
    for entry in fs::read_dir(".")? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let made = name.strip_suffix(".db").and_then(|s| s.rsplit('-').next()?.parse::<u128>().ok());
        if name.starts_with(prefix) && allowed(&name) && entry.file_type()?.is_file() && made.is_some_and(|n| n < oldest) {
            fs::remove_file(&name)?;
        }
    }
    Ok(())
}
fn validate(name: &str) -> Result<Connection> {
    ensure!(allowed(name), "Select a local Slayarr backup filename");
    inspect(name)
}
/// Opens a snapshot to read it, once it proved to be one.
fn inspect(name: &str) -> Result<Connection> {
    let m = fs::symlink_metadata(name)?;
    ensure!(
        m.is_file() && !m.file_type().is_symlink(),
        "Backup must be a regular file"
    );
    let db = Connection::open_with_flags(name, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    ensure!(
        db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "Snapshot did not pass SQLite quick check"
    );
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        (1..=upgrade::VERSION).contains(&version),
        "Unsupported backup version"
    );
    for sql in [
        "SELECT id,key,kind,title FROM media",
        "SELECT name,url FROM providers",
        "SELECT id,title,url FROM jobs",
        "SELECT enabled FROM settings",
    ] {
        db.prepare(sql)?;
    }
    Ok(db)
}
pub fn verify(name: &str) -> Result<String> {
    let copy = validate(name)?;
    let n: i64 = copy.query_row("SELECT count(*) FROM media", [], |r| r.get(0))?;
    Ok(format!("Verified {name} with {n} library entries"))
}
pub fn restore(db: &mut Connection, name: &str) -> Result<String> {
    let src = validate(name)?;
    let saved = snapshot(db, "before-restore")?;
    {
        let backup = rusqlite::backup::Backup::new(&src, db)?;
        backup.run_to_completion(256, Duration::from_millis(5), None)?;
    }
    db.execute("UPDATE settings SET enabled=0,last_run=0", [])?;
    if db.prepare("SELECT 1 FROM sqlite_schema WHERE name='sessions'")?.exists([])? {
        db.execute("DELETE FROM sessions", [])?;
    }
    // A copy from before the first account must not let the next visitor take over.
    db.execute("DELETE FROM options WHERE name=? AND value='new'", [account::STAGE])?;
    Ok(format!(
        "Restored {name}. Previous database saved to {saved}. Scheduling paused."
    ))
}
static SNAPSHOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn backups(db: &Connection) -> Result<Value> {
    catalogue(db, false)
}
pub fn catalogue(db: &Connection, archived: bool) -> Result<Value> {
    let _guard = SNAPSHOT_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Snapshot operation interrupted"))?;
    let mut out = vec![];
    for entry in fs::read_dir(".")? {
        let f = entry?;
        let actual = f.file_name().to_string_lossy().to_string();
        let name = if archived {
            let Some(base) = actual.strip_suffix(".retired") else {
                continue;
            };
            base.to_owned()
        } else {
            actual.clone()
        };
        if !allowed(&name) || !f.file_type()?.is_file() || import::safe(Path::new(&actual)).is_err()
        {
            continue;
        }
        let stamp = name
            .trim_end_matches(".db")
            .rsplit('-')
            .next()
            .unwrap_or_default()
            .parse::<i64>()
            .unwrap_or_default();
        let date: Option<String> = db.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%SZ',? / 1000,'unixepoch')",
            [stamp],
            |r| r.get(0),
        )?;
        let kind = if name.starts_with("scheduled-") {
            "scheduled"
        } else if name.starts_with("pre-") {
            "update"
        } else {
            "manual"
        };
        let bytes = f.metadata()?.len();
        let id = snapshot_id(db, &name, bytes)?;
        out.push(json!({"id":id,"name":name,"path":name,"time":date,"size":bytes,"type":kind}))
    }
    out.sort_by(|a, b| b["time"].as_str().cmp(&a["time"].as_str()));

    Ok(Value::Array(out))
}
pub fn due(db: &Connection) -> Result<Option<String>> {
    let days = preferences::whole(db, "backup_days")?;
    if days == 0 {
        return Ok(None);
    }
    // The first one comes when the first period is over.
    db.execute("INSERT OR IGNORE INTO task_state VALUES('backed_up',unixepoch())", [])?;
    let due=db.query_row("SELECT unixepoch()-coalesce((SELECT CAST(value AS INTEGER) FROM task_state WHERE name='backed_up'),0)>=?",[days*86400],|r|r.get::<_,bool>(0))?;
    if !due {
        return Ok(None);
    }
    prune(db, "scheduled-")?;
    let file = snapshot(db, "scheduled")?;
    db.execute(
        "INSERT OR REPLACE INTO task_state VALUES('backed_up',unixepoch())",
        [],
    )?;
    Ok(Some(file))
}

pub fn snapshot_id(db: &Connection, name: &str, bytes: u64) -> Result<i64> {
    ensure!(allowed(name), "Invalid snapshot filename");
    use rusqlite::OptionalExtension;
    if let Some(id) = db
        .prepare_cached("SELECT id FROM snapshot_catalog WHERE name=? AND bytes=?")?
        .query_row(params![name, bytes], |r| r.get(0))
        .optional()?
    {
        return Ok(id);
    }
    db.prepare_cached("INSERT INTO snapshot_catalog(name,bytes) SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM snapshot_catalog WHERE name=?1 AND bytes=?2) ON CONFLICT(name) DO UPDATE SET id=(SELECT max(id)+1 FROM snapshot_catalog),bytes=excluded.bytes")?.execute(params![name,bytes])?;
    Ok(db.query_row(
        "SELECT id FROM snapshot_catalog WHERE name=? AND bytes=?",
        params![name, bytes],
        |r| r.get(0),
    )?)
}
/// The file of a backup in the list, for the person to keep elsewhere.
pub fn file(name: &str) -> Result<fs::File> {
    ensure!(allowed(name), "Unknown backup");
    import::safe(Path::new(name))?;
    ensure!(fs::symlink_metadata(name)?.is_file(), "Unknown backup");
    Ok(fs::File::open(name)?)
}
/// Deletes a backup for good. It has to be among the deleted ones already.
pub fn erase(db: &Connection, id: i64) -> Result<String> {
    let _guard = SNAPSHOT_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Snapshot operation interrupted"))?;
    let (name, size): (String, u64) = db
        .query_row("SELECT name,bytes FROM snapshot_catalog WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))
        .context("Refresh the snapshot list")?;
    ensure!(allowed(&name), "Unrecognized snapshot");
    let file = format!("{name}.retired");
    import::safe(Path::new(&file))?;
    let meta = fs::symlink_metadata(&file).context("Refresh the snapshot list")?;
    ensure!(meta.is_file() && meta.len() == size, "Snapshot changed. Refresh first.");
    fs::remove_file(&file)?;
    Ok(format!("Deleted {name}"))
}
pub fn retire(db: &Connection, id: i64, restore: bool) -> Result<String> {
    let _guard = SNAPSHOT_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Snapshot operation interrupted"))?;
    let (name, size): (String, u64) = db
        .query_row(
            "SELECT name,bytes FROM snapshot_catalog WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("Refresh the snapshot list")?;
    ensure!(allowed(&name), "Unrecognized snapshot");
    let archived = format!("{name}.retired");
    let (src, dst) = if restore {
        (&archived, &name)
    } else {
        (&name, &archived)
    };
    import::safe(Path::new(src))?;
    let meta = fs::symlink_metadata(src)?;
    ensure!(
        meta.is_file() && meta.len() == size,
        "Snapshot changed. Refresh first."
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        ensure!(
            !Path::new(&format!("{name}{suffix}")).try_exists()?,
            "Database side files present"
        );
    }
    fs::hard_link(src, dst)
        .context("Cannot change the snapshot name. Check for an existing destination.")?;
    fs::remove_file(src).context("Both names remain. Review the two entries.")?;
    Ok(if restore {
        "Returned snapshot to backup list"
    } else {
        "Moved snapshot to retired backups"
    }
    .to_owned())
}

/// The checked copy that takes the place of the database at the restart, and whether the person asked for it on
/// the web page. An app needs to be allowed to change things until the end.
static PENDING: std::sync::Mutex<Option<(Connection, bool)>> = std::sync::Mutex::new(None);
/// Why the last restore failed.
static FAILURE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub const MAX_UPLOAD: u64 = 128 * 1024 * 1024;
pub fn upload_route(path: &str) -> bool {
    let parts = path
        .split('?')
        .next()
        .unwrap_or_default()
        .trim_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    matches!(
        parts.as_slice(),
        [
            "prowlarr", "api", "v1", "system", "backup", "restore", "upload"
        ] | [
            "radarr", "api", "v3", "system", "backup", "restore", "upload"
        ] | [
            "sonarr",
            "api",
            "v3" | "v5",
            "system",
            "backup",
            "restore",
            "upload"
        ]
    )
}
// Only read the payload. Neither the client filename nor the multipart field becomes a path.
pub fn payload<'a>(body: &'a [u8], content: &str) -> Result<&'a [u8]> {
    let mut bytes = body;
    if content
        .split(';')
        .next()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("multipart/form-data"))
    {
        let boundary = content
            .split(';')
            .find_map(|part| part.trim().strip_prefix("boundary="))
            .context("Missing upload boundary")?
            .trim_matches('"');
        ensure!(
            !boundary.is_empty()
                && boundary.len() <= 70
                && boundary.bytes().all(|b| b.is_ascii_graphic()),
            "Invalid upload boundary"
        );
        let header = format!("--{boundary}\r\n");
        let footer = format!("\r\n--{boundary}--");
        let part = body
            .strip_prefix(header.as_bytes())
            .context("Invalid multipart upload")?;
        let pos = part
            .windows(4)
            .take(8192)
            .position(|w| w == b"\r\n\r\n")
            .context("Invalid upload headers")?;
        let headers = std::str::from_utf8(&part[..pos])?.to_ascii_lowercase();
        ensure!(
            headers.contains("content-disposition: form-data") && headers.contains("filename="),
            "Expected a single file"
        );
        let part = &part[pos + 4..];
        bytes = part
            .strip_suffix(b"\r\n")
            .unwrap_or(part)
            .strip_suffix(footer.as_bytes())
            .context("Missing upload terminator")?;
    }
    ensure!(
        (bytes.starts_with(b"SQLite format 3\0") || migrate::is(bytes))
            && bytes.len() >= 512
            && bytes.len() as u64 <= MAX_UPLOAD,
        "Expected a Slayarr SQLite snapshot up to 128 MiB"
    );
    Ok(bytes)
}

fn matches_file(path: &str, bytes: &[u8]) -> Result<bool> {
    import::safe(Path::new(path))?;
    let mut file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != bytes.len() as u64 {
        return Ok(false);
    }
    let mut buf = [0u8; 32768];
    for chunk in bytes.chunks(buf.len()) {
        file.read_exact(&mut buf[..chunk.len()])?;
        if &buf[..chunk.len()] != chunk {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn upload(db: &Connection, bytes: &[u8]) -> Result<()> {
    let names = db
        .prepare("SELECT id,name FROM snapshot_catalog WHERE bytes=? ORDER BY id DESC")?
        .query_map([bytes.len()], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, name) in names {
        if allowed(&name) && matches_file(&name, bytes).unwrap_or(false) {
            return schedule_restore(db, id, Some(bytes), false);
        }
    }
    bail!("Only exact copies of registered local snapshots are accepted")
}
/// A backup that the person chose on the web page. It may come from another installation, so nothing but its
/// contents counts, and `staged_copy` accepts only the tables and triggers that Slayarr makes itself.
pub fn restore_file(db: &Connection, bytes: &[u8]) -> Result<()> {
    ensure!(!migrate::is(bytes), "This looks like a backup of Radarr or Sonarr. Use Import from Radarr or Sonarr for it.");
    ensure!(bytes.starts_with(b"SQLite format 3\0"), "This is not a backup of Slayarr");
    let _guard = SNAPSHOT_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Snapshot operation interrupted"))?;
    /// Exists only while it is read.
    struct Upload(String);
    impl Drop for Upload {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let _ = fs::remove_file(format!("{}{suffix}", self.0));
            }
        }
    }
    let upload = Upload(format!("restore-{}.tmp", stamp()?));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&upload.0)?, bytes)?;
    let src = inspect(&upload.0).map_err(|e| anyhow::anyhow!("This is not a backup of Slayarr that can be read ({e})"))?;
    stage(db, &src, true)
}
pub fn definitions(db: &Connection) -> Result<std::collections::BTreeSet<(String, String, String)>> {
    Ok(db.prepare("SELECT type,name,replace(sql,char(13),'') FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*'")?.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
}
pub fn staged_copy(src: &Connection, key: &str) -> Result<Connection> {
    let version: i64 = src.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        (4..=upgrade::VERSION).contains(&version),
        "Web restore requires schema 4 to {}",
        upgrade::VERSION
    );
    let mut candidate = Connection::open_in_memory()?;
    candidate.execute_batch("PRAGMA temp_store=MEMORY;")?;
    if version < 6 {
        candidate.execute_batch(upgrade::SCHEMA_5)?;
    } else if version < 8 {
        upgrade::install_7(&candidate, version)?;
    } else {
        upgrade::install(&candidate)?;
        if version == 8 {
            upgrade::with_one_server(&candidate)?;
        }
        if !src.prepare("SELECT 1 FROM pragma_table_info('media') WHERE name='naming_convention'")?.exists([])? {
            upgrade::without_naming(&candidate)?;
        }
    }
    let expected = definitions(&candidate)?;
    let actual = definitions(src)?;
    ensure!(
        [
            "media",
            "details",
            "settings",
            "options",
            "providers",
            "jobs",
            "commands",
            "transfers"
        ]
        .iter()
        .all(|table| actual
            .iter()
            .any(|(kind, name, _)| kind == "table" && name == table)),
        "Missing required snapshot tables"
    );
    ensure!(
        actual.is_subset(&expected),
        "Unexpected schema objects in snapshot"
    );
    rusqlite::backup::Backup::new(src, &mut candidate)?.run_to_completion(
        256,
        Duration::from_millis(1),
        None,
    )?;
    let tx = candidate.transaction()?;
    upgrade::install(&tx)?;
    tmdb::expire(&tx)?;
    tx.execute("UPDATE settings SET enabled=0,last_run=0", [])?;
    tx.execute("UPDATE commands SET status='cancelled',ended=CURRENT_TIMESTAMP,message='Cancelled during restore' WHERE status IN ('queued','started')",[])?;
    tx.execute(
        "UPDATE transfers SET status='Unconfirmed' WHERE status='Sending'",
        [],
    )?;
    tx.execute("INSERT OR REPLACE INTO options(name,value) VALUES('api_key',?),('api_write','0'),('dispatch','0')",[key])?;
    tx.execute("INSERT INTO events(note) VALUES('Snapshot restored. Scheduler, API writes and client dispatch paused.')",[])?;
    tx.commit()?;
    ensure!(
        candidate.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "Restored copy failed inspection"
    );
    Ok(candidate)
}

pub fn schedule_restore(db: &Connection, id: i64, upload: Option<&[u8]>, page: bool) -> Result<()> {
    let _guard = SNAPSHOT_LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Snapshot operation interrupted"))?;
    let (name, size): (String, u64) = db
        .query_row(
            "SELECT name,bytes FROM snapshot_catalog WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("Unknown snapshot")?;
    ensure!(
        allowed(&name) && size <= 512 * 1024 * 1024,
        "Select a registered snapshot up to 512 MiB"
    );
    import::safe(Path::new(&name))?;
    ensure!(
        fs::metadata(&name)?.len() == size,
        "Snapshot changed. Refresh the list"
    );
    if let Some(bytes) = upload {
        ensure!(matches_file(&name, bytes)?, "Snapshot changed")
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        ensure!(
            !Path::new(&format!("{name}{suffix}")).try_exists()?,
            "Expected a standalone backup"
        );
    }
    stage(db, &validate(&name)?, page)
}
/// Keeps a checked copy of the snapshot and restarts, so that nothing uses the database while it is replaced.
fn stage(db: &Connection, src: &Connection, page: bool) -> Result<()> {
    ensure!(running(), "Service is draining");
    src.execute_batch("BEGIN")?;
    let candidate = staged_copy(src, &catalog::option(db, "api_key")?)?;
    let mut pending = PENDING
        .lock()
        .map_err(|_| anyhow::anyhow!("Restore queue unavailable"))?;
    ensure!(pending.is_none(), "Restore pending");
    request_stop(RELOAD)?;
    *pending = Some((candidate, page));
    Ok(())
}
/// What became of the last restore, for the web page to ask after the restart.
pub fn outcome() -> Result<String> {
    match &*FAILURE.lock().map_err(|_| anyhow::anyhow!("Restore queue unavailable"))? {
        Some(why) => bail!("Nothing was restored • {why}"),
        None => Ok("Restored the backup".into()),
    }
}
/// Writes every row that `read` finds in one database into another with `write`.
fn copy(from: &Connection, to: &Connection, read: &str, write: &str) -> Result<()> {
    let (mut read, mut write) = (from.prepare(read)?, to.prepare(write)?);
    let width = read.column_count();
    let mut rows = read.query([])?;
    while let Some(row) = rows.next()? {
        let values = (0..width).map(|n| row.get::<_, rusqlite::types::Value>(n)).collect::<rusqlite::Result<Vec<_>>>()?;
        write.execute(rusqlite::params_from_iter(values))?;
    }
    Ok(())
}
/// Puts a waiting copy in the place of the database. If that fails, Slayarr goes on with what it had.
pub fn apply_pending(db: &mut Connection) -> Result<()> {
    let pending = PENDING.lock().map_err(|_| anyhow::anyhow!("Restore queue unavailable"))?.take();
    let Some((src, page)) = pending else {
        return Ok(());
    };
    let failure = replace(db, &src, page).err().map(|e| e.to_string());
    if let Some(why) = &failure {
        db.execute("INSERT INTO events(note) VALUES(?)", [format!("Restore failed • {why}")])?;
    }
    *FAILURE.lock().map_err(|_| anyhow::anyhow!("Restore queue unavailable"))? = failure;
    outbound::configure(db)
}
fn replace(db: &mut Connection, src: &Connection, page: bool) -> Result<()> {
    ensure!(
        catalog::option(db, "api_key")? == catalog::option(src, "api_key")?
            && (page || catalog::option(db, "api_write")? == "1"),
        "API permissions changed. Restore cancelled"
    );
    // The address belongs to this installation, too.
    src.execute("INSERT OR REPLACE INTO options(name,value) VALUES('url_base',?)", [catalog::option(db, "url_base")?])?;
    // IDs belong to this installation. A restored catalog must not recycle an old ID.
    src.execute_batch("DELETE FROM local_account; DELETE FROM sessions; DELETE FROM media_server; DELETE FROM account_links; DELETE FROM account_roles")?;
    src.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", [account::STAGE, &catalog::option(db, account::STAGE)?])?;
    // The same goes for accounts and what they may do: one that was removed or closed since stays closed.
    src.execute("UPDATE people SET enabled=0", [])?;
    copy(db, &src, "SELECT name,salt,verifier,auto,enabled FROM people", "INSERT INTO people(name,salt,verifier,auto,enabled) VALUES(?,?,?,?,?) ON CONFLICT(name) DO UPDATE SET salt=excluded.salt,verifier=excluded.verifier,auto=excluded.auto,enabled=excluded.enabled")?;
    // An account may have another number in the backup.
    copy(db, &src, "SELECT p.name,l.server,l.subject,l.admin,l.present FROM account_links l JOIN people p ON p.id=l.person", "INSERT INTO account_links(person,server,subject,admin,present) SELECT id,?2,?3,?4,?5 FROM people WHERE name=?1")?;
    copy(db, &src, "SELECT p.name,r.admin FROM account_roles r JOIN people p ON p.id=r.person", "INSERT INTO account_roles(person,admin) SELECT id,?2 FROM people WHERE name=?1")?;
    copy(db, &src, "SELECT kind,server,name,address,key,owner,newcomers,inherit FROM media_server", "INSERT INTO media_server(kind,server,name,address,key,owner,newcomers,inherit) VALUES(?,?,?,?,?,?,?,?)")?;
    requests::carry(db, &src)?;
    src.execute("DELETE FROM snapshot_catalog", [])?;
    {
        let mut read = db.prepare("SELECT id,name,bytes FROM snapshot_catalog ORDER BY id")?;
        let mut write = src.prepare("INSERT INTO snapshot_catalog(id,name,bytes) VALUES(?,?,?)")?;
        let mut rows = read.query([])?;
        while let Some(row) = rows.next()? {
            write.execute(params![
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?
            ])?;
        }
    }
    tmdb::expire(src)?;
    let saved = snapshot(db, "before-restore")?;
    rusqlite::backup::Backup::new(src, db)?
        .run_to_completion(256, Duration::from_millis(1), None)
        .with_context(|| format!("Restore failed. Previous snapshot {saved}"))?;
    Ok(())
}
