//! Indexers with settings of their own: Prowlarr's named Newznab services, the built-in trackers,
//! and trackers described by a definition file that the person imported.
use super::*;
use rusqlite::OptionalExtension;
use std::io::Write;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

/// Newznab and Torznab services Prowlarr offers by name. The address can be changed.
const SERVICES: &[(&str, &str, &str, &str)] = &[
    ("NZBgeek", "https://api.nzbgeek.info", "/api", "usenet"),
    ("abNZB", "https://abnzb.com", "/api", "usenet"),
    ("altHUB", "https://api.althub.co.za", "/api", "usenet"),
    ("AnimeTosho (Usenet)", "https://feed.animetosho.org", "/api", "usenet"),
    ("DOGnzb", "https://api.dognzb.cr", "/api", "usenet"),
    ("DrunkenSlug", "https://drunkenslug.com", "/api", "usenet"),
    ("GingaDADDY", "https://www.gingadaddy.com", "/api", "usenet"),
    ("Miatrix", "https://www.miatrix.com", "/api", "usenet"),
    ("Newz69", "https://newz69.keagaming.com", "/api", "usenet"),
    ("NinjaCentral", "https://ninjacentral.co.za", "/api", "usenet"),
    ("Nzb.life", "https://api.nzb.life", "/api", "usenet"),
    ("NZBCat", "https://nzb.cat", "/api", "usenet"),
    ("NZBFinder", "https://nzbfinder.ws", "/api", "usenet"),
    ("NZBNDX", "https://www.nzbndx.com", "/api", "usenet"),
    ("NzbNoob", "https://www.nzbnoob.com", "/api", "usenet"),
    ("nzbplanet.net", "https://api.nzbplanet.net", "/api", "usenet"),
    ("NZBStars", "https://nzbstars.com", "/api", "usenet"),
    ("OZnzb", "https://api.oznzb.com", "/api", "usenet"),
    ("SimplyNZBs", "https://simplynzbs.com", "/api", "usenet"),
    ("SpotNZB", "https://spotnzb.xyz", "/api", "usenet"),
    ("Tabula Rasa", "https://www.tabula-rasa.pw", "/api/v1/api", "usenet"),
    ("VeryCouch LazyMuch", "https://api.verycouch.com", "/api", "usenet"),
    ("Generic Newznab", "", "/api", "usenet"),
    ("AnimeTosho", "https://feed.animetosho.org", "/api", "torrent"),
    ("MoreThanTV", "https://www.morethantv.me", "/api/torznab", "torrent"),
    ("Generic Torznab", "", "/api", "torrent"),
];
pub const AGENT: &str = concat!("Slayarr/", env!("CARGO_PKG_VERSION"));

