//! Media artwork resolves through saved TMDB identities. Client URLs are never opened.
use super::*;
use rusqlite::OptionalExtension;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

/// Images of library titles, by kind and TMDB ID.
const FOLDER: &str = "MediaCover";
/// TMDB allows no copy to be kept for longer.
const LIFETIME: Duration = Duration::from_secs(180 * 86400);
/// Posters of titles that a list or a search showed and nobody added, inside FOLDER.
const SEEN: &str = "seen";
/// How much room those may take. The oldest go first.
const MAX_SEEN: u64 = 256 * 1024 * 1024;
const MAX_IMAGE: usize = 4 * 1024 * 1024;
const MAX_CACHE: usize = 32 * 1024 * 1024;
struct Image {
    key: String,
    when: Instant,
    data: Vec<u8>,
}
static CACHE: LazyLock<Mutex<VecDeque<Image>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

/// The image a route stands for, and where its copy belongs.
pub fn resolve(db: &Connection, url: &str) -> Result<(String, PathBuf)> {
    let path = url
        .split('?')
        .next()
        .unwrap_or("")
        .trim_start_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    let (app, version, id, name) = match path.as_slice() {
        [app, "api", version, "mediacover", id, name] => (app, *version, id, name),
        [app, place, id, name] if place.eq_ignore_ascii_case("mediacover") => (app, "v3", id, name),
        _ => bail!("Unknown artwork route"),
    };
    let id = id.parse::<i64>()?;
    ensure!(id > 0, "Unknown title");
    let (stem, ext) = name.rsplit_once('.').context("Expected filename")?;
    ensure!(matches!(ext, "jpg" | "png" | "gif"), "Unsupported filename");
    let (role, width) = stem.split_once('-').unwrap_or((stem, ""));
    let poster = match role {
        "poster" => true,
        "fanart" | "banner" => false,
        _ => bail!("Unknown artwork"),
    };
    let size = match width {
        "" => {
            if poster {
                "w500"
            } else {
                "w1280"
            }
        }
        _ => match width.parse::<u16>()? {
            0 => bail!("Invalid size"),
            1..=185 if poster => "w185",
            1..=342 if poster => "w342",
            1..=500 if poster => "w500",
            _ if poster => "w780",
            1..=300 => "w300",
            301..=780 => "w780",
            _ => "w1280",
        },
    };
    let sql = match (*app, version) {
        ("radarr", "v3") => {
            "SELECT CASE WHEN ?2 THEN t.poster ELSE json_extract(t.body,'$.backdrop') END,t.kind,t.tmdb FROM details d JOIN metadata t ON t.kind='movie' AND t.tmdb=d.external_id WHERE d.media_id=?1 AND d.provider='tmdb' AND d.series IS NULL"
        }
        ("sonarr", "v3" | "v5") => {
            "SELECT CASE WHEN ?2 THEN t.poster ELSE json_extract(t.body,'$.backdrop') END,t.kind,t.tmdb FROM api_ids a JOIN shows s ON s.series=a.label JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb WHERE a.domain='series' AND a.id=?1"
        }
        _ => bail!("Unknown library"),
    };
    let (path, kind, tmdb) = db
        .query_row(sql, params![id, poster], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })
        .context("No matching artwork")?;
    let leaf = path.strip_prefix('/').context("Invalid TMDB image")?;
    let (key, extension) = leaf.rsplit_once('.').context("Missing image extension")?;
    ensure!(
        !key.is_empty()
            && key.len() <= 128
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            && matches!(extension, "jpg" | "png" | "gif"),
        "Invalid TMDB image"
    );
    Ok((format!("https://image.tmdb.org/t/p/{size}/{leaf}"), place(&kind, tmdb, size, leaf)))
}

