//! Permissions, dates and empty folders, as the Media Management settings ask for them.
use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// The mode that a setting such as "755" stands for. The owner always keeps full access.
pub fn chmod(value: &str) -> Result<u32> {
    let mode = u32::from_str_radix(value, 8).ok().filter(|_| matches!(value.len(), 3 | 4));
    mode.filter(|mode| mode & 0o700 == 0o700)
        .context("Must contain a valid Unix permissions octal, with full access for the owner")
}
fn group(name: &str) -> Result<Option<u32>> {
    if name.is_empty() {
        return Ok(None);
    }
    if let Ok(id) = name.parse() {
        return Ok(Some(id));
    }
    let known = fs::read_to_string("/etc/group").unwrap_or_default();
    let id = known
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|row| row[0] == name)
        .and_then(|row| row.get(2)?.parse().ok());
    Ok(Some(id.with_context(|| format!("Unknown group {name}"))?))
}
/// Give new files and folders the chosen permissions. A disk that refuses does not stop the import.
pub fn permit<'a>(db: &Connection, paths: impl IntoIterator<Item = &'a Path>) -> Result<()> {
    if !preferences::flag(db, "set_permissions")? {
        return Ok(());
    }
    let mode = chmod(&preferences::text(db, "chmod_folder")?)?;
    let owner = preferences::text(db, "chown_group")?;
    for path in paths {
        // A file gets the same access, but cannot be run.
        let mode = if path.is_dir() { mode } else { mode & !0o111 };
        let result = fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(anyhow::Error::from)
            .and_then(|()| match group(&owner)? {
                Some(id) => Ok(chown(path, None, Some(id))?),
                None => Ok(()),
            });
        if let Err(e) = result {
            let note = format!("Unable to apply permissions to {}. {e}", path.display());
            db.execute("INSERT INTO events(note) SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM events WHERE note=?1)", [note])?;
        }
    }
    Ok(())
}
/// Give files the date of their release or broadcast.
fn date(db: &Connection) -> Result<()> {
    let film = match preferences::text(db, "file_date_movie")?.as_str() {
        "cinemas" => "r.cinema",
        "release" => "coalesce(r.physical,r.digital)",
        _ => "NULL",
    };
    let episode = if preferences::text(db, "file_date_episode")? == "none" { "NULL" } else { "nullif(m.air,'')" };
    let rows = db
        .prepare(&format!(
            "SELECT path,min(day) FROM (SELECT m.path,unixepoch(iif(m.kind='movie',{film},{episode})) AS day FROM media m LEFT JOIN film_release r ON r.id=m.id WHERE m.path IS NOT NULL) WHERE day IS NOT NULL GROUP BY path"
        ))?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (path, day) in rows {
        let time = UNIX_EPOCH + Duration::from_secs(day.max(0) as u64);
        // Reading and writing the date only needs an open file, and a missing one is the scan's business.
        let Ok(file) = fs::File::open(&path) else { continue };
        let same = file.metadata()?.modified()?.duration_since(UNIX_EPOCH).is_ok_and(|now| now.as_secs() / 86400 == day.max(0) as u64 / 86400);
        if !same {
            let _ = file.set_modified(time);
        }
    }
    Ok(())
}
/// Remove empty folders below this one. True when nothing is left in it.
fn prune(folder: &Path) -> Result<bool> {
    let mut empty = true;
    let Ok(entries) = fs::read_dir(folder) else { return Ok(false) };
    for entry in entries {
        let entry = entry?;
        empty &= entry.file_type()?.is_dir() && prune(&entry.path())? && fs::remove_dir(entry.path()).is_ok();
    }
    Ok(empty)
}
/// Make or remove the folders of titles without files.
fn tidy(db: &Connection) -> Result<()> {
    let base = Path::new("media");
    let delete = preferences::flag(db, "delete_empty")?;
    let make = |name| Ok::<_, anyhow::Error>(!delete && preferences::flag(db, name)?);
    let (films, series) = (make("create_movie_folders")?, make("create_series_folders")?);
    if !delete && !films && !series {
        return Ok(());
    }
    let mut homes: Vec<(PathBuf, bool)> = vec![];
    for row in db
        .prepare("SELECT id,title FROM media WHERE kind='movie'")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
    {
        let (id, title) = row?;
        homes.extend(folders::film(db, base, Some(id), &title).ok().map(|f| (f, films)));
    }
    for name in db
        .prepare("SELECT label FROM api_ids WHERE domain='series'")?
        .query_map([], |r| r.get::<_, String>(0))?
    {
        homes.extend(folders::series(db, base, &name?).ok().map(|f| (f, series)));
    }
    for (home, make) in homes {
        let root = folders::root_of(db, base, &home)?;
        if home == root || !root.is_dir() {
            continue;
        }
        if home.is_dir() {
            if delete && import::safe(&home).is_ok() && prune(&home)? {
                let _ = fs::remove_dir(&home);
            }
        } else if make && fs::read_dir(&root).is_ok_and(|mut all| all.next().is_some()) {
            // An empty root may be a drive that is not connected.
            let missing = folders::missing(&home)?;
            folders::create(&missing)?;
            permit(db, missing.iter().map(PathBuf::as_path))?;
        }
    }
    Ok(())
}
/// What follows every scan.
pub fn settle(db: &Connection) -> Result<()> {
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    date(db)?;
    tidy(db)
}
#[test]
fn folder_modes() {
    assert_eq!(chmod("755").unwrap(), 0o755);
    assert_eq!(chmod("2775").unwrap(), 0o2775);
    for wrong in ["", "75", "855", "555", "rwx", "77777"] {
        assert!(chmod(wrong).is_err(), "{wrong}");
    }
}
