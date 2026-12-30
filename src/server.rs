//! The HTTP server. Every connection has a thread of its own that reads requests before a worker sees them and sends the
//! answers, so that visitors who are slow, or never finish, keep no worker from the others. The forms of requests and
//! answers are those of tiny_http.
use super::*;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, BufWriter, Cursor, Error, ErrorKind, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, atomic::AtomicUsize, mpsc};
use std::time::Instant;
use tiny_http::HTTPVersion;

type Io<T> = std::io::Result<T>;
/// Connections at a time. For one more, the one that has been waiting longest is closed.
const MOST: usize = 256;
/// The first line and the headers together.
const HEAD: u64 = 64 << 10;
/// Bodies up to this size are complete before a worker sees the request. Only somebody who is signed in may send more.
const AHEAD: u64 = 64 << 10;
/// No route takes more: a backup with the form around it.
const LARGEST_BODY: u64 = maintenance::MAX_UPLOAD + (16 << 10);
/// Larger answers go straight to the connection instead of through memory.
const DIRECT: usize = 16 << 20;
/// How long a connection stays open between requests, how long a request may take, and how long nothing may move.
const IDLE: Duration = Duration::from_secs(75);
const WHOLE: Duration = Duration::from_secs(20);
const STALL: Duration = Duration::from_secs(30);
/// Somebody who takes longer than this to receive an answer may have to make room.
const SLOW: Duration = Duration::from_secs(10);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// Reads from a connection until a set time or, without one, for as long as something arrives.
struct Wire {
    stream: Arc<TcpStream>,
    until: Option<Instant>,
}
impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> Io<usize> {
        let left = self.until.map_or(STALL, |t| t.saturating_duration_since(Instant::now()));
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        (&*self.stream).read(buf)
    }
}
fn wrong() -> Error {
    ErrorKind::InvalidData.into()
}
/// The next line without its end. Only CR LF ends one: others could be read differently by a proxy in front.
fn line(from: &mut impl BufRead, most: &mut u64) -> Io<Vec<u8>> {
    let mut out = vec![];
    let size = from.by_ref().take(*most).read_until(b'\n', &mut out)? as u64;
    if !out.ends_with(b"\n") {
        return Err(if size == *most { ErrorKind::FileTooLarge } else { ErrorKind::UnexpectedEof }.into());
    }
    *most -= size;
    out.pop();
    if out.pop() != Some(b'\r') || out.contains(&b'\r') {
        return Err(wrong());
    }
    Ok(out)
}
/// The body of a request, which never reads into the next one.
struct Body {
    from: BufReader<Wire>,
    /// What is left of the body or, if it comes in chunks, of the present one.
    left: u64,
    chunked: bool,
    begun: bool,
}
impl Body {
    fn next_chunk(&mut self) -> Io<()> {
        let mut most = 1024;
        if std::mem::replace(&mut self.begun, true) && !line(&mut self.from, &mut most)?.is_empty() {
            return Err(wrong());
        }
        let text = String::from_utf8(line(&mut self.from, &mut most)?).map_err(|_| wrong())?;
        let size = text.split(';').next().unwrap_or_default().trim_end();
        if size.is_empty() || size.len() > 15 || !size.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(wrong());
        }
        self.left = u64::from_str_radix(size, 16).map_err(|_| wrong())?;
        if self.left == 0 {
            self.chunked = false;
            let mut most = 8192;
            while !line(&mut self.from, &mut most)?.is_empty() {}
        }
        Ok(())
    }
}
impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> Io<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 && self.chunked {
            self.next_chunk()?;
        }
        if self.left == 0 {
            return Ok(0);
        }
        let most = usize::try_from(self.left).map_or(buf.len(), |n| n.min(buf.len()));
        let n = self.from.read(&mut buf[..most])?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

