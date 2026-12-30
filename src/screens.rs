//! Looks for the screenshot that TMDB has of an episode in the video that is about to be imported. One without it
//! waits for a person. This only compares brightness, point by point: TMDB's pictures may not go into an AI model,
//! so they never reach the classifier of nudity.rs. Upstream has nothing like it.
use super::*;
use nudity::Verdict;
use rusqlite::OptionalExtension;
use std::{ffi::OsString, path::Path, time::Duration};

/// Size to which pictures are reduced before they are compared.
const WIDTH: usize = 64;
const HEIGHT: usize = 36;
const SIZE: usize = WIDTH * HEIGHT;
/// How alike two pictures have to be, where 1 is the same picture.
const ALIKE: f32 = 0.92;
const LIMIT: Duration = Duration::from_secs(1800);

pub fn on(db: &Connection) -> Result<bool> {
    Ok(catalog::option(db, "screen_check")? == "1")
}
/// The names of the screenshots of these episodes at TMDB. Films have none.
fn stills(db: &Connection, mids: &[i64]) -> Result<Vec<String>> {
    Ok(db
        .prepare_cached("SELECT still FROM episode_extra WHERE still<>'' AND media_id IN (SELECT value FROM json_each(?)) ORDER BY media_id")?
        .query_map([json!(mids).to_string()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Changes with the file and with the screenshots. Only a hash is kept of these, so that nothing of TMDB outlasts its time.
fn stamp(path: &Path, stills: &[String]) -> Result<String> {
    let hash = ring::digest::digest(&ring::digest::SHA256, json!(stills).to_string().as_bytes());
    let hash: String = hash.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{} {hash}", probe::stamp(path)?))
}
/// What is known about a file. One that was not compared yet is put on the list for that.
pub fn verdict(db: &Connection, path: &Path, mids: &[i64]) -> Result<Verdict> {
    if !on(db)? {
        return Ok(Verdict::Clear);
    }
    let stills = stills(db, mids)?;
    if stills.is_empty() {
        return Ok(Verdict::Clear);
    }
    let (name, stamp) = (path.to_string_lossy(), stamp(path, &stills)?);
    let known = db
        .prepare_cached("SELECT done,compared,found,problem FROM screen_checks WHERE path=? AND stamp=?")?
        .query_row(params![name, stamp], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, i64>(1)?, r.get::<_, bool>(2)?, r.get::<_, String>(3)?)))
        .optional()?;
    Ok(match known {
        None => {
            db.prepare_cached("INSERT OR REPLACE INTO screen_checks(path,stamp,episodes) VALUES(?,?,?)")?.execute(params![name, stamp, json!(mids).to_string()])?;
            Verdict::Waiting
        }
        Some((false, ..)) => Verdict::Waiting,
        Some((_, _, _, problem)) if !problem.is_empty() => Verdict::Held(format!("Screenshots could not be compared: {problem}")),
        Some((_, compared, false, _)) if compared > 0 => Verdict::Held("The screenshot of this episode was not found in the video".into()),
        _ => Verdict::Clear,
    })
}

/// Differences from the average, so that brighter and darker copies count as the same. A plain picture says nothing.
fn pattern(picture: &[f32]) -> Option<Vec<f32>> {
    let mean = picture.iter().sum::<f32>() / picture.len() as f32;
    let length = picture.iter().map(|v| (v - mean).powi(2)).sum::<f32>().sqrt();
    (length / (picture.len() as f32).sqrt() >= 6.0).then(|| picture.iter().map(|v| (v - mean) / length).collect())
}
/// The picture without black bars, stretched to the same size.
fn trimmed(picture: &[u8]) -> Vec<f32> {
    let lit = |x: usize, y: usize| picture[y * WIDTH + x] > 32;
    let rows: Vec<_> = (0..HEIGHT).filter(|y| (0..WIDTH).any(|x| lit(x, *y))).collect();
    let columns: Vec<_> = (0..WIDTH).filter(|x| (0..HEIGHT).any(|y| lit(*x, y))).collect();
    let (Some(top), Some(left)) = (rows.first(), columns.first()) else { return picture.iter().map(|v| f32::from(*v)).collect() };
    let (high, wide) = (rows[rows.len() - 1] - top, columns[columns.len() - 1] - left);
    (0..SIZE)
        .map(|n| {
            let y = (n / WIDTH) as f32 * high as f32 / (HEIGHT - 1) as f32;
            let x = (n % WIDTH) as f32 * wide as f32 / (WIDTH - 1) as f32;
            let (y0, x0) = (y as usize, x as usize);
            let at = |dy: usize, dx: usize| f32::from(picture[(top + (y0 + dy).min(high)) * WIDTH + left + (x0 + dx).min(wide)]);
            let (fy, fx) = (y - y0 as f32, x - x0 as f32);
            (at(0, 0) * (1.0 - fx) + at(0, 1) * fx) * (1.0 - fy) + (at(1, 0) * (1.0 - fx) + at(1, 1) * fx) * fy
        })
        .collect()
}
/// As it is, and without black bars, which a video and its screenshot need not share.
type Look = [Option<Vec<f32>>; 2];
fn look(picture: &[u8]) -> Look {
    [pattern(&picture.iter().map(|v| f32::from(*v)).collect::<Vec<_>>()), pattern(&trimmed(picture))]
}
fn alike(a: &Look, b: &Look) -> bool {
    a.iter().zip(b).any(|pair| matches!(pair, (Some(a), Some(b)) if a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>() >= ALIKE))
}
/// Whether one of the screenshots is among the pictures of the video. `every` looks twice a second, and otherwise
/// only at the pictures that are stored in full, which takes a fraction of the time.
fn search(path: &Path, wanted: &[Look], every: bool) -> Result<Option<bool>> {
    let mut file = OsString::from("file:");
    file.push(path);
    let scale = format!("{}scale={WIDTH}:{HEIGHT}:flags=area", if every { "fps=2," } else { "" });
    let mut args: Vec<OsString> = ["-skip_frame", if every { "noref" } else { "nokey" }, "-i"].map(OsString::from).into();
    args.push(file);
    args.extend(["-map", "0:V:0", "-vf", &scale, "-fps_mode", if every { "cfr" } else { "passthrough" }, "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"].map(OsString::from));
    let pictures = nudity::ffmpeg(&args, vec![], 256 << 20, LIMIT)?;
    let mut frames = pictures.chunks_exact(SIZE).peekable();
    if frames.peek().is_none() {
        return Ok(None);
    }
    Ok(Some(frames.any(|frame| { let own = look(frame); wanted.iter().any(|w| alike(w, &own)) })))
}
/// How many screenshots say something, and whether the video has one of them. Nothing when the service stops.
fn compare(db: &Connection, path: &Path, stills: &[String]) -> Result<Option<(i64, bool)>> {
    let mut wanted = vec![];
    for still in stills {
        let data = match covers::still(db, still.trim_start_matches('/')) {
            Ok(data) => data,
            // Without a screenshot there is nothing to compare, which says nothing against the file.
            Err(e) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("The screenshot for {name} could not be fetched, so it was not compared. {}", logs::redact(&e.to_string()))])?;
                continue;
            }
        };
        let scale = format!("scale={WIDTH}:{HEIGHT}:flags=area");
        let args = ["-i", "pipe:0", "-frames:v", "1", "-vf", &scale, "-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"].map(OsString::from);
        let picture = nudity::ffmpeg(&args, data, SIZE as u64, Duration::from_secs(60))?;
        if picture.len() == SIZE {
            let own = look(&picture);
            if own.iter().any(Option::is_some) {
                wanted.push(own);
            }
        }
    }
    if wanted.is_empty() {
        return Ok(Some((0, false)));
    }
    let mut found = search(path, &wanted, false)?;
    if found != Some(true) && running() {
        found = search(path, &wanted, true)?;
    }
    if !running() {
        return Ok(None);
    }
    Ok(Some((wanted.len() as i64, found.context("The video can't be read")?)))
}
/// Compare every file on the list.
pub fn work(db: &Connection) -> Result<()> {
    loop {
        let next: Option<(String, String, String)> = db
            .prepare_cached("SELECT path,stamp,episodes FROM screen_checks WHERE done=0 LIMIT 1")?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((file, was, episodes)) = next else { return Ok(()) };
        let path = Path::new(&file);
        let stills = stills(db, &serde_json::from_str::<Vec<i64>>(&episodes)?)?;
        // It changed or went away since. The next import puts it on the list again.
        if !on(db)? || stamp(path, &stills).ok().as_ref() != Some(&was) {
            db.execute("DELETE FROM screen_checks WHERE path=? AND stamp=?", [&file, &was])?;
            continue;
        }
        let (compared, found, problem) = match compare(db, path, &stills) {
            Ok(None) => return Ok(()),
            Ok(Some((compared, found))) => (compared, found, String::new()),
            Err(e) => (0, false, logs::redact(&e.to_string())),
        };
        db.execute("UPDATE screen_checks SET done=1,compared=?,found=?,problem=? WHERE path=? AND stamp=?", params![compared, found, problem, file, was])?;
        for path in db.prepare("SELECT path FROM screen_checks WHERE done=1")?.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
            if !Path::new(&path).exists() {
                db.execute("DELETE FROM screen_checks WHERE path=?", [path])?;
            }
        }
    }
}

#[test]
fn pictures_are_compared_by_their_pattern() {
    // Two unlike scenes, of blocks with made up brightness.
    let scene = |seed: usize| -> Vec<u8> { (0..SIZE).map(|n| (((n / WIDTH / 6) * 7 + (n % WIDTH / 8) * 13 + 5) * seed % 180 + 50) as u8).collect() };
    let (one, other) = (scene(31), scene(97));
    assert!(alike(&look(&one), &look(&one)) && !alike(&look(&one), &look(&other)));
    let darker: Vec<u8> = one.iter().map(|v| v / 2 + 20).collect();
    assert!(alike(&look(&one), &look(&darker)));
    // The same scene between black bars.
    let barred: Vec<u8> = (0..SIZE)
        .map(|n| match n / WIDTH {
            y @ 5..31 => one[((y - 5) * (HEIGHT - 1) + 12) / 25 * WIDTH + n % WIDTH],
            _ => 16,
        })
        .collect();
    assert!(alike(&look(&one), &look(&barred)));
    // Black or plain pictures match nothing, not even each other.
    assert!(!alike(&look(&[0; SIZE]), &look(&[0; SIZE])) && !alike(&look(&[120; SIZE]), &look(&one)));
}
