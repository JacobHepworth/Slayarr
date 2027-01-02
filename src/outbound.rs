//! Request pacing per service address. One shared lane covers TMDB metadata and artwork.
//! Other services are told apart by host and port, because one machine often runs several.
//! No API keys, paths, query strings or response bodies enter the cooldown database.
use super::*;
use rusqlite::OptionalExtension;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Nothing was sent, because the service is being left alone for this many seconds.
#[derive(Debug)]
pub struct Cooling(pub i64);
impl std::fmt::Display for Cooling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Provider requests paused for {} more seconds", self.0)
    }
}
impl std::error::Error for Cooling {}
/// Somebody has used up what they may do for now, and has to wait this many seconds. Without them, waiting does not help.
#[derive(Debug)]
pub struct Limited(pub String, pub Option<i64>);
impl std::fmt::Display for Limited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Limited {}
/// A waiting time in words, never shorter than it is.
pub fn span(seconds: i64) -> String {
    let (n, unit) = match seconds.max(1) {
        s if s <= 5400 => ((s + 59) / 60, "minute"),
        s if s <= 129_600 => ((s + 3599) / 3600, "hour"),
        s => ((s + 86399) / 86400, "day"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}
thread_local! {
    /// The person whose lookups at TMDB this thread is doing, and how many they may do in an hour. 0 is no limit.
    static ASKING: std::cell::Cell<Option<(i64, i64)>> = const { std::cell::Cell::new(None) };
}
/// Lookups count for this person until this is dropped.
pub struct Asking(());
impl Drop for Asking {
    fn drop(&mut self) {
        ASKING.set(None);
    }
}
pub fn asking(person: i64, most: i64) -> Asking {
    ASKING.set(Some((person, most)));
    Asking(())
}

/// The proxy and certificate settings, kept here because every request needs them.
#[derive(Default)]
struct Network {
    proxy: Option<Proxy>,
    /// Always check certificates, not for local addresses, or never.
    checks: &'static str,
}
struct Proxy {
    url: String,
    /// Addresses that are reached without the proxy.
    skipped: Vec<String>,
    skip_local: bool,
    wireguard: bool,
}
static NETWORK: RwLock<Network> = RwLock::new(Network { proxy: None, checks: "enabled" });
/// Read the settings again. The next request uses them.
pub fn configure(db: &Connection) -> Result<()> {
    let use_proxy = preferences::flag(db, "proxy")?;
    let use_wg = use_proxy && preferences::flag(db, "proxy_wireguard")?;
    if !use_wg {
        wireguard::stop();
    }
    let skipped = || -> Result<Vec<String>> {
        Ok(preferences::text(db, "proxy_skip")?
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect())
    };
    let proxy = if use_wg {
        let kill_switch = preferences::flag(db, "wireguard_killswitch")?;
        let raw = catalog::option(db, "wireguard_config")?;
        let skip_local = preferences::flag(db, "proxy_skip_local")?;
        match wireguard::configure(&raw, kill_switch) {
            Ok(url) => Some(Proxy {
                url,
                skipped: skipped()?,
                skip_local,
                wireguard: true,
            }),
            Err(_) if kill_switch => Some(Proxy {
                // Fail closed when the kill switch is on so requests never leak directly.
                url: "socks5h://127.0.0.1:1".into(),
                skipped: skipped()?,
                skip_local,
                wireguard: true,
            }),
            Err(_) => None,
        }
    } else if use_proxy {
        let encoded = |s: &str| -> String {
            s.bytes()
                .map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") })
                .collect()
        };
        let user = preferences::text(db, "proxy_user")?;
        let password = catalog::option(db, "proxy_password")?;
        let login = if user.is_empty() { String::new() } else { format!("{}:{}@", encoded(&user), encoded(&password)) };
        // The proxy looks the names up, where its protocol allows that.
        let scheme = match preferences::text(db, "proxy_type")?.as_str() {
            "socks4" => "socks4a",
            "socks5" => "socks5h",
            _ => "http",
        };
        let at = Some(preferences::text(db, "proxy_host")?).filter(|s| !s.is_empty()).unwrap_or_else(|| "127.0.0.1".into());
        Some(Proxy {
            url: format!("{scheme}://{login}{at}:{}", preferences::whole(db, "proxy_port")?),
            skipped: skipped()?,
            skip_local: preferences::flag(db, "proxy_skip_local")?,
            wireguard: false,
        })
    } else {
        None
    };
    let checks = match preferences::text(db, "certificates")?.as_str() {
        "disabled" => "disabled",
        "disabledForLocalAddresses" => "local",
        _ => "enabled",
    };
    *NETWORK.write().map_err(|_| anyhow::anyhow!("Network settings unavailable"))? = Network { proxy, checks };
    Ok(())
}
fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => local(ip.into()),
            None => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        },
    }
}
/// Whether an entry such as "10.0.0.0/8" or "10.0.0.1-10.0.0.9" covers an address.
fn covers(range: &str, ip: IpAddr) -> bool {
    let bits = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => (32, u128::from(u32::from(ip))),
        IpAddr::V6(ip) => (128, u128::from(ip)),
    };
    let (size, value) = bits(ip);
    let read = |s: &str| s.trim().parse().ok().map(bits).filter(|(n, _)| *n == size).map(|(_, v)| v);
    if let Some((base, prefix)) = range.split_once('/') {
        let Some((base, prefix)) = read(base).zip(prefix.parse::<u32>().ok().filter(|n| *n <= size)) else {
            return false;
        };
        let rest = size - prefix;
        return rest >= 128 || base >> rest == value >> rest;
    }
    let (from, to) = range.split_once('-').unwrap_or((range, range));
    read(from).zip(read(to)).is_some_and(|(from, to)| (from..=to).contains(&value))
}
impl Proxy {
    fn skips(&self, scheme: &str, name: &str, port: u16) -> bool {
        let ip = name.trim_matches(['[', ']']).parse::<IpAddr>().ok();
        if name == "localhost" || ip.is_some_and(|ip| ip.is_loopback()) || self.skip_local && ip.is_none() && !name.contains('.') {
            return true;
        }
        // Radarr and Sonarr send addresses of the home network to the proxy. A VPN provider can't reach them.
        if self.wireguard && self.skip_local && ip.is_some_and(local) {
            return true;
        }
        let whole = match (scheme, port) {
            ("http", 80) | ("https", 443) => format!("{scheme}://{name}"),
            _ => format!("{scheme}://{name}:{port}"),
        };
        self.skipped.iter().any(|entry| {
            ip.is_some_and(|ip| covers(entry, ip))
                // Any part of the address will do, and a star at the start says so.
                || regex::Regex::new(&entry.trim_start_matches('*').replace('*', ".*")).is_ok_and(|r| r.is_match(&whole))
        })
    }
}
impl Network {
    fn apply(&self, cmd: &mut Command, url: &str) {
        let Ok((name, port)) = address(url) else { return };
        let scheme = if url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:")) { "https" } else { "http" };
        let mut wg_proxied = false;
        if let Some(proxy) = &self.proxy {
            for key in ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY", "no_proxy", "NO_PROXY"] {
                cmd.env_remove(key);
            }
            if !proxy.skips(scheme, &name, port) {
                // In the environment, because arguments are visible to other programs.
                cmd.env("ALL_PROXY", &proxy.url);
                wg_proxied = proxy.wireguard;
            }
        }
        let near = || {
            if wg_proxied {
                return name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(local);
            }
            (name.trim_matches(['[', ']']), port)
                .to_socket_addrs()
                .is_ok_and(|all| all.map(|a| a.ip()).all(local))
        };
        if scheme == "https"
            && (matches!(name.as_str(), "localhost" | "127.0.0.1") || self.checks == "disabled" || self.checks == "local" && near())
        {
            cmd.arg("--insecure");
        }
    }
}
/// A request to this address, with the settings for proxies and certificates.
pub fn command(url: &str) -> Command {
    let mut cmd = crate::http_command();
    cmd.args(["-q", "--include", "--suppress-connect-headers"]);
    if let Ok(network) = NETWORK.read() {
        network.apply(&mut cmd, url);
    }
    cmd
}
const HOURLY: i64 = 1200;
pub const TMDB: &str = "api.themoviedb.org";
/// TheXEM has limits of its own, asked for by its owner, wherever its address points.
const XEM: &str = "thexem.info";
const XEM_FAILED: i64 = 6 * 3600;
static LANES: LazyLock<Mutex<HashMap<String, Arc<Mutex<Lane>>>>> = LazyLock::new(Default::default);
#[derive(Default)]
struct Lane {
    last: Option<Instant>,
    blocked: i64,
}
fn address(url: &str) -> Result<(String, u16)> {
    let (scheme, rest) = url.split_once("://").context("Missing service host")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let address = authority.rsplit('@').next().unwrap_or_default();
    let end = if address.starts_with('[') {
        address.find(']').context("Invalid client address")? + 1
    } else {
        address.find(':').unwrap_or(address.len())
    };
    let (key, port) = address.split_at(end);
    let port = match port.trim_start_matches(':') {
        "" if scheme.eq_ignore_ascii_case("https") => 443,
        "" => 80,
        port => port.parse::<u16>().context("Invalid service port")?,
    };
    let key = key.trim_end_matches('.').to_ascii_lowercase();
    ensure!(
        !key.is_empty()
            && key.len() <= 255
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-:[]".contains(&b)),
        "Invalid service host"
    );
    Ok((key, port))
}
fn host(url: &str) -> Result<String> {
    let (key, port) = address(url)?;
    Ok(
        if matches!(
            key.as_str(),
            "image.tmdb.org" | "api.tmdb.org" | "api.themoviedb.org"
        ) {
            TMDB.into()
        } else {
            format!("{key}:{port}")
        },
    )
}
fn clock() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}
fn store() -> Result<Connection> {
    #[cfg(test)]
    let db = Connection::open_in_memory()?;
    #[cfg(not(test))]
    let db = {
        let path = std::path::Path::new("slayarr-limits.db");
        if path.try_exists()? {
            import::safe(path)?;
        }
        Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?
    };
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch("PRAGMA trusted_schema=OFF;CREATE TABLE IF NOT EXISTS cooldowns(host TEXT PRIMARY KEY,until_epoch INTEGER NOT NULL,status INTEGER NOT NULL) WITHOUT ROWID;CREATE TABLE IF NOT EXISTS paused(host TEXT PRIMARY KEY) WITHOUT ROWID;CREATE TABLE IF NOT EXISTS tmdb_usage(stamp INTEGER PRIMARY KEY,requests INTEGER NOT NULL);CREATE TABLE IF NOT EXISTS daily(name TEXT PRIMARY KEY,stamp INTEGER NOT NULL) WITHOUT ROWID;CREATE TABLE IF NOT EXISTS person_usage(person INTEGER NOT NULL,stamp INTEGER NOT NULL,requests INTEGER NOT NULL,PRIMARY KEY(person,stamp)) WITHOUT ROWID;")?;
    Ok(db)
}
fn until(db: &Connection, key: &str) -> Result<i64> {
    Ok(db
        .query_row(
            "SELECT until_epoch FROM cooldowns WHERE host=?",
            [key],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default())
}
fn wait(status: u16, retry: &str, now: i64) -> i64 {
    let minimum = match status {
        429 => 900,
        401 | 403 => 3600,
        0 | 408 | 500..=599 => 60,
        _ => 0,
    };
    if (200..300).contains(&status) {
        return 0;
    }
    let value = retry.trim();
    let server = if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        value.parse::<i64>().unwrap_or(i64::MAX)
    } else {
        httpdate::parse_http_date(value)
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| (d.as_secs() as i64).saturating_sub(now))
            .unwrap_or(0)
    };
    minimum.max(server)
}
/// Where a redirect leads.
fn location(data: &[u8]) -> Option<String> {
    let end = data.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&data[..end]);
    let found = head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("location"));
    found.map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty())
}
fn response(mut data: &[u8]) -> Result<(&[u8], u16, &str)> {
    for _ in 0..8 {
        let end = data[..data.len().min(65536)]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .context("Incomplete HTTP headers")?;
        let mut lines = data[..end].split(|b| *b == b'\n');
        let first = std::str::from_utf8(lines.next().context("Missing HTTP status")?)?;
        ensure!(first.starts_with("HTTP/"), "Invalid HTTP response");
        let status = first
            .split_ascii_whitespace()
            .nth(1)
            .context("Missing status")?
            .parse::<u16>()?;
        data = &data[end + 4..];
        if (100..200).contains(&status) {
            continue;
        }
        let retry = lines
            .filter_map(|line| std::str::from_utf8(line).ok()?.split_once(':'))
            .filter(|(key, _)| key.eq_ignore_ascii_case("retry-after"))
            .map(|(_, value)| value.trim())
            .max_by_key(|value| wait(status, value, clock().unwrap_or(0)))
            .unwrap_or("");
        return Ok((data, status, retry));
    }
    bail!("Too many interim responses")
}
fn paused(db: &Connection, key: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM paused WHERE host=?")?
        .exists([key])?)
}
pub fn tmdb_paused() -> Result<bool> {
    paused(&store()?, TMDB)
}
pub fn pause_tmdb(pause: bool) -> Result<()> {
    let db = store()?;
    if pause {
        db.execute("INSERT OR IGNORE INTO paused(host) VALUES(?)", [TMDB])?;
    } else {
        db.execute("DELETE FROM paused WHERE host=?", [TMDB])?;
    }
    Ok(())
}
pub fn xem_paused() -> Result<bool> {
    paused(&store()?, XEM)
}
/// Lets requests to TheXEM start again after it refused one. Waiting times still apply.
pub fn resume_xem() -> Result<()> {
    store()?.execute("DELETE FROM paused WHERE host=?", [XEM])?;
    Ok(())
}
pub fn xem_wait() -> Result<i64> {
    Ok(until(&store()?, XEM)?.saturating_sub(clock()?).max(0))
}
/// Claims the one request a day allowed for this. Kept here, so that neither switching TheXEM off
/// nor restoring a backup asks again early.
pub fn xem_daily(name: &str) -> Result<bool> {
    claim(&store()?, name, clock()?)
}
/// Whether a daily job is due. Asking marks it as done for the day.
pub fn daily(name: &str) -> Result<bool> {
    claim(&store()?, name, clock()?)
}
fn claim(db: &Connection, name: &str, now: i64) -> Result<bool> {
    Ok(db.execute(
        "INSERT INTO daily(name,stamp) VALUES(?1,?2) ON CONFLICT(name) DO UPDATE SET stamp=excluded.stamp WHERE stamp NOT BETWEEN ?2-86399 AND ?2",
        params![name, now],
    )? > 0)
}
/// An answer that can't be used counts as a failure too.
pub fn xem_failed() -> Result<()> {
    block(&store()?, XEM, clock()? + XEM_FAILED + 1, 0)
}
fn block(db: &Connection, key: &str, until: i64, status: u16) -> Result<()> {
    db.execute("INSERT INTO cooldowns(host,until_epoch,status) VALUES(?,?,?) ON CONFLICT(host) DO UPDATE SET until_epoch=excluded.until_epoch,status=excluded.status WHERE excluded.until_epoch>until_epoch",params![key,until,status])?;
    Ok(())
}
/// The service certainly did not act on the request, so it can be sent again later.
#[derive(Debug)]
pub struct Refused(String, Option<i32>);
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Refused {}
/// A service said in its own words that it did not do what was asked.
pub fn refused(why: impl Into<String>) -> anyhow::Error {
    Refused(why.into(), None).into()
}
/// No answer came at all.
#[derive(Debug)]
struct Silent(String, Option<i32>);
impl std::fmt::Display for Silent {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Silent {}
/// Curl's exit code, when a request failed because no answer came.
pub fn silence(e: &anyhow::Error) -> Option<i32> {
    e.downcast_ref::<Refused>().and_then(|r| r.1).or_else(|| e.downcast_ref::<Silent>()?.1)
}
/// Whether requests to this address go through the proxy or the tunnel.
pub fn proxied(url: &str) -> bool {
    let Ok((name, port)) = address(url) else { return false };
    let scheme = if url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:")) { "https" } else { "http" };
    NETWORK.read().is_ok_and(|n| n.proxy.as_ref().is_some_and(|p| !p.skips(scheme, &name, port)))
}
/// The service answered with another address. Only callers that follow it look inside.
#[derive(Debug)]
pub struct Moved(pub String);
impl std::fmt::Display for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Provider request failed (redirected)")
    }
}
impl std::error::Error for Moved {}
#[derive(Debug)]
pub struct Gone(u16);
impl std::fmt::Display for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Provider request failed (HTTP {})", self.0)
    }
}
impl std::error::Error for Gone {}
pub fn available(url: &str) -> Result<()> {
    let remaining = until(&store()?, &host(url)?)?.saturating_sub(clock()?);
    ensure!(
        remaining <= 0,
        "Provider requests paused for {remaining} more seconds"
    );
    Ok(())
}
/// Saving a service's settings lets it be tried again at once after a refused credential or a failed
/// connection. Rate limits and server errors still run their course, and TMDB is never reset.
pub fn settings_saved(url: &str) -> Result<()> {
    let Ok(key) = host(url) else { return Ok(()) };
    if key != TMDB && clear_refusal(&store()?, &key)? {
        LANES
            .lock()
            .map_err(|_| anyhow::anyhow!("Request scheduling unavailable"))?
            .remove(&key);
    }
    Ok(())
}
fn clear_refusal(db: &Connection, key: &str) -> Result<bool> {
    Ok(db.execute(
        "DELETE FROM cooldowns WHERE host=? AND status IN (0,401,403)",
        [key],
    )? > 0)
}
fn refused_there(db: &Connection, key: &str) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM cooldowns WHERE host=? AND status IN (401,403)")?.exists([key])?)
}
fn budget_wait(db: &Connection, now: i64) -> Result<i64> {
    let (count, first): (i64, i64) = db.query_row(
        "SELECT coalesce(sum(requests),0),coalesce(min(stamp),0) FROM tmdb_usage WHERE stamp>=?",
        [now - 3600],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(if count >= HOURLY {
        first.saturating_add(3601).saturating_sub(now)
    } else {
        0
    })
}
fn reserve(db: &mut Connection) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = clock()?;
    ensure!(
        !paused(&tx, TMDB)? && until(&tx, TMDB)? <= now,
        "TMDB requests paused"
    );
    let wait = budget_wait(&tx, now)?;
    ensure!(
        wait == 0,
        "Slayarr's hourly TMDB budget is exhausted. Next request in {wait} seconds."
    );
    if let Some((person, most)) = ASKING.get() {
        count(&tx, person, most, now)?;
    }
    tx.execute("DELETE FROM tmdb_usage WHERE stamp<?", [now - 3600])?;
    tx.execute("INSERT INTO tmdb_usage(stamp,requests) VALUES(?,1) ON CONFLICT(stamp) DO UPDATE SET requests=requests+1",[now])?;
    tx.commit()?;
    Ok(())
}
/// Counts a lookup for a person, unless they have none left in this hour.
fn count(db: &Connection, person: i64, most: i64, now: i64) -> Result<()> {
    db.execute("DELETE FROM person_usage WHERE stamp<?", [now - 3600])?;
    let (used, first): (i64, i64) =
        db.query_row("SELECT coalesce(sum(requests),0),coalesce(min(stamp),0) FROM person_usage WHERE person=?", [person], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if most > 0 && used >= most {
        let wait = (first + 3601 - now).max(1);
        return Err(Limited(format!("You have used all your lookups for this hour. Please wait and try again in {}.", span(wait)), Some(wait)).into());
    }
    db.execute("INSERT INTO person_usage(person,stamp,requests) VALUES(?,?,1) ON CONFLICT(person,stamp) DO UPDATE SET requests=requests+1", [person, now])?;
    Ok(())
}
/// What people read when an error means that they have to wait: a sentence, and the seconds if they are known.
pub fn patience(e: &anyhow::Error) -> Option<(String, Option<i64>)> {
    if let Some(Limited(text, wait)) = e.downcast_ref::<Limited>() {
        return Some((text.clone(), *wait));
    }
    let text = e.to_string();
    if !["Provider", "TMDB requests paused", "TMDB denied access", "Slayarr's hourly TMDB budget"].iter().any(|s| text.starts_with(s)) {
        return None;
    }
    let state = || -> Result<_> { let db = store()?; standstill(&db, clock()?) };
    state().ok().flatten()
}
fn standstill(db: &Connection, now: i64) -> Result<Option<(String, Option<i64>)>> {
    // Only somebody who looks at the key can end this.
    if paused(db, TMDB)? {
        return Ok(Some(("Lookups at TMDB are switched off. An administrator has to resume them in Slayarr.".into(), None)));
    }
    let budget = budget_wait(db, now)?;
    let (until, status): (i64, u16) = db.query_row("SELECT until_epoch,status FROM cooldowns WHERE host=?", [TMDB], |r| Ok((r.get(0)?, r.get(1)?))).optional()?.unwrap_or_default();
    let wait = (until - now).max(budget);
    if wait <= 0 {
        return Ok(None);
    }
    let why = if budget > 0 || status == 429 { "The limit for lookups at TMDB has been reached." } else { "TMDB cannot be reached right now." };
    Ok(Some((format!("{why} Please wait and try again in {}.", span(wait)), Some(wait))))
}
pub fn remaining() -> Result<i64> {
    let db = store()?;
    let now = clock()?;
    Ok(until(&db, TMDB)?
        .saturating_sub(now)
        .max(budget_wait(&db, now)?)
        .max(0))
}
/// Whether TMDB may be asked for what nobody waits for. A third of each hour's requests is left for posters, searches
/// and what people do.
pub fn tmdb_idle() -> Result<bool> {
    let db = store()?;
    let now = clock()?;
    if paused(&db, TMDB)? || until(&db, TMDB)? > now {
        return Ok(false);
    }
    let used: i64 = db.query_row("SELECT coalesce(sum(requests),0) FROM tmdb_usage WHERE stamp>=?", [now - 3600], |r| r.get(0))?;
    Ok(used < HOURLY * 2 / 3)
}
pub fn run(url: &str, send: impl FnOnce() -> Result<std::process::Output>) -> Result<Vec<u8>> {
    Ok(run_as(host(url)?, send)?.0)
}
/// As `run`, with the Content-Type of the answer.
pub fn run_typed(url: &str, send: impl FnOnce() -> Result<std::process::Output>) -> Result<(Vec<u8>, String)> {
    run_as(host(url)?, send)
}
pub fn run_xem(send: impl FnOnce() -> Result<std::process::Output>) -> Result<Vec<u8>> {
    Ok(run_as(XEM.into(), send)?.0)
}
/// The answer whatever its status, sent in turn and with the same pauses as `run`.
pub fn exchange(url: &str, personal: bool, relayed: bool, send: impl FnOnce() -> Result<std::process::Output>) -> Result<http::Reply> {
    let done = attempt(host(url)?, personal, relayed, send)?;
    if done.status == 0 || !done.success {
        return Err(done.unanswered());
    }
    let out = done.out?.stdout;
    let body = response(&out)?.0;
    let headers = String::from_utf8_lossy(&out[..out.len() - body.len()])
        .lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect();
    Ok(http::Reply { status: done.status, headers, body: body.to_vec() })
}
struct Attempt {
    out: Result<std::process::Output>,
    status: u16,
    success: bool,
    delay: i64,
}
impl Attempt {
    fn unanswered(&self) -> anyhow::Error {
        let note = format!("Provider connection failed. Requests paused for {} seconds.", self.delay);
        // Curl's codes for an unknown host and a refused connection.
        let code = self.out.as_ref().ok().and_then(|r| r.status.code());
        if matches!(code, Some(6 | 7)) {
            Refused(note, code).into()
        } else {
            Silent(note, code).into()
        }
    }
}
fn run_as(
    key: String,
    send: impl FnOnce() -> Result<std::process::Output>,
) -> Result<(Vec<u8>, String)> {
    let done = attempt(key, false, false, send)?;
    let delay = done.delay;
    match done.status {
        401 | 403 => Err(Refused(format!(
            "Provider denied access. Check credentials and permissions. Requests paused for {delay} seconds."
        ), None)
        .into()),
        429 => bail!("Provider rate limit reached. Requests paused for {delay} seconds."),
        0 => Err(done.unanswered()),
        200..=299 if done.success => {
            let out = done.out?.stdout;
            let body = response(&out)?.0;
            let head = String::from_utf8_lossy(&out[..out.len() - body.len()]);
            let kind = head.lines().rev().filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("content-type"));
            Ok((body.to_vec(), kind.map_or_else(String::new, |(_, value)| value.trim().to_owned())))
        }
        301 | 302 | 303 | 307 | 308 if done.success => match done.out.as_ref().ok().and_then(|out| location(&out.stdout)) {
            Some(to) => Err(Moved(to).into()),
            None => bail!("Provider request failed (HTTP {})", done.status),
        },
        404 | 410 => Err(Gone(done.status).into()),
        status => bail!("Provider request failed (HTTP {status})"),
    }
}
/// A pause after a refused credential neither stops a `personal` request nor follows from one. HTTP 502 as the answer to a
/// `relayed` one is about another service, so it pauses nothing.
fn attempt(key: String, personal: bool, relayed: bool, send: impl FnOnce() -> Result<std::process::Output>) -> Result<Attempt> {
    let lane = {
        let mut all = LANES
            .lock()
            .map_err(|_| anyhow::anyhow!("Request scheduling unavailable"))?;
        all.entry(key.clone()).or_default().clone()
    };
    let mut state = lane
        .lock()
        .map_err(|_| anyhow::anyhow!("Service unavailable"))?;
    let mut db = store()?;
    state.blocked = state.blocked.max(until(&db, &key)?);
    let left = state.blocked.saturating_sub(clock()?);
    if left > 0 && !(personal && refused_there(&db, &key)?) {
        return Err(Cooling(left).into());
    }
    let gap = Duration::from_millis(match key.as_str() {
        TMDB => 500,
        XEM => 1000,
        _ => 250,
    });
    if let Some(last) = state.last {
        std::thread::sleep(gap.saturating_sub(last.elapsed()));
    }
    ensure!(
        !paused(&db, &key)?,
        "Provider paused. Review the credential and resume in Settings."
    );
    if key == TMDB {
        reserve(&mut db)?;
    }
    state.last = Some(Instant::now());
    let result = send();
    let (status, retry) = result
        .as_ref()
        .ok()
        .and_then(|out| response(&out.stdout).ok())
        .map_or((0, ""), |(_, status, retry)| (status, retry));
    let success = result.as_ref().is_ok_and(|r| r.status.success());
    let now = clock()?;
    let mut delay = wait(
        if !success && status < 400 { 0 } else { status },
        retry,
        now,
    );
    if personal && matches!(status, 401 | 403) || relayed && status == 502 {
        delay = 0;
    }
    if key == XEM && !(success && (200..300).contains(&status)) {
        delay = delay.max(XEM_FAILED);
    }
    if delay > 0 {
        state.blocked = now.saturating_add(delay).saturating_add(1);
        block(&db, &key, state.blocked, status)?;
    }
    if key == XEM && status == 403 {
        db.execute("INSERT OR IGNORE INTO paused(host) VALUES(?)", [XEM])?;
        bail!("TheXEM refused access. No more requests until you resume it in Settings.");
    }
    if key == TMDB && matches!(status, 401 | 403) {
        db.execute("INSERT OR IGNORE INTO paused(host) VALUES(?)", [TMDB])?;
        bail!(
            "TMDB denied access. Requests paused. Review your key and permissions before resuming in Settings."
        );
    }
    Ok(Attempt { status, success, delay, out: result })
}

