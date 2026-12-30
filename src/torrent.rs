//! Torrent files, magnet links and NZB files, fetched with the settings of their indexer before a client gets them.
use super::*;
use indexer::Ask;
use rusqlite::OptionalExtension;

/// What a download client is given.
pub enum Payload {
    Nzb(Vec<u8>),
    Magnet(String),
    File(Vec<u8>),
}
pub struct Fetched {
    pub payload: Payload,
    /// In capital letters.
    pub hash: String,
}
/// The release is not wanted after all. Its job is closed, and another release may be searched for.
#[derive(Debug)]
pub struct Dropped {
    pub reason: String,
    /// Put it on the blocklist.
    pub block: bool,
}
fn dropped(reason: impl Into<String>, block: bool) -> anyhow::Error {
    Dropped { reason: reason.into(), block }.into()
}
impl std::fmt::Display for Dropped {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}
impl std::error::Error for Dropped {}
/// The indexer sent an error in place of the file, such as a used-up limit. The release may be had later.
#[derive(Debug)]
pub struct Faulty(String);
impl std::fmt::Display for Faulty {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Faulty {}

/// One value of a torrent file: where its content lies, and the parts of a list or dictionary.
struct Node {
    from: usize,
    to: usize,
    text: Option<(usize, usize)>,
    parts: Vec<Node>,
}
fn node(data: &[u8], at: usize, depth: usize) -> Result<Node> {
    ensure!(depth < 40, "Invalid torrent file");
    let bad = || anyhow::anyhow!("Invalid torrent file");
    match *data.get(at).ok_or_else(bad)? {
        b'i' => {
            let end = data[at..].iter().take(24).position(|b| *b == b'e').ok_or_else(bad)?;
            Ok(Node { from: at, to: at + end + 1, text: None, parts: vec![] })
        }
        b'l' | b'd' => {
            let mut parts = vec![];
            let mut next = at + 1;
            while *data.get(next).ok_or_else(bad)? != b'e' {
                let part = node(data, next, depth + 1)?;
                next = part.to;
                parts.push(part);
            }
            ensure!(data[at] == b'l' || parts.len().is_multiple_of(2), "Invalid torrent file");
            Ok(Node { from: at, to: next + 1, text: None, parts })
        }
        b'0'..=b'9' => {
            let end = at + data[at..].iter().take(12).position(|b| *b == b':').ok_or_else(bad)?;
            let size: usize = std::str::from_utf8(&data[at..end])?.parse().map_err(|_| bad())?;
            let to = (end + 1).checked_add(size).filter(|to| *to <= data.len()).ok_or_else(bad)?;
            Ok(Node { from: at, to, text: Some((end + 1, to)), parts: vec![] })
        }
        _ => Err(bad()),
    }
}
impl Node {
    fn bytes<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        self.text.map_or(&[], |(from, to)| &data[from..to])
    }
    fn get(&self, data: &[u8], key: &str) -> Option<&Node> {
        self.parts.chunks_exact(2).find(|p| p[0].bytes(data) == key.as_bytes()).map(|p| &p[1])
    }
}
fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02X}")).collect()
}
/// The hash of a torrent file. Fails for anything else, such as a sign-in page.
pub fn hash(data: &[u8]) -> Result<String> {
    let root = node(data, 0, 0)?;
    let info = root.get(data, "info").filter(|n| !n.parts.is_empty()).context("Invalid torrent file")?;
    ensure!(info.get(data, "name").is_some(), "Invalid torrent file");
    // Only torrents of the second version have no pieces here.
    let kind = if info.get(data, "pieces").is_some() { &ring::digest::SHA1_FOR_LEGACY_USE_ONLY } else { &ring::digest::SHA256 };
    Ok(hex(ring::digest::digest(kind, &data[info.from..info.to]).as_ref()))
}
/// The name of a torrent, which is that of its folder or only file.
pub fn title(data: &[u8]) -> Option<String> {
    let root = node(data, 0, 0).ok()?;
    let name = root.get(data, "info")?.get(data, "name")?;
    Some(String::from_utf8_lossy(name.bytes(data)).into_owned())
}
/// The files in a torrent.
fn names(data: &[u8]) -> Result<Vec<String>> {
    let root = node(data, 0, 0)?;
    let info = root.get(data, "info").context("Invalid torrent file")?;
    let text = |n: &Node| String::from_utf8_lossy(n.bytes(data)).into_owned();
    if let Some(files) = info.get(data, "files") {
        return Ok(files.parts.iter().filter_map(|f| f.get(data, "path")?.parts.last().map(text)).collect());
    }
    // In the second version, files are the names whose only entry is an empty one.
    fn walk(tree: &Node, data: &[u8], out: &mut Vec<String>) {
        for pair in tree.parts.chunks_exact(2) {
            if pair[1].get(data, "").is_some() {
                out.push(String::from_utf8_lossy(pair[0].bytes(data)).into_owned());
            } else {
                walk(&pair[1], data, out);
            }
        }
    }
    let mut out = vec![];
    if let Some(tree) = info.get(data, "file tree") {
        walk(tree, data, &mut out);
    } else {
        out.extend(info.get(data, "name").map(text));
    }
    Ok(out)
}
/// Why the files of a torrent are not wanted, by the kinds its indexer refuses.
fn unwanted(db: &Connection, s: &trackers::Settings, data: &[u8]) -> Result<Option<String>> {
    if !s.on("rejectTorrentFilesWithBlockedExtensionsWhileGrabbing") {
        return Ok(None);
    }
    let kinds = s.list("failDownloads");
    let names = names(data)?;
    let chosen = catalog::option(db, "rejected_extensions")?;
    let mut lines = vec![];
    let mut seen: Vec<String> = vec![];
    for (kind, label) in [
        (files::DANGEROUS, "Found potentially dangerous files with extensions"),
        (files::EXECUTABLE, "Found executables with extensions"),
        (files::REJECTED, "Found files with user defined rejected extensions"),
    ] {
        if !kinds.contains(&kind) {
            continue;
        }
        let mut found = files::flagged(names.iter().map(String::as_str), kind, &chosen);
        found.retain(|e| !seen.iter().any(|s| s.eq_ignore_ascii_case(e)));
        if !found.is_empty() {
            lines.push(format!("{label}: {}", found.join(", ")));
            seen.extend(found);
        }
    }
    Ok((!lines.is_empty()).then(|| format!("Caution:\n{}", lines.join("\n"))))
}
/// The hash a magnet link names, in capital letters.
pub fn magnet(url: &str) -> Option<String> {
    let query = url.strip_prefix("magnet:?")?;
    let mut topics = form_urlencoded::parse(query.as_bytes()).filter(|(k, _)| k == "xt" || k.starts_with("xt.")).map(|(_, v)| v.into_owned()).collect::<Vec<_>>();
    // The first version goes first, as upstream.
    topics.sort_by_key(|t| !t.starts_with("urn:btih:"));
    topics.iter().find_map(|topic| {
        let full = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit()).then(|| s.to_ascii_uppercase());
        if let Some(hash) = topic.strip_prefix("urn:btih:") {
            return match hash.len() {
                40 => full(hash),
                32 => base32(hash),
                _ => None,
            };
        }
        let hash = topic.strip_prefix("urn:btmh:1220")?;
        if hash.len() == 64 { full(hash) } else { None }
    })
}
fn base32(text: &str) -> Option<String> {
    let mut out = vec![];
    let (mut held, mut bits) = (0u32, 0);
    for b in text.to_ascii_uppercase().bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'2'..=b'7' => b - b'2' + 26,
            _ => return None,
        };
        held = held << 5 | u32::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(hex(&out))
}
enum Got {
    Magnet(String),
    Data(Vec<u8>),
}
/// Get what a link leads to. The indexer's own headers stay with the site they were meant for.
fn fetch(db: &Connection, source: &str, link: &str, usenet: bool) -> Result<Got> {
    if !usenet && let Some(tracker) = site::load(db, source)? {
        let found = tracker.payload(link);
        site::keep_session(db, source)?;
        return match found {
            Ok(site::Payload::File(data)) => Ok(Got::Data(data)),
            Ok(site::Payload::Link(link)) if link.starts_with("magnet:") => Ok(Got::Magnet(link)),
            Ok(site::Payload::Link(_)) => bail!("The release is not a torrent"),
            Err(e) if e.is::<outbound::Gone>() => Err(dropped("The release is no longer available on the indexer", false)),
            Err(e) => Err(e.context("Downloading torrent failed")),
        };
    }
    let settings = trackers::settings(db, source)?;
    let port = indexer_proxy::port(db, source)?;
    let mut url = link.to_owned();
    for _ in 0..10 {
        if !usenet && url.starts_with("magnet:") {
            return Ok(Got::Magnet(url));
        }
        let mut headers = vec![];
        if !usenet {
            headers.push(("Accept", "application/x-bittorrent".to_owned()));
        }
        if let Some(s) = &settings
            && trackers::host(&url) == trackers::host(link)
        {
            headers.extend(s.download_headers(&url));
        }
        trackers::wait_for(&trackers::host(&url), 2);
        match indexer::send(port, &Ask { url: url.clone(), headers, most: 64 << 20, ..Ask::default() }) {
            Ok(data) => return Ok(Got::Data(data)),
            Err(e) => match e.downcast::<outbound::Moved>() {
                Ok(to) => url = trackers::absolute(&url, &to.0),
                Err(e) if e.is::<outbound::Gone>() => {
                    return Err(dropped("The release is no longer available on the indexer", false));
                }
                Err(e) => return Err(e.context(if usenet { "Downloading nzb failed" } else { "Downloading torrent failed" })),
            },
        }
    }
    bail!("The release's link is redirected too often")
}
/// Fetch the NZB file of a queued job.
pub fn nzb(db: &Connection, job: i64, link: &str) -> Result<Payload> {
    let Got::Data(data) = fetch(db, &source_of(db, job)?, link, true)? else {
        bail!("Invalid NZB link");
    };
    check_nzb(&data)?;
    Ok(Payload::Nzb(data))
}
fn check_nzb(data: &[u8]) -> Result<()> {
    let bad = |why: String| dropped(format!("Invalid NZB: {why}"), false);
    let text = String::from_utf8_lossy(data);
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let xml = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}'), options).map_err(|_| bad("Unable to parse".into()))?;
    let root = xml.root_element();
    let name = root.tag_name().name();
    if name == "error"
        && let (Some(code), Some(text)) = (root.attribute("code"), root.attribute("description"))
    {
        let short = |s: &str| s.chars().filter(|c| !c.is_control()).take(200).collect::<String>();
        return Err(Faulty(format!("Invalid NZB: Contains indexer error: {} - {}", short(code), short(text))).into());
    }
    if name != "nzb" {
        return Err(bad(format!("Unexpected root element. Expected 'nzb' found '{name}'")));
    }
    let space = root.tag_name().namespace();
    if !root.children().any(|n| n.tag_name().name() == "file" && n.tag_name().namespace() == space) {
        return Err(bad("No files".into()));
    }
    Ok(())
}
fn source_of(db: &Connection, job: i64) -> Result<String> {
    Ok(db
        .prepare_cached("SELECT source FROM automation_jobs WHERE job=?")?
        .query_row([job], |r| r.get(0))
        .optional()?
        .unwrap_or_default())
}
/// Fetch the torrent of a queued job and check it against the blocklist.
pub fn prepare(db: &Connection, job: i64, link: &str) -> Result<Fetched> {
    let source = source_of(db, job)?;
    let found = match fetch(db, &source, link, false)? {
        Got::Magnet(link) => Fetched { hash: magnet(&link).context("Failed to parse magnet link")?, payload: Payload::Magnet(link) },
        Got::Data(data) => Fetched { hash: hash(&data)?, payload: Payload::File(data) },
    };
    let settings = trackers::settings(db, &source)?;
    let known: bool = db.prepare_cached("SELECT 1 FROM job_hash WHERE job=?")?.exists([job])?;
    if !known {
        remember(db, job, Some(&found.hash))?;
        if repeated(db, job, &found.hash, settings.as_ref())? {
            return Err(dropped("Release previously added to blocklist", false));
        }
    }
    if let (Payload::File(data), Some(s)) = (&found.payload, &settings)
        && let Some(reason) = unwanted(db, s, data)?
    {
        return Err(dropped(reason, true));
    }
    Ok(found)
}
/// Whether a torrent whose hash only showed now was blocklisted before.
fn repeated(db: &Connection, job: i64, hash: &str, settings: Option<&trackers::Settings>) -> Result<bool> {
    // Only now the hash is known. A person who chose the release has seen it.
    let interactive = db
        .prepare_cached("SELECT 1 FROM release_flags WHERE job=? AND body LIKE 'interactive|%'")?
        .exists([job])?;
    let strict = settings.is_some_and(|s| s.on("rejectBlocklistedTorrentHashesWhileGrabbing"));
    Ok(strict
        && !interactive
        && db
            .prepare_cached("SELECT 1 FROM job_media g JOIN job_media o ON o.media_id=g.media_id JOIN jobs j ON j.id=o.job AND j.state='Blocked' JOIN job_hash h ON h.job=j.id AND h.hash=?2 WHERE g.job=?1")?
            .exists(params![job, hash])?)
}
pub fn remember(db: &Connection, job: i64, hash: Option<&str>) -> Result<()> {
    if let Some(hash) = hash.map(str::trim).filter(|h| !h.is_empty()) {
        db.execute("INSERT OR REPLACE INTO job_hash(job,hash) VALUES(?,?)", params![job, hash.to_ascii_uppercase()])?;
    }
    Ok(())
}
/// The seeding goal of a release: ratio and minutes. Season packs can have one of their own.
pub fn goal(db: &Connection, job: i64, title: &str) -> Result<(Option<f64>, Option<i64>)> {
    let Some(source) = db
        .prepare_cached("SELECT source FROM automation_jobs WHERE job=?")?
        .query_row([job], |r| r.get::<_, String>(0))
        .optional()?
    else {
        return Ok((None, None));
    };
    if let Some(s) = trackers::settings(db, &source)?
        && s.whole("seedCriteria.seasonPackSeedGoal") == Some(1)
        && episode::read(title).is_some_and(|i| i.full)
    {
        return Ok((s.ratio("seedCriteria.seasonPackSeedRatio"), s.whole("seedCriteria.seasonPackSeedTime")));
    }
    Ok(db
        .prepare_cached("SELECT ratio,minutes FROM seed_goals WHERE source=?")?
        .query_row([source], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or((None, None)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hashes_of_files_and_links() {
        let info = b"d4:name1:a12:piece lengthi1e6:pieces0:e";
        let file = [b"d8:announce1:x4:info".as_slice(), info, b"e"].concat();
        assert_eq!(hash(&file).unwrap(), hex(ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, info).as_ref()));
        for bad in [b"<html>".as_slice(), b"d4:infod4:name", b"d4:info999999999:e", b"i1e", b"d4:info1:ae", b""] {
            assert!(hash(bad).is_err());
        }
        let full = "0123456789ABCDEF0123456789ABCDEF01234567";
        assert_eq!(magnet(&format!("magnet:?dn=a&xt=urn:btih:{}", full.to_lowercase())).as_deref(), Some(full));
        assert_eq!(magnet("magnet:?xt=urn:btih:AERUKZ4JVPG66AJDIVTYTK6N54ASGRLH").as_deref(), Some(full));
        assert_eq!(magnet("magnet:?xt=example"), None);
    }
}