/// A saved indexer, ready to be asked. It holds no database connection, so searches can run side by side.
pub struct Source {
    pub name: String,
    pub base: String,
    pub settings: Value,
    pub port: Option<u16>,
    /// Counts the queries of a search. Signing in and downloads aren't any.
    pub budget: std::sync::Arc<limits::Budget>,
    engine: Engine,
}
enum Engine {
    Definition(Box<cardigann::Definition>),
    Native(&'static api_trackers::Tracker),
}
/// What a torrent client is given.
pub enum Payload {
    Link(String),
    File(Vec<u8>),
}
impl Source {
    pub fn text(&self, key: &str) -> &str {
        self.settings[key].as_str().unwrap_or_default().trim()
    }
    /// Results per page. Nothing for trackers that send everything at once.
    pub fn page_size(&self) -> usize {
        match &self.engine {
            Engine::Definition(d) => d.page_size(),
            Engine::Native(t) => api_trackers::page_size(t),
        }
    }
    /// The releases found, and whether the page was full, so that another may follow.
    pub fn search(&self, f: &Fields) -> Result<(Vec<Value>, bool)> {
        match &self.engine {
            Engine::Definition(d) => cardigann::search(self, d, f),
            Engine::Native(t) => api_trackers::search(self, t, f),
        }
    }
    pub fn payload(&self, link: &str) -> Result<Payload> {
        if link.starts_with("magnet:") {
            return Ok(Payload::Link(link.to_owned()));
        }
        match &self.engine {
            Engine::Definition(d) => cardigann::download(self, d, link),
            Engine::Native(t) if t.usenet => Ok(Payload::Link(link.to_owned())),
            Engine::Native(t) => self.torrent(&Ask {
                headers: api_trackers::headers(self, t)?,
                ..Ask::get(link)
            }),
        }
    }
    /// Fetches a torrent file. Some trackers answer with a redirect to a magnet link instead.
    pub fn torrent(&self, ask: &Ask) -> Result<Payload> {
        let reply = self.send(ask)?;
        if let Some(to) = reply.header("location").filter(|l| l.starts_with("magnet:")) {
            return Ok(Payload::Link(to.to_owned()));
        }
        let b = &reply.body;
        ensure!(
            b.starts_with(b"d") && b.trim_ascii_end().ends_with(b"e") && b.windows(6).any(|w| w == b"4:info"),
            "{} did not return a torrent file. Check its settings and your account.",
            self.name
        );
        Ok(Payload::File(reply.body))
    }
    /// One exchange with the tracker. Redirects are followed on request, with the session's cookies.
    pub fn send(&self, ask: &Ask) -> Result<Reply> {
        let mut ask = ask.clone();
        for _ in 0..6 {
            let reply = self.once(&ask)?;
            let Some(to) = reply.redirect().filter(|to| ask.follow && !to.starts_with("magnet:")) else {
                return Ok(reply);
            };
            if reply.status != 307 && reply.status != 308 {
                ask.body = None;
            }
            ask.url = to;
        }
        bail!("Too many redirects")
    }
    fn once(&self, ask: &Ask) -> Result<Reply> {
        let url = clean_url(&ask.url);
        ensure!(url.starts_with("http://") || url.starts_with("https://"), "Unsupported address");
        let mut config = format!("url = {}\nuser-agent = {}\n", quote(&url)?, quote(AGENT)?);
        let site = host(&url);
        // Cookies and keys only go to the tracker itself, never to a site it links to.
        if related(&site, &host(&self.base)) {
            for (name, value) in &ask.headers {
                let own = if name.eq_ignore_ascii_case("user-agent") { "user-agent" } else { "header" };
                let line = if own == "header" { format!("{name}: {value}") } else { value.clone() };
                config += &format!("{own} = {}\n", quote(&line)?);
            }
            let mut cookies = self.cookies();
            cookies.retain(|(k, _)| !k.starts_with("slayarr_"));
            if !cookies.is_empty() {
                let line = cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
                config += &format!("header = {}\n", quote(&format!("Cookie: {line}"))?);
            }
        }
        if let Some(body) = &ask.body {
            config += &format!("data-raw = {}\n", quote(body)?);
        }
        let mut curl = outbound::command(&url);
        if let Some(port) = self.port {
            ensure!(port != 0 && Some(port) != PORT.get().copied(), "Invalid proxy port");
            curl.args(["--proxy", &format!("http://127.0.0.1:{port}"), "--noproxy", ""]);
        }
        let mut raw = vec![];
        let result = outbound::run(&url, || {
            let mut p = curl
                .args([
                    "--globoff", "--proto", "=http,https", "-sS", "--compressed", "--max-time", "30", "--max-filesize", "16777216",
                    "--config", "-",
                ])
                .stdin(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .spawn()?;
            p.stdin.take().unwrap().write_all(config.as_bytes())?;
            let out = p.wait_with_output()?;
            raw.clone_from(&out.stdout);
            Ok(out)
        });
        let reply = Reply::parse(&raw, &url);
        let reply = match (result, reply) {
            (Ok(_), reply) => reply?,
            (Err(_), Ok(reply)) if (300..400).contains(&reply.status) => reply,
            (Err(e), reply) => {
                // The session may have ended, so the next attempt signs in again.
                if reply.is_ok_and(|r| matches!(r.status, 401 | 403)) && related(&site, &host(&self.base)) {
                    sign_out(&self.name);
                }
                return Err(e);
            }
        };
        if related(&site, &host(&self.base)) {
            self.keep(&reply)?;
        }
        Ok(reply)
    }
    pub fn cookies(&self) -> Vec<(String, String)> {
        SESSIONS.lock().ok().and_then(|s| s.get(&self.name).cloned()).unwrap_or_default()
    }
    pub fn set_cookies(&self, line: &str) -> Result<()> {
        let found = line
            .split(';')
            .filter_map(|c| c.trim().split_once('='))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect::<Vec<_>>();
        let mut all = SESSIONS.lock().map_err(|_| anyhow::anyhow!("Sessions unavailable"))?;
        let own = all.entry(self.name.clone()).or_default();
        for (name, value) in found {
            own.retain(|(k, _)| *k != name);
            own.push((name, value));
        }
        Ok(())
    }
    fn keep(&self, reply: &Reply) -> Result<()> {
        for (_, value) in reply.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie")) {
            let mut parts = value.split(';');
            let pair = parts.next().unwrap_or_default();
            let gone = parts.any(|p| p.trim().eq_ignore_ascii_case("max-age=0"));
            if let Some((name, _)) = pair.split_once('=')
                && (gone || pair.trim_end().ends_with("=deleted"))
            {
                if let Ok(mut all) = SESSIONS.lock()
                    && let Some(own) = all.get_mut(&self.name)
                {
                    own.retain(|(k, _)| k != name.trim());
                }
                continue;
            }
            self.set_cookies(pair)?;
        }
        Ok(())
    }
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Vec<(String, String)>>>> = LazyLock::new(Default::default);
pub fn sign_out(name: &str) {
    if let Ok(mut all) = SESSIONS.lock() {
        all.remove(name);
    }
}
/// Signs out for good, as when the settings change.
pub fn forget_session(db: &Connection, name: &str) -> Result<()> {
    sign_out(name);
    db.execute("DELETE FROM indexer_sessions WHERE source=?", [name])?;
    Ok(())
}
/// Saves the cookies in use, so that a restart doesn't end the session.
pub fn keep_session(db: &Connection, name: &str) -> Result<()> {
    let own = SESSIONS.lock().ok().and_then(|s| s.get(name).cloned()).filter(|c| !c.is_empty());
    match own {
        Some(cookies) => db
            .prepare_cached("INSERT INTO indexer_sessions(source,cookies) VALUES(?,?) ON CONFLICT(source) DO UPDATE SET cookies=excluded.cookies WHERE cookies<>excluded.cookies")?
            .execute(params![name, serde_json::to_string(&cookies)?])?,
        None => db.prepare_cached("DELETE FROM indexer_sessions WHERE source=?")?.execute([name])?,
    };
    Ok(())
}
fn restore_session(db: &Connection, name: &str) -> Result<()> {
    let saved = db
        .prepare_cached("SELECT cookies FROM indexer_sessions WHERE source=?")?
        .query_row([name], |r| r.get::<_, String>(0))
        .optional()?;
    if let (Some(saved), Ok(mut all)) = (saved, SESSIONS.lock())
        && let Ok(cookies) = serde_json::from_str(&saved)
    {
        all.entry(name.to_owned()).or_insert(cookies);
    }
    Ok(())
}
#[derive(Clone)]
pub struct Ask {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Makes it a POST request.
    pub body: Option<String>,
    pub follow: bool,
}
impl Ask {
    pub fn get(url: &str) -> Self {
        Self { url: url.into(), headers: vec![], body: None, follow: true }
    }
}
pub struct Reply {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Reply {
    fn parse(mut raw: &[u8], url: &str) -> Result<Self> {
        loop {
            let end = raw.windows(4).position(|w| w == b"\r\n\r\n").context("Incomplete HTTP headers")?;
            let head = String::from_utf8_lossy(&raw[..end]).into_owned();
            raw = &raw[end + 4..];
            let mut lines = head.lines();
            let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).context("Missing status")?.parse::<u16>()?;
            if (100..200).contains(&status) {
                continue;
            }
            let headers = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
                .collect();
            return Ok(Self { status, url: url.into(), headers, body: raw.to_vec() });
        }
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn redirect(&self) -> Option<String> {
        (300..400).contains(&self.status).then(|| self.header("location").map(|l| join(&self.url, l)))?
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.body).context("The indexer did not answer with JSON. Check its settings and your account.")
    }
}
fn quote(s: &str) -> Result<String> {
    ensure!(!s.contains('\0'), "Unexpected control character");
    let s = s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t");
    Ok(format!("\"{s}\""))
}
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |p| p.1);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.rsplit('@').next().unwrap_or_default().to_ascii_lowercase()
}
/// The same host, or one a level below the other, such as www.
fn related(a: &str, b: &str) -> bool {
    let a = a.trim_start_matches("www.");
    let b = b.trim_start_matches("www.");
    a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}")) && a.contains('.')
}
/// Addresses in web pages often hold spaces and letters that belong escaped.
pub fn clean_url(url: &str) -> String {
    let mut out = String::new();
    for c in url.trim().split('#').next().unwrap_or_default().chars() {
        if c.is_ascii_graphic() && !matches!(c, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}') {
            out.push(c);
        } else if !matches!(c, '\r' | '\n' | '\t') {
            let mut buf = [0; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out += &format!("%{b:02X}");
            }
        }
    }
    out
}
/// A link as seen from the page it is on.
pub fn join(base: &str, link: &str) -> String {
    let link = link.trim();
    if link.contains("://") || link.starts_with("magnet:") {
        return link.to_owned();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    if let Some(other) = link.strip_prefix("//") {
        return format!("{scheme}://{other}");
    }
    let rest = rest.split('#').next().unwrap_or_default();
    let page = rest.split('?').next().unwrap_or_default();
    let (site, path) = page.split_once('/').unwrap_or((page, ""));
    if link.is_empty() {
        return format!("{scheme}://{rest}");
    }
    if link.starts_with('?') {
        return format!("{scheme}://{site}/{path}{link}");
    }
    let (target, query) = link.find('?').map_or((link, ""), |n| link.split_at(n));
    let mut parts = if target.starts_with('/') {
        vec![]
    } else {
        path.split('/').rev().skip(1).collect::<Vec<_>>().into_iter().rev().collect()
    };
    let count = target.trim_start_matches('/').split('/').count();
    for (n, part) in target.trim_start_matches('/').split('/').enumerate() {
        match part {
            "." | ".." => {
                if part == ".." {
                    parts.pop();
                }
                if n + 1 == count {
                    parts.push("");
                }
            }
            part => parts.push(part),
        }
    }
    format!("{scheme}://{site}/{}{query}", parts.join("/"))
}
/// Digits and a unit, as in "1.4 GiB".
pub fn bytes(size: &str) -> u64 {
    let s = size.trim();
    let number: String = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).collect();
    let unit = s.trim_start_matches(|c: char| !c.is_alphabetic()).to_lowercase();
    // With both signs the last one marks the decimals. A lone comma does so before one or two digits.
    let last = number.rfind(['.', ',']);
    let number: String = number
        .char_indices()
        .filter_map(|(n, c)| match c {
            '.' | ',' if Some(n) == last => (number.len() - n <= 3 || c == '.').then_some('.'),
            '.' | ',' => None,
            c => Some(c),
        })
        .collect();
    let factor = match unit.chars().next() {
        Some('k') => 1u64 << 10,
        Some('m') => 1 << 20,
        Some('g') => 1 << 30,
        Some('t') => 1 << 40,
        Some('p') => 1 << 50,
        _ => 1,
    };
    (number.trim_matches('.').parse::<f64>().unwrap_or(0.) * factor as f64) as u64
}
/// The words to search for. Everything but letters, digits and a few signs becomes a space.
pub fn words(q: &str) -> String {
    let q = q.replace(['’', '‘', '`', '´'], "'");
    let clean: String = q
        .chars()
        .map(|c| if c.is_alphanumeric() || "-._@/'[]+%".contains(c) { c } else { ' ' })
        .collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// "S01E02" for a request that carries season and episode apart from the name.
pub fn episode(f: &Fields) -> String {
    let get = |k: &str| f.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
    match (get("season"), get("ep")) {
        (Some(year), Some(day)) if day.contains('/') => format!("{year}.{}", day.replace('/', ".")),
        (season, ep) => {
            let part = |mark: &str, v: Option<&str>| {
                v.map_or(String::new(), |v| v.parse::<u32>().map_or(v.to_owned(), |n| format!("{mark}{n:02}")))
            };
            part("S", season) + &part("E", ep)
        }
    }
}
#[derive(Default)]
pub struct Found {
    pub title: String,
    pub url: String,
    pub size: u64,
    pub seeders: Option<u64>,
    pub leechers: Option<u64>,
    pub date: Option<i64>,
    pub flags: Vec<&'static str>,
    pub category: String,
    pub tmdb: Option<i64>,
    pub usenet: bool,
    /// What the tracker asks for before a torrent may stop seeding.
    pub ratio: Option<f64>,
    pub minutes: Option<i64>,
}
impl Found {
    /// The same shape as an entry read from a Newznab feed.
    pub fn row(self, source: &Source) -> Option<Value> {
        let url = if self.url.starts_with("magnet:") { self.url.trim().replace(' ', "%20") } else { clean_url(&self.url) };
        if self.title.trim().is_empty() || !valid(&url) {
            return None;
        }
        let title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(json!({
            "flags": self.flags.join(","), "source": source.name, "title": title, "quality": library::parse(&title).2,
            "protocol": if self.usenet { "usenet" } else { "torrent" }, "url": url, "tmdb": self.tmdb,
            "peers": self.seeders.zip(self.leechers).map(|(s, l)| s + l), "seeders": self.seeders,
            "category": self.category, "date": self.date.map(dates::write).unwrap_or_default(), "stamp": self.date, "bytes": self.size,
            "min_ratio": self.ratio, "min_minutes": self.minutes,
        }))
    }
}
/// A tracker's minimum ratio. Zero means that it asks for none.
pub fn ratio(v: &str) -> Option<f64> {
    v.trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite() && *n > 0.)
}
/// Trackers state the minimum seeding time in seconds.
pub fn minutes(v: &str) -> Option<i64> {
    let seconds = v.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.)?;
    Some(((seconds / 60.).ceil() as i64).min(5_256_000))
}
/// Freeleech and the like, from how much a download and an upload count.
pub fn factors(down: Option<f64>, up: Option<f64>) -> Vec<&'static str> {
    let mut out = vec![];
    match down {
        Some(0.) => out.push("freeleech"),
        Some(0.5) => out.push("halfleech"),
        _ => (),
    }
    if up == Some(2.) {
        out.push("doubleupload");
    }
    out
}

