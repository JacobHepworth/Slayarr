//! Userspace WireGuard tunnel, IP stack, in-tunnel DNS and local SOCKS5 proxy.
//! Runs without container privileges or kernel interfaces.
use super::*;
use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use ring::rand::{SecureRandom, SystemRandom};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dns, tcp};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr, Ipv4Address, Ipv6Address};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MASK: &str = "********";
const DEFAULT_MTU: usize = 1420;
const HANDSHAKE_FALLBACK: Duration = Duration::from_millis(2000);
const KILLSWITCH_TIMEOUT: Duration = Duration::from_millis(3500);
/// How long a request waits for the silent peer before the peer is asked for a new handshake. Well below both limits above.
const NUDGE: Duration = Duration::from_millis(800);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IpNet {
    pub addr: IpAddr,
    pub prefix: u8,
}
impl IpNet {
    fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        let (ip_part, prefix_part) = match s.split_once('/') {
            Some((a, p)) => (a.trim(), Some(p.trim())),
            None => (s, None),
        };
        let addr: IpAddr = ip_part.parse().with_context(|| format!("Invalid IP address: {ip_part}"))?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix_part {
            Some(p) => p
                .parse::<u8>()
                .ok()
                .filter(|n| *n <= max)
                .with_context(|| format!("Invalid subnet prefix in {s}"))?,
            None => max,
        };
        Ok(Self { addr, prefix })
    }
    fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(net), IpAddr::V4(target)) => {
                if self.prefix == 0 {
                    true
                } else {
                    let shift = 32 - u32::from(self.prefix);
                    (u32::from(net) >> shift) == (u32::from(target) >> shift)
                }
            }
            (IpAddr::V6(net), IpAddr::V6(target)) => {
                if self.prefix == 0 {
                    true
                } else {
                    let shift = 128 - u32::from(self.prefix);
                    (u128::from(net) >> shift) == (u128::from(target) >> shift)
                }
            }
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct PeerConfig {
    pub public_key: [u8; 32],
    pub preshared_key: Option<[u8; 32]>,
    pub endpoint: String,
    pub allowed_ips: Vec<IpNet>,
    pub keepalive: Option<u16>,
}

#[derive(Clone)]
pub struct Config {
    pub private_key: [u8; 32],
    pub addresses: Vec<IpNet>,
    pub dns: Vec<IpAddr>,
    pub mtu: usize,
    pub peers: Vec<PeerConfig>,
}

fn decode_base64_32(input: &str, field: &str) -> Result<[u8; 32]> {
    let s = input.trim();
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    ensure!(clean.len() == 44 && clean[43] == b'=' && clean[42] != b'=', "Invalid WireGuard {field}");
    let mut out = Vec::with_capacity(33);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0]).with_context(|| format!("Invalid WireGuard {field}"))?;
        let b = val(chunk[1]).with_context(|| format!("Invalid WireGuard {field}"))?;
        let c = val(chunk[2]).with_context(|| format!("Invalid WireGuard {field}"))?;
        let d = if chunk[3] == b'=' { 0 } else { val(chunk[3]).with_context(|| format!("Invalid WireGuard {field}"))? };
        out.push((a << 2) | (b >> 4));
        out.push((b << 4) | (c >> 2));
        if chunk[3] != b'=' {
            out.push((c << 6) | d);
        }
    }
    out.try_into().map_err(|_| anyhow::anyhow!("Invalid WireGuard {field}"))
}

pub fn split_endpoint(endpoint: &str) -> Result<(String, u16)> {
    let s = endpoint.trim();
    ensure!(!s.is_empty() && !s.chars().any(char::is_whitespace), "Invalid WireGuard Endpoint");
    let (host, port_str) = if let Some(rest) = s.strip_prefix('[') {
        let (h, tail) = rest.split_once(']').context("Invalid IPv6 WireGuard Endpoint")?;
        let p = tail.strip_prefix(':').context("Missing port in WireGuard Endpoint")?;
        (h.trim(), p.trim())
    } else {
        let (h, p) = s.rsplit_once(':').context("WireGuard Endpoint must be host:port")?;
        ensure!(!h.contains(':'), "Wrap IPv6 WireGuard Endpoint host in brackets, as [addr]:port");
        (h.trim(), p.trim())
    };
    ensure!(!host.is_empty(), "Missing host in WireGuard Endpoint");
    let port: u16 = port_str
        .parse()
        .ok()
        .filter(|p| *p > 0)
        .context("Invalid port in WireGuard Endpoint")?;
    Ok((host.to_owned(), port))
}

fn strip_comment(line: &str) -> &str {
    match line.find(['#', ';']) {
        Some(idx) => &line[..idx],
        None => line,
    }
}

/// Replace PrivateKey and PresharedKey values with asterisks for API and UI display.
pub fn mask(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let mut out = Vec::new();
    for raw in text.lines() {
        // A key that is commented out is still a key.
        let code = strip_comment(raw.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '#' | ';')));
        if let Some((k, v)) = code.split_once('=') {
            let key = k.trim();
            if (key.eq_ignore_ascii_case("PrivateKey") || key.eq_ignore_ascii_case("PresharedKey")) && !v.trim().is_empty() {
                let comment = if raw.trim_start().starts_with(['#', ';']) { "# " } else { "" };
                out.push(format!("{comment}{key} = {MASK}"));
                continue;
            }
        }
        out.push(raw.to_owned());
    }
    out.join("\n")
}

/// Restore masked PrivateKey and PresharedKey values from the previously stored configuration.
pub fn merge_secrets(submitted: &str, existing: &str) -> String {
    if submitted.trim().is_empty() || !submitted.contains(MASK) {
        return submitted.to_owned();
    }
    #[derive(Default)]
    struct StoredPeer {
        pubkey: String,
        psk: Option<String>,
    }
    let mut old_priv: Option<String> = None;
    let mut old_peers: Vec<StoredPeer> = Vec::new();
    let mut section = "";
    for raw in existing.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let sec = sec.trim();
            if sec.eq_ignore_ascii_case("Interface") {
                section = "interface";
            } else if sec.eq_ignore_ascii_case("Peer") {
                section = "peer";
                old_peers.push(StoredPeer::default());
            } else {
                section = "";
            }
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim(), v.trim());
            if section == "interface" && k.eq_ignore_ascii_case("PrivateKey") && !v.is_empty() && v != MASK {
                old_priv = Some(v.to_owned());
            } else if section == "peer"
                && let Some(peer) = old_peers.last_mut()
            {
                if k.eq_ignore_ascii_case("PublicKey") {
                    peer.pubkey = v.to_owned();
                } else if k.eq_ignore_ascii_case("PresharedKey") && !v.is_empty() && v != MASK {
                    peer.psk = Some(v.to_owned());
                }
            }
        }
    }

    // First pass over submitted: collect PublicKey per [Peer] index so PresharedKey matches in any key order.
    let mut new_peer_pubkeys: Vec<String> = Vec::new();
    section = "";
    for raw in submitted.lines() {
        let line = strip_comment(raw).trim();
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if sec.trim().eq_ignore_ascii_case("Peer") {
                section = "peer";
                new_peer_pubkeys.push(String::new());
            } else {
                section = "";
            }
            continue;
        }
        if section == "peer"
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("PublicKey")
            && let Some(last) = new_peer_pubkeys.last_mut()
        {
            *last = v.trim().to_owned();
        }
    }

    let mut out = Vec::new();
    let mut peer_idx: Option<usize> = None;
    section = "";
    for raw in submitted.lines() {
        let code = strip_comment(raw);
        let trimmed = code.trim();
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let sec = sec.trim();
            if sec.eq_ignore_ascii_case("Interface") {
                section = "interface";
            } else if sec.eq_ignore_ascii_case("Peer") {
                section = "peer";
                peer_idx = Some(peer_idx.map_or(0, |i| i + 1));
            } else {
                section = "";
            }
            out.push(raw.to_owned());
            continue;
        }
        if let Some((k, v)) = code.split_once('=') {
            let (key, val) = (k.trim(), v.trim());
            if section == "interface" && key.eq_ignore_ascii_case("PrivateKey") && val == MASK
                && let Some(secret) = &old_priv
            {
                out.push(format!("{key} = {secret}"));
                continue;
            }
            if section == "peer" && key.eq_ignore_ascii_case("PresharedKey") && val == MASK
                && let Some(idx) = peer_idx
            {
                let pubkey = new_peer_pubkeys.get(idx).map(String::as_str).unwrap_or("");
                let found = old_peers
                    .iter()
                    .find(|p| !pubkey.is_empty() && p.pubkey == pubkey)
                    .and_then(|p| p.psk.as_ref())
                    .or_else(|| old_peers.get(idx).and_then(|p| p.psk.as_ref()));
                if let Some(secret) = found {
                    out.push(format!("{key} = {secret}"));
                    continue;
                }
            }
        }
        out.push(raw.to_owned());
    }
    out.join("\n")
}