struct Head {
    method: Method,
    url: String,
    version: HTTPVersion,
    headers: Vec<Header>,
    size: u64,
    chunked: bool,
    /// Whether the client waits for a word before it sends the body.
    asks: bool,
    keep: bool,
}
/// The status that answers a request that can't be read. None closes the connection without a word.
fn status(e: &Error) -> Option<u16> {
    match e.kind() {
        ErrorKind::InvalidData => Some(400),
        ErrorKind::FileTooLarge => Some(431),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => Some(408),
        _ => None,
    }
}
fn head(from: &mut BufReader<Wire>) -> std::result::Result<Head, Option<u16>> {
    let bad = Some(400);
    let mut most = HEAD;
    let mut next = || line(from, &mut most).map_err(|e| status(&e)).and_then(|l| String::from_utf8(l).ok().filter(|l| l.is_ascii()).ok_or(bad));
    let mut first = next()?;
    // Some clients end the body before with an empty line too many.
    if first.is_empty() {
        first = next()?;
    }
    let parts: Vec<&str> = first.split(' ').collect();
    let [method, url, version] = parts[..] else { return Err(bad) };
    let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    if !token(method) || !url.starts_with('/') || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(bad);
    }
    let version = match version {
        "HTTP/1.1" => HTTPVersion(1, 1),
        "HTTP/1.0" => HTTPVersion(1, 0),
        _ => return Err(Some(505)),
    };
    let mut headers: Vec<Header> = vec![];
    loop {
        let l = next()?;
        if l.is_empty() {
            break;
        }
        let (name, value) = l.split_once(':').filter(|(name, _)| token(name)).ok_or(bad)?;
        let value = value.trim_matches([' ', '\t']);
        if value.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
            return Err(bad);
        }
        if headers.len() == 100 {
            return Err(Some(431));
        }
        headers.push(Header::from_bytes(name, value).map_err(|()| bad)?);
    }
    let all = |name: &'static str| headers.iter().filter(|h| h.field.equiv(name)).map(|h| h.value.as_str()).collect::<Vec<_>>();
    let (sizes, coding, expect) = (all("Content-Length"), all("Transfer-Encoding"), all("Expect"));
    // Two answers to where a request ends would let one hide behind another.
    if all("Host").len() > 1 || sizes.len() + coding.len() > 1 || !coding.is_empty() && version == HTTPVersion(1, 0) {
        return Err(bad);
    }
    if coding.first().is_some_and(|c| !c.eq_ignore_ascii_case("chunked")) {
        return Err(Some(501));
    }
    let size = match sizes.first() {
        Some(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.parse().map_err(|_| Some(413))?,
        Some(_) => return Err(bad),
        None => 0,
    };
    if size > LARGEST_BODY {
        return Err(Some(413));
    }
    if expect.iter().any(|e| !e.eq_ignore_ascii_case("100-continue")) {
        return Err(Some(417));
    }
    let close = all("Connection").iter().flat_map(|c| c.split(',')).any(|c| c.trim().eq_ignore_ascii_case("close"));
    let (chunked, asks, keep) = (!coding.is_empty(), !expect.is_empty(), !close && version == HTTPVersion(1, 1));
    Ok(Head { method: method.parse().map_err(|()| bad)?, url: url.to_owned(), version, size, chunked, asks, keep, headers })
}

enum Answer {
    Whole(Vec<u8>),
    /// Already sent. Says whether that worked.
    Sent(bool),
    /// Somebody else has the connection from now on.
    Taken,
}
/// A request whose head and first 64 KiB have arrived. One that is dropped is answered as failed.
pub struct Request {
    method: Method,
    url: String,
    version: HTTPVersion,
    headers: Vec<Header>,
    peer: SocketAddr,
    body: Box<dyn Read + Send>,
    stream: Arc<TcpStream>,
    shared: Arc<Shared>,
    reply: Option<mpsc::Sender<Answer>>,
}
impl Request {
    pub fn method(&self) -> &Method {
        &self.method
    }
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }
    pub fn peer(&self) -> IpAddr {
        self.peer.ip().to_canonical()
    }
    pub fn as_reader(&mut self) -> &mut dyn Read {
        &mut self.body
    }
    pub fn respond<R: Read>(mut self, response: Response<R>) -> Io<()> {
        self.answer(response)
    }
    fn answer<R: Read>(&mut self, mut response: Response<R>) -> Io<()> {
        let Some(reply) = self.reply.take() else { return Ok(()) };
        dress(&mut response);
        let (version, bare) = (self.version.clone(), self.method == Method::Head);
        if response.data_length().is_some_and(|n| n > DIRECT) {
            let mut out = BufWriter::with_capacity(64 << 10, &*self.stream);
            let done = response.raw_print(&mut out, version, &self.headers, bare, None).and_then(|()| out.flush());
            let _ = reply.send(Answer::Sent(done.is_ok()));
        } else {
            let mut out = vec![];
            response.raw_print(&mut out, version, &self.headers, bare, None)?;
            self.shared.sending.fetch_add(1, Ordering::AcqRel);
            if reply.send(Answer::Whole(out)).is_err() {
                self.shared.sending.fetch_sub(1, Ordering::AcqRel);
            }
        }
        Ok(())
    }
    /// The connection itself, for answers that go on. It closes when the last copy is dropped.
    pub fn into_stream(mut self) -> Arc<TcpStream> {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(Answer::Taken);
        }
        self.stream.clone()
    }
}
impl Drop for Request {
    fn drop(&mut self) {
        let _ = self.answer(Response::empty(500));
    }
}
/// What every answer says, unless it says something else itself.
fn dress<R: Read>(response: &mut Response<R>) {
    for (name, value) in [("X-Content-Type-Options", "nosniff"), ("X-Frame-Options", "DENY"), ("Referrer-Policy", "no-referrer"), ("Server", "Slayarr")] {
        if !response.headers().iter().any(|h| h.field.equiv(name)) {
            response.add_header(Header::from_bytes(name, value).unwrap());
        }
    }
}