fn definition(db: &Connection, id: &str) -> Result<cardigann::Definition> {
    let body: String = db
        .query_row("SELECT body FROM indexer_definitions WHERE id=?", [id], |r| r.get(0))
        .optional()?
        .with_context(|| format!("Import the definition {id} again"))?;
    cardigann::Definition::parse(&body)
}
fn engine(db: &Connection, kind: &str) -> Result<Engine> {
    Ok(match kind.split_once(':') {
        Some(("cardigann", id)) => Engine::Definition(Box::new(definition(db, id)?)),
        Some(("native", key)) => Engine::Native(api_trackers::find(key)?),
        _ => bail!("Unknown indexer type"),
    })
}
/// Nothing for a plain Newznab or Torznab feed.
pub fn load(db: &Connection, name: &str) -> Result<Option<Source>> {
    let row = db
        .prepare_cached("SELECT s.kind,s.settings,p.url FROM indexer_setup s JOIN providers p ON p.name=s.source WHERE s.source=?")?
        .query_row([name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .optional()?;
    let Some((kind, settings, base)) = row else { return Ok(None) };
    restore_session(db, name)?;
    Ok(Some(Source {
        name: name.to_owned(),
        base,
        settings: serde_json::from_str(&settings)?,
        port: indexer_proxy::port(db, name)?,
        budget: Default::default(),
        engine: engine(db, &kind)?,
    }))
}
/// Search modes and categories, in the form read from a feed's capabilities.
pub fn caps(source: &Source) -> Value {
    match &source.engine {
        Engine::Definition(d) => d.caps(),
        Engine::Native(t) => api_trackers::caps(t),
    }
}
fn field(name: &str, label: &str, kind: &str, value: &str) -> Value {
    json!({"name":name,"label":label,"type":kind,"value":value})
}
fn newznab(name: &str, base: &str, path: &str) -> Value {
    json!({"kind":format!("newznab:{name}"),"name":name,"fields":[
        field("baseUrl", "URL", "url", base), field("apiPath", "API path", "text", path),
        field("apiKey", "API key", "password", ""), field("additionalParameters", "Additional parameters", "text", ""),
    ]})
}
/// Every type of indexer that can be added, with the settings it needs.
pub fn catalogue(db: &Connection) -> Result<Vec<Value>> {
    let mut out = vec![];
    for (name, base, path, protocol) in SERVICES {
        let mut row = newznab(name, base, path);
        row["group"] = json!(if *protocol == "usenet" { "Usenet" } else { "Torznab" });
        out.push(row);
    }
    for t in api_trackers::ALL {
        let mut fields = vec![field("baseUrl", "URL", "url", t.base)];
        fields.extend(t.fields.iter().map(|(name, label, kind, value)| field(name, label, kind, value)));
        out.push(json!({"kind":format!("native:{}", t.key),"name":t.name,"group":"Built in","fields":fields}));
    }
    let mut st = db.prepare("SELECT about FROM indexer_definitions ORDER BY name COLLATE NOCASE")?;
    for row in st.query_map([], |r| r.get::<_, String>(0))? {
        out.push(serde_json::from_str(&row?)?);
    }
    Ok(out)
}
fn about(d: &cardigann::Definition) -> Result<Value> {
    let links = d.links();
    let mut base = field("baseUrl", "URL", "url", links.first().map_or("", String::as_str));
    base["choices"] = json!(links);
    let mut fields = vec![base];
    fields.extend(d.settings());
    Ok(json!({"kind":format!("cardigann:{}", d.id()?),"name":d.name(),"group":"Imported","privacy":d.privacy(),"language":d.language(),"description":d.description(),"fields":fields}))
}
pub fn known(db: &Connection, kind: &str) -> Result<Value> {
    if let Some(id) = kind.strip_prefix("cardigann:") {
        let row: String = db
            .prepare_cached("SELECT about FROM indexer_definitions WHERE id=?")?
            .query_row([id], |r| r.get(0))
            .optional()?
            .with_context(|| format!("Import the definition {id} first"))?;
        return Ok(serde_json::from_str(&row)?);
    }
    catalogue(db)?.into_iter().find(|t| t["kind"] == kind).context("Unknown indexer type")
}
fn text_of(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_owned(),
        v => v.to_string(),
    }
}
/// Adds an indexer or changes its settings. An empty secret keeps the saved one. Call inside a transaction.
pub fn save(db: &Connection, name: &str, kind: &str, given: &Value) -> Result<()> {
    let name = name.trim();
    let about = known(db, kind)?;
    let old = db
        .prepare_cached("SELECT settings FROM indexer_setup WHERE source=? AND kind=?")?
        .query_row([name, kind], |r| r.get::<_, String>(0))
        .optional()?
        .map(|s| serde_json::from_str::<Value>(&s))
        .transpose()?
        .unwrap_or_default();
    let mut settings = json!({});
    for f in about["fields"].as_array().into_iter().flatten() {
        let key = f["name"].as_str().unwrap_or_default();
        let secret = f["type"] == "password";
        settings[key] = json!(match given.get(key).map(text_of) {
            Some(v) if !(secret && v.is_empty()) => v,
            _ if old.get(key).is_some() => text_of(&old[key]),
            _ => text_of(&f["value"]),
        });
    }
    let get = |key: &str| settings[key].as_str().unwrap_or_default().to_owned();
    let mut base = clean_url(&get("baseUrl"));
    ensure!(base.starts_with("https://") || base.starts_with("http://"), "Enter the indexer's URL");
    if kind.starts_with("newznab:") {
        let path = get("apiPath");
        let mut url = format!("{}/{}", base.trim_end_matches('/'), path.trim_matches('/'));
        let mut sep = '?';
        if !get("apiKey").is_empty() {
            url += &format!("?{}", form_urlencoded::Serializer::new(String::new()).append_pair("apikey", &get("apiKey")).finish());
            sep = '&';
        }
        let extra = get("additionalParameters");
        if let extra @ [_, ..] = extra.trim_start_matches(['&', '?']).as_bytes() {
            url += &format!("{sep}{}", clean_url(std::str::from_utf8(extra)?));
        }
        db.execute("DELETE FROM indexer_settings WHERE source=?", [name])?;
        return indexer::configure(db, name, &url);
    }
    if !base.split_once("://").is_some_and(|(_, rest)| rest.contains('/')) {
        base.push('/');
    }
    let keeps_path = matches!(&engine(db, kind)?, Engine::Native(t) if t.feed);
    if !base.ends_with('/') && !keeps_path {
        base.push('/');
    }
    indexer::configure(db, name, &base)?;
    db.execute("DELETE FROM indexer_settings WHERE source=?", [name])?;
    db.execute("INSERT OR REPLACE INTO indexer_setup(source,kind,settings) VALUES(?,?,?)", params![name, kind, settings.to_string()])?;
    // Trackers carry far more than films and series, so ask for those unless told otherwise.
    db.execute("INSERT INTO indexer_policy(source,cats) VALUES(?,'2000,5000') ON CONFLICT(source) DO UPDATE SET cats=iif(cats='',excluded.cats,cats)", [name])?;
    let source = load(db, name)?.context("Indexer was not saved")?;
    db.execute("INSERT OR REPLACE INTO capabilities(source,body) VALUES(?,?)", params![name, caps(&source).to_string()])?;
    Ok(())
}
/// The saved settings with every secret left out.
pub fn shown(about: &Value, settings: &Value) -> Vec<Value> {
    let mut fields = about["fields"].as_array().cloned().unwrap_or_default();
    for f in &mut fields {
        let key = f["name"].as_str().unwrap_or_default().to_owned();
        let secret = f["type"] == "password";
        f["value"] = if secret { json!("") } else { settings[&key].clone() };
        f["saved"] = json!(!text_of(&settings[&key]).is_empty());
    }
    fields
}
pub fn setup(db: &Connection, name: &str) -> Result<Option<(String, Value)>> {
    let row = db
        .prepare_cached("SELECT kind,settings FROM indexer_setup WHERE source=?")?
        .query_row([name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .optional()?;
    row.map(|(kind, body)| Ok((kind, serde_json::from_str(&body)?))).transpose()
}
/// Adds definition files. Only the person's own copies are used. Slayarr never supplies any.
/// `file` is its name at the address for updates, which isn't always its ID.
fn import(db: &Connection, body: &str, file: Option<&str>) -> Result<String> {
    let d = cardigann::Definition::parse(body)?;
    let mut about = about(&d)?;
    if let Some(file) = file {
        about["file"] = json!(file);
    }
    db.execute(
        "INSERT OR REPLACE INTO indexer_definitions(id,name,body,about) VALUES(?,?,?,?)",
        params![d.id()?, d.name(), body, about.to_string()],
    )?;
    // Search modes may have changed for indexers that already use it.
    let users = db
        .prepare("SELECT source FROM indexer_setup WHERE kind=?")?
        .query_map([format!("cardigann:{}", d.id()?)], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for name in users {
        forget_session(db, &name)?;
        db.execute("INSERT OR REPLACE INTO capabilities(source,body) VALUES(?,?)", params![name, d.caps().to_string()])?;
    }
    logs::add(db, &format!("Imported the definition of {}", d.name()))?;
    Ok(d.name())
}
pub fn api(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
    let tx = db.transaction()?;
    let message = match path {
        "tracker-types" => {
            // Those that Radarr and Sonarr know have fuller settings of their own.
            let known = |t: &Value| t["group"] == "Built in" && t["kind"].as_str().and_then(|k| k.strip_prefix("native:")).is_some_and(|k| trackers::KINDS.iter().any(|own| own.id.trim_end_matches("Indexer").eq_ignore_ascii_case(k)));
            return Ok(catalogue(&tx)?.into_iter().filter(|t| !known(t)).collect());
        }
        "tracker-setup" => {
            let Some((kind, settings)) = setup(&tx, get("title"))? else { return Ok(Value::Null) };
            let about = known(&tx, &kind)?;
            return Ok(json!({"kind":kind,"name":about["name"],"fields":shown(&about, &settings)}));
        }
        "save-tracker" => {
            save(&tx, get("title"), get("kind"), &serde_json::from_str(get("settings"))?)?;
            format!("Configured {}", get("title"))
        }
        "import-definition" => format!("Imported {}", import(&tx, f.get("body").map_or("", String::as_str), None)?),
        "definitions" => {
            return catalog::json_rows(
                &tx,
                "SELECT json_object('id',id,'name',name,'used',(SELECT count(*) FROM indexer_setup WHERE kind='cardigann:'||id)) FROM indexer_definitions ORDER BY name COLLATE NOCASE",
            );
        }
        "remove-definition" => {
            let used = tx.prepare("SELECT 1 FROM indexer_setup WHERE kind='cardigann:'||?")?.exists([get("id")])?;
            ensure!(!used, "Remove the indexers that use this definition first");
            ensure!(tx.execute("DELETE FROM indexer_definitions WHERE id=?", [get("id")])? == 1, "Unknown definition");
            "Removed definition".to_owned()
        }
        _ => bail!("Unknown indexer action"),
    };
    // An import says so itself.
    if path != "import-definition" {
        logs::add(&tx, &message)?;
    }
    tx.commit()?;
    Ok(json!({"message":message}))
}
/// Remembers which indexer issued a link, because its download needs that indexer's session.
/// Remembers what trackers ask of those who download, for when a release is sent to a client.
pub fn remember_goals(db: &Connection, rows: &[Value]) -> Result<()> {
    for row in rows.iter().filter(|r| !r["min_ratio"].is_null() || !r["min_minutes"].is_null()) {
        db.prepare_cached("INSERT OR REPLACE INTO release_goals(url,ratio,minutes,seen) VALUES(?,?,?,unixepoch())")?
            .execute(params![row["url"].as_str(), row["min_ratio"].as_f64(), row["min_minutes"].as_i64()])?;
    }
    db.prepare_cached("DELETE FROM release_goals WHERE seen<unixepoch()-86400*30 AND NOT EXISTS(SELECT 1 FROM jobs WHERE jobs.url=release_goals.url)")?
        .execute([])?;
    Ok(())
}
/// Whether the tracker asks for a minimum ratio or seeding time.
pub fn has_minimum(db: &Connection, link: &str) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM release_goals WHERE url=?")?.exists([link])?)
}
/// Where one definition is, at the address the person entered.
fn place(source: &str, file: &str) -> String {
    if source.contains("{id}") { source.replace("{id}", file) } else { format!("{}/{file}", source.trim_end_matches('/')) }
}
static OFFERED: LazyLock<Mutex<Option<(String, Instant, Vec<Value>)>>> = LazyLock::new(Default::default);
/// The trackers listed at the address the person entered. The list is asked for once a day, and only when it is needed.
pub fn offered(db: &Connection) -> Result<Vec<Value>> {
    let source = catalog::option(db, "definition_source")?;
    if source.is_empty() {
        return Ok(vec![]);
    }
    if let Ok(kept) = OFFERED.lock()
        && let Some((from, at, list)) = kept.as_ref()
        && *from == source
        && at.elapsed() < Duration::from_secs(86400)
    {
        return Ok(list.clone());
    }
    let url = source.split("{id}").next().unwrap_or_default().trim_end_matches('/');
    let body = indexer::request(None, url)?;
    let all: Vec<Value> = serde_json::from_slice(&body).context("The address for definitions has no list of trackers")?;
    let plain = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 100 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    let list = all
        .iter()
        .filter(|t| plain(&t["id"]) && plain(&t["file"]) && t["name"].is_string() && (t["implementation"].is_null() || t["implementation"] == "cardigann"))
        .map(|t| json!({"id":t["id"],"file":t["file"],"name":t["name"],"privacy":t["type"],"language":t["language"]}))
        .collect::<Vec<_>>();
    if let Ok(mut kept) = OFFERED.lock() {
        *kept = Some((source, Instant::now(), list.clone()));
    }
    Ok(list)
}
/// Imports the one definition that the person chose from that list, and describes its settings.
pub fn choose(db: &Connection, id: &str) -> Result<Value> {
    let source = catalog::option(db, "definition_source")?;
    ensure!(!source.is_empty(), "Enter the address for definitions in Settings first");
    let list = offered(db)?;
    let file = list.iter().find(|t| t["id"] == id).and_then(|t| t["file"].as_str()).context("This tracker is not in the list")?;
    let body = String::from_utf8(indexer::request(None, &place(&source, file))?)?;
    ensure!(cardigann::Definition::parse(&body)?.id()? == id, "The address has a different definition under this name");
    let tx = db.unchecked_transaction()?;
    import(&tx, &body, Some(file))?;
    tx.commit()?;
    known(db, &format!("cardigann:{id}"))
}
/// Fetches newer versions of the definitions that indexers use, from the address the person entered.
/// Nothing is added that they neither imported nor chose.
pub fn update(db: &Connection) -> Result<String> {
    let source = catalog::option(db, "definition_source")?;
    ensure!(!source.is_empty(), "Enter the address for definition updates in Settings first");
    let used = db
        .prepare("SELECT id,body,coalesce(json_extract(about,'$.file'),id) FROM indexer_definitions WHERE EXISTS(SELECT 1 FROM indexer_setup WHERE kind='cardigann:'||id) ORDER BY id")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let (mut updated, mut failed) = (0, vec![]);
    for (id, old, file) in &used {
        let fresh = indexer::request(None, &place(&source, file)).and_then(|b| Ok(String::from_utf8(b)?)).and_then(|body| {
            ensure!(cardigann::Definition::parse(&body)?.id()? == *id, "A different definition");
            Ok(body)
        });
        match fresh {
            Ok(body) if body == *old => (),
            Ok(body) => {
                let tx = db.unchecked_transaction()?;
                import(&tx, &body, Some(file))?;
                tx.commit()?;
                updated += 1;
            }
            // The definition in use stays as it is.
            Err(e) => {
                logs::trouble(db, &format!("Updating the definition {id} failed. {e:#}"));
                failed.push(id.as_str());
            }
        }
    }
    let note = format!("Updated {updated} of {} definitions in use", used.len());
    ensure!(failed.is_empty(), "{note}. Not updated: {}", failed.join(", "));
    Ok(note)
}

// The API describes these indexers as Prowlarr does: by implementation, and by file for definitions.
fn implementation(kind: &str) -> (&str, &str) {
    match kind.split_once(':') {
        Some(("cardigann", id)) => ("Cardigann", id),
        Some(("native", key)) => (api_trackers::find(key).map_or(key, |t| t.name), ""),
        Some((_, name)) => ("Newznab", name),
        None => (kind, ""),
    }
}
pub fn describe(db: &Connection, rows: &mut Value) -> Result<()> {
    for row in rows.as_array_mut().into_iter().flatten() {
        let Some((kind, settings)) = setup(db, row["name"].as_str().unwrap_or_default())? else { continue };
        // Its definition is missing or unreadable. The rest of the entry still holds.
        let Ok(about) = known(db, &kind) else { continue };
        let (name, file) = implementation(&kind);
        row["implementation"] = json!(name);
        row["implementationName"] = json!(name);
        row["definitionName"] = json!(file);
        let mut fields = shown(&about, &settings);
        fields.extend(row["fields"].as_array().into_iter().flatten().filter(|f| f["name"] == "categories").cloned());
        row["fields"] = Value::Array(fields);
    }
    Ok(())
}
pub fn schemas(db: &Connection) -> Result<Vec<Value>> {
    Ok(catalogue(db)?
        .into_iter()
        .map(|t| {
            let (name, file) = implementation(t["kind"].as_str().unwrap_or_default());
            json!({"name":t["name"],"implementation":name,"implementationName":name,"definitionName":file,"configContract":format!("{name}Settings"),"priority":25,"enable":false,"appProfileId":0,"privacy":t["privacy"],"language":t["language"],"description":t["description"],"fields":t["fields"]})
        })
        .collect())
}
/// Saves the settings sent through the API and leaves the general ones to the caller.
/// Nothing when the entry is a plain feed.
pub fn from_api(db: &Connection, id: Option<i64>, v: &Value) -> Result<Option<(i64, Value)>> {
    let saved = match id {
        Some(id) => {
            let name: String = db.query_row("SELECT name FROM effective_sources WHERE id=?", [id], |r| r.get(0)).context("Unknown indexer")?;
            setup(db, &name)?.map(|(kind, _)| (name, kind))
        }
        None => None,
    };
    let (name, kind) = match (saved, v["implementation"].as_str()) {
        (Some(saved), _) => saved,
        (None, Some(sort)) if id.is_none() && sort != "Generic" => {
            let file = v["definitionName"].as_str().unwrap_or_default();
            let kind = match sort {
                "Cardigann" => format!("cardigann:{file}"),
                "Newznab" | "Torznab" if file.is_empty() => format!("newznab:Generic {sort}"),
                "Newznab" | "Torznab" => format!("newznab:{file}"),
                other => format!("native:{}", api_trackers::find(other)?.key),
            };
            let name = v["name"].as_str().context("Give the source a name")?.trim().to_owned();
            ensure!(!db.prepare_cached("SELECT 1 FROM providers WHERE name=? COLLATE NOCASE")?.exists([&name])?, "Duplicate indexer");
            (name, kind)
        }
        _ => return Ok(None),
    };
    let mut rest = v.clone();
    if let Some(fields) = v["fields"].as_array() {
        let given = fields.iter().filter_map(|f| Some((f["name"].as_str()?.to_owned(), f["value"].clone()))).collect::<serde_json::Map<_, _>>();
        let enabled = db.prepare_cached("SELECT enabled FROM providers WHERE name=?")?.query_row([&name], |r| r.get::<_, bool>(0)).optional()?;
        save(db, &name, &kind, &Value::Object(given))?;
        db.execute("UPDATE providers SET enabled=? WHERE name=?", params![enabled.unwrap_or(false), name])?;
        rest["fields"] = Value::Array(fields.iter().filter(|f| f["name"] == "categories" && f["value"].is_array()).cloned().collect());
    } else {
        ensure!(id.is_some(), "Settings required");
    }
    let id = db.query_row("SELECT id FROM effective_sources WHERE name=?", [&name], |r| r.get::<_, i64>(0))?;
    if let Some(o) = rest.as_object_mut() {
        o.remove("implementation");
        o.remove("id");
    }
    Ok(Some((id, rest)))
}