pub fn parse(text: &str) -> Result<Config> {
    ensure!(!text.trim().is_empty(), "Provide a WireGuard configuration");
    let mut section = "";
    let mut private_key: Option<[u8; 32]> = None;
    let mut addresses: Vec<IpNet> = Vec::new();
    let mut dns: Vec<IpAddr> = Vec::new();
    let mut mtu: Option<usize> = None;

    #[derive(Default)]
    struct DraftPeer {
        public_key: Option<[u8; 32]>,
        preshared_key: Option<[u8; 32]>,
        endpoint: Option<String>,
        allowed_ips: Vec<IpNet>,
        keepalive: Option<u16>,
    }
    let mut peers: Vec<DraftPeer> = Vec::new();

    for (line_no, raw) in text.lines().enumerate() {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let sec = sec.trim();
            if sec.eq_ignore_ascii_case("Interface") {
                section = "interface";
            } else if sec.eq_ignore_ascii_case("Peer") {
                section = "peer";
                peers.push(DraftPeer::default());
            } else {
                bail!("Unknown WireGuard section [{sec}] on line {}", line_no + 1);
            }
            continue;
        }
        let (k, v) = line
            .split_once('=')
            .with_context(|| format!("Expected Key = Value on line {}", line_no + 1))?;
        let (key, val) = (k.trim(), v.trim());
        match section {
            "interface" => match key.to_ascii_lowercase().as_str() {
                "privatekey" => {
                    ensure!(val != MASK, "Enter the WireGuard PrivateKey");
                    private_key = Some(decode_base64_32(val, "PrivateKey")?);
                }
                "address" => {
                    for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        addresses.push(IpNet::parse(part)?);
                    }
                }
                "dns" => {
                    for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        // Search domains in wg-quick configs are ignored; IP servers are used inside the tunnel.
                        if let Ok(ip) = part.parse::<IpAddr>() {
                            dns.push(ip);
                        }
                    }
                }
                "mtu" => {
                    let parsed: usize = val
                        .parse()
                        .ok()
                        .filter(|n| (576..=65535).contains(n))
                        .context("WireGuard MTU must be between 576 and 65535")?;
                    mtu = Some(parsed);
                }
                // Standard wg-quick directives that do not apply in userspace mode.
                "listenport" | "table" | "fwmark" | "preup" | "postup" | "predown" | "postdown" | "saveconfig" => {}
                _ => bail!("Unsupported WireGuard Interface setting: {key}"),
            },
            "peer" => {
                let peer = peers.last_mut().context("Missing [Peer] section")?;
                match key.to_ascii_lowercase().as_str() {
                    "publickey" => peer.public_key = Some(decode_base64_32(val, "PublicKey")?),
                    "presharedkey" if !val.is_empty() => {
                        ensure!(val != MASK, "Enter the WireGuard PresharedKey");
                        peer.preshared_key = Some(decode_base64_32(val, "PresharedKey")?);
                    }
                    "presharedkey" => {}
                    "endpoint" => {
                        split_endpoint(val)?;
                        peer.endpoint = Some(val.to_owned());
                    }
                    "allowedips" => {
                        for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                            peer.allowed_ips.push(IpNet::parse(part)?);
                        }
                    }
                    "persistentkeepalive" => {
                        if !val.is_empty() && !val.eq_ignore_ascii_case("off") {
                            let n: u16 = val.parse().context("WireGuard PersistentKeepalive must be 0 to 65535")?;
                            peer.keepalive = (n > 0).then_some(n);
                        }
                    }
                    _ => bail!("Unsupported WireGuard Peer setting: {key}"),
                }
            }
            _ => bail!("WireGuard settings must start with [Interface]"),
        }
    }

    let private_key = private_key.context("Missing PrivateKey in [Interface]")?;
    ensure!(!addresses.is_empty(), "Missing Address in [Interface]");
    ensure!(!peers.is_empty(), "Missing [Peer] section in WireGuard configuration");
    let has_v4 = addresses.iter().any(|a| a.addr.is_ipv4());
    let has_v6 = addresses.iter().any(|a| a.addr.is_ipv6());
    let mtu = mtu.unwrap_or(DEFAULT_MTU);
    if has_v6 {
        ensure!(mtu >= 1280, "WireGuard MTU must be at least 1280 when IPv6 is configured");
    }
    if dns.is_empty() {
        if has_v4 {
            dns.push(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)));
            dns.push(IpAddr::V4(Ipv4Addr::new(9, 9, 9, 9)));
        }
        if has_v6 {
            dns.push("2606:4700:4700::1111".parse().unwrap());
        }
    }
    let mut built_peers = Vec::with_capacity(peers.len());
    for p in peers {
        let public_key = p.public_key.context("Missing PublicKey in [Peer]")?;
        let endpoint = p.endpoint.context("Missing Endpoint in [Peer]")?;
        let allowed_ips = if p.allowed_ips.is_empty() {
            vec![
                IpNet { addr: IpAddr::V4(Ipv4Addr::UNSPECIFIED), prefix: 0 },
                IpNet { addr: IpAddr::V6(Ipv6Addr::UNSPECIFIED), prefix: 0 },
            ]
        } else {
            p.allowed_ips
        };
        built_peers.push(PeerConfig {
            public_key,
            preshared_key: p.preshared_key,
            endpoint,
            allowed_ips,
            keepalive: p.keepalive,
        });
    }
    Ok(Config { private_key, addresses, dns, mtu, peers: built_peers })
}

struct WgDevice {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
    mtu: usize,
}
struct WgRxToken(Vec<u8>);
struct WgTxToken<'a>(&'a mut VecDeque<Vec<u8>>);

impl RxToken for WgRxToken {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}
impl TxToken for WgTxToken<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buf = vec![0u8; len];
        let res = f(&mut buf);
        self.0.push_back(buf);
        res
    }
}
impl Device for WgDevice {
    type RxToken<'a> = WgRxToken;
    type TxToken<'a> = WgTxToken<'a>;

    fn receive(&mut self, _timestamp: SmolInstant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let pkt = self.rx.pop_front()?;
        Some((WgRxToken(pkt), WgTxToken(&mut self.tx)))
    }
    fn transmit(&mut self, _timestamp: SmolInstant) -> Option<Self::TxToken<'_>> {
        if self.tx.len() >= 1024 {
            return None;
        }
        Some(WgTxToken(&mut self.tx))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

#[derive(Clone, Default)]
pub struct Health {
    pub problem: Option<String>,
}

struct ActivePeer {
    cfg: PeerConfig,
    tunn: Tunn,
    resolved: Option<(SocketAddr, Instant)>,
    /// When the endpoint's name could not be looked up. Lookups block, so they are not repeated at once.
    unresolved: Option<Instant>,
    last_rx: Option<Instant>,
}
impl ActivePeer {
    fn endpoint(&mut self) -> Result<SocketAddr> {
        if let Some((addr, when)) = self.resolved
            && when.elapsed() < Duration::from_secs(60)
        {
            return Ok(addr);
        }
        let (host, port) = split_endpoint(&self.cfg.endpoint)?;
        if self.unresolved.is_none_or(|t| t.elapsed() >= Duration::from_secs(10)) {
            if let Some(addr) = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut all| all.next()) {
                self.resolved = Some((addr, Instant::now()));
                self.unresolved = None;
                return Ok(addr);
            }
            self.unresolved = Some(Instant::now());
        }
        // The last known address is better than none.
        self.resolved.map(|(addr, _)| addr).ok_or_else(|| anyhow::anyhow!(host))
    }
    fn heard(&mut self, src: SocketAddr) {
        self.last_rx = Some(Instant::now());
        self.resolved = Some((src, Instant::now()));
    }
    fn saw_rx_since(&self, since: Instant) -> bool {
        self.last_rx.is_some_and(|t| t >= since)
    }
}

#[derive(Clone)]
enum Target {
    Ip(IpAddr),
    Domain(String),
}