fn place(kind: &str, tmdb: i64, size: &str, leaf: &str) -> PathBuf {
    Path::new(FOLDER).join(kind).join(tmdb.to_string()).join(format!("{size}-{leaf}"))
}
fn aside(leaf: &str) -> PathBuf {
    Path::new(FOLDER).join(SEEN).join(format!("w342-{leaf}"))
}
fn fresh(file: &Path) -> bool {
    file.symlink_metadata().is_ok_and(|m| {
        m.is_file() && m.modified().is_ok_and(|at| at.elapsed().map_or(true, |age| age < LIFETIME))
    })
}
/// Keep a copy. Without one the image is only fetched again.
fn keep(file: &Path, data: &[u8]) -> Result<()> {
    fs::create_dir_all(file.parent().context("Missing image folder")?)?;
    let part = file.with_extension("partial");
    fs::write(&part, data)?;
    fs::rename(&part, file)?;
    Ok(())
}
/// Delete copies that are too old, were replaced, or belong to a title that left the library.
pub fn sweep(db: &Connection) -> Result<()> {
    let mut find = db.prepare_cached("SELECT poster,json_extract(body,'$.backdrop') FROM metadata WHERE kind=? AND tmdb=?")?;
    for kind in ["movie", "series"] {
        let Ok(titles) = fs::read_dir(Path::new(FOLDER).join(kind)) else {
            continue;
        };
        for title in titles.flatten() {
            let folder = title.path();
            let current: Vec<String> = match title.file_name().to_str().and_then(|s| s.parse::<i64>().ok()) {
                Some(tmdb) => find
                    .query_row(params![kind, tmdb], |r| {
                        Ok([r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?])
                    })
                    .optional()?
                    .into_iter()
                    .flatten()
                    .flatten()
                    .collect(),
                None => continue,
            };
            for file in fs::read_dir(&folder)?.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                let wanted = name
                    .split_once('-')
                    .is_some_and(|(_, leaf)| current.iter().any(|path| path.strip_prefix('/') == Some(leaf)));
                if !wanted || !fresh(&file.path()) {
                    fs::remove_file(file.path())?;
                }
            }
            // Only an empty folder can be removed this way.
            let _ = fs::remove_dir(&folder);
        }
    }
    let mut seen = vec![];
    for file in fs::read_dir(Path::new(FOLDER).join(SEEN)).into_iter().flatten().flatten() {
        let m = file.metadata()?;
        seen.push((m.modified()?, m.len(), file.path()));
    }
    seen.sort_by_key(|(at, ..)| std::cmp::Reverse(*at));
    let mut total = 0;
    for (_, size, file) in seen {
        total += size;
        if total > MAX_SEEN || !fresh(&file) {
            fs::remove_file(file)?;
        }
    }
    Ok(())
}
fn mime(bytes: &[u8]) -> Result<&'static str> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Ok("image/webp");
    }
    if bytes.starts_with(&[255, 216, 255]) {
        Ok("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok("image/png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Ok("image/gif")
    } else {
        bail!("Unexpected image format")
    }
}