#[test]
fn proxies_and_certificates_apply_by_address() {
    let proxy = |skipped: &[&str], skip_local| Proxy {
        url: "http://p.invalid:1".into(),
        skipped: skipped.iter().map(|s| s.to_string()).collect(),
        skip_local,
        wireguard: false,
    };
    let vpn = |skip_local| Proxy { wireguard: true, ..proxy(&[], skip_local) };
    for (name, on, off) in [("192.168.1.5", true, false), ("box", true, false), ("1.1.1.1", false, false), ("127.0.0.1", true, true)] {
        assert_eq!((vpn(true).skips("http", name, 80), vpn(false).skips("http", name, 80)), (on, off), "{name}");
    }
    assert!(!proxy(&[], true).skips("http", "192.168.1.5", 80));
    let all = proxy(&["*.skip.invalid", "10.0.0.0/8", "192.168.1.5-192.168.1.9", "one.invalid"], true);
    for (name, skipped) in [
        ("127.0.0.2", true),
        ("localhost", true),
        ("nas", true),
        ("a.skip.invalid", true),
        ("10.4.0.1", true),
        ("11.4.0.1", false),
        ("192.168.1.7", true),
        ("192.168.1.10", false),
        ("one.invalid", true),
        ("two.invalid", false),
    ] {
        assert_eq!(all.skips("http", name, 80), skipped, "{name}");
    }
    assert!(!proxy(&[], false).skips("http", "nas", 80));
    let unchecked = |checks, url: &str| {
        let mut cmd = Command::new("curl");
        Network { proxy: None, checks }.apply(&mut cmd, url);
        cmd.get_args().any(|a| a == "--insecure")
    };
    for (checks, url, off) in [
        ("enabled", "https://192.168.1.2/x", false),
        ("enabled", "https://localhost/x", true),
        ("local", "https://192.168.1.2:8443/x", true),
        ("local", "https://93.184.216.34/x", false),
        ("disabled", "https://93.184.216.34/x", true),
        ("disabled", "http://93.184.216.34/x", false),
    ] {
        assert_eq!(unchecked(checks, url), off, "{checks} {url}");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_budget_survives_pause_changes() -> Result<()> {
        let mut db = store()?;
        let now = clock()?;
        db.execute(
            "INSERT INTO tmdb_usage(stamp,requests) VALUES(?,?)",
            params![now, HOURLY],
        )?;
        assert_eq!(budget_wait(&db, now)?, 3601);
        assert!(reserve(&mut db).is_err());
        assert_eq!(budget_wait(&db, now + 3601)?, 0);
        Ok(())
    }
    #[test]
    fn people_have_lookups_of_their_own() -> Result<()> {
        let (db, now) = (store()?, clock()?);
        for _ in 0..2 {
            count(&db, 1, 2, now)?;
        }
        let e = count(&db, 1, 2, now + 60).unwrap_err();
        assert_eq!(patience(&e), Some(("You have used all your lookups for this hour. Please wait and try again in 60 minutes.".into(), Some(3541))));
        count(&db, 2, 2, now + 60)?;
        count(&db, 1, 0, now + 60)?;
        count(&db, 1, 2, now + 3661)
    }
    #[test]
    fn a_standstill_says_why_and_how_long() -> Result<()> {
        let (db, now) = (store()?, 1_000_000);
        assert_eq!(standstill(&db, now)?, None);
        block(&db, TMDB, now + 60, 0)?;
        assert_eq!(standstill(&db, now)?, Some(("TMDB cannot be reached right now. Please wait and try again in 1 minute.".into(), Some(60))));
        block(&db, TMDB, now + 900, 429)?;
        assert_eq!(standstill(&db, now)?, Some(("The limit for lookups at TMDB has been reached. Please wait and try again in 15 minutes.".into(), Some(900))));
        assert_eq!(standstill(&db, now + 900)?, None);
        db.execute("INSERT INTO tmdb_usage(stamp,requests) VALUES(?,?)", params![now, HOURLY])?;
        assert!(standstill(&db, now + 1000)?.is_some_and(|(text, wait)| text.contains("limit") && wait == Some(2601)));
        db.execute("INSERT INTO paused(host) VALUES(?)", [TMDB])?;
        assert!(standstill(&db, now)?.is_some_and(|(text, wait)| text.contains("administrator") && wait.is_none()));
        assert_eq!([span(1), span(5400), span(5401), span(129_601)], ["1 minute", "90 minutes", "2 hours", "2 days"]);
        Ok(())
    }
    #[test]
    fn retry_delays_honor_longer_server_instructions() {
        assert_eq!(wait(429, "", 0), 900);
        assert_eq!(wait(429, "-1", 0), 900);
        assert_eq!(wait(429, "3600", 0), 3600);
        assert_eq!(wait(429, "Thu, 01 Jan 1970 01:00:00 GMT", 50), 3550);
        assert_eq!(wait(503, "120", 0), 120);
        assert_eq!(wait(401, "1", 0), 3600);
        assert_eq!(wait(403, "", 0), 3600);
        assert_eq!(wait(200, "500", 0), 0);
    }
    #[test]
    fn binary_artwork_and_response_headers_are_separate() -> Result<()> {
        let (data, status, retry) = response(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/2 200\r\nContent-Type: image/jpeg\r\n\r\n\xff\xd8\xff\n\x00")?;
        assert_eq!(data, b"\xff\xd8\xff\n\x00");
        assert_eq!((status, retry), (200, ""));
        assert!(response(b"unknown").is_err());
        assert_eq!(
            host("https://IMAGE.tmdb.org:443/t/p/")?,
            host("https://api.themoviedb.org/3/")?
        );
        assert_eq!(
            host("https://user:password@example.invalid/api?token=x")?,
            "example.invalid:443"
        );
        assert_eq!(host("http://[::1]:8989/api")?, "[::1]:8989");
        assert_ne!(host("http://nas:8080")?, host("http://nas:6789")?);
        Ok(())
    }
    #[test]
    fn paused_requests_never_reach_the_transport() -> Result<()> {
        let first = run("https://cooldown.invalid/search", || {
            Ok(std::process::Output {
                status: std::process::ExitStatus::default(),
                stdout: b"HTTP/2 429\r\nRetry-After: 3600\r\n\r\n".to_vec(),
                stderr: vec![],
            })
        });
        assert!(first.unwrap_err().to_string().contains("3600"));
        let next = run("https://cooldown.invalid:443/other", || {
            panic!("unexpected request")
        });
        assert!(next.is_err());
        let mut sent = false;
        run("https://cooldown.invalid:8443/other", || {
            sent = true;
            Ok(std::process::Output {
                status: std::process::ExitStatus::default(),
                stdout: b"HTTP/2 200\r\n\r\n".to_vec(),
                stderr: vec![],
            })
        })?;
        assert!(sent, "another service on the same machine keeps working");
        Ok(())
    }
    #[test]
    fn thexem_waits_longer_and_answers_once_a_day() -> Result<()> {
        let db = store()?;
        assert!(claim(&db, "all 1", 1_000_000)?);
        assert!(claim(&db, "all 2", 1_000_000)?);
        assert!(!claim(&db, "all 1", 1_000_000 + 86399)?);
        assert!(claim(&db, "all 1", 1_000_000 + 86400)?);
        let failed = run_xem(|| {
            Ok(std::process::Output {
                status: std::process::ExitStatus::default(),
                stdout: b"HTTP/2 404\r\n\r\n".to_vec(),
                stderr: vec![],
            })
        });
        assert!(failed.is_err());
        let next = run_xem(|| panic!("unexpected request")).unwrap_err().to_string();
        assert!(next.contains("2160"), "{next}");
        Ok(())
    }
    #[test]
    fn saved_settings_clear_refusals_but_not_rate_limits() -> Result<()> {
        let db = store()?;
        for (key, status) in [("a:1", 401), ("b:1", 0), ("c:1", 429), ("d:1", 503)] {
            db.execute(
                "INSERT INTO cooldowns VALUES(?,9999999999,?)",
                params![key, status],
            )?;
        }
        assert!(clear_refusal(&db, "a:1")? && clear_refusal(&db, "b:1")?);
        assert!(!clear_refusal(&db, "c:1")? && !clear_refusal(&db, "d:1")?);
        Ok(())
    }
}
