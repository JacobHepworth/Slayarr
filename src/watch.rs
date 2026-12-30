//! Slayarr's own look at open torrents: file types that have no place in one, and downloads that hang.
//! Neither exists upstream in this form.
use super::*;
use catalog::option;
use rusqlite::OptionalExtension;

/// Types that Windows, macOS, Linux or Android run or install, and archives that only malware still uses.
pub const DEFAULTS: &str = "apk, arj, bat, cmd, com, cpl, deb, dll, dmg, exe, gadget, hta, jar, js, jse, lnk, lzh, msi, msp, pif, pkg, ps1, psm1, reg, rpm, scf, scr, sh, sys, vb, vbe, vbs, wsf, wsh, zipx";
const HUNG_HOURS: i64 = 6;
/// The client may not have been watched in between, so a longer gap says little about the download.
const LONGEST_GAP: i64 = 3600;

pub fn blocking(db: &Connection) -> Result<bool> {
    Ok(option(db, "block_files")? != "0")
}
pub fn blocked(db: &Connection) -> Result<String> {
    let own = option(db, "blocked_files")?;
    Ok(if own.is_empty() { DEFAULTS.into() } else { own })
}
/// Hours without progress. Zero turns healing off.
pub fn hours(db: &Connection) -> Result<i64> {
    Ok(option(db, "hung_hours")?.parse().unwrap_or(HUNG_HOURS))
}
/// A list of file types as it is stored. An empty one stands for the defaults.
pub fn types(text: &str) -> Result<String> {
    let mut out: Vec<String> = vec![];
    for word in text.split([',', ';', ' ', '\n', '\r', '\t']) {
        let word = word.trim_start_matches('.').to_ascii_lowercase();
        if word.is_empty() || out.contains(&word) {
            continue;
        }
        ensure!(
            word.len() <= 12 && word.bytes().all(|b| b.is_ascii_alphanumeric()),
            "Enter file types such as exe, separated by commas"
        );
        ensure!(
            !matches!(
                word.as_str(),
                "3gp" | "asf" | "ass" | "avi" | "divx" | "flv" | "idx" | "img" | "iso" | "m2ts" | "m4v" | "mk3d" | "mkv" | "mov" | "mp4" | "mpeg" | "mpg"
                    | "mts" | "ogm" | "ogv" | "smi" | "srt" | "ssa" | "sub" | "sup" | "ts" | "vob" | "vtt" | "webm" | "wmv" | "wtv"
            ),
            "{word} is a video or subtitle type, so blocking it would remove good downloads"
        );
        out.push(word);
    }
    ensure!(out.len() <= 100, "Enter at most 100 file types");
    Ok(out.join(", "))
}
/// The first file of a blocked type, by its name as it can be shown.
pub fn dangerous(files: &[String], blocked: &str) -> Option<String> {
    files.iter().find_map(|path| {
        let name = path.rsplit(['/', '\\']).next()?;
        // aria2 calls the download of a magnet link's details this.
        if name.starts_with("[METADATA]") {
            return None;
        }
        // Windows ignores spaces and dots at the end.
        let (_, kind) = name.trim_end_matches([' ', '.']).rsplit_once('.')?;
        let kind = kind.to_ascii_lowercase();
        blocked.split(", ").any(|b| b == kind).then(|| {
            // Marks that reverse the direction of writing can disguise the type.
            let shown = |c: &char| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}');
            let name: Vec<char> = name.trim().chars().filter(shown).collect();
            name[name.len().saturating_sub(120)..].iter().collect()
        })
    })
}
pub fn checked(db: &Connection, job: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM download_watch WHERE job=? AND checked=1")?.exists([job])?)
}
/// The files of a torrent never change, so one look is enough until the settings change.
pub fn set_checked(db: &Connection, job: i64) -> Result<()> {
    db.execute("INSERT INTO download_watch(job,checked) VALUES(?,1) ON CONFLICT(job) DO UPDATE SET checked=1", [job])?;
    Ok(())
}
pub fn recheck(db: &Connection) -> Result<()> {
    db.execute("UPDATE download_watch SET checked=0", [])?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Hung {
    No,
    /// Found just now, and still where it was in the client's queue.
    New,
    Moved,
    /// The client would not move it.
    Kept,
    /// Moved, but the client did not let it continue yet.
    Held,
}
/// Compare a download with the last look at it. Also returns how many seconds it has been stuck.
pub fn observe(db: &Connection, job: i64, item: &client::Item) -> Result<(Hung, i64)> {
    let limit = hours(db)? * 3600;
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let last = db
        .query_row("SELECT mark,idle,seen,hung FROM download_watch WHERE job=?", [job], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?))
        })
        .optional()?;
    let (idle, state) = match last {
        Some((mark, idle, seen, state)) if limit > 0 && mark == item.mark => {
            let gap = (now - seen).clamp(0, LONGEST_GAP);
            // Waiting its turn is not hanging, but it doesn't undo it either.
            (if item.trying { idle + gap } else if state > 0 { idle } else { 0 }, state)
        }
        _ => (0, 0),
    };
    db.execute(
        "INSERT INTO download_watch(job,mark,idle,seen,hung) VALUES(?,?,?,?,?) ON CONFLICT(job) DO UPDATE SET mark=excluded.mark,idle=excluded.idle,seen=excluded.seen,hung=excluded.hung",
        params![job, item.mark, idle, now, state],
    )?;
    let hung = match state {
        1 => Hung::Moved,
        2 => Hung::Kept,
        3 => Hung::Held,
        _ if limit > 0 && item.trying && idle >= limit => Hung::New,
        _ => Hung::No,
    };
    Ok((hung, idle))
}
pub fn set_hung(db: &Connection, job: i64, hung: Hung) -> Result<()> {
    let state = match hung {
        Hung::No | Hung::New => 0,
        Hung::Moved => 1,
        Hung::Kept => 2,
        Hung::Held => 3,
    };
    db.execute("UPDATE download_watch SET hung=? WHERE job=?", [state, job])?;
    Ok(())
}
pub fn advice(hung: Hung, idle: i64) -> String {
    let hours = (idle / 3600).max(1);
    format!(
        "No progress for {hours} hour{}. {} Consider blocking this release and looking for another",
        if hours == 1 { "" } else { "s" },
        match hung {
            Hung::Moved => "Moved to the end of the client's queue.",
            Hung::Held => "Moved to the end of the client's queue, where it is still paused.",
            _ => "It could not be moved to the end of the client's queue.",
        }
    )
}
#[test]
fn dangerous_names() -> Result<()> {
    let find = |name: &str| dangerous(&["Film/film.mkv".into(), name.into()], DEFAULTS);
    for name in ["setup.exe", "a/b.mkv.SCR", "a\\b.lnk. ", "film\u{202e}vkm.exe"] {
        assert!(find(name).is_some(), "{name}");
    }
    for name in ["film.exe/film.mkv", "exe", "notes.txt", "part.r00", "film.iso", "[METADATA]film.com", ""] {
        assert!(find(name).is_none(), "{name}");
    }
    assert_eq!(find("film\u{202e}vkm.exe").as_deref(), Some("filmvkm.exe"));
    // The defaults have to pass their own check.
    assert_eq!(types(DEFAULTS)?, DEFAULTS);
    Ok(())
}