pub fn fetch(db: &Connection, url: &str) -> Result<(Vec<u8>, &'static str)> {
    tmdb::expire(db)?;
    let (key, file) = resolve(db, url)?;
    image(db, key, Some(file))
}
/// The wide picture behind the page of a title, such as movie/12.
pub fn backdrop(db: &Connection, title: &str) -> Result<(Vec<u8>, &'static str)> {
    let (kind, id) = title.split_once('/').context("Unknown title")?;
    let app = if kind == "series" { "sonarr" } else { "radarr" };
    fetch(db, &format!("/{app}/mediacover/{}/fanart.jpg", id.parse::<i64>()?))
}
/// Where the small poster with this name belongs: with its title in the library, or aside.
fn small(db: &Connection, leaf: &str) -> Result<PathBuf> {
    let (stem, ext) = leaf.rsplit_once('.').context("Invalid poster")?;
    ensure!(
        !stem.is_empty()
            && stem.len() <= 128
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            && matches!(ext, "jpg" | "png" | "webp"),
        "Invalid poster"
    );
    tmdb::expire(db)?;
    let own = db
        .prepare_cached("SELECT kind,tmdb FROM metadata WHERE poster=? AND kind IN ('movie','series') LIMIT 1")?
        .query_row([format!("/{leaf}")], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
        .optional()?
        .map(|(kind, tmdb)| place(&kind, tmdb, "w342", leaf));
    let (Some(own), seen) = (own, aside(leaf)) else { return Ok(aside(leaf)) };
    // A title that was added takes its poster along, which stays as old as it is.
    if !fresh(&own) && fresh(&seen) && let Some(folder) = own.parent() {
        let _ = fs::create_dir_all(folder).and_then(|()| fs::rename(&seen, &own));
    }
    Ok(own)
}
fn small_url(leaf: &str) -> String {
    format!("https://image.tmdb.org/t/p/w342/{leaf}")
}
pub fn thumbnail(db: &Connection, leaf: &str) -> Result<(Vec<u8>, &'static str)> {
    let file = small(db, leaf)?;
    image(db, small_url(leaf), Some(file))
}
/// The same if there is a copy. This never asks TMDB, nor waits for an image that somebody else asked for.
pub fn saved(db: &Connection, leaf: &str) -> Result<Option<(Vec<u8>, &'static str)>> {
    let file = small(db, leaf)?;
    at_hand(&small_url(leaf), Some(&file))
}
/// The screenshot of an episode, small. It is only kept in memory, for a few hours.
pub fn still(db: &Connection, leaf: &str) -> Result<Vec<u8>> {
    let (stem, ext) = leaf.rsplit_once('.').context("Invalid image")?;
    ensure!(!stem.is_empty() && stem.len() <= 128 && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) && matches!(ext, "jpg" | "png" | "webp"), "Invalid image");
    Ok(image(db, format!("https://image.tmdb.org/t/p/w300/{leaf}"), None)?.0)
}
/// An image in full, for a file beside the media.
pub fn original(db: &Connection, leaf: &str) -> Result<Vec<u8>> {
    let (stem, ext) = leaf.rsplit_once('.').context("Invalid image")?;
    ensure!(!stem.is_empty() && stem.len() <= 128 && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) && matches!(ext, "jpg" | "png" | "webp"), "Invalid image");
    ensure!(!catalog::option(db, "tmdb")?.is_empty(), "Configure TMDB before requesting artwork");
    let data = load(&format!("https://image.tmdb.org/t/p/original/{leaf}"), "33554432")?;
    mime(&data)?;
    Ok(data)
}
/// A copy on disk or in memory.
fn at_hand(key: &str, file: Option<&Path>) -> Result<Option<(Vec<u8>, &'static str)>> {
    if let Some(file) = file
        && fresh(file)
        && let Ok(data) = fs::read(file)
        && let Ok(content) = mime(&data)
    {
        return Ok(Some((data, content)));
    }
    let mut cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("Cache unavailable"))?;
    cache.retain(|x| x.when.elapsed() < Duration::from_secs(21600));
    let Some(i) = cache.iter().position(|x| x.key == key) else { return Ok(None) };
    let hit = cache.remove(i).unwrap();
    let result = (hit.data.clone(), mime(&hit.data)?);
    cache.push_back(hit);
    Ok(Some(result))
}
fn image(db: &Connection, key: String, file: Option<PathBuf>) -> Result<(Vec<u8>, &'static str)> {
    static SERIAL: Mutex<()> = Mutex::new(());
    if let Some(hit) = at_hand(&key, file.as_deref())? {
        return Ok(hit);
    }
    // Only what TMDB has to send waits in line.
    let _guard = SERIAL
        .lock()
        .map_err(|_| anyhow::anyhow!("Image cache unavailable"))?;
    if let Some(hit) = at_hand(&key, file.as_deref())? {
        return Ok(hit);
    }
    ensure!(
        !catalog::option(db, "tmdb")?.is_empty(),
        "Configure TMDB before requesting artwork"
    );
    let data = load(&key, "4194304")?;
    ensure!(data.len() <= MAX_IMAGE, "Artwork too large");
    let content = mime(&data)?;
    if let Some(file) = &file {
        // Images on disk need no second copy in memory.
        match keep(file, &data) {
            Ok(()) => return Ok((data, content)),
            Err(e) => logs::trouble(db, &format!("Could not store artwork. {e}")),
        }
    }
    let mut cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("Cache unavailable"))?;
    cache.retain(|x| x.key != key);
    let mut bytes = cache.iter().map(|x| x.data.len()).sum::<usize>();
    while bytes + data.len() > MAX_CACHE || cache.len() >= 256 {
        if let Some(old) = cache.pop_front() {
            bytes -= old.data.len()
        } else {
            break;
        }
    }
    cache.push_back(Image {
        key,
        when: Instant::now(),
        data: data.clone(),
    });
    Ok((data, content))
}
fn load(url: &str, most: &str) -> Result<Vec<u8>> {
    outbound::run(url, || {
        Ok(outbound::command(url)
            .args(["-q", "--globoff", "--proto", "=https", "-s", "--user-agent", "Slayarr/0.3", "--max-time", "30", "--max-filesize", most, "--", url])
            .output()?)
    })
}