struct Open {
    stream: Arc<TcpStream>,
    since: Instant,
    phase: Phase,
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// For a request, or the rest of one.
    Waiting,
    /// A worker has the request.
    Working,
    Sending,
}
impl Open {
    /// Whether it may be closed for the sake of another one.
    fn spare(&self) -> bool {
        self.phase == Phase::Waiting || self.phase == Phase::Sending && self.since.elapsed() > SLOW
    }
}
#[derive(Default)]
struct Shared {
    queue: Mutex<VecDeque<Request>>,
    news: Condvar,
    open: Mutex<HashMap<u64, Open>>,
    sending: AtomicUsize,
}
impl Shared {
    fn mark(&self, id: u64, phase: Phase) {
        if let Some(open) = locked(&self.open).get_mut(&id) {
            (open.phase, open.since) = (phase, Instant::now());
        }
    }
}
/// Takes a connection off the list when its thread ends.
struct Listed(Arc<Shared>, u64);
impl Drop for Listed {
    fn drop(&mut self) {
        locked(&self.0.open).remove(&self.1);
    }
}

pub struct Server {
    shared: Arc<Shared>,
    address: SocketAddr,
}
impl Server {
    pub fn open(bind: &str, port: u16) -> Result<Self> {
        let listener = TcpListener::bind((bind.trim_matches(['[', ']']), port))?;
        let (address, shared) = (listener.local_addr()?, Arc::new(Shared::default()));
        let all = shared.clone();
        std::thread::Builder::new().name("accept".into()).spawn(move || {
            for id in 0.. {
                match listener.accept() {
                    Ok((stream, peer)) => admit(&all, id, stream, peer),
                    // Out of file handles, for example. Others may close soon.
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
        Ok(Self { shared, address })
    }
    pub fn address(&self) -> SocketAddr {
        self.address
    }
    pub fn recv_timeout(&self, limit: Duration) -> Option<Request> {
        let queue = locked(&self.shared.queue);
        let (mut queue, _) = self.shared.news.wait_timeout_while(queue, limit, |q| q.is_empty()).unwrap_or_else(|e| e.into_inner());
        queue.pop_front()
    }
    /// Lets the last answers out before the service ends.
    pub fn settle(&self) {
        let start = Instant::now();
        while self.shared.sending.load(Ordering::Acquire) > 0 && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
fn admit(shared: &Arc<Shared>, id: u64, stream: TcpStream, peer: SocketAddr) {
    let stream = Arc::new(stream);
    if stream.set_write_timeout(Some(STALL)).is_err() || stream.set_nodelay(true).is_err() {
        return;
    }
    {
        let mut open = locked(&shared.open);
        if open.len() >= MOST {
            let Some(oldest) = open.iter().filter(|(_, o)| o.spare()).min_by_key(|(_, o)| o.since).map(|(id, _)| *id) else { return };
            if let Some(gone) = open.remove(&oldest) {
                let _ = gone.stream.shutdown(Shutdown::Both);
            }
        }
        open.insert(id, Open { stream: stream.clone(), since: Instant::now(), phase: Phase::Waiting });
    }
    let listed = Listed(shared.clone(), id);
    // Without room for another thread, the connection closes.
    let _ = std::thread::Builder::new().name("visitor".into()).stack_size(256 << 10).spawn(move || attend(&listed, stream, peer));
}
/// Everything that is asked on one connection, one after the other.
fn attend(listed: &Listed, stream: Arc<TcpStream>, peer: SocketAddr) {
    let Listed(shared, id) = listed;
    let mut from = BufReader::new(Wire { stream: stream.clone(), until: None });
    loop {
        from.get_mut().until = Some(Instant::now() + IDLE);
        if from.fill_buf().map_or(true, <[u8]>::is_empty) {
            return;
        }
        from.get_mut().until = Some(Instant::now() + WHOLE);
        let head = match head(&mut from) {
            Ok(head) => head,
            Err(code) => return refuse(&stream, code),
        };
        if head.asks && (&*stream).write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() {
            return;
        }
        let mut body = Body { from, left: head.size, chunked: head.chunked, begun: false };
        let mut ahead = vec![];
        if let Err(e) = body.by_ref().take(AHEAD).read_to_end(&mut ahead) {
            return refuse(&stream, status(&e));
        }
        // A connection with an unfinished body can't be used again.
        let (body, rest): (Box<dyn Read + Send>, _) = if body.left == 0 && !body.chunked {
            (Box::new(Cursor::new(ahead)), Some(body.from))
        } else {
            body.from.get_mut().until = None;
            (Box::new(Cursor::new(ahead).chain(body)), None)
        };
        let keep = head.keep && rest.is_some();
        let (reply, answer) = mpsc::channel();
        shared.mark(*id, Phase::Working);
        let request = Request { method: head.method, url: head.url, version: head.version, headers: head.headers, peer, body, stream: stream.clone(), shared: shared.clone(), reply: Some(reply) };
        locked(&shared.queue).push_back(request);
        shared.news.notify_one();
        let answer = answer.recv();
        shared.mark(*id, Phase::Sending);
        match answer {
            Ok(Answer::Whole(text)) => {
                let sent = send(&stream, &text, keep);
                shared.sending.fetch_sub(1, Ordering::AcqRel);
                if sent.is_err() {
                    return;
                }
            }
            Ok(Answer::Sent(true)) => (),
            _ => return,
        }
        shared.mark(*id, Phase::Waiting);
        match rest {
            Some(rest) if keep => from = rest,
            _ => return leave(&stream),
        }
    }
}
fn send(mut stream: &TcpStream, text: &[u8], keep: bool) -> Io<()> {
    // The first line ends before the headers.
    let start = text.windows(2).position(|w| w == b"\r\n").map_or(0, |n| n + 2);
    if keep || start == 0 {
        return stream.write_all(text);
    }
    let mut all = Vec::with_capacity(text.len() + 19);
    all.extend(&text[..start]);
    all.extend(b"Connection: close\r\n");
    all.extend(&text[start..]);
    stream.write_all(&all)
}
fn refuse(stream: &TcpStream, code: Option<u16>) {
    let Some(code) = code else { return };
    let (mut response, mut text) = (Response::empty(code), vec![]);
    dress(&mut response);
    if response.raw_print(&mut text, HTTPVersion(1, 1), &[], false, None).is_ok() && send(stream, &text, false).is_ok() {
        leave(stream);
    }
}
/// Closes a connection. What still arrives is thrown away for a moment, or the client could lose the answer.
fn leave(mut stream: &TcpStream) {
    let until = Instant::now() + Duration::from_secs(5);
    let mut waste = [0; 8192];
    if stream.shutdown(Shutdown::Write).is_err() || stream.set_read_timeout(Some(Duration::from_secs(1))).is_err() {
        return;
    }
    while Instant::now() < until && stream.read(&mut waste).is_ok_and(|n| n > 0) {}
}

/// The headers that let a page run its own script and nothing else.
pub fn policy(html: &str) -> Header {
    let mut scripts = String::new();
    for script in html.split("<script>").skip(1).filter_map(|s| s.split_once("</script>")) {
        // Browsers make line endings uniform before they compare.
        let text = script.0.replace("\r\n", "\n").replace('\r', "\n");
        scripts.push_str(&format!(" 'sha256-{}'", http::base64(ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref())));
    }
    if scripts.is_empty() {
        scripts.push_str(" 'none'");
    }
    let text = format!("default-src 'none'; script-src{scripts}; style-src 'self' 'unsafe-inline'; img-src 'self' blob:; connect-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'");
    Header::from_bytes("Content-Security-Policy", text).unwrap()
}

/// Whether an address is this computer or in SLAYARR_TRUSTED_NETWORKS, where proxies are believed.
pub fn trusted(from: IpAddr, networks: &str) -> bool {
    let bits = |ip: IpAddr| match ip.to_canonical() {
        IpAddr::V4(ip) => (u128::from(ip.to_bits()) << 96, 32),
        IpAddr::V6(ip) => (ip.to_bits(), 128),
    };
    from.to_canonical().is_loopback()
        || networks.split(',').any(|entry| {
            let (name, length) = entry.trim().split_once('/').unwrap_or((entry.trim(), ""));
            let Ok(network) = name.parse() else {
                return false;
            };
            let ((a, size), (b, other)) = (bits(network), bits(from));
            let length = if length.is_empty() { Ok(size) } else { length.parse::<u32>() };
            size == other && length.is_ok_and(|n| n <= size && (n == 0 || (a ^ b) >> (128 - n) == 0))
        })
}
/// Who asks, for counting wrong guesses: the address or, as trusted proxies name it, the last one before them in
/// X-Forwarded-For. What stands further in front could be made up. With IPv6 it is the network, as people have a whole one.
pub fn visitor(peer: IpAddr, forwarded: &str, networks: &str) -> String {
    let mut who = peer;
    for name in forwarded.rsplit(',').map(str::trim) {
        if !trusted(who, networks) {
            break;
        }
        // Some proxies add the port.
        let Some(next) = name.parse().ok().or_else(|| name.parse::<SocketAddr>().ok().map(|a| a.ip())) else { break };
        who = next;
    }
    match who.to_canonical() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => format!("{:x}", ip.to_bits() >> 64),
    }
}
#[test]
fn a_flood_of_connections_shuts_nobody_out() -> Result<()> {
    let server = Server::open("127.0.0.1", 0)?;
    let ask = |mut s: &TcpStream| s.write_all(b"GET /ping HTTP/1.1\r\nHost: a\r\n\r\n");
    // One whose request is being worked on stays.
    let first = TcpStream::connect(server.address())?;
    ask(&first)?;
    let working = server.recv_timeout(Duration::from_secs(5)).context("no request")?;
    let idle = (0..MOST + 40).map(|_| TcpStream::connect(server.address())).collect::<Io<Vec<_>>>()?;
    for text in ["1", "2", "3"] {
        let next = TcpStream::connect(server.address())?;
        ask(&next)?;
        server.recv_timeout(Duration::from_secs(5)).context("no room")?.respond(Response::from_string(text))?;
        let mut got = [0; 12];
        next.set_read_timeout(Some(Duration::from_secs(5)))?;
        (&next).read_exact(&mut got)?;
        assert_eq!(&got, b"HTTP/1.1 200");
    }
    assert!(locked(&server.shared.open).len() <= MOST);
    working.respond(Response::from_string("late"))?;
    first.set_read_timeout(Some(Duration::from_secs(5)))?;
    assert!((&first).read(&mut [0; 12])? > 0);
    drop(idle);
    Ok(())
}
#[test]
fn visitors_behind_proxies() {
    for (peer, forwarded, who) in [
        ("192.0.2.1", "198.51.100.1", "192.0.2.1"),
        ("10.0.0.1", "", "10.0.0.1"),
        ("10.0.0.1", "203.0.113.1, 198.51.100.1", "198.51.100.1"),
        ("10.0.0.1", "198.51.100.1:4711, 10.0.0.2", "198.51.100.1"),
        ("::ffff:10.0.0.1", "[2001:db8:1:2::9]:80", "20010db800010002"),
        ("10.0.0.1", "198.51.100.1, unknown", "10.0.0.1"),
        ("127.0.0.1", "10.0.0.5", "10.0.0.5"),
    ] {
        assert_eq!(visitor(peer.parse().unwrap(), forwarded, "10.0.0.0/8"), who, "{peer} {forwarded}");
    }
}
