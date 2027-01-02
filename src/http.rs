//! One HTTP request to a service the person configured, paced and paused by `outbound`.
//! Addresses, headers and bodies reach curl on its standard input, never on its command line.
use super::*;
use std::io::Write;
use std::process::Stdio;

pub struct Request {
    method: &'static str,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    /// Sent as they are, or as the file of a form when that has a name.
    data: Option<Vec<u8>>,
    parts: Vec<String>,
    secure: bool,
    personal: bool,
    relayed: bool,
    seconds: u32,
    most: u64,
}
/// A body that is too long for curl's settings, on its way there.
struct Held(std::path::PathBuf);
impl Held {
    fn new(data: &[u8]) -> Result<Self> {
        use std::{os::unix::fs::OpenOptionsExt, sync::atomic::{AtomicU64, Ordering}};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis();
        let path = std::path::PathBuf::from(format!("slayarr-body-{now}-{}.sending.tmp", NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        let out = Self(path);
        file.write_all(data)?;
        Ok(out)
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
/// Curl reads at most about 100 kB in one line of its settings.
const LINE: usize = 60_000;
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Reply {
    pub fn good(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    /// Where the server moved the address that gave this answer.
    pub fn moved(&self, url: &str) -> Option<String> {
        let next = self.header("Location").filter(|_| matches!(self.status, 301 | 302 | 303 | 307 | 308))?;
        Some(if next.contains("://") {
            next.to_owned()
        } else {
            let host = url.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
            if next.starts_with('/') { format!("{host}{next}") } else { format!("{}/{next}", url.split('?').next().and_then(|u| u.rsplit_once('/')).map_or(host.as_str(), |u| u.0)) }
        })
    }
    pub fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.body).context("The service sent an answer that isn't JSON")
    }
}
/// A value inside double quotes, as curl's configuration file reads it.
pub fn quoted(value: &str) -> Result<String> {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => bail!("Text for a service can't contain a zero byte"),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}
pub fn query(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new()).extend_pairs(pairs).finish()
}
/// Adds parameters to an address that may already have some.
pub fn with_query(url: &str, pairs: &[(&str, &str)]) -> String {
    let joint = if !url.contains('?') { "?" } else if url.ends_with(['?', '&']) { "" } else { "&" };
    format!("{url}{joint}{}", query(pairs))
}
/// One part of an address, such as a name inside its path.
pub fn segment(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
impl Request {
    pub fn new(method: &'static str, url: impl Into<String>) -> Self {
        Self { method, url: url.into(), headers: vec![], body: None, data: None, parts: vec![], secure: false, personal: false, relayed: false, seconds: 30, most: 32 << 20 }
    }
    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }
    pub fn post(url: impl Into<String>) -> Self {
        Self::new("POST", url)
    }
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }
    pub fn basic(self, user: &str, password: &str) -> Self {
        let value = format!("Basic {}", base64(format!("{user}:{password}").as_bytes()));
        self.header("Authorization", &value)
    }
    pub fn text(mut self, kind: &str, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self.header("Content-Type", kind)
    }
    pub fn json(self, body: &Value) -> Self {
        self.text("application/json", body.to_string())
    }
    pub fn form(self, pairs: &[(&str, &str)]) -> Self {
        self.text("application/x-www-form-urlencoded", query(pairs))
    }
    pub fn bytes(mut self, kind: &str, body: Vec<u8>) -> Self {
        self.data = Some(body);
        self.header("Content-Type", kind)
    }
    /// A form with a file, and with the fields added by `field`.
    pub fn upload(mut self, field: &str, name: &str, kind: &str, file: Vec<u8>) -> Self {
        // curl reads quotes and backslashes in this name its own way.
        let name = name.replace(['"', '\\', ';'], "_");
        self.data = Some(file);
        self.parts.push(format!("{field}=@FILE;filename=\"{name}\";type={kind}"));
        self
    }
    pub fn field(mut self, name: &str, value: &str) -> Self {
        self.parts.push(format!("{name}={value}"));
        self
    }
    pub fn https_only(mut self) -> Self {
        self.secure = true;
        self
    }
    /// Carries what one person typed in. When the service refuses that, others can still use it.
    pub fn personal(mut self) -> Self {
        self.personal = true;
        self
    }
    /// Makes the service ask another one. When that one fails, this one is still well.
    pub fn relayed(mut self) -> Self {
        self.relayed = true;
        self
    }
    pub fn seconds(mut self, seconds: u32) -> Self {
        self.seconds = seconds;
        self
    }
    /// The most bytes of an answer.
    pub fn most(mut self, bytes: u64) -> Self {
        self.most = bytes;
        self
    }
    fn config(&self, held: Option<&Held>) -> Result<String> {
        ensure!(
            valid(&self.url) && self.url.starts_with("http") && !self.url.chars().any(char::is_control),
            "Use an address that starts with http:// or https://"
        );
        let mut config = format!("url = {}\nrequest = {}\n", quoted(&self.url)?, quoted(self.method)?);
        for (name, value) in &self.headers {
            ensure!(!value.chars().any(char::is_control), "Invalid {name} value");
            config.push_str(&format!("header = {}\n", quoted(&format!("{name}: {value}"))?));
        }
        if let Some(held) = held {
            let path = held.0.to_str().context("Invalid file name")?;
            if self.parts.is_empty() {
                config.push_str(&format!("data-binary = {}\n", quoted(&format!("@{path}"))?));
            }
            for part in &self.parts {
                config.push_str(&match part.split_once("=@FILE;") {
                    Some((field, rest)) => format!("form = {}\n", quoted(&format!("{field}=@{path};{rest}"))?),
                    None => format!("form-string = {}\n", quoted(part)?),
                });
            }
            return Ok(config);
        }
        match &self.body {
            Some(body) => config.push_str(&format!("data-raw = {}\n", quoted(body)?)),
            None if matches!(self.method, "POST" | "PUT") => config.push_str("data-raw = \"\"\n"),
            None => (),
        }
        Ok(config)
    }
    /// The answer, whatever its status. Fails only when the service can't be reached or is paused.
    pub fn send(self) -> Result<Reply> {
        let long = self.body.as_ref().filter(|b| b.len() > LINE).map(|b| b.as_bytes());
        let held = self.data.as_deref().or(long).map(Held::new).transpose()?;
        let config = self.config(held.as_ref())?;
        outbound::exchange(&self.url, self.personal, self.relayed, || {
            let mut child = outbound::command(&self.url)
                .args(["--globoff", "-sS", "--connect-timeout", "10", "--max-filesize", &self.most.to_string()])
                .args(["--proto", if self.secure { "=https" } else { "=http,https" }])
                .args(["--max-time", &self.seconds.to_string()])
                .args(["--user-agent", concat!("Slayarr/", env!("CARGO_PKG_VERSION")), "--config", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            child.stdin.take().context("Missing request stream")?.write_all(config.as_bytes())?;
            Ok(child.wait_with_output()?)
        })
    }
    /// The answer when the service accepted the request.
    pub fn ok(self) -> Result<Reply> {
        let reply = self.send()?;
        if !reply.good() {
            // Most services explain themselves in one of these.
            let said = reply.json().unwrap_or_default();
            let why = ["error", "description", "message", "errorDescription"].iter().find_map(|key| said[key].as_str()).unwrap_or_default();
            let why: String = why.chars().filter(|c| !c.is_control()).take(200).collect();
            bail!("The service refused the request (HTTP {}){}{why}", reply.status, if why.is_empty() { "" } else { ": " });
        }
        Ok(reply)
    }
}
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn base64(input: &[u8]) -> String {
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() { BASE64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' })
        }
    }
    out
}

#[test]
fn text_survives_curl_configuration_and_encoding() {
    assert_eq!(quoted("a\"b\\c\nd\te").unwrap(), "\"a\\\"b\\\\c\\nd\\te\"");
    assert!(quoted("a\0b").is_err());
    assert!(Request::get("http://x/").header("A", "b\r\nC: d").config(None).is_err());
    assert!(Request::get("file:///etc/passwd").config(None).is_err());
    for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
        assert_eq!(base64(plain.as_bytes()), coded);
    }
    assert_eq!(segment("a b/ü"), "a%20b%2F%C3%BC");
    assert_eq!(with_query("http://x/?a=1", &[("b", "c d")]), "http://x/?a=1&b=c+d");
}