enum Stage {
    Greeting,
    Auth,
    Request,
    Resolving {
        target: Target,
        port: u16,
        queries: Vec<dns::QueryHandle>,
        started: Instant,
    },
    Connecting {
        target: Target,
        port: u16,
        tcp: SocketHandle,
        started: Instant,
    },
    Relay {
        tcp: SocketHandle,
        client_eof: bool,
        half_closed: bool,
    },
    /// Answered with a failure. Only the answer still has to go out.
    Finished,
}

struct Client {
    stream: TcpStream,
    in_buf: Vec<u8>,
    out_buf: Vec<u8>,
    stage: Stage,
    closing: bool,
}

fn reply_socks(out_buf: &mut Vec<u8>, closing: &mut bool, code: u8, close: bool) {
    out_buf.extend_from_slice(&[0x05, code, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
    if close {
        *closing = true;
    }
}

struct Running {
    config_raw: String,
    kill_switch: bool,
    proxy_url: String,
    socks_addr: SocketAddr,
    stop: Arc<AtomicBool>,
    health: Arc<Mutex<Health>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Running {
    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.thread.take() {
            // Wakes the worker.
            let _ = TcpStream::connect_timeout(&self.socks_addr, Duration::from_millis(50));
            let _ = handle.join();
        }
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.shutdown();
    }
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

pub fn stop() {
    if let Ok(mut guard) = RUNNING.lock()
        && let Some(mut running) = guard.take()
    {
        running.shutdown();
    }
}

/// Returns `(endpoint_or_error, kill_switch_on)` when the active WireGuard tunnel has an issue.
pub fn health_check(db: &Connection) -> Result<Option<(String, bool)>> {
    let kill_switch = preferences::flag(db, "wireguard_killswitch")?;
    let raw = catalog::option(db, "wireguard_config")?;
    let cfg = match parse(&raw) {
        Ok(c) => c,
        Err(e) => return Ok(Some((e.to_string(), kill_switch))),
    };
    for p in &cfg.peers {
        let (host, port) = split_endpoint(&p.endpoint)?;
        let found = (host.as_str(), port).to_socket_addrs().is_ok_and(|mut all| all.next().is_some());
        if !found {
            return Ok(Some((host, kill_switch)));
        }
    }
    if let Ok(guard) = RUNNING.lock() {
        match guard.as_ref() {
            Some(r) if r.thread.as_ref().is_none_or(|t| t.is_finished()) => return Ok(Some(("WireGuard tunnel stopped".into(), kill_switch))),
            Some(r) => {
                if let Ok(h) = r.health.lock()
                    && let Some(problem) = &h.problem
                {
                    return Ok(Some((problem.clone(), kill_switch)));
                }
            }
            None => return Ok(Some(("WireGuard tunnel is not running".into(), kill_switch))),
        }
    }
    Ok(None)
}

pub fn configure(raw_config: &str, kill_switch: bool) -> Result<String> {
    let mut guard = RUNNING.lock().map_err(|_| anyhow::anyhow!("WireGuard state unavailable"))?;
    if let Some(existing) = guard.as_ref()
        && existing.config_raw == raw_config
        && existing.kill_switch == kill_switch
        && existing.thread.as_ref().is_some_and(|t| !t.is_finished())
    {
        return Ok(existing.proxy_url.clone());
    }
    if let Some(mut old) = guard.take() {
        old.shutdown();
    }
    let running = start(raw_config, kill_switch)?;
    let proxy_url = running.proxy_url.clone();
    *guard = Some(running);
    Ok(proxy_url)
}

fn start(raw_config: &str, kill_switch: bool) -> Result<Running> {
    let cfg = parse(raw_config)?;
    let listener = TcpListener::bind("127.0.0.1:0").context("Failed to bind local WireGuard SOCKS5 listener")?;
    listener.set_nonblocking(true)?;
    let socks_addr = listener.local_addr()?;

    let udp4 = UdpSocket::bind("0.0.0.0:0").context("Failed to bind WireGuard UDP socket")?;
    udp4.set_nonblocking(true)?;
    let udp6 = UdpSocket::bind("[::]:0").and_then(|s| {
        s.set_nonblocking(true)?;
        Ok(s)
    }).ok();

    let rng = SystemRandom::new();
    let mut token_bytes = [0u8; 16];
    rng.fill(&mut token_bytes).map_err(|_| anyhow::anyhow!("Random generator unavailable"))?;
    let mut seed_bytes = [0u8; 8];
    rng.fill(&mut seed_bytes).map_err(|_| anyhow::anyhow!("Random generator unavailable"))?;
    let token: String = token_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let random_seed = u64::from_le_bytes(seed_bytes);

    let proxy_url = format!("socks5h://wg:{token}@127.0.0.1:{}", socks_addr.port());
    let stop_flag = Arc::new(AtomicBool::new(false));
    let health = Arc::new(Mutex::new(Health::default()));

    let worker_stop = Arc::clone(&stop_flag);
    let worker_health = Arc::clone(&health);
    let worker_token = token.into_bytes();

    let thread = std::thread::Builder::new()
        .name("slayarr-wireguard".into())
        .spawn(move || run_worker(cfg, kill_switch, listener, udp4, udp6, worker_token, random_seed, worker_stop, worker_health))
        .context("Failed to start WireGuard worker")?;

    Ok(Running {
        config_raw: raw_config.to_owned(),
        kill_switch,
        proxy_url,
        socks_addr,
        stop: stop_flag,
        health,
        thread: Some(thread),
    })
}

fn pick_peer_index(peers: &[ActivePeer], dst: IpAddr) -> Option<usize> {
    let mut best: Option<(usize, u8)> = None;
    for (idx, peer) in peers.iter().enumerate() {
        for net in &peer.cfg.allowed_ips {
            if net.contains(dst) && best.is_none_or(|(_, p)| net.prefix >= p) {
                best = Some((idx, net.prefix));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

fn packet_dst(pkt: &[u8]) -> Option<IpAddr> {
    let version = pkt.first()? >> 4;
    match version {
        4 if pkt.len() >= 20 => Some(IpAddr::V4(Ipv4Addr::new(pkt[16], pkt[17], pkt[18], pkt[19]))),
        6 if pkt.len() >= 40 => {
            let bytes: [u8; 16] = pkt[24..40].try_into().ok()?;
            Some(IpAddr::V6(Ipv6Addr::from(bytes)))
        }
        _ => None,
    }
}

fn spawn_direct_fallback(mut client_stream: TcpStream, mut already_queued: Vec<u8>, target: Target, port: u16) {
    std::thread::spawn(move || {
        let _ = client_stream.set_nonblocking(false);
        let _ = client_stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = client_stream.set_write_timeout(Some(Duration::from_secs(30)));
        let addresses: Vec<SocketAddr> = match &target {
            Target::Ip(ip) => vec![SocketAddr::new(*ip, port)],
            Target::Domain(host) => (host.as_str(), port).to_socket_addrs().map(Iterator::collect).unwrap_or_default(),
        };
        // A name often has an IPv6 address that this network can't reach, so each one gets a try.
        let remote = addresses.iter().find_map(|addr| TcpStream::connect_timeout(addr, Duration::from_secs(5)).ok());
        let Some(mut remote) = remote else {
            let _ = client_stream.write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
            return;
        };
        let _ = remote.set_read_timeout(Some(Duration::from_secs(60)));
        let _ = remote.set_write_timeout(Some(Duration::from_secs(60)));
        already_queued.extend_from_slice(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
        if client_stream.write_all(&already_queued).is_err() {
            return;
        }
        let Ok(mut client_reader) = client_stream.try_clone() else { return };
        let Ok(mut remote_writer) = remote.try_clone() else { return };
        let up = std::thread::spawn(move || {
            let _ = std::io::copy(&mut client_reader, &mut remote_writer);
            let _ = remote_writer.shutdown(Shutdown::Write);
        });
        let _ = std::io::copy(&mut remote, &mut client_stream);
        let _ = client_stream.shutdown(Shutdown::Write);
        let _ = up.join();
    });
}

#[allow(clippy::too_many_arguments)]
fn run_worker(
    cfg: Config,
    kill_switch: bool,
    listener: TcpListener,
    udp4: UdpSocket,
    udp6: Option<UdpSocket>,
    token: Vec<u8>,
    random_seed: u64,
    stop: Arc<AtomicBool>,
    health: Arc<Mutex<Health>>,
) {
    let boot = Instant::now();
    let smol_now = || SmolInstant::from_millis(boot.elapsed().as_millis() as i64);

    let mut device = WgDevice {
        rx: VecDeque::new(),
        tx: VecDeque::new(),
        mtu: cfg.mtu,
    };

    let mut iface_cfg = IfaceConfig::new(HardwareAddress::Ip);
    iface_cfg.random_seed = random_seed;
    let mut iface = Interface::new(iface_cfg, &mut device, smol_now());

    let local_v4 = cfg.addresses.iter().find_map(|a| match a.addr {
        IpAddr::V4(v4) => Some((v4, a.prefix)),
        _ => None,
    });
    let local_v6 = cfg.addresses.iter().find_map(|a| match a.addr {
        IpAddr::V6(v6) => Some((v6, a.prefix)),
        _ => None,
    });

    iface.update_ip_addrs(|addrs| {
        if let Some((v4, prefix)) = local_v4 {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv4(Ipv4Address::from(v4)), prefix));
        }
        if let Some((v6, prefix)) = local_v6 {
            let _ = addrs.push(IpCidr::new(IpAddress::Ipv6(Ipv6Address::from(v6)), prefix));
        }
    });
    if let Some((v4, _)) = local_v4 {
        let _ = iface.routes_mut().add_default_ipv4_route(Ipv4Address::from(v4));
    }
    if let Some((v6, _)) = local_v6 {
        let _ = iface.routes_mut().add_default_ipv6_route(Ipv6Address::from(v6));
    }

    let mut sockets = SocketSet::new(vec![]);
    let mut dns_servers: Vec<IpAddress> = cfg
        .dns
        .iter()
        .copied()
        .filter(|ip| (ip.is_ipv4() && local_v4.is_some()) || (ip.is_ipv6() && local_v6.is_some()))
        .map(IpAddress::from)
        .collect();
    if dns_servers.is_empty() {
        if local_v4.is_some() {
            dns_servers.push(IpAddress::v4(1, 1, 1, 1));
        } else if local_v6.is_some() {
            dns_servers.push(IpAddress::Ipv6("2606:4700:4700::1111".parse::<Ipv6Addr>().unwrap().into()));
        }
    }
    // One server at a time. The next one takes over when it does not answer.
    let mut dns_index = 0;
    let dns_handle = (!dns_servers.is_empty()).then(|| sockets.add(dns::Socket::new(&dns_servers[..1], vec![])));

    let mut peers: Vec<ActivePeer> = cfg
        .peers
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let secret = StaticSecret::from(cfg.private_key);
            let pubkey = PublicKey::from(p.public_key);
            let tunn = Tunn::new(secret, pubkey, p.preshared_key, p.keepalive, (i as u32) + 1, None);
            ActivePeer {
                cfg: p,
                tunn,
                resolved: None,
                unresolved: None,
                last_rx: None,
            }
        })
        .collect();

    let mut clients: Vec<Client> = Vec::new();
    let mut dead: Vec<SocketHandle> = Vec::new();
    // Not always the same start: after a restart, servers may still remember the last connections.
    let mut next_ephemeral: u16 = 49152 + (random_seed % 16384) as u16;
    let mut last_nudge: Option<Instant> = None;
    let mut last_timer = Instant::now();
    let mut udp_buf = vec![0u8; 65536];
    // BoringTun panics if its own header does not fit after the largest packet.
    let mut wg_scratch = vec![0u8; 65536 + 256];

    let send_udp = |pkt: &[u8], addr: SocketAddr| -> std::io::Result<usize> {
        match addr {
            SocketAddr::V4(_) => udp4.send_to(pkt, addr),
            SocketAddr::V6(_) => match &udp6 {
                Some(s) => s.send_to(pkt, addr),
                None => Err(std::io::Error::new(ErrorKind::AddrNotAvailable, "IPv6 UDP unavailable")),
            },
        }
    };

    let set_problem = |msg: Option<String>| {
        if let Ok(mut h) = health.lock() {
            h.problem = msg;
        }
    };

    while !stop.load(Ordering::Acquire) {
        // 1. Accept any waiting local SOCKS5 connections.
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    if stream.set_nonblocking(true).is_ok() && clients.len() < 256 {
                        let _ = stream.set_nodelay(true);
                        clients.push(Client {
                            stream,
                            in_buf: Vec::with_capacity(512),
                            out_buf: Vec::with_capacity(512),
                            stage: Stage::Greeting,
                            closing: false,
                        });
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }

        // 2. Receive outer WireGuard UDP datagrams.
        for sock in std::iter::once(&udp4).chain(udp6.iter()) {
            loop {
                let (n, src) = match sock.recv_from(&mut udp_buf) {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => break,
                };
                let datagram = &udp_buf[..n];
                // Try matching endpoint first, otherwise try every configured peer (supports roaming).
                let mut order: Vec<usize> = (0..peers.len()).collect();
                order.sort_by_key(|&i| if peers[i].resolved.is_some_and(|(a, _)| a == src) { 0 } else { 1 });
                for idx in order {
                    let peer = &mut peers[idx];
                    match peer.tunn.decapsulate(Some(src.ip()), datagram, &mut wg_scratch) {
                        TunnResult::WriteToNetwork(resp) => {
                            peer.heard(src);
                            let _ = send_udp(resp, src);
                            // Drain packets buffered by BoringTun while handshake was completing.
                            while let TunnResult::WriteToNetwork(queued) = peer.tunn.decapsulate(None, &[], &mut wg_scratch) {
                                let _ = send_udp(queued, src);
                            }
                            set_problem(None);
                            break;
                        }
                        TunnResult::WriteToTunnelV4(pkt, from) => {
                            peer.heard(src);
                            // As in WireGuard, a peer only speaks for its own AllowedIPs.
                            if peer.cfg.allowed_ips.iter().any(|net| net.contains(from.into())) {
                                device.rx.push_back(pkt.to_vec());
                            }
                            set_problem(None);
                            break;
                        }
                        TunnResult::WriteToTunnelV6(pkt, from) => {
                            peer.heard(src);
                            // As in WireGuard, a peer only speaks for its own AllowedIPs.
                            if peer.cfg.allowed_ips.iter().any(|net| net.contains(from.into())) {
                                device.rx.push_back(pkt.to_vec());
                            }
                            set_problem(None);
                            break;
                        }
                        TunnResult::Done => {
                            peer.heard(src);
                            set_problem(None);
                            break;
                        }
                        TunnResult::Err(_) => {}
                    }
                }
            }
        }

        // 3. Advance smoltcp state machine on decrypted inbound packets.
        let _ = iface.poll(smol_now(), &mut device, &mut sockets);

        // 4. Drive SOCKS5 clients and bridge with smoltcp DNS & TCP sockets.
        let mut idx = 0;
        while idx < clients.len() {
            let mut drop_client = false;
            let mut fallback: Option<(Target, u16)> = None;

            {
                let Client { stream, in_buf, out_buf, stage, closing } = &mut clients[idx];

                // Flush any queued bytes towards the local SOCKS5 client first.
                if !out_buf.is_empty() {
                    match stream.write(out_buf) {
                        Ok(0) => drop_client = true,
                        Ok(n) => {
                            out_buf.drain(..n);
                        }
                        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                        Err(_) => drop_client = true,
                    }
                }

                if !drop_client && *closing && out_buf.is_empty() {
                    drop_client = true;
                }

                if !drop_client && !*closing && matches!(stage, Stage::Greeting | Stage::Auth | Stage::Request) {
                    let mut tmp = [0u8; 1024];
                    match stream.read(&mut tmp) {
                        Ok(0) => drop_client = true,
                        Ok(n) => in_buf.extend_from_slice(&tmp[..n]),
                        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                        Err(_) => drop_client = true,
                    }
                }

                if !drop_client && !*closing {
                    let mut open_tcp: Option<(Target, IpAddr, u16, Instant)> = None;

                    match stage {
                        Stage::Greeting => {
                            if in_buf.len() >= 2 {
                                let ver = in_buf[0];
                                let nmethods = in_buf[1] as usize;
                                if ver != 0x05 {
                                    drop_client = true;
                                } else if in_buf.len() >= 2 + nmethods {
                                    let has_auth = in_buf[2..2 + nmethods].contains(&0x02);
                                    in_buf.drain(..2 + nmethods);
                                    if has_auth {
                                        out_buf.extend_from_slice(&[0x05, 0x02]);
                                        *stage = Stage::Auth;
                                    } else {
                                        out_buf.extend_from_slice(&[0x05, 0xFF]);
                                        *closing = true;
                                    }
                                }
                            }
                        }
                        Stage::Auth => {
                            if in_buf.len() >= 2 {
                                let ver = in_buf[0];
                                let ulen = in_buf[1] as usize;
                                if ver != 0x01 {
                                    drop_client = true;
                                } else if in_buf.len() >= 3 + ulen {
                                    let plen = in_buf[2 + ulen] as usize;
                                    if in_buf.len() >= 3 + ulen + plen {
                                        let user = &in_buf[2..2 + ulen];
                                        let pass = &in_buf[3 + ulen..3 + ulen + plen];
                                        let ok = user == b"wg"
                                            && pass.len() == token.len()
                                            && pass.iter().zip(&token).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
                                        in_buf.drain(..3 + ulen + plen);
                                        if ok {
                                            out_buf.extend_from_slice(&[0x01, 0x00]);
                                            *stage = Stage::Request;
                                        } else {
                                            out_buf.extend_from_slice(&[0x01, 0x01]);
                                            *closing = true;
                                        }
                                    }
                                }
                            }
                        }
                        Stage::Request => {
                            if in_buf.len() >= 4 {
                                let ver = in_buf[0];
                                let cmd = in_buf[1];
                                let atyp = in_buf[3];
                                if ver != 0x05 {
                                    drop_client = true;
                                } else if cmd != 0x01 {
                                    reply_socks(out_buf, closing, 0x07, true);
                                } else {
                                    let parsed = match atyp {
                                        0x01 if in_buf.len() >= 10 => {
                                            let ip = IpAddr::V4(Ipv4Addr::new(in_buf[4], in_buf[5], in_buf[6], in_buf[7]));
                                            let port = u16::from_be_bytes([in_buf[8], in_buf[9]]);
                                            Some((10, Target::Ip(ip), port))
                                        }
                                        0x04 if in_buf.len() >= 22 => {
                                            let bytes: [u8; 16] = in_buf[4..20].try_into().unwrap();
                                            let ip = IpAddr::V6(Ipv6Addr::from(bytes));
                                            let port = u16::from_be_bytes([in_buf[20], in_buf[21]]);
                                            Some((22, Target::Ip(ip), port))
                                        }
                                        0x03 if in_buf.len() >= 5 => {
                                            let dlen = in_buf[4] as usize;
                                            if in_buf.len() >= 7 + dlen {
                                                let host = String::from_utf8_lossy(&in_buf[5..5 + dlen]).into_owned();
                                                let port = u16::from_be_bytes([in_buf[5 + dlen], in_buf[6 + dlen]]);
                                                let target = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
                                                    Ok(ip) => Target::Ip(ip),
                                                    Err(_) => Target::Domain(host),
                                                };
                                                Some((7 + dlen, target, port))
                                            } else {
                                                None
                                            }
                                        }
                                        0x01 | 0x03 | 0x04 => None,
                                        _ => {
                                            reply_socks(out_buf, closing, 0x08, true);
                                            None
                                        }
                                    };

                                    if let Some((consumed, target, port)) = parsed {
                                        in_buf.drain(..consumed);
                                        let any_endpoint_ok = peers.iter_mut().any(|p| p.endpoint().is_ok());
                                        if !any_endpoint_ok {
                                            let bad_host = peers
                                                .first()
                                                .and_then(|p| split_endpoint(&p.cfg.endpoint).ok().map(|(h, _)| h))
                                                .unwrap_or_else(|| "WireGuard peer".into());
                                            set_problem(Some(bad_host));
                                            if kill_switch {
                                                reply_socks(out_buf, closing, 0x04, true);
                                            } else {
                                                fallback = Some((target, port));
                                            }
                                        } else {
                                            match target {
                                                Target::Ip(ip) => open_tcp = Some((Target::Ip(ip), ip, port, Instant::now())),
                                                Target::Domain(ref domain) => {
                                                    let clean = domain.trim_end_matches('.');
                                                    let mut queries = Vec::new();
                                                    if let Some(dh) = dns_handle
                                                        && !clean.is_empty()
                                                        && clean.len() <= 253
                                                    {
                                                        let dns_sock = sockets.get_mut::<dns::Socket>(dh);
                                                        if local_v4.is_some()
                                                            && let Ok(q) = dns_sock.start_query(iface.context(), clean, DnsQueryType::A)
                                                        {
                                                            queries.push(q);
                                                        }
                                                        if local_v6.is_some()
                                                            && let Ok(q) = dns_sock.start_query(iface.context(), clean, DnsQueryType::Aaaa)
                                                        {
                                                            queries.push(q);
                                                        }
                                                    }
                                                    if queries.is_empty() {
                                                        reply_socks(out_buf, closing, 0x04, true);
                                                    } else {
                                                        *stage = Stage::Resolving {
                                                            target: target.clone(),
                                                            port,
                                                            queries,
                                                            started: Instant::now(),
                                                        };
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Stage::Resolving { target, port, queries, started } => {
                            let alive = peers.iter().any(|p| p.saw_rx_since(*started));
                            let elapsed = started.elapsed();
                            if !kill_switch && !alive && elapsed >= HANDSHAKE_FALLBACK {
                                if let Some(dh) = dns_handle {
                                    let dns_sock = sockets.get_mut::<dns::Socket>(dh);
                                    for q in queries.drain(..) {
                                        dns_sock.cancel_query(q);
                                    }
                                }
                                set_problem(Some("WireGuard peer did not respond".into()));
                                fallback = Some((target.clone(), *port));
                            } else if kill_switch && !alive && elapsed >= KILLSWITCH_TIMEOUT {
                                if let Some(dh) = dns_handle {
                                    let dns_sock = sockets.get_mut::<dns::Socket>(dh);
                                    for q in queries.drain(..) {
                                        dns_sock.cancel_query(q);
                                    }
                                }
                                set_problem(Some("WireGuard peer did not respond".into()));
                                reply_socks(out_buf, closing, 0x04, true);
                            } else if let Some(dh) = dns_handle {
                                let dns_sock = sockets.get_mut::<dns::Socket>(dh);
                                let mut resolved_ip: Option<IpAddr> = None;
                                queries.retain(|&q| match dns_sock.get_query_result(q) {
                                    Ok(addrs) => {
                                        if resolved_ip.is_none() {
                                            resolved_ip = addrs.iter().find_map(|a| match a {
                                                IpAddress::Ipv4(v4) if local_v4.is_some() => Some(IpAddr::V4((*v4).into())),
                                                IpAddress::Ipv6(v6) if local_v6.is_some() => Some(IpAddr::V6((*v6).into())),
                                                _ => None,
                                            });
                                        }
                                        false
                                    }
                                    Err(dns::GetQueryResultError::Pending) => true,
                                    Err(dns::GetQueryResultError::Failed) => false,
                                });
                                if let Some(ip) = resolved_ip {
                                    for q in queries.drain(..) {
                                        dns_sock.cancel_query(q);
                                    }
                                    open_tcp = Some((target.clone(), ip, *port, Instant::now()));
                                } else if queries.is_empty() || elapsed >= CONNECT_TIMEOUT {
                                    // smoltcp gives up on a silent server by itself at about the same time.
                                    if alive && elapsed >= CONNECT_TIMEOUT - Duration::from_secs(1) {
                                        dns_index = (dns_index + 1) % dns_servers.len();
                                        dns_sock.update_servers(&dns_servers[dns_index..=dns_index]);
                                    }
                                    for q in queries.drain(..) {
                                        dns_sock.cancel_query(q);
                                    }
                                    if !alive {
                                        set_problem(Some("WireGuard peer did not respond".into()));
                                        if !kill_switch {
                                            fallback = Some((target.clone(), *port));
                                        } else {
                                            reply_socks(out_buf, closing, 0x04, true);
                                        }
                                    } else {
                                        reply_socks(out_buf, closing, 0x04, true);
                                    }
                                }
                            }
                        }
                        Stage::Connecting { target, port, tcp: handle, started } => {
                            let alive = peers.iter().any(|p| p.saw_rx_since(*started));
                            let elapsed = started.elapsed();
                            let sock = sockets.get_mut::<tcp::Socket>(*handle);
                            if sock.may_send() {
                                let h = *handle;
                                reply_socks(out_buf, closing, 0x00, false);
                                *stage = Stage::Relay {
                                    tcp: h,
                                    client_eof: false,
                                    half_closed: false,
                                };
                            } else if !kill_switch && !alive && elapsed >= HANDSHAKE_FALLBACK {
                                sock.abort();
                                dead.push(*handle);
                                set_problem(Some("WireGuard peer did not respond".into()));
                                fallback = Some((target.clone(), *port));
                            } else if kill_switch && !alive && elapsed >= KILLSWITCH_TIMEOUT {
                                sock.abort();
                                dead.push(*handle);
                                set_problem(Some("WireGuard peer did not respond".into()));
                                reply_socks(out_buf, closing, 0x04, true);
                                *stage = Stage::Finished;
                            } else if !sock.is_open() || sock.state() == tcp::State::Closed || elapsed >= CONNECT_TIMEOUT {
                                sock.abort();
                                dead.push(*handle);
                                if !alive {
                                    set_problem(Some("WireGuard peer did not respond".into()));
                                    if !kill_switch {
                                        fallback = Some((target.clone(), *port));
                                    } else {
                                        reply_socks(out_buf, closing, 0x04, true);
                                    }
                                } else {
                                    reply_socks(out_buf, closing, 0x05, true);
                                }
                                *stage = Stage::Finished;
                            }
                        }
                        Stage::Finished => {}
                        Stage::Relay { tcp: handle, client_eof, half_closed } => {
                            let sock = sockets.get_mut::<tcp::Socket>(*handle);
                            // Forward buffered/incoming client bytes into smoltcp TCP send buffer.
                            if !in_buf.is_empty() && sock.can_send()
                                && let Ok(sent) = sock.send_slice(in_buf)
                            {
                                in_buf.drain(..sent);
                            }
                            while !*client_eof && in_buf.is_empty() && sock.can_send() {
                                let mut tmp = [0u8; 16384];
                                match stream.read(&mut tmp) {
                                    Ok(0) => {
                                        *client_eof = true;
                                        sock.close();
                                        break;
                                    }
                                    Ok(n) => {
                                        let sent = sock.send_slice(&tmp[..n]).unwrap_or(0);
                                        if sent < n {
                                            in_buf.extend_from_slice(&tmp[sent..n]);
                                            break;
                                        }
                                    }
                                    Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => break,
                                    Err(_) => {
                                        sock.abort();
                                        drop_client = true;
                                        break;
                                    }
                                }
                            }
                            // Forward smoltcp TCP receive buffer back to local SOCKS5 client.
                            while !drop_client && out_buf.len() < 65536 && sock.can_recv() {
                                let mut tmp = [0u8; 16384];
                                match sock.recv_slice(&mut tmp) {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        if out_buf.is_empty() {
                                            match stream.write(&tmp[..n]) {
                                                Ok(written) => {
                                                    if written < n {
                                                        out_buf.extend_from_slice(&tmp[written..n]);
                                                    }
                                                }
                                                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                                                    out_buf.extend_from_slice(&tmp[..n]);
                                                }
                                                Err(_) => {
                                                    sock.abort();
                                                    drop_client = true;
                                                }
                                            }
                                        } else {
                                            out_buf.extend_from_slice(&tmp[..n]);
                                        }
                                    }
                                }
                            }
                            if !drop_client && !sock.may_recv() && out_buf.is_empty() {
                                if !*half_closed {
                                    let _ = stream.shutdown(Shutdown::Write);
                                    *half_closed = true;
                                }
                                if *client_eof || !sock.is_active() {
                                    drop_client = true;
                                }
                            }
                        }
                    }

                    if let Some((target, ip, port, started)) = open_tcp {
                        let local_ip = match ip {
                            IpAddr::V4(_) => local_v4.map(|(v4, _)| IpAddress::Ipv4(v4.into())),
                            IpAddr::V6(_) => local_v6.map(|(v6, _)| IpAddress::Ipv6(v6.into())),
                        };
                        if let Some(src_ip) = local_ip && pick_peer_index(&peers, ip).is_some() {
                            let rx = tcp::SocketBuffer::new(vec![0u8; 65536]);
                            let tx = tcp::SocketBuffer::new(vec![0u8; 65536]);
                            let mut tcp_sock = tcp::Socket::new(rx, tx);
                            tcp_sock.set_nagle_enabled(false);
                            // A connection whose tunnel is gone ends after a minute instead of never.
                            tcp_sock.set_keep_alive(Some(smoltcp::time::Duration::from_secs(20)));
                            tcp_sock.set_timeout(Some(smoltcp::time::Duration::from_secs(60)));
                            let local_port = next_ephemeral;
                            next_ephemeral = if next_ephemeral == u16::MAX { 49152 } else { next_ephemeral + 1 };
                            if tcp_sock
                                .connect(iface.context(), (IpAddress::from(ip), port), (src_ip, local_port))
                                .is_ok()
                            {
                                let handle = sockets.add(tcp_sock);
                                *stage = Stage::Connecting {
                                    target,
                                    port,
                                    tcp: handle,
                                    started,
                                };
                            } else {
                                reply_socks(out_buf, closing, 0x04, true);
                            }
                        } else {
                            reply_socks(out_buf, closing, 0x04, true);
                        }
                    }
                }
            }

            if let Some((target, port)) = fallback {
                let removed = clients.swap_remove(idx);
                spawn_direct_fallback(removed.stream, removed.out_buf, target, port);
                continue;
            }
            if drop_client {
                let removed = clients.swap_remove(idx);
                match removed.stage {
                    Stage::Resolving { mut queries, .. } => {
                        if let Some(dh) = dns_handle {
                            let dns_sock = sockets.get_mut::<dns::Socket>(dh);
                            for q in queries.drain(..) {
                                dns_sock.cancel_query(q);
                            }
                        }
                    }
                    Stage::Connecting { tcp: h, .. } | Stage::Relay { tcp: h, .. } => {
                        sockets.get_mut::<tcp::Socket>(h).abort();
                        dead.push(h);
                    }
                    _ => {}
                }
                let _ = removed.stream.shutdown(Shutdown::Both);
                continue;
            }
            idx += 1;
        }

        // 5. Poll smoltcp again so any newly queued DNS queries or TCP segments emit IP packets immediately.
        let _ = iface.poll(smol_now(), &mut device, &mut sockets);

        // Only now, so that the other side was told that these connections ended.
        for h in dead.drain(..) {
            sockets.remove(h);
        }

        // 6. Encrypt and send outbound IP packets over WireGuard UDP.
        while let Some(ip_pkt) = device.tx.pop_front() {
            let Some(dst) = packet_dst(&ip_pkt) else { continue };
            let Some(peer_idx) = pick_peer_index(&peers, dst) else { continue };
            let peer = &mut peers[peer_idx];
            let Ok(endpoint) = peer.endpoint() else { continue };
            if let TunnResult::WriteToNetwork(wg_pkt) = peer.tunn.encapsulate(&ip_pkt, &mut wg_scratch) {
                let _ = send_udp(wg_pkt, endpoint);
            }
        }

        // Requests that wait while the peer is silent. A new handshake tells whether the peer is gone or just the
        // site behind it, and it replaces one that was lost or a session that a restarted peer forgot.
        let waiting = clients
            .iter()
            .filter_map(|c| match &c.stage {
                Stage::Resolving { started, .. } | Stage::Connecting { started, .. } => Some(*started),
                _ => None,
            })
            .filter(|t| t.elapsed() >= NUDGE)
            .max();
        if let Some(since) = waiting
            && last_nudge.is_none_or(|t| t.elapsed() >= NUDGE)
        {
            last_nudge = Some(Instant::now());
            for peer in peers.iter_mut().filter(|p| !p.saw_rx_since(since)) {
                let Ok(endpoint) = peer.endpoint() else { continue };
                if let TunnResult::WriteToNetwork(wg_pkt) = peer.tunn.format_handshake_initiation(&mut wg_scratch, true) {
                    let _ = send_udp(wg_pkt, endpoint);
                }
            }
        }

        // 7. Periodic WireGuard handshake retries, rekeys and PersistentKeepalive timers.
        if last_timer.elapsed() >= Duration::from_millis(250) {
            last_timer = Instant::now();
            for peer in &mut peers {
                if let TunnResult::WriteToNetwork(wg_pkt) = peer.tunn.update_timers(&mut wg_scratch)
                    && let Ok(endpoint) = peer.endpoint()
                {
                    let _ = send_udp(wg_pkt, endpoint);
                }
            }
        }

        // 8. Sleep until socket I/O or protocol timer requires attention.
        let smol_wait = iface
            .poll_delay(smol_now(), &sockets)
            .map(|d| d.total_millis().min(250) as i32)
            .unwrap_or(if clients.is_empty() { 1000 } else { 250 });
        let has_keepalive = peers.iter().any(|p| p.cfg.keepalive.is_some());
        let timeout_ms = if !device.rx.is_empty() {
            0
        } else if clients.is_empty() && !has_keepalive {
            smol_wait.max(2000)
        } else {
            smol_wait.clamp(1, 250)
        };

        let mut fds = Vec::with_capacity(3 + clients.len());
        fds.push(libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        fds.push(libc::pollfd { fd: udp4.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        if let Some(s6) = &udp6 {
            fds.push(libc::pollfd { fd: s6.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        }
        for c in &clients {
            let mut events: libc::c_short = 0;
            if !c.out_buf.is_empty() {
                events |= libc::POLLOUT;
            }
            let want_read = match &c.stage {
                Stage::Greeting | Stage::Auth | Stage::Request => !c.closing,
                Stage::Relay { tcp: h, client_eof, .. } => {
                    !*client_eof && c.in_buf.is_empty() && sockets.get::<tcp::Socket>(*h).can_send()
                }
                _ => false,
            };
            if want_read {
                events |= libc::POLLIN;
            }
            if events != 0 {
                fds.push(libc::pollfd { fd: c.stream.as_raw_fd(), events, revents: 0 });
            }
        }
        unsafe {
            libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(bytes: &[u8; 32]) -> String {
        const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(44);
        for chunk in bytes.chunks(3) {
            let b0 = chunk[0];
            let b1 = *chunk.get(1).unwrap_or(&0);
            let b2 = *chunk.get(2).unwrap_or(&0);
            out.push(TABLE[(b0 >> 2) as usize] as char);
            out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(b2 & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    }

    fn ipv4_udp_dns_reply(req_ip: &[u8], answer_ip: [u8; 4]) -> Option<Vec<u8>> {
        let ihl = ((req_ip.first()? & 0x0f) as usize) * 4;
        if req_ip.len() < ihl + 20 || req_ip[9] != 17 {
            return None;
        }
        let dst_port = u16::from_be_bytes([req_ip[ihl + 2], req_ip[ihl + 3]]);
        if dst_port != 53 {
            return None;
        }
        let src_port = u16::from_be_bytes([req_ip[ihl], req_ip[ihl + 1]]);
        let dns_req = &req_ip[ihl + 8..];
        if dns_req.len() < 17 {
            return None;
        }
        // Locate end of QNAME + QTYPE(2) + QCLASS(2).
        let mut pos = 12;
        while pos < dns_req.len() && dns_req[pos] != 0 {
            let label_len = dns_req[pos] as usize;
            pos += 1 + label_len;
        }
        pos += 1 + 4;
        if pos > dns_req.len() {
            return None;
        }
        let mut dns_resp = Vec::with_capacity(pos + 16);
        dns_resp.extend_from_slice(&dns_req[0..2]); // Transaction ID
        dns_resp.extend_from_slice(&[0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00]);
        dns_resp.extend_from_slice(&dns_req[12..pos]); // Question
        dns_resp.extend_from_slice(&[0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x3c, 0x00, 0x04]);
        dns_resp.extend_from_slice(&answer_ip);

        let udp_len = (8 + dns_resp.len()) as u16;
        let total_len = (20 + usize::from(udp_len)) as u16;
        let mut pkt = vec![0u8; usize::from(total_len)];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&total_len.to_be_bytes());
        pkt[6] = 0x40;
        pkt[8] = 64;
        pkt[9] = 17; // UDP
        pkt[12..16].copy_from_slice(&req_ip[16..20]); // src = original dst
        pkt[16..20].copy_from_slice(&req_ip[12..16]); // dst = original src
        let mut sum: u32 = 0;
        for chunk in pkt[..20].chunks_exact(2) {
            sum += u32::from(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        while (sum >> 16) != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        let csum = !(sum as u16);
        pkt[10..12].copy_from_slice(&csum.to_be_bytes());
        pkt[20..22].copy_from_slice(&53u16.to_be_bytes());
        pkt[22..24].copy_from_slice(&src_port.to_be_bytes());
        pkt[24..26].copy_from_slice(&udp_len.to_be_bytes());
        pkt[26..28].copy_from_slice(&0u16.to_be_bytes()); // Optional in IPv4
        pkt[28..].copy_from_slice(&dns_resp);
        Some(pkt)
    }

    #[test]
    fn parses_masks_and_merges_wireguard_configs() -> Result<()> {
        let priv_key = b64(&[7u8; 32]);
        let pub_key = b64(&[9u8; 32]);
        let psk = b64(&[11u8; 32]);
        let raw = format!(
            "# Sample provider config\n\
             [Interface]\n\
             PrivateKey = {priv_key}\n\
             Address = 10.64.0.2/32, fd00::2/128\n\
             DNS = 10.64.0.1, internal.lan\n\
             MTU = 1380\n\
             Table = off\n\
             PostUp = true\n\n\
             [Peer] ; primary\n\
             PresharedKey = {psk}\n\
             PublicKey = {pub_key}\n\
             Endpoint = [::1]:51820\n\
             AllowedIPs = 0.0.0.0/0, ::/0\n\
             PersistentKeepalive = 25\n"
        );
        let cfg = parse(&raw)?;
        assert_eq!(cfg.addresses.len(), 2);
        assert_eq!(cfg.dns, vec![IpAddr::V4(Ipv4Addr::new(10, 64, 0, 1))]);
        assert_eq!(cfg.mtu, 1380);
        assert_eq!(cfg.peers.len(), 1);
        assert_eq!(cfg.peers[0].keepalive, Some(25));

        let masked = mask(&raw);
        assert!(!masked.contains(&priv_key));
        assert!(!masked.contains(&psk));
        assert!(masked.contains(&pub_key));
        assert!(parse(&masked).is_err(), "masked config without merge must be rejected");

        let edited = masked.replace("MTU = 1380", "MTU = 1400");
        let merged = merge_secrets(&edited, &raw);
        let reparsed = parse(&merged)?;
        assert_eq!(reparsed.private_key, [7u8; 32]);
        assert_eq!(reparsed.peers[0].preshared_key, Some([11u8; 32]));
        assert_eq!(reparsed.mtu, 1400);

        let scrubbed = logs::redact(&format!("PrivateKey = {priv_key} and PresharedKey={psk}"));
        assert!(!scrubbed.contains(&priv_key));
        assert!(!scrubbed.contains(&psk));

        let disabled = mask(&format!("#PrivateKey = {priv_key}\n ; PresharedKey={psk}"));
        assert!(!disabled.contains(&priv_key) && !disabled.contains(&psk), "commented-out keys are masked too");

        assert!(parse("").is_err());
        assert!(parse(&raw.replace("MTU = 1380", "MTU = 900")).is_err(), "IPv6 requires MTU >= 1280");
        Ok(())
    }

    #[test]
    fn tunnels_dns_and_http_and_enforces_kill_switch_and_fallback() -> Result<()> {
        let client_secret_bytes = [21u8; 32];
        let server_secret_bytes = [42u8; 32];
        let psk_bytes = [55u8; 32];
        let client_pub = PublicKey::from(&StaticSecret::from(client_secret_bytes));
        let server_pub = PublicKey::from(&StaticSecret::from(server_secret_bytes));

        // Direct fallback HTTP server on host loopback.
        let direct_listener = TcpListener::bind("127.0.0.1:0")?;
        let direct_port = direct_listener.local_addr()?.port();
        let direct_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let direct_stop = Arc::new(AtomicBool::new(false));
        let dhits = Arc::clone(&direct_hits);
        let dstop = Arc::clone(&direct_stop);
        let direct_thread = std::thread::spawn(move || {
            let _ = direct_listener.set_nonblocking(true);
            while !dstop.load(Ordering::Acquire) {
                match direct_listener.accept() {
                    Ok((mut s, _)) => {
                        dhits.fetch_add(1, Ordering::Relaxed);
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 512];
                        let _ = s.read(&mut buf);
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 14\r\nConnection: close\r\n\r\ndirect-payload");
                        let _ = s.shutdown(Shutdown::Both);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });

        // In-memory WireGuard responder peer on 127.0.0.1:0 UDP with its own virtual 10.64.0.1 IP stack.
        let server_udp = UdpSocket::bind("127.0.0.1:0")?;
        server_udp.set_nonblocking(true)?;
        let server_addr = server_udp.local_addr()?;
        let peer_active = Arc::new(AtomicBool::new(true));
        let peer_stop = Arc::new(AtomicBool::new(false));
        let pactive = Arc::clone(&peer_active);
        let pstop = Arc::clone(&peer_stop);

        let peer_thread = std::thread::spawn(move || {
            let mut tunn = Tunn::new(
                StaticSecret::from(server_secret_bytes),
                client_pub,
                Some(psk_bytes),
                None,
                99,
                None,
            );
            let boot = Instant::now();
            let now = || SmolInstant::from_millis(boot.elapsed().as_millis() as i64);
            let mut dev = WgDevice { rx: VecDeque::new(), tx: VecDeque::new(), mtu: 1420 };
            let mut icfg = IfaceConfig::new(HardwareAddress::Ip);
            icfg.random_seed = 0x1234_5678;
            let mut iface = Interface::new(icfg, &mut dev, now());
            iface.update_ip_addrs(|a| {
                let _ = a.push(IpCidr::new(IpAddress::v4(10, 64, 0, 1), 24));
            });
            let _ = iface.routes_mut().add_default_ipv4_route(Ipv4Address::new(10, 64, 0, 1));
            let mut sockets = SocketSet::new(vec![]);
            let new_listener = |port: u16| {
                let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0u8; 16384]), tcp::SocketBuffer::new(vec![0u8; 16384]));
                s.listen(port).unwrap();
                s
            };
            let mut listeners = vec![
                (80u16, sockets.add(new_listener(80)), false),
                (direct_port, sockets.add(new_listener(direct_port)), false),
            ];
            let mut client_ep: Option<SocketAddr> = None;
            let mut ubuf = vec![0u8; 65536];
            let mut scratch = vec![0u8; 65536];

            while !pstop.load(Ordering::Acquire) {
                while let Ok((n, src)) = server_udp.recv_from(&mut ubuf) {
                    if !pactive.load(Ordering::Acquire) {
                        continue;
                    }
                    client_ep = Some(src);
                    match tunn.decapsulate(Some(src.ip()), &ubuf[..n], &mut scratch) {
                        TunnResult::WriteToNetwork(resp) => {
                            let _ = server_udp.send_to(resp, src);
                            while let TunnResult::WriteToNetwork(q) = tunn.decapsulate(None, &[], &mut scratch) {
                                let _ = server_udp.send_to(q, src);
                            }
                        }
                        TunnResult::WriteToTunnelV4(ip_pkt, _) => {
                            if let Some(dns_reply) = ipv4_udp_dns_reply(ip_pkt, [10, 64, 0, 1]) {
                                if let TunnResult::WriteToNetwork(enc) = tunn.encapsulate(&dns_reply, &mut scratch) {
                                    let _ = server_udp.send_to(enc, src);
                                }
                            } else {
                                dev.rx.push_back(ip_pkt.to_vec());
                            }
                        }
                        _ => {}
                    }
                }
                if pactive.load(Ordering::Acquire) {
                    let _ = iface.poll(now(), &mut dev, &mut sockets);
                    let mut replacement = Vec::new();
                    for (port, handle, answered) in &mut listeners {
                        let sock = sockets.get_mut::<tcp::Socket>(*handle);
                        if sock.can_recv() {
                            let mut req = [0u8; 1024];
                            let _ = sock.recv_slice(&mut req);
                            if !*answered && sock.can_send() {
                                let _ = sock.send_slice(b"HTTP/1.1 200 OK\r\nContent-Length: 14\r\nConnection: close\r\n\r\ntunnel-payload");
                                sock.close();
                                *answered = true;
                                replacement.push(*port);
                            }
                        }
                    }
                    for port in replacement {
                        listeners.push((port, sockets.add(new_listener(port)), false));
                    }
                    let _ = iface.poll(now(), &mut dev, &mut sockets);
                    while let Some(pkt) = dev.tx.pop_front() {
                        if let Some(dst) = client_ep
                            && let TunnResult::WriteToNetwork(enc) = tunn.encapsulate(&pkt, &mut scratch)
                        {
                            let _ = server_udp.send_to(enc, dst);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });

        let conf = format!(
            "[Interface]\n\
             PrivateKey = {}\n\
             Address = 10.64.0.2/32\n\
             DNS = 10.64.0.1\n\
             [Peer]\n\
             PublicKey = {}\n\
             PresharedKey = {}\n\
             Endpoint = {server_addr}\n\
             AllowedIPs = 0.0.0.0/0\n",
            b64(&client_secret_bytes),
            b64(&server_pub.to_bytes()),
            b64(&psk_bytes)
        );

        let fetch_via = |proxy_url: &str, url: &str| -> std::io::Result<std::process::Output> {
            crate::http_command()
                .env_remove("no_proxy")
                .env_remove("NO_PROXY")
                .env("ALL_PROXY", proxy_url)
                .args(["-q", "-sS", "--max-time", "8", url])
                .output()
        };

        // 1. Peer active + Kill Switch ON: resolves tracker.wg.invalid inside tunnel and fetches over WireGuard TCP.
        // Not through configure(), whose one tunnel other tests may stop.
        let strict = start(&conf, true)?;
        let proxy_strict = strict.proxy_url.clone();
        let ok_out = fetch_via(&proxy_strict, "http://tracker.wg.invalid/test")?;
        assert!(ok_out.status.success(), "expected tunnel request to succeed");
        assert_eq!(String::from_utf8_lossy(&ok_out.stdout), "tunnel-payload");
        assert_eq!(direct_hits.load(Ordering::Relaxed), 0);

        // A refused connection, by name and by address, is that site's problem. The tunnel goes on.
        for url in ["http://tracker.wg.invalid:81/", "http://10.64.0.1:81/"] {
            assert!(!fetch_via(&proxy_strict, url)?.status.success());
        }
        // So is a site that never answers: the peer still does.
        assert!(!fetch_via(&proxy_strict, "http://10.99.0.1/")?.status.success());
        assert!(strict.health.lock().unwrap().problem.is_none(), "the peer is fine");
        // Nobody else on this computer can use the tunnel.
        let stranger = format!("socks5h://wg:wrong@{}", strict.socks_addr);
        assert!(!fetch_via(&stranger, "http://tracker.wg.invalid/")?.status.success());
        assert_eq!(fetch_via(&proxy_strict, "http://tracker.wg.invalid/")?.stdout, b"tunnel-payload");

        // 2. Peer drops + Kill Switch ON: fails closed without touching the direct listener.
        peer_active.store(false, Ordering::Release);
        let blocked_out = fetch_via(&proxy_strict, &format!("http://localhost:{direct_port}/test"))?;
        assert!(!blocked_out.status.success(), "kill switch must block request when peer is down");
        assert_eq!(direct_hits.load(Ordering::Relaxed), 0);

        // The same for an address, which needs no DNS. The worker survives and says what is wrong.
        assert!(!fetch_via(&proxy_strict, "http://10.64.0.1/")?.status.success());
        assert!(strict.health.lock().unwrap().problem.is_some());
        // The peer comes back, and so does the same tunnel.
        peer_active.store(true, Ordering::Release);
        assert_eq!(fetch_via(&proxy_strict, "http://tracker.wg.invalid/")?.stdout, b"tunnel-payload");
        assert!(strict.health.lock().unwrap().problem.is_none());
        drop(strict);
        peer_active.store(false, Ordering::Release);

        // 3. Peer down + Kill Switch OFF: falls back to direct connection after handshake timeout.
        let loose = start(&conf, false)?;
        let proxy_fallback = loose.proxy_url.clone();
        let fallback_out = fetch_via(&proxy_fallback, &format!("http://localhost:{direct_port}/test"))?;
        assert!(fallback_out.status.success(), "expected direct fallback when kill switch is off");
        assert_eq!(String::from_utf8_lossy(&fallback_out.stdout), "direct-payload");
        assert_eq!(direct_hits.load(Ordering::Relaxed), 1);

        // 4. Peer recovers + Kill Switch OFF: automatically routes back through the WireGuard tunnel.
        peer_active.store(true, Ordering::Release);
        let recovered_out = fetch_via(&proxy_fallback, &format!("http://localhost:{direct_port}/test"))?;
        assert!(recovered_out.status.success(), "expected recovery back into tunnel");
        assert_eq!(String::from_utf8_lossy(&recovered_out.stdout), "tunnel-payload");
        assert_eq!(direct_hits.load(Ordering::Relaxed), 1);

        // A dead site is no reason to leave the tunnel.
        let dead_site = fetch_via(&proxy_fallback, "http://10.99.0.1/")?;
        assert!(!dead_site.status.success());
        assert!(loose.health.lock().unwrap().problem.is_none());

        drop(loose);
        peer_stop.store(true, Ordering::Release);
        direct_stop.store(true, Ordering::Release);
        let _ = peer_thread.join();
        let _ = direct_thread.join();
        Ok(())
    }
}

