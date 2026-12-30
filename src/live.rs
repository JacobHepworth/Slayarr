//! Live updates in the form of Radarr's and Sonarr's SignalR hubs, at `/radarr/signalr/messages` and
//! `/sonarr/signalr/messages`. Triggers note what changed while somebody listens, and a worker tells it.
use super::*;
use http::base64;
use ring::rand::SecureRandom;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{ErrorKind, Write};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::Instant;

/// Where the web page listens. It only hears which things changed, and reads them through its own routes.
pub const PAGE: &str = "/live";
/// Ends every message of the hub protocol.
const END: char = '\u{1e}';
const MOST: usize = 64;
/// A client that takes nothing for this many messages is cut off.
const WAITING: usize = 5000;
const LARGEST: usize = 1 << 20;
const QUIET: Duration = Duration::from_secs(60);
const PING: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_secs(110);
const TICK: Duration = Duration::from_millis(200);

struct State {
    out: VecDeque<String>,
    ready: bool,
    closed: bool,
    /// Whether a transport has it at the moment.
    busy: bool,
    polled: bool,
    seen: Instant,
}
struct Line {
    /// Which hub it is on: Radarr's, Sonarr's or, if none, the web page's.
    tv: Option<bool>,
    state: Mutex<State>,
    news: Condvar,
}
static LINES: LazyLock<Mutex<HashMap<String, Arc<Line>>>> = LazyLock::new(Default::default);
fn lines() -> MutexGuard<'static, HashMap<String, Arc<Line>>> {
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}
impl Line {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn push(&self, message: String) {
        let mut state = self.state();
        if state.out.len() >= WAITING {
            state.closed = true;
        } else {
            state.out.push_back(message);
        }
        self.news.notify_all();
    }
    /// What is waiting, after at most `limit`. Nothing at all means that the line is closed.
    fn take(&self, limit: Duration) -> Option<String> {
        let mut state = self.state();
        let until = Instant::now() + limit;
        while state.out.is_empty() && !state.closed {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self.news.wait_timeout(state, left.min(TICK)).unwrap_or_else(|e| e.into_inner()).0;
        }
        if state.out.is_empty() && state.closed {
            return None;
        }
        Some(state.out.drain(..).collect())
    }
    /// What the client says: first a handshake, then pings and calls, of which this hub has none.
    fn hear(&self, text: &str) {
        self.state().seen = Instant::now();
        for message in text.split(END).filter(|m| !m.trim().is_empty()) {
            let v: Value = serde_json::from_str(message).unwrap_or_default();
            if !self.state().ready {
                let name = v["protocol"].as_str().unwrap_or_default();
                if name != "json" {
                    self.push(sealed(&json!({"error":format!("The protocol '{name}' is not supported.")})));
                    self.state().closed = true;
                    continue;
                }
                self.push(sealed(&json!({})));
                self.state().ready = true;
                if let Some(tv) = self.tv {
                    tell(tv, &json!({"name":"version","body":{"version":system::original(tv)}}));
                }
            } else if v["type"] == 7 {
                self.state().closed = true;
            } else if let (true, Some(id)) = (v["type"] == 1 || v["type"] == 4, v["invocationId"].as_str()) {
                self.push(sealed(&json!({"type":3,"invocationId":id,"error":"Unknown hub method"})));
            }
        }
        self.news.notify_all();
    }
}
fn sealed(v: &Value) -> String {
    format!("{v}{END}")
}
fn tell(tv: bool, message: &Value) {
    let text = sealed(&json!({"type":1,"target":"receiveMessage","arguments":[message]}));
    for line in lines().values().filter(|l| l.tv == Some(tv)) {
        if line.state().ready {
            line.push(text.clone());
        }
    }
}
fn listened(tv: bool) -> bool {
    lines().values().any(|l| l.tv == Some(tv) && l.state().ready)
}
fn watched() -> bool {
    lines().values().any(|l| l.tv.is_none())
}
/// Tells open pages what changed, without its contents.
fn announce(changed: &BTreeSet<String>) {
    if !changed.is_empty() {
        let text = sealed(&json!({"changed":changed}));
        for line in lines().values().filter(|l| l.tv.is_none()) {
            line.push(text.clone());
        }
    }
}
/// Whether a request is for a hub, and what it wants there.
fn route(url: &str) -> Option<(bool, &str)> {
    let path = url.split('?').next()?;
    let (tv, rest) = match path.strip_prefix("/radarr/") {
        Some(rest) => (false, rest),
        None => (true, path.strip_prefix("/sonarr/")?),
    };
    let rest = rest.strip_prefix("signalr/messages")?.trim_end_matches('/');
    matches!(rest, "" | "/negotiate").then_some((tv, rest))
}
pub fn wants(url: &str) -> bool {
    route(url).is_some()
}
fn open_line(tv: Option<bool>) -> Result<(String, Arc<Line>)> {
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| anyhow::anyhow!("No random numbers available"))?;
    let token = base64(&bytes).trim_end_matches('=').replace('+', "-").replace('/', "_");
    let mut all = lines();
    all.retain(|_, line| {
        let state = line.state();
        !state.closed && (state.busy || state.seen.elapsed() < QUIET)
    });
    ensure!(all.len() < MOST, "Too many live connections");
    let line = Arc::new(Line {
        tv,
        state: Mutex::new(State { out: VecDeque::new(), ready: tv.is_none(), closed: false, busy: false, polled: false, seen: Instant::now() }),
        news: Condvar::new(),
    });
    all.insert(token.clone(), line.clone());
    Ok((token, line))
}
fn close(token: &str) {
    if let Some(line) = lines().remove(token) {
        line.state().closed = true;
        line.news.notify_all();
    }
}
/// Ask everybody to come back later, because the service stops or restarts.
pub fn hang_up() {
    for (_, line) in lines().drain() {
        line.push(sealed(&json!({"type":7,"allowReconnect":true})));
        line.state().closed = true;
        line.news.notify_all();
    }
}
fn say(req: server::Request, status: u16, mime: &str, body: String) -> Result<()> {
    let mut response = Response::from_string(body).with_status_code(status);
    for (k, v) in [("Content-Type", mime), ("Cache-Control", "no-store"), ("X-Content-Type-Options", "nosniff")] {
        response.add_header(Header::from_bytes(k, v).unwrap());
    }
    Ok(req.respond(response)?)
}
pub fn serve(mut req: server::Request, url: &str, db: &Connection, trusted: bool) -> Result<()> {
    let (tv, rest) = route(url).context("Not a live connection")?;
    let query: Fields = form_urlencoded::parse(url.split_once('?').map_or("", |q| q.1).as_bytes()).into_owned().collect();
    let header = |k: &str| req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(k)).map(|h| h.value.as_str().to_owned());
    let key = catalog::option(db, "api_key")?;
    let given = query
        .get("access_token")
        .cloned()
        .or_else(|| header("x-api-key"))
        .or_else(|| header("authorization").map(|v| v.replace("Bearer ", "")))
        .unwrap_or_default();
    if key.is_empty() || !trusted || !account::equal(given.as_bytes(), key.as_bytes()) {
        return say(req, 401, "text/plain", String::new());
    }
    let post = req.method() == &Method::Post;
    if rest == "/negotiate" {
        if !post {
            return say(req, 405, "text/plain", String::new());
        }
        let Ok((token, _)) = open_line(Some(tv)) else { return say(req, 503, "text/plain", "Too many live connections".into()) };
        let transports = json!([{"transport":"WebSockets","transferFormats":["Text","Binary"]},{"transport":"ServerSentEvents","transferFormats":["Text"]},{"transport":"LongPolling","transferFormats":["Text","Binary"]}]);
        let newer = query.get("negotiateVersion").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0) > 0;
        let answer = if newer {
            json!({"negotiateVersion":1,"connectionId":token,"connectionToken":token,"availableTransports":transports})
        } else {
            json!({"negotiateVersion":0,"connectionId":token,"availableTransports":transports})
        };
        return say(req, 200, "application/json", answer.to_string());
    }
    let socket = header("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let found = query.get("id").map(|id| (id.clone(), lines().get(id).filter(|l| l.tv == Some(tv)).cloned()));
    let (token, line) = match found {
        Some((id, Some(line))) => (id, line),
        Some(_) => return say(req, 404, "text/plain", "No Connection with that ID".into()),
        // Only a WebSocket can do without negotiating first.
        None if socket => match open_line(Some(tv)) {
            Ok(new) => new,
            Err(e) => return say(req, 503, "text/plain", e.to_string()),
        },
        None => return say(req, 400, "text/plain", "Connection ID required".into()),
    };
    if req.method() == &Method::Delete {
        close(&token);
        return say(req, 202, "text/plain", String::new());
    }
    if post {
        let mut data = vec![];
        req.as_reader().take(LARGEST as u64 + 1).read_to_end(&mut data)?;
        if data.len() > LARGEST {
            return say(req, 413, "text/plain", String::new());
        }
        line.hear(&String::from_utf8_lossy(&data));
        return say(req, 202, "text/plain", String::new());
    }
    if req.method() != &Method::Get {
        return say(req, 405, "text/plain", String::new());
    }
    {
        let mut state = line.state();
        if state.busy {
            drop(state);
            return say(req, 409, "text/plain", "The connection is already in use".into());
        }
        state.busy = true;
    }
    let events = header("accept").is_some_and(|v| v.contains("text/event-stream"));
    let accept = header("sec-websocket-key");
    // These last for as long as the client stays, so none of them may keep a worker.
    std::thread::Builder::new().name("live".into()).spawn(move || {
        let _ = if socket {
            web_socket(req, &line, accept)
        } else if events {
            event_stream(req, &line)
        } else {
            let done = long_poll(req, &line);
            let mut state = line.state();
            state.busy = false;
            state.seen = Instant::now();
            if !state.closed {
                return;
            }
            done
        };
        close(&token);
    })?;
    Ok(())
}
pub fn page(req: server::Request, db: &Connection, trusted: bool) -> Result<()> {
    if !trusted {
        return say(req, 401, "text/plain", String::new());
    }
    let find = |k: &str| req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(k)).map(|h| h.value.as_str().to_owned());
    let (upgrade, key) = (find("upgrade"), find("sec-websocket-key"));
    if !upgrade.is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        return say(req, 400, "text/plain", String::new());
    }
    let (token, line) = match open_line(None) {
        Ok(new) => new,
        Err(e) => return say(req, 503, "text/plain", e.to_string()),
    };
    line.state().busy = true;
    // From here on every change counts, so this doesn't wait for the worker to notice the page.
    db.execute("INSERT OR IGNORE INTO live_on VALUES(1)", [])?;
    std::thread::Builder::new().name("live".into()).spawn(move || {
        let _ = web_socket(req, &line, key);
        close(&token);
    })?;
    Ok(())
}
fn long_poll(req: server::Request, line: &Line) -> Result<()> {
    // The first request only confirms the connection.
    if !std::mem::replace(&mut line.state().polled, true) {
        return say(req, 200, "text/plain", String::new());
    }
    match line.take(POLL) {
        Some(text) => say(req, 200, "text/plain", text),
        None => say(req, 204, "text/plain", String::new()),
    }
}
fn event_stream(req: server::Request, line: &Line) -> Result<()> {
    let held = req.into_stream();
    let mut out = &*held;
    out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache, no-store\r\nX-Content-Type-Options: nosniff\r\nX-Accel-Buffering: no\r\nConnection: close\r\n\r\n:\r\n\r\n")?;
    out.flush()?;
    while let Some(text) = line.take(PING) {
        ensure!(line.state().seen.elapsed() < QUIET, "The client went silent");
        let text = if text.is_empty() { sealed(&json!({"type":6})) } else { text };
        // JSON has no line breaks of its own.
        out.write_all(format!("data: {text}\r\n\r\n").as_bytes())?;
        out.flush()?;
    }
    Ok(())
}
fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | kind];
    match data.len() {
        n if n < 126 => out.push(n as u8),
        n if n <= 0xffff => {
            out.push(126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend(data);
    out
}
/// The first whole frame of `buffer`: whether it is the last of its message, its kind and its contents.
fn unframe(buffer: &mut Vec<u8>) -> Result<Option<(bool, u8, Vec<u8>)>> {
    if buffer.len() < 2 {
        return Ok(None);
    }
    ensure!(buffer[1] & 0x80 != 0 && buffer[0] & 0x70 == 0, "Invalid frame");
    let extra = match buffer[1] & 0x7f {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    if buffer.len() < 6 + extra {
        return Ok(None);
    }
    let size = match extra {
        0 => u64::from(buffer[1] & 0x7f),
        _ => buffer[2..2 + extra].iter().fold(0, |n, b| n << 8 | u64::from(*b)),
    };
    ensure!(size <= LARGEST as u64, "Message too large");
    let (start, size) = (6 + extra, size as usize);
    if buffer.len() < start + size {
        return Ok(None);
    }
    let mask: [u8; 4] = buffer[start - 4..start].try_into()?;
    let data = buffer[start..start + size].iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m).collect();
    let head = buffer[0];
    buffer.drain(..start + size);
    Ok(Some((head & 0x80 != 0, head & 0x0f, data)))
}
fn web_socket(req: server::Request, line: &Line, key: Option<String>) -> Result<()> {
    let Some(key) = key else { return say(req, 400, "text/plain", String::new()) };
    let proof = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    let held = req.into_stream();
    let mut stream = &*held;
    stream.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nConnection: upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: {}\r\n\r\n", base64(proof.as_ref())).as_bytes())?;
    stream.set_read_timeout(Some(TICK))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let (mut buffer, mut whole, mut chunk, mut spoke) = (vec![], vec![], [0u8; 8192], Instant::now());
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(n) => buffer.extend(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => (),
            Err(e) => return Err(e.into()),
        }
        while let Some((last, kind, data)) = unframe(&mut buffer)? {
            line.state().seen = Instant::now();
            match kind {
                0..=2 => {
                    whole.extend(data);
                    ensure!(whole.len() <= LARGEST, "Message too large");
                    if last {
                        line.hear(&String::from_utf8_lossy(&std::mem::take(&mut whole)));
                    }
                }
                8 => return Ok(stream.write_all(&frame(8, &data))?),
                9 => stream.write_all(&frame(10, &data))?,
                _ => (),
            }
        }
        ensure!(line.state().seen.elapsed() < QUIET, "The client went silent");
        match line.take(Duration::ZERO) {
            Some(text) if !text.is_empty() => {
                stream.write_all(&frame(1, text.as_bytes()))?;
                spoke = Instant::now();
            }
            Some(_) if spoke.elapsed() >= PING => {
                stream.write_all(&frame(1, sealed(&json!({"type":6})).as_bytes()))?;
                spoke = Instant::now();
            }
            Some(_) => (),
            // 1000: closed as intended.
            None => return Ok(stream.write_all(&frame(8, &1000u16.to_be_bytes()))?),
        }
    }
}

/// Note a change that no trigger sees.
pub fn note(db: &Connection, what: &str, item: i64, action: &str) -> Result<()> {
    db.execute("INSERT INTO live(what,item,action) SELECT ?,?,? WHERE EXISTS(SELECT 1 FROM live_on)", params![what, item, action])?;
    Ok(())
}
fn versions(tv: bool) -> &'static [&'static str] {
    if tv { &["v3", "v5"] } else { &["v3"] }
}
fn resource(db: &Connection, tv: bool, version: &str, path: &str) -> Option<Value> {
    let app = if tv { "sonarr" } else { "radarr" };
    let v = compat::read(db, &format!("/{app}/api/{version}/{path}")).ok()?;
    Some(languages::outward(v, tv)).filter(|v| !v.is_null())
}
fn send(tv: bool, version: &str, name: &str, action: &str, resource: Option<Value>) {
    let mut body = json!({"action":action});
    if let Some(v) = resource {
        body["resource"] = v;
    }
    let mut message = json!({"name":name,"body":body});
    if tv {
        message["version"] = json!(if version == "v5" { 5 } else { 3 });
    }
    tell(tv, &message);
}
/// One noted change, as the messages that upstream sends about it.
fn report(db: &Connection, tv: bool, what: &str, item: i64, action: &str) {
    let (path, names): (&str, &[&str]) = match (what, tv) {
        ("movie", false) => ("movie", &["movie"]),
        ("moviefile", false) => ("moviefile", &["moviefile"]),
        ("collection", false) => ("collection", &["collection"]),
        ("moviestate", false) => ("movie", &["calendar", "wanted/cutoff", "wanted/missing"]),
        ("series", true) => ("series", &["series"]),
        ("episodefile", true) => ("episodefile", &["episodefile"]),
        ("episodestate", true) => ("episode", &["calendar", "episode", "wanted/cutoff", "wanted/missing"]),
        ("command", _) => ("command", &["command"]),
        ("health", _) => ("", &["health"]),
        ("task", _) => ("", &["system/task"]),
        ("commands", _) => ("", &["command"]),
        ("tag", _) => ("", &["tag"]),
        ("queue", _) => ("", &["queue", "queue/details"]),
        _ => return,
    };
    for version in versions(tv) {
        let body = match action {
            "deleted" => Some(json!({"id":item})),
            "sync" => None,
            _ => match resource(db, tv, version, &format!("{path}/{item}")) {
                Some(v) => Some(v),
                None => continue,
            },
        };
        for name in names {
            // Upstream announces a removal without its number first.
            send(tv, version, name, action, body.clone());
        }
    }
}
const SETTINGS: [&str; 7] = ["indexer", "downloadclient", "importlist", "notification", "metadata", "rootfolder", "qualitydefinition"];
type Known = BTreeMap<(bool, &'static str, &'static str), BTreeMap<i64, Value>>;
/// Settings live in many tables, so what the API says about them is compared.
fn compare(db: &Connection, known: &mut Known, changed: &mut BTreeSet<String>) {
    let page = watched();
    for tv in [false, true] {
        let app = listened(tv);
        if !app && !page {
            known.retain(|k, _| k.0 != tv);
            continue;
        }
        // The page asks with the numbers of the older API.
        for version in versions(tv).iter().filter(|v| app || **v == "v3") {
            for setting in SETTINGS {
                let name = if setting == "notification" && *version == "v5" { "connection" } else { setting };
                let Some(Value::Array(rows)) = resource(db, tv, version, name) else { continue };
                let now: BTreeMap<i64, Value> = rows
                    .into_iter()
                    .filter_map(|mut row| {
                        // The free space of a folder changes all the time.
                        if setting == "rootfolder" {
                            row = json!({"id":row["id"],"path":row["path"]});
                        }
                        Some((row["id"].as_i64()?, row))
                    })
                    .collect();
                let Some(old) = known.insert((tv, version, setting), now.clone()) else { continue };
                if old != now {
                    changed.insert(setting.into());
                }
                if setting == "qualitydefinition" {
                    if old != now {
                        send(tv, version, name, "sync", None);
                    }
                    continue;
                }
                for (id, row) in &now {
                    let action = match old.get(id) {
                        None => "created",
                        Some(before) if before != row => "updated",
                        _ => continue,
                    };
                    let row = if setting == "rootfolder" { resource(db, tv, version, &format!("{name}/{id}")).unwrap_or_else(|| row.clone()) } else { row.clone() };
                    send(tv, version, name, action, Some(row));
                }
                for id in old.keys().filter(|id| !now.contains_key(id)) {
                    send(tv, version, name, "deleted", Some(json!({"id":id})));
                }
            }
        }
    }
}
pub fn start() -> Result<std::thread::JoinHandle<()>> {
    let db = open()?;
    db.execute_batch("DELETE FROM live_on; DELETE FROM live;")?;
    Ok(std::thread::Builder::new().name("live-updates".into()).spawn(move || {
        let (mut on, mut stamp, mut known, mut status) = (false, 0i64, Known::new(), None::<Instant>);
        let (mut dirty, mut looked) = (false, Instant::now());
        while running() {
            std::thread::sleep(Duration::from_millis(250));
            let wanted = listened(false) || listened(true) || watched();
            let mut changed = BTreeSet::new();
            let result = (|| -> Result<()> {
                if wanted != on {
                    db.execute_batch(if wanted { "INSERT OR IGNORE INTO live_on VALUES(1);" } else { "DELETE FROM live_on; DELETE FROM live;" })?;
                    on = wanted;
                    known.clear();
                    dirty = on;
                }
                if !on {
                    return Ok(());
                }
                let now: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
                if now != stamp {
                    stamp = now;
                    dirty = true;
                    let mut found = db.prepare_cached("DELETE FROM live RETURNING id,what,item,action")?;
                    let mut rows = found
                        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    rows.sort();
                    // The state is read now, so telling it once is enough.
                    let mut told = std::collections::HashSet::new();
                    rows.retain(|(_, what, item, action)| told.insert((what.clone(), *item, action.clone())));
                    for (_, what, item, action) in rows {
                        changed.insert(what.clone());
                        for tv in [false, true] {
                            if listened(tv) {
                                report(&db, tv, &what, item, &action);
                            }
                        }
                        if what == "queue" {
                            status.get_or_insert_with(Instant::now);
                        }
                    }
                }
                // As upstream, the totals wait until the queue has settled.
                if status.is_some_and(|t| t.elapsed() >= Duration::from_secs(5)) {
                    status = None;
                    for tv in [false, true] {
                        for version in versions(tv).iter().filter(|_| listened(tv)) {
                            if let Some(v) = resource(&db, tv, version, "queue/status") {
                                send(tv, version, "queue/status", "updated", Some(v));
                            }
                        }
                    }
                }
                if dirty && (known.is_empty() || looked.elapsed() >= Duration::from_secs(2)) {
                    (dirty, looked) = (false, Instant::now());
                    compare(&db, &mut known, &mut changed);
                }
                Ok(())
            })();
            announce(&changed);
            if let Err(e) = result {
                eprintln!("Live updates: {}", logs::redact(&e.to_string()));
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        hang_up();
    })?)
}
#[test]
fn frames_of_a_web_socket() -> Result<()> {
    for size in [0, 5, 125, 126, 65535, 65536] {
        let text = vec![b'a'; size];
        let plain = frame(1, &text);
        // A client masks what it sends.
        let head = plain.len() - size;
        let mut sent = plain[..head].to_vec();
        sent[1] |= 0x80;
        sent.extend([1, 2, 3, 4]);
        sent.extend(text.iter().zip([1, 2, 3, 4].iter().cycle()).map(|(b, m)| b ^ m));
        let rest = sent.split_off(sent.len() - 1);
        assert!(unframe(&mut sent)?.is_none());
        sent.extend(rest);
        sent.push(9);
        assert_eq!(unframe(&mut sent)?, Some((true, 1, text)));
        assert_eq!(sent, [9]);
    }
    assert!(unframe(&mut frame(1, b"unmasked")).is_err());
    assert!(unframe(&mut vec![0x81, 0xff, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_err());
    Ok(())
}
#[test]
fn addresses_of_the_hubs() {
    assert_eq!(route("/radarr/signalr/messages?id=1"), Some((false, "")));
    assert_eq!(route("/sonarr/signalr/messages/negotiate?negotiateVersion=1"), Some((true, "/negotiate")));
    for other in ["/prowlarr/signalr/messages", "/signalr/messages", "/radarr/signalr/messages/other", "/radarr/signalr/messagesnegotiate"] {
        assert!(!wants(other), "{other}");
    }
}
