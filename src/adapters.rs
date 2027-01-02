//! The download clients that `client.rs` and `download.rs` don't speak to themselves. Each one takes a
//! release, reports its downloads and removes them. Nothing here touches the database.
use super::*;
use client::{Item, State};
use http::{Reply, Request, base64};
use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::Instant,
};

pub struct Client {
    pub kind: &'static str,
    pub name: &'static str,
    pub url: String,
    pub login: clients::Login,
    pub settings: HashMap<&'static str, String>,
}
/// A release on its way to a client.
pub struct Order<'a> {
    pub payload: &'a torrent::Payload,
    /// In capital letters. Empty for Usenet.
    pub hash: &'a str,
    /// The title of the release as a file name.
    pub name: &'a str,
    /// "movie" or "tv", as in the names of the settings.
    pub group: &'static str,
    pub recent: bool,
    pub ratio: Option<f64>,
    pub minutes: Option<i64>,
    /// More words for clients with tags.
    pub tags: Vec<String>,
}
/// The seeding goal of a download, by its ID.
pub type Goals = HashMap<String, (Option<f64>, Option<i64>)>;
type Found = HashMap<String, Item>;

/// Words separated by commas, each once.
pub fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for word in text.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        if !out.iter().any(|w| w == word) {
            out.push(word.to_owned());
        }
    }
    out
}
fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
fn join(folder: &str, name: &str) -> String {
    let folder = folder.replace('\\', "/");
    if name.is_empty() { folder } else { format!("{}/{}", folder.trim_end_matches('/'), name.trim_start_matches('/')) }
}
fn last(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default()
}
/// The first run of numbers and dots, as parts.
fn version(text: &str) -> Vec<u32> {
    let from = text.find(|c: char| c.is_ascii_digit()).unwrap_or(text.len());
    let rest = &text[from..];
    let to = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
    rest[..to].split('.').filter_map(|n| n.parse().ok()).collect()
}
fn progress(item: &mut Item, total: i64, left: i64) {
    if item.state != State::Completed && total > 0 {
        item.percent = (100 * i128::from((total - left).max(0)) / i128::from(total)).clamp(0, 99) as i64;
    }
}
/// Sessions and other answers that stay valid for a while.
static KEPT: LazyLock<Mutex<HashMap<String, (Instant, String)>>> = LazyLock::new(Default::default);
fn kept(id: &str, seconds: u64, make: impl FnOnce() -> Result<String>) -> Result<String> {
    let held = || KEPT.lock().map_err(|_| anyhow::anyhow!("Sessions unavailable"));
    if let Some((since, value)) = held()?.get(id)
        && since.elapsed() < Duration::from_secs(seconds)
    {
        return Ok(value.clone());
    }
    let value = make()?;
    let mut all = held()?;
    all.retain(|_, (since, _)| since.elapsed() < Duration::from_secs(6 * 3600));
    all.insert(id.to_owned(), (Instant::now(), value.clone()));
    Ok(value)
}
fn forget(id: &str) {
    if let Ok(mut all) = KEPT.lock() {
        all.remove(id);
    }
}
fn cookies(reply: &Reply) -> String {
    let all = reply.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"));
    all.filter_map(|(_, v)| v.split(';').next()).map(str::trim).collect::<Vec<_>>().join("; ")
}
fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
/// A number that some versions of a service write as text.
fn whole(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|n| n as i64)).or_else(|| v.as_str()?.parse().ok()).unwrap_or(0)
}

impl Client {
    pub fn text(&self, name: &str) -> &str {
        self.settings.get(name).map_or("", String::as_str)
    }
    fn number(&self, name: &str) -> i64 {
        self.text(name).parse().unwrap_or(0)
    }
    fn on(&self, name: &str) -> bool {
        self.text(name) == "1"
    }
    fn of(&self, group: &str, name: &str) -> &str {
        self.text(&format!("{group}_{name}"))
    }
    fn first(&self, order: &Order) -> bool {
        self.priority(order) == 1
    }
    fn priority(&self, order: &Order) -> i64 {
        self.of(order.group, if order.recent { "recent" } else { "older" }).parse().unwrap_or(0)
    }
    /// The categories of both libraries that are in use.
    fn wanted(&self, app: &str, name: &str) -> Vec<&str> {
        [("radarr", "movie"), ("sonarr", "tv")]
            .into_iter()
            .filter(|(own, _)| app.is_empty() || app == *own)
            .map(|(_, group)| self.of(group, name))
            .filter(|s| !s.is_empty())
            .collect()
    }
    fn at(&self, path: &str) -> String {
        format!("{}{path}", self.url.trim_end_matches('/'))
    }
    /// Tells sessions of different accounts apart.
    fn id(&self, what: &str) -> String {
        format!("{what}|{}|{}|{}|{}", self.url, self.login.user, self.login.pass, self.login.key)
    }
    fn signed(&self, ask: Request) -> Request {
        if self.login.user.is_empty() && self.login.pass.is_empty() { ask } else { ask.basic(&self.login.user, &self.login.pass) }
    }
    fn good(&self, reply: Reply) -> Result<Reply> {
        match reply.status {
            200..=299 => Ok(reply),
            401 | 403 => Err(outbound::refused(format!("Failed to authenticate with {}. Requests are paused for a while.", self.name))),
            400..=499 => Err(outbound::refused(format!("{} refused the request (HTTP {})", self.name, reply.status))),
            status => bail!("{} answered with HTTP {status}", self.name),
        }
    }
    fn said(&self, why: &str) -> anyhow::Error {
        let why: String = why.chars().filter(|c| !c.is_control()).take(200).collect();
        outbound::refused(format!("{} returned an error: {why}", self.name))
    }
    fn old(&self, needed: &str, found: &str) -> Result<()> {
        ensure!(version(found) >= version(needed), "{} version should be at least {needed}. Version reported is {found}", self.name);
        Ok(())
    }

    /// The folder that finished downloads of one library go to, where the client can tell.
    pub fn place(&self, group: &str) -> Result<Option<String>> {
        let own = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let (directory, category) = (self.of(group, "directory"), self.of(group, "category"));
        let folder = match self.kind {
            "trans" | "vuze" if !directory.is_empty() => directory.to_owned(),
            "trans" | "vuze" => {
                let config = self.transmission("session-get", json!({}))?;
                let home = own(&config["download-dir"]);
                if category.is_empty() || self.labels(&config) { home } else { join(&home, category) }
            }
            "deluge" => {
                let config = self.deluge("core.get_config", json!([]))?;
                let label = if category.is_empty() { Value::Null } else { self.deluge("label.get_options", json!([category])).unwrap_or_default() };
                [self.text("completed"), self.text("directory")].into_iter().find(|s| !s.is_empty()).map(str::to_owned).unwrap_or_else(|| {
                    if label["apply_move_completed"] == true && label["move_completed"] == true {
                        own(&label["move_completed_path"])
                    } else if config["move_completed"] == true {
                        own(&config["move_completed_path"])
                    } else {
                        own(&config["download_location"])
                    }
                })
            }
            "utor" => {
                let v = self.utorrent(&[("action", "getsettings")], None)?;
                let setting = |name: &str| list(&v["settings"]).find(|row| row[0] == name).map_or_else(String::new, |row| own(&row[2]));
                if setting("dir_completed_download_flag") == "true" {
                    let home = setting("dir_completed_download");
                    if setting("dir_add_label") == "true" { client::under(&home, category) } else { home }
                } else if setting("dir_active_download_flag") == "true" {
                    setting("dir_active_download")
                } else {
                    String::new()
                }
            }
            "flood" if !self.text("directory").is_empty() => self.text("directory").to_owned(),
            "flood" => own(&self.flood("GET", "/client/settings", None)?["directoryDefault"]),
            "hadouken" => own(&self.hadouken("webui.getSettings", json!([]))?["bittorrent.defaultSavePath"]),
            "dst" | "dsn" => {
                let folder = self.station_folder(group)?;
                if folder.is_empty() { folder } else { self.station_path(&folder)? }
            }
            "freebox" => {
                let own = self.text("directory");
                if own.is_empty() {
                    let config = self.freebox(Request::get(self.at("/downloads/config/")))?;
                    client::under(&unbase64(config["download_dir"].as_str().unwrap_or_default())?, category)
                } else {
                    own.to_owned()
                }
            }
            // As a folder of Slayarr's own, it is given in full.
            "hole" | "nzbhole" => std::env::current_dir()?.join(files::located(self.text("watch"))?).to_string_lossy().into_owned(),
            _ => String::new(),
        };
        Ok(Some(folder).filter(|s| !s.is_empty()))
    }

    /// Check the connection and create or look for the categories in use.
    pub fn test(&self, app: &str) -> Result<()> {
        match self.kind {
            "trans" | "vuze" => self.transmission_test(app),
            "deluge" => self.deluge_test(app),
            "rtor" => {
                let found = scalar(&self.rtorrent("system.client_version", &[])?)?;
                self.old("0.9.0", &found)?;
                self.rtorrent_items(&Goals::new()).map(drop)
            }
            "utor" => {
                let build = whole(&self.utorrent(&[("action", "getsettings")], None)?["build"]);
                ensure!(build >= 25406, "Old uTorrent client with unsupported API, need 3.0 or higher");
                self.utorrent_items().map(drop)
            }
            "flood" => self.flood("GET", "/auth/verify", None).map(drop),
            "hadouken" => {
                let info = self.hadouken("core.getSystemInfo", json!([]))?;
                self.old("5.1", info["versions"]["hadouken"].as_str().unwrap_or("0"))?;
                self.hadouken_items().map(drop)
            }
            "dst" | "dsn" => self.station_test(app),
            "freebox" => {
                ensure!(self.freebox(Request::get(self.at("/login")))?["logged_in"] == true, "Not logged in to the Freebox");
                Ok(())
            }
            "vortex" => self.vortex_test(app),
            "rqbit" => {
                let root = self.good(Request::get(self.at("/")).send()?)?.json()?;
                self.old("8.0.0", root["version"].as_str().context("RQBit did not report its version")?)
            }
            "tribler" => self.tribler_items(&[]).map(drop),
            _ => self.hole_test(),
        }
    }
    /// Hand over a release. The answer is the ID to find it by.
    pub fn add(&self, order: &Order) -> Result<String> {
        match self.kind {
            "trans" | "vuze" => self.transmission_add(order),
            "deluge" => self.deluge_add(order),
            "rtor" => self.rtorrent_add(order),
            "utor" => self.utorrent_add(order),
            "flood" => self.flood_add(order),
            "hadouken" => self.hadouken_add(order),
            "dst" | "dsn" => self.station_add(order),
            "freebox" => self.freebox_add(order),
            "vortex" => self.vortex_add(order),
            "rqbit" => self.rqbit_add(order),
            "tribler" => self.tribler_add(order),
            // Nothing left this computer, so the release can simply be tried again.
            _ => self.hole_add(order).map_err(|e| if e.is::<outbound::Refused>() { e } else { outbound::refused(format!("{e:#}")) }),
        }
    }
    /// What the client says about these downloads, and maybe others.
    pub fn items(&self, ids: &[String], goals: &Goals) -> Result<Found> {
        match self.kind {
            "trans" | "vuze" => self.transmission_items(),
            "deluge" => self.deluge_items(ids),
            "rtor" => self.rtorrent_items(goals),
            "utor" => self.utorrent_items(),
            "flood" => self.flood_items(ids, goals),
            "hadouken" => self.hadouken_items(),
            "dst" | "dsn" => self.station_items(ids),
            "freebox" => self.freebox_items(),
            "vortex" => self.vortex_items(),
            "rqbit" => self.rqbit_items(goals),
            "tribler" => self.tribler_items(ids),
            _ => self.hole_items(ids),
        }
    }
    /// Drop a download. True when its files are left for Slayarr to delete.
    pub fn remove(&self, id: &str, item: &Item) -> Result<bool> {
        let hash = id.to_lowercase();
        match self.kind {
            "vuze" => self.transmission("torrent-remove", json!({"ids":[id],"delete-local-data":true})).map(|_| false),
            "trans" => self.transmission("torrent-remove", json!({"ids":[hash],"delete-local-data":true})).map(|_| false),
            "deluge" => self.deluge("core.remove_torrent", json!([hash, true])).map(|_| false),
            "rtor" => {
                self.zero("d.erase", &[Arg::Text(id)])?;
                Ok(true)
            }
            "utor" => self.utorrent(&[("action", "removedata"), ("hash", id)], None).map(|_| false),
            "flood" => self.flood("POST", "/torrents/delete", Some(json!({"hashes":[id],"deleteData":true}))).map(|_| false),
            "hadouken" => self.hadouken("webui.perform", json!(["removedata", [id]])).map(|_| false),
            "dst" | "dsn" => {
                let (api, newer) = self.station_tasks()?;
                self.station(&api, "delete", if newer { 2 } else { 1 }, &[("id", id), ("force_complete", "false")], None)?;
                Ok(true)
            }
            "freebox" => self.freebox(Request::new("DELETE", self.at(&format!("/downloads/{}/erase", http::segment(id))))).map(|_| false),
            "vortex" => self.vortex(&format!("/nzb/{}/cancelDelete", item.handle), &[], None).map(|_| false),
            "rqbit" => self.good(Request::post(self.at(&format!("/torrents/{}/delete", http::segment(id)))).send()?).map(|_| false),
            "tribler" => {
                let ask = Request::new("DELETE", self.at(&format!("/downloads/{}", http::segment(&hash)))).json(&json!({"remove_data":true}));
                self.tribler(ask).map(|_| false)
            }
            _ => Ok(true),
        }
    }
    /// Mark a download as imported, where the client has categories.
    pub fn imported(&self, id: &str, group: &str) -> Result<()> {
        let (from, to) = (self.of(group, "category"), self.of(group, "imported"));
        let hash = id.to_lowercase();
        if self.kind == "rtor" {
            let view = if group == "tv" { "sonarr_imported" } else { "radarr_imported" };
            self.zero("d.views.push_back_unique", &[Arg::Text(id), Arg::Text(view)])?;
        }
        if to.is_empty() || to == from {
            return Ok(());
        }
        match self.kind {
            "trans" => {
                let all = self.transmission("torrent-get", json!({"ids":[hash],"fields":["labels"]}))?;
                let mut labels: Vec<_> = list(&all["torrents"][0]["labels"]).filter_map(Value::as_str).filter(|l| !l.eq_ignore_ascii_case(from) && !l.eq_ignore_ascii_case(to)).collect();
                labels.push(to);
                self.transmission("torrent-set", json!({"ids":[hash],"labels":labels}))?;
            }
            "deluge" => {
                self.deluge("label.set_torrent", json!([hash, to]))?;
            }
            "rtor" => {
                self.rtorrent("d.custom1.set", &[Arg::Text(id), Arg::Text(to)])?;
            }
            "utor" => {
                self.utorrent(&[("action", "setprops"), ("hash", id), ("s", "label"), ("v", to)], None)?;
                if !from.is_empty() {
                    self.utorrent(&[("action", "setprops"), ("hash", id), ("s", "label"), ("v", from), ("s", "label"), ("v", "")], None)?;
                }
            }
            "flood" => {
                let all = self.flood("GET", "/torrents", None)?;
                let mut tags: Vec<String> = list(&all["torrents"][id]["tags"]).filter_map(|t| t.as_str().map(str::to_owned)).collect();
                tags.extend(words(to));
                self.flood("PATCH", "/torrents/tags", Some(json!({"hashes":[id],"tags":words(&tags.join(","))})))?;
            }
            _ => (),
        }
        Ok(())
    }
    /// Whether the client leaves finished files to Slayarr, even before they may be removed.
    pub fn gives_files(&self) -> Option<bool> {
        match self.kind {
            "vortex" | "dsn" | "nzbhole" | "pneu" => Some(true),
            "hole" => Some(!self.on("read_only")),
            _ => None,
        }
    }

    // Transmission, and Vuze with its copy of that interface.

    fn transmission(&self, method: &str, arguments: Value) -> Result<Value> {
        let session = self.id("transmission");
        let body = json!({"method":method,"arguments":arguments});
        let mut id = kept(&session, 6 * 3600, || Ok(String::new()))?;
        for again in [false, true] {
            let reply = self.signed(Request::post(&self.url)).header("X-Transmission-Session-Id", &id).json(&body).send()?;
            if reply.status == 409 && !again {
                id = reply.header("X-Transmission-Session-Id").context("Remote host did not return a Session Id.")?.to_owned();
                forget(&session);
                kept(&session, 1, || Ok(id.clone()))?;
                continue;
            }
            let mut v = self.good(reply)?.json()?;
            let result = v["result"].as_str().unwrap_or("Unexpected response");
            if result != "success" {
                return Err(self.said(result));
            }
            return Ok(v["arguments"].take());
        }
        bail!("Transmission did not accept its own session")
    }
    /// Only Transmission from version 4 has labels. Others keep categories apart by folder.
    fn labels(&self, config: &Value) -> bool {
        self.kind == "trans" && version(config["version"].as_str().unwrap_or_default()) >= vec![4]
    }
    fn transmission_test(&self, app: &str) -> Result<()> {
        let config = self.transmission("session-get", json!({}))?;
        if self.kind == "vuze" {
            ensure!(whole(&config["rpc-version"]) >= 14, "Protocol version not supported, use Vuze 5.0.0.0 or higher with Vuze Web Remote plugin.");
        } else {
            self.old("2.40", config["version"].as_str().unwrap_or("0"))?;
        }
        for (own, group) in [("radarr", "movie"), ("sonarr", "tv")] {
            ensure!(
                !app.is_empty() && app != own || self.labels(&config) || self.of(group, "category").is_empty() || self.of(group, "directory").is_empty(),
                "Cannot use Category and Directory"
            );
        }
        self.transmission_items().map(drop)
    }
    fn transmission_add(&self, order: &Order) -> Result<String> {
        let category = self.of(order.group, "category");
        let mut ask = json!({"paused":self.on("paused")});
        match order.payload {
            torrent::Payload::Magnet(link) => ask["filename"] = json!(link),
            torrent::Payload::File(data) => ask["metainfo"] = json!(base64(data)),
            torrent::Payload::Nzb(_) => bail!("{} takes torrents only", self.name),
        }
        let directory = self.of(order.group, "directory");
        if !directory.is_empty() {
            ask["download-dir"] = json!(directory);
        } else if !category.is_empty() {
            let config = self.transmission("session-get", json!({}))?;
            if !self.labels(&config) {
                ask["download-dir"] = json!(join(config["download-dir"].as_str().unwrap_or_default(), category));
            }
        }
        if !category.is_empty() {
            ask["labels"] = json!([category]);
        }
        self.transmission("torrent-add", ask)?;
        // The torrent is accepted at this point. The rest is best effort.
        let hash = order.hash.to_lowercase();
        let mut limits = json!({});
        if let Some(ratio) = order.ratio {
            limits["seedRatioLimit"] = json!(ratio);
            limits["seedRatioMode"] = json!(1);
        }
        if let Some(minutes) = order.minutes {
            limits["seedIdleLimit"] = json!(minutes);
            limits["seedIdleMode"] = json!(1);
        }
        if limits != json!({}) {
            limits["ids"] = json!([hash]);
            logs::attempt("Setting the seed goal in Transmission", self.transmission("torrent-set", limits));
        }
        if self.first(order) {
            logs::attempt("Setting the priority in Transmission", self.transmission("queue-move-top", json!({"ids":[hash]})));
        }
        Ok(order.hash.to_owned())
    }
    fn transmission_items(&self) -> Result<Found> {
        const FIELDS: [&str; 17] = [
            "hashString", "name", "downloadDir", "totalSize", "leftUntilDone", "isFinished", "eta", "status", "secondsSeeding", "errorString",
            "uploadedEver", "downloadedEver", "seedRatioLimit", "seedRatioMode", "seedIdleLimit", "seedIdleMode", "file-count",
        ];
        let config = self.transmission("session-get", json!({}))?;
        let all = self.transmission("torrent-get", json!({"fields":FIELDS}))?;
        let mut out = Found::new();
        for t in all["torrents"].as_array().context("Unexpected torrent list")? {
            let (total, left, status) = (whole(&t["totalSize"]), whole(&t["leftUntilDone"]), whole(&t["status"]));
            let error = t["errorString"].as_str().unwrap_or_default();
            // 0 stopped, 1 waits for a check, 2 checks, 3 queued, 4 downloads, 5 waits to seed, 6 seeds.
            let mut item = Item::new(if !error.is_empty() {
                State::Warning
            } else if total == 0 {
                State::Queued
            } else if left == 0 && matches!(status, 0 | 5 | 6) || t["isFinished"] == true && !matches!(status, 1 | 2) {
                State::Completed
            } else if status == 3 {
                State::Queued
            } else {
                State::Downloading
            });
            if !error.is_empty() {
                item.message = format!("{} returned an error: {error}", self.name);
            }
            progress(&mut item, total, left);
            item.eta = Some(whole(&t["eta"])).filter(|n| *n >= 0 && item.state != State::Completed);
            let (folder, name) = (t["downloadDir"].as_str().unwrap_or_default(), t["name"].as_str().unwrap_or_default());
            item.output = if self.kind == "trans" {
                join(folder, &name.replace(':', "_"))
            } else if last(folder) == name || whole(&t["file-count"]).max(whole(&t["fileCount"])) > 1 {
                folder.to_owned()
            } else {
                join(folder, name)
            };
            let (stopped, seeding) = (status == 0, status == 6);
            let (up, down) = (whole(&t["uploadedEver"]), whole(&t["downloadedEver"]));
            let ratio = if down <= 0 { 0. } else { up as f64 / down as f64 };
            let ratio_met = match whole(&t["seedRatioMode"]) {
                1 => stopped && ratio >= t["seedRatioLimit"].as_f64().unwrap_or(f64::MAX),
                0 => stopped && config["seedRatioLimited"] == true && ratio >= config["seedRatioLimit"].as_f64().unwrap_or(f64::MAX),
                _ => false,
            };
            let idle_met = match whole(&t["seedIdleMode"]) {
                1 => (stopped || seeding) && whole(&t["secondsSeeding"]) > whole(&t["seedIdleLimit"]) * 60,
                0 => stopped && config["idle-seeding-limit-enabled"] == true,
                _ => false,
            };
            item.removable = ratio_met || idle_met;
            item.loose = stopped;
            out.insert(t["hashString"].as_str().unwrap_or_default().to_uppercase(), item);
        }
        Ok(out)
    }

    // Deluge

    fn deluge_raw(&self, cookie: &str, method: &str, params: Value) -> Result<(Value, String)> {
        let mut ask = Request::post(&self.url);
        if !cookie.is_empty() {
            ask = ask.header("Cookie", cookie);
        }
        let reply = self.good(ask.json(&json!({"method":method,"params":params,"id":1})).send()?)?;
        let given = cookies(&reply);
        Ok((reply.json()?, given))
    }
    fn deluge(&self, method: &str, params: Value) -> Result<Value> {
        let session = self.id("deluge");
        let mut message = String::new();
        for _ in 0..2 {
            let cookie = kept(&session, 600, || self.deluge_login())?;
            let (mut v, _) = self.deluge_raw(&cookie, method, params.clone())?;
            if v["error"].is_null() {
                return Ok(v["result"].take());
            }
            message = v["error"]["message"].as_str().unwrap_or("Unknown error").to_owned();
            forget(&session);
            if !matches!(v["error"]["code"].as_i64(), Some(1 | 2)) {
                break;
            }
        }
        Err(self.said(&message))
    }
    fn deluge_login(&self) -> Result<String> {
        let (v, cookie) = self.deluge_raw("", "auth.login", json!([self.login.pass]))?;
        if v["result"] != true {
            return Err(outbound::refused("Failed to authenticate with Deluge."));
        }
        // The web page is a program of its own, which may not be connected to the one that downloads.
        if self.deluge_raw(&cookie, "web.connected", json!([]))?.0["result"] != true {
            let hosts = self.deluge_raw(&cookie, "web.get_hosts", json!([]))?.0;
            let host = list(&hosts["result"]).find(|h| h[1] == "127.0.0.1").context("Failed to connect to Deluge daemon.")?;
            let done = self.deluge_raw(&cookie, "web.connect", json!([host[0]]))?.0;
            ensure!(done["error"].is_null(), "Failed to connect to Deluge daemon.");
        }
        Ok(cookie)
    }
    fn deluge_test(&self, app: &str) -> Result<()> {
        let methods = self.deluge("system.listMethods", json!([]))?;
        let has = |name: &str| list(&methods).any(|m| m == name);
        self.deluge(if has("daemon.get_version") { "daemon.get_version" } else { "daemon.info" }, json!([]))?;
        let wanted: Vec<_> = self.wanted(app, "category").into_iter().chain(self.wanted(app, "imported")).collect();
        if !wanted.is_empty() {
            ensure!(
                list(&methods).any(|m| m.as_str().is_some_and(|m| m.starts_with("label."))),
                "Label plugin not activated. You must have the Label plugin enabled in Deluge to use categories."
            );
        }
        for label in wanted {
            let known = |c: &Self| -> Result<bool> { Ok(list(&c.deluge("label.get_labels", json!([]))?).any(|l| l == label)) };
            if !known(self)? {
                self.deluge("label.add", json!([label]))?;
                ensure!(known(self)?, "Configuration of label failed. Slayarr was unable to add the label {label} to Deluge.");
            }
        }
        self.deluge_items(&[]).map(drop)
    }
    fn deluge_add(&self, order: &Order) -> Result<String> {
        let mut options = json!({"add_paused":self.on("paused"),"remove_at_ratio":false});
        if !self.text("directory").is_empty() {
            options["download_location"] = json!(self.text("directory"));
        }
        if !self.text("completed").is_empty() {
            options["move_completed_path"] = json!(self.text("completed"));
            options["move_completed"] = json!(true);
        }
        let done = match order.payload {
            torrent::Payload::Magnet(link) => self.deluge("core.add_torrent_magnet", json!([link, options]))?,
            torrent::Payload::File(data) => self.deluge("core.add_torrent_file", json!([format!("{}.torrent", order.name), base64(data), options]))?,
            torrent::Payload::Nzb(_) => bail!("Deluge takes torrents only"),
        };
        let hash = done.as_str().filter(|h| !h.is_empty()).ok_or_else(|| outbound::refused("Deluge failed to add the torrent"))?;
        // The torrent is accepted at this point. The rest is best effort.
        if let Some(ratio) = order.ratio {
            logs::attempt("Setting the seed goal in Deluge", self.deluge("core.set_torrent_options", json!([[hash], {"stop_ratio":ratio,"stop_at_ratio":1}])));
        }
        let category = self.of(order.group, "category");
        if !category.is_empty() {
            logs::attempt("Setting the label in Deluge", self.deluge("label.set_torrent", json!([hash, category])));
        }
        if self.first(order) {
            logs::attempt("Setting the priority in Deluge", self.deluge("core.queue_top", json!([[hash]])));
        }
        Ok(hash.to_uppercase())
    }
    fn deluge_items(&self, ids: &[String]) -> Result<Found> {
        const FIELDS: [&str; 11] = ["hash", "name", "state", "eta", "is_finished", "save_path", "total_size", "total_done", "ratio", "is_auto_managed", "stop_at_ratio"];
        let mut fields = json!(FIELDS);
        fields.as_array_mut().context("Missing fields")?.push(json!("stop_ratio"));
        let v = self.deluge("web.update_ui", json!([fields, {}]))?;
        let Some(all) = v["torrents"].as_object().filter(|_| v["connected"] != false) else {
            // The next request connects to the daemon again.
            forget(&self.id("deluge"));
            bail!("Deluge is not connected to its daemon");
        };
        let (mut out, mut nameless) = (Found::new(), false);
        for t in all.values() {
            let (Some(hash), Some(name)) = (t["hash"].as_str().filter(|s| !s.is_empty()), t["name"].as_str().filter(|s| !s.is_empty())) else {
                nameless = true;
                continue;
            };
            let state = t["state"].as_str().unwrap_or_default();
            let mut item = Item::new(match state {
                "Error" => State::Warning,
                _ if t["is_finished"] == true && state != "Checking" => State::Completed,
                "Queued" => State::Queued,
                "Paused" => State::Paused,
                _ => State::Downloading,
            });
            if item.state == State::Warning {
                item.message = "Deluge is reporting an error".into();
            }
            let total = whole(&t["total_size"]);
            progress(&mut item, total, total - whole(&t["total_done"]));
            item.eta = Some(whole(&t["eta"])).filter(|n| *n > 0 && item.state != State::Completed);
            item.output = join(t["save_path"].as_str().unwrap_or_default(), name);
            item.removable = t["is_auto_managed"] == true
                && t["stop_at_ratio"] == true
                && t["ratio"].as_f64().unwrap_or(0.) >= t["stop_ratio"].as_f64().unwrap_or(f64::MAX)
                && state == "Paused";
            out.insert(hash.to_uppercase(), item);
        }
        if nameless {
            // Deluge does this after its page lost the connection to the daemon, so connect it again.
            let _ = self.deluge("web.disconnect", json!([]));
            forget(&self.id("deluge"));
            ensure!(ids.iter().all(|id| out.contains_key(id)), "Deluge reported a torrent without its name");
        }
        Ok(out)
    }

    // rTorrent, over XML-RPC

    fn rtorrent(&self, method: &str, args: &[Arg]) -> Result<String> {
        let mut body = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><methodCall><methodName>{method}</methodName><params>");
        for arg in args {
            body.push_str("<param><value>");
            match arg {
                Arg::Text(text) => body.push_str(&format!("<string>{}</string>", escaped(text))),
                Arg::Data(data) => body.push_str(&format!("<base64>{}</base64>", base64(data))),
            }
            body.push_str("</value></param>");
        }
        body.push_str("</params></methodCall>");
        let reply = self.good(self.signed(Request::post(&self.url)).text("text/xml", body).send()?)?.text();
        let xml = roxmltree::Document::parse(&reply).context("rTorrent sent an answer that isn't XML")?;
        if let Some(fault) = xml.descendants().find(|n| n.has_tag_name("fault")) {
            let why = fault.descendants().find(|n| n.has_tag_name("string")).and_then(|n| n.text()).unwrap_or("Unknown fault");
            return Err(self.said(why));
        }
        Ok(reply)
    }
    /// A call that answers with 0 when it worked.
    fn zero(&self, method: &str, args: &[Arg]) -> Result<()> {
        let code = scalar(&self.rtorrent(method, args)?)?;
        if code == "0" { Ok(()) } else { Err(self.said(&format!("{method} answered {code}"))) }
    }
    fn rtorrent_add(&self, order: &Order) -> Result<String> {
        let mut rest = vec![];
        let (category, directory) = (self.of(order.group, "category"), self.of(order.group, "directory"));
        if !category.is_empty() {
            rest.push(format!("d.custom1.set={category}"));
        }
        if self.priority(order) != 2 {
            rest.push(format!("d.priority.set={}", self.priority(order)));
        }
        if !directory.is_empty() {
            rest.push(format!("d.directory.set={directory}"));
        }
        let stopped = self.on("paused");
        let (method, what) = match order.payload {
            torrent::Payload::Magnet(link) => (if stopped { "load.normal" } else { "load.start" }, Arg::Text(link)),
            torrent::Payload::File(data) => (if stopped { "load.raw" } else { "load.raw_start" }, Arg::Data(data)),
            torrent::Payload::Nzb(_) => bail!("rTorrent takes torrents only"),
        };
        let mut args = vec![Arg::Text(""), what];
        args.extend(rest.iter().map(|s| Arg::Text(s)));
        self.zero(method, &args)?;
        // It answers before it has read the torrent, and says nothing when it then refuses it.
        for _ in 0..10 {
            let name = self.rtorrent("d.name", &[Arg::Text(order.hash)]).and_then(|r| scalar(&r)).unwrap_or_default();
            if !name.is_empty() && name != format!("{}.meta", order.hash) {
                return Ok(order.hash.to_owned());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        match order.payload {
            // The details of a magnet link may take longer.
            torrent::Payload::Magnet(_) => Ok(order.hash.to_owned()),
            _ => Err(outbound::refused("rTorrent did not load the torrent")),
        }
    }
    fn rtorrent_items(&self, goals: &Goals) -> Result<Found> {
        const FIELDS: [&str; 10] =
            ["d.hash=", "d.base_path=", "d.size_bytes=", "d.left_bytes=", "d.down.rate=", "d.ratio=", "d.is_active=", "d.complete=", "d.timestamp.finished=", "d.name="];
        let args: Vec<_> = ["", ""].into_iter().chain(FIELDS).map(Arg::Text).collect();
        let reply = self.rtorrent("d.multicall2", &args)?;
        let mut out = Found::new();
        for row in table(&reply)? {
            let text = |n: usize| row.get(n).map_or("", String::as_str);
            let number = |n: usize| text(n).parse::<i64>().unwrap_or(0);
            let (path, total, left, rate) = (text(1), number(2), number(3), number(4));
            let ready = !path.is_empty() && !path.starts_with('.');
            let mut item = Item::new(match (ready, number(7) == 1, number(6) == 1) {
                (false, ..) => State::Queued,
                (_, true, _) => State::Completed,
                (_, _, true) => State::Downloading,
                _ => State::Paused,
            });
            progress(&mut item, total, left);
            item.eta = (rate > 0 && item.state != State::Completed).then(|| left / rate);
            if ready {
                item.output = path.into();
            }
            let hash = text(0).to_uppercase();
            item.removable = item.state == State::Completed && met(goals.get(&hash), number(5) as f64 / 1000., Some(number(8)).filter(|n| *n > 0));
            out.insert(hash, item);
        }
        Ok(out)
    }

    // uTorrent

    fn utorrent(&self, pairs: &[(&str, &str)], file: Option<(&str, &[u8])>) -> Result<Value> {
        let session = self.id("utorrent");
        for again in [false, true] {
            // The token, and the cookie that belongs to it.
            let held = kept(&session, 60, || {
                let reply = self.good(self.signed(Request::get(self.at("/token.html"))).send()?)?;
                let page = reply.text();
                let token = page.split('<').filter_map(|part| part.split_once('>')).map(|(_, text)| text.trim()).find(|t| !t.is_empty());
                Ok(format!("{}\n{}", token.context("uTorrent did not give a token")?, cookies(&reply)))
            })?;
            let (token, cookie) = held.split_once('\n').unwrap_or((&held, ""));
            let mut query = vec![("token", token)];
            query.extend_from_slice(pairs);
            let url = http::with_query(&self.at("/"), &query);
            let mut ask = match file {
                Some((name, data)) => Request::post(url).upload("torrent_file", name, "application/x-bittorrent", data.to_vec()),
                None => Request::get(url),
            };
            if !cookie.is_empty() {
                ask = ask.header("Cookie", cookie);
            }
            let reply = self.signed(ask).header("Cache-Control", "no-cache").send()?;
            if reply.status == 400 && !again {
                forget(&session);
                continue;
            }
            let v = self.good(reply)?.json()?;
            if let Some(why) = v["error"].as_str() {
                return Err(self.said(why));
            }
            return Ok(v);
        }
        bail!("uTorrent did not accept its own token")
    }
    fn utorrent_add(&self, order: &Order) -> Result<String> {
        match order.payload {
            torrent::Payload::Magnet(link) => self.utorrent(&[("action", "add-url"), ("s", link)], None)?,
            torrent::Payload::File(data) => self.utorrent(&[("action", "add-file"), ("path", "")], Some((&format!("{}.torrent", order.name), data)))?,
            torrent::Payload::Nzb(_) => bail!("uTorrent takes torrents only"),
        };
        // The torrent is accepted at this point. The rest is best effort.
        let hash = order.hash;
        let ratio = order.ratio.map(|n| ((n * 1000.).round() as i64).to_string());
        let seconds = order.minutes.map(|n| (n * 60).to_string());
        if ratio.is_some() || seconds.is_some() {
            let mut pairs = vec![("action", "setprops"), ("hash", hash), ("s", "seed_override"), ("v", "1")];
            for (name, value) in [("seed_ratio", &ratio), ("seed_time", &seconds)] {
                if let Some(value) = value {
                    pairs.extend([("s", name), ("v", value.as_str())]);
                }
            }
            logs::attempt("Setting the seed goal in uTorrent", self.utorrent(&pairs, None));
        }
        let category = self.of(order.group, "category");
        if !category.is_empty() {
            logs::attempt("Setting the label in uTorrent", self.utorrent(&[("action", "setprops"), ("hash", hash), ("s", "label"), ("v", category)], None));
        }
        if self.first(order) {
            logs::attempt("Setting the priority in uTorrent", self.utorrent(&[("action", "queuetop"), ("hash", hash)], None));
        }
        let state = ["start", "forcestart", "pause", "stop"][self.number("state").clamp(0, 3) as usize];
        logs::attempt("Setting the initial state in uTorrent", self.utorrent(&[("action", state), ("hash", hash)], None));
        Ok(hash.to_owned())
    }
    fn utorrent_items(&self) -> Result<Found> {
        let v = self.utorrent(&[("list", "1")], None)?;
        let mut out = Found::new();
        for t in v["torrents"].as_array().context("Unexpected torrent list")? {
            // The positions are those of uTorrent's documentation.
            let (status, name, left) = (whole(&t[1]), t[2].as_str().unwrap_or_default(), whole(&t[18]));
            let has = |flag: i64| status & flag != 0;
            const STARTED: i64 = 1;
            const CHECKED: i64 = 8;
            const ERROR: i64 = 16;
            const PAUSED: i64 = 32;
            const QUEUED: i64 = 64;
            const LOADED: i64 = 128;
            let mut item = Item::new(if has(ERROR) {
                State::Warning
            } else if has(LOADED) && has(CHECKED) && left == 0 && whole(&t[4]) == 1000 {
                State::Completed
            } else if has(PAUSED) {
                State::Paused
            } else if has(STARTED) {
                State::Downloading
            } else {
                State::Queued
            });
            if item.state == State::Warning {
                item.message = "uTorrent is reporting an error".into();
            }
            progress(&mut item, whole(&t[3]), left);
            item.eta = Some(whole(&t[10])).filter(|n| *n > 0 && item.state != State::Completed);
            let folder = t[26].as_str().unwrap_or_default();
            item.output = if last(folder) == name { folder.to_owned() } else { join(folder, name) };
            item.removable = !has(QUEUED) && !has(STARTED);
            out.insert(t[0].as_str().unwrap_or_default().to_uppercase(), item);
        }
        Ok(out)
    }

    // Flood

    fn flood(&self, method: &'static str, path: &str, body: Option<Value>) -> Result<Value> {
        // A session is only used for a minute, so one that ended by itself is not missed.
        let session = self.id("flood");
        let cookie = kept(&session, 60, || {
            let ask = Request::post(self.at("/auth/authenticate")).json(&json!({"username":self.login.user,"password":self.login.pass}));
            Ok(cookies(&self.good(ask.send()?)?))
        })?;
        let mut ask = Request::new(method, self.at(path));
        if !cookie.is_empty() {
            ask = ask.header("Cookie", &cookie);
        }
        if let Some(body) = &body {
            ask = ask.json(body);
        }
        let reply = self.good(ask.send()?).inspect_err(|_| forget(&session))?;
        Ok(reply.json().unwrap_or_default())
    }
    fn flood_add(&self, order: &Order) -> Result<String> {
        let tags: Vec<_> = words(self.of(order.group, "category")).into_iter().chain(order.tags.iter().cloned()).collect();
        // It doesn't allow commas in tags, which is how it separates them.
        let mut body = json!({"tags":words(&tags.iter().map(|t| t.replace(',', "")).collect::<Vec<_>>().join(","))});
        if !self.text("directory").is_empty() {
            body["destination"] = json!(self.text("directory"));
        }
        if if order.group == "tv" { self.on("start") } else { !self.on("paused") } {
            body["start"] = json!(true);
        }
        let path = match order.payload {
            torrent::Payload::Magnet(link) => {
                body["urls"] = json!([link]);
                "/torrents/add-urls"
            }
            torrent::Payload::File(data) => {
                body["files"] = json!([base64(data)]);
                "/torrents/add-files"
            }
            torrent::Payload::Nzb(_) => bail!("Flood takes torrents only"),
        };
        self.flood("POST", path, Some(body))?;
        Ok(order.hash.to_owned())
    }
    fn flood_items(&self, ids: &[String], goals: &Goals) -> Result<Found> {
        let v = self.flood("GET", "/torrents", None)?;
        let mut out = Found::new();
        for (hash, t) in v["torrents"].as_object().context("Unexpected torrent list")? {
            let id = hash.to_uppercase();
            let is = |name: &str| list(&t["status"]).any(|s| s == name);
            let mut item = Item::new(if is("seeding") || is("complete") {
                State::Completed
            } else if is("stopped") {
                State::Paused
            } else if is("error") {
                State::Warning
            } else if is("downloading") {
                State::Downloading
            } else {
                State::Queued
            });
            item.message = t["message"].as_str().unwrap_or_default().into();
            let total = whole(&t["sizeBytes"]);
            progress(&mut item, total, total - whole(&t["bytesDone"]));
            item.eta = Some(whole(&t["eta"])).filter(|n| *n > 0 && item.state != State::Completed);
            item.removable = item.state == State::Completed
                && met(goals.get(&id), t["ratio"].as_f64().unwrap_or(0.), Some(whole(&t["dateFinished"])).filter(|n| *n > 0));
            let folder = t["directory"].as_str().unwrap_or_default();
            if item.state == State::Completed && ids.contains(&id) {
                let content = self.flood("GET", &format!("/torrents/{}/contents", http::segment(hash)), None)?;
                let paths: Vec<_> = list(&content).filter_map(|f| f["path"].as_str()).collect();
                let root = |p: &str| p.split(['/', '\\']).find(|s| !s.is_empty()).unwrap_or_default().to_owned();
                item.output = match paths.as_slice() {
                    [] => bail!("Failed to fetch the list of contents of a torrent"),
                    [one] => join(folder, one),
                    [first, rest @ ..] if rest.iter().all(|p| root(p) == root(first)) => join(folder, &root(first)),
                    all => {
                        // They lie loose in a folder that may be shared.
                        item.files = all.iter().map(|p| join(folder, p)).collect();
                        folder.to_owned()
                    }
                };
            }
            out.insert(id, item);
        }
        Ok(out)
    }

    // Hadouken

    fn hadouken(&self, method: &str, params: Value) -> Result<Value> {
        let ask = Request::post(&self.url).json(&json!({"jsonrpc":"2.0","method":method,"params":params,"id":1}));
        let mut v = self.good(self.signed(ask).send()?)?.json()?;
        if !v["error"].is_null() {
            return Err(self.said(v["error"]["message"].as_str().unwrap_or("Unknown error")));
        }
        Ok(v["result"].take())
    }
    fn hadouken_add(&self, order: &Order) -> Result<String> {
        let label = json!({"label":self.of(order.group, "category")});
        match order.payload {
            torrent::Payload::Magnet(link) => {
                self.hadouken("webui.addTorrent", json!(["url", link, label]))?;
                Ok(order.hash.to_owned())
            }
            torrent::Payload::File(data) => {
                let hash = self.hadouken("webui.addTorrent", json!(["file", base64(data), label]))?;
                Ok(hash.as_str().filter(|h| !h.is_empty()).unwrap_or(order.hash).to_uppercase())
            }
            torrent::Payload::Nzb(_) => bail!("Hadouken takes torrents only"),
        }
    }
    fn hadouken_items(&self) -> Result<Found> {
        let v = self.hadouken("webui.list", json!([]))?;
        let mut out = Found::new();
        for t in v["torrents"].as_array().context("Unexpected torrent list")? {
            let (flags, total, done) = (whole(&t[1]), whole(&t[3]), whole(&t[5]));
            let finished = whole(&t[4]) >= 1000;
            let error = t[21].as_str().unwrap_or_default();
            let (loading, checking, paused) = (flags & 1 != 0, flags & 3 == 2, flags & 35 == 32);
            let mut item = Item::new(if !error.is_empty() {
                State::Warning
            } else if finished && !checking {
                State::Completed
            } else if paused {
                State::Paused
            } else if !loading && !checking && flags & 64 != 0 {
                State::Queued
            } else {
                State::Downloading
            });
            item.message = error.into();
            progress(&mut item, total, total - done);
            let rate = whole(&t[9]);
            item.eta = (rate > 0 && item.state != State::Completed).then(|| (total - done).max(0) / rate);
            item.output = join(t[26].as_str().unwrap_or_default(), t[2].as_str().unwrap_or_default());
            item.removable = finished && paused;
            out.insert(t[0].as_str().unwrap_or_default().to_uppercase(), item);
        }
        Ok(out)
    }

    // Synology Download Station

    /// The addresses and versions of the interfaces that this machine offers.
    fn station_apis(&self) -> Result<Value> {
        const NAMES: &str = "SYNO.API.Auth,SYNO.DownloadStation.Info,SYNO.DownloadStation.Task,SYNO.DownloadStation2.Task,SYNO.DownloadStation2.Settings.Location,SYNO.FileStation.List";
        let held = kept(&self.id("station apis"), 3600, || {
            let query = [("api", "SYNO.API.Info"), ("version", "1"), ("method", "query"), ("query", NAMES)];
            let v = self.station_reply(Request::get(http::with_query(&self.at("/query.cgi"), &query)), "", "SYNO.API.Info")?;
            Ok(v.to_string())
        })?;
        Ok(serde_json::from_str(&held)?)
    }
    fn station_reply(&self, ask: Request, session: &str, api: &str) -> Result<Value> {
        let mut v = self.good(ask.send()?)?.json()?;
        if v["success"] == true {
            return Ok(v["data"].take());
        }
        let code = whole(&v["error"]["code"]);
        if matches!(code, 105..=107 | 119) && !session.is_empty() {
            forget(session);
        }
        let task = api.ends_with(".Task");
        let why = match (code, api) {
            (105, _) => "The account has no permission for this",
            (106 | 107 | 119, _) => "The session ended",
            (102..=104, _) => "This version of DSM does not support the request",
            (400, "SYNO.API.Auth") => "Wrong account or password",
            (401, "SYNO.API.Auth") => "The account is disabled",
            (402, "SYNO.API.Auth") => "The account has no permission to sign in",
            (403 | 404 | 406, "SYNO.API.Auth") => "The account needs a verification code, which can't be entered here",
            (407, "SYNO.API.Auth") => "This address is blocked",
            (408..=410, "SYNO.API.Auth") => "The password has expired",
            (400, _) if task => "The file could not be uploaded",
            (401, _) if task => "There are too many tasks",
            (402, _) if task => "The destination is not allowed",
            (403, _) if task => "The destination does not exist",
            (404, _) if task => "The task is unknown",
            (406, _) if task => "There is no default destination",
            (407, _) if task => "The destination could not be set",
            (408, _) if task => "The file does not exist",
            (160, "SYNO.FileStation.List") => "The account needs access to File Station",
            (408, "SYNO.FileStation.List") => "The folder does not exist",
            _ => "",
        };
        let why = if why.is_empty() { format!("Error {code}") } else { why.to_owned() };
        Err(self.said(&why))
    }
    /// `version` is what upstream asks for, held within what the machine offers.
    fn station(&self, api: &str, method: &str, version: i64, pairs: &[(&str, &str)], file: Option<(&str, &str, &[u8])>) -> Result<Value> {
        let apis = self.station_apis()?;
        let route = |name: &str| -> Result<String> {
            Ok(self.at(&format!("/{}", apis[name]["path"].as_str().with_context(|| format!("{name} was not found on the Diskstation"))?)))
        };
        let url = route(api)?;
        let session = self.id("station");
        let sid = kept(&session, 6 * 3600, || {
            let version = if whole(&apis["SYNO.API.Auth"]["maxVersion"]) >= 7 { "6" } else { "2" };
            let query = [
                ("api", "SYNO.API.Auth"),
                ("version", version),
                ("method", "login"),
                ("account", self.login.user.as_str()),
                ("passwd", self.login.pass.as_str()),
                ("format", "sid"),
                ("session", "DownloadStation"),
            ];
            let v = self.station_reply(Request::get(http::with_query(&route("SYNO.API.Auth")?, &query)), "", "SYNO.API.Auth")?;
            Ok(v["sid"].as_str().context("The Diskstation did not start a session")?.to_owned())
        })?;
        let (low, high) = (whole(&apis[api]["minVersion"]).max(1), whole(&apis[api]["maxVersion"]).max(1));
        let version = version.clamp(low, high.max(low)).to_string();
        let mut all = vec![("api", api), ("version", version.as_str()), ("method", method)];
        all.extend_from_slice(pairs);
        let ask = match file {
            None => {
                all.push(("_sid", &sid));
                Request::get(http::with_query(&url, &all))
            }
            Some((field, name, data)) => {
                // The newer interface looks for the session in the address, the older one in the form.
                let newer = api.contains("DownloadStation2");
                let mut ask = Request::post(if newer { http::with_query(&url, &[("_sid", &sid)]) } else { url });
                if !newer {
                    ask = ask.field("_sid", &sid);
                }
                for (name, value) in all {
                    ask = ask.field(name, value);
                }
                ask.upload(field, name, "application/octet-stream", data.to_vec())
            }
        };
        self.station_reply(ask, &session, api)
    }
    /// The interface for tasks, and whether it is the newer one.
    fn station_tasks(&self) -> Result<(String, bool)> {
        let newer = self.station_apis()?["SYNO.DownloadStation2.Task"].is_object();
        Ok((if newer { "SYNO.DownloadStation2.Task" } else { "SYNO.DownloadStation.Task" }.to_owned(), newer))
    }
    fn station_list(&self) -> Result<Vec<Value>> {
        let (api, newer) = self.station_tasks()?;
        let kind = if self.kind == "dst" { "bt" } else { "nzb" };
        let mut all = if newer {
            let mut detail = self.station(&api, "list", 1, &[("additional", "detail")], None)?;
            let transfer = self.station(&api, "list", 1, &[("additional", "transfer")], None)?;
            let mut rows = detail["task"].as_array_mut().map(std::mem::take).unwrap_or_default();
            for row in &mut rows {
                let same = list(&transfer["task"]).find(|t| t["id"] == row["id"]);
                row["additional"]["transfer"] = same.map(|t| t["additional"]["transfer"].clone()).unwrap_or_default();
            }
            rows
        } else {
            let mut v = self.station(&api, "list", 1, &[("additional", "detail,transfer")], None)?;
            v["tasks"].as_array_mut().map(std::mem::take).context("Unexpected task list")?
        };
        all.retain(|t| t["type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(kind)));
        Ok(all)
    }
    /// Where downloads go, as a shared folder without the slash in front.
    fn station_folder(&self, group: &str) -> Result<String> {
        let directory = self.of(group, "directory");
        if !directory.is_empty() {
            return Ok(directory.trim_start_matches('/').to_owned());
        }
        let config = self.station("SYNO.DownloadStation.Info", "getConfig", 1, &[], None)?;
        let folder = config["default_destination"].as_str().unwrap_or_default().trim_end_matches('/').to_owned();
        let category = self.of(group, "category");
        Ok(if folder.is_empty() || category.is_empty() { folder } else { format!("{folder}/{category}") })
    }
    fn station_info(&self, path: &str) -> Result<Value> {
        let path = json!([path]).to_string();
        let mut v = self.station("SYNO.FileStation.List", "getinfo", 2, &[("path", &path), ("additional", "[\"real_path\"]")], None)?;
        Ok(v["files"][0].take())
    }
    /// The place on disk behind a path that starts with a shared folder.
    fn station_path(&self, path: &str) -> Result<String> {
        let path = format!("/{}", path.trim_matches('/'));
        let end = path[1..].find('/').map_or(path.len(), |n| n + 1);
        let (share, rest) = path.split_at(end);
        let real = kept(&self.id(&format!("station share {share}")), 3600, || {
            let info = self.station_info(share)?;
            Ok(info["additional"]["real_path"].as_str().with_context(|| format!("The shared folder {share} was not found"))?.to_owned())
        })?;
        Ok(format!("{}{rest}", real.trim_end_matches('/')))
    }
    fn station_test(&self, app: &str) -> Result<()> {
        let (api, _) = self.station_tasks()?;
        let info = &self.station_apis()?[&api];
        ensure!(
            whole(&info["minVersion"]) <= 2 && whole(&info["maxVersion"]) >= 2,
            "Download Station API version not supported, should be at least 2. It supports from {} to {}",
            whole(&info["minVersion"]),
            whole(&info["maxVersion"])
        );
        for (own, group) in [("radarr", "movie"), ("sonarr", "tv")] {
            if !app.is_empty() && app != own {
                continue;
            }
            let folder = self.station_folder(group)?;
            ensure!(!folder.is_empty(), "No default destination. Set one in Download Station for the user {}.", self.login.user);
            let info = self.station_info(&format!("/{folder}"))?;
            let share = folder.split('/').next().unwrap_or_default();
            ensure!(!info["additional"].is_null(), "Shared folder does not exist. The Diskstation does not have a shared folder with the name '{share}'.");
            ensure!(info["isdir"] == true, "Folder does not exist. The folder '{folder}' must be created manually inside the shared folder '{share}'.");
        }
        self.station_list().map(drop)
    }
    fn station_add(&self, order: &Order) -> Result<String> {
        let (api, newer) = self.station_tasks()?;
        let mut folder = self.station_folder(order.group)?;
        const PLACE: &str = "SYNO.DownloadStation2.Settings.Location";
        if folder.is_empty() && newer && order.group == "movie" && self.station_apis()?[PLACE].is_object() {
            // The newer interface wants a destination, which only Radarr looks up here.
            let v = self.station(PLACE, "get", 1, &[], None)?;
            folder = v["default_destination"].as_str().unwrap_or_default().to_owned();
        }
        let before: Vec<Value> = self.station_list()?.iter().map(|t| t["id"].clone()).collect();
        let (mut uris, quoted) = (vec![], format!("\"{folder}\""));
        match order.payload {
            torrent::Payload::Magnet(link) => {
                let mut pairs = if newer { vec![("type", "url"), ("url", link.as_str()), ("create_list", "false")] } else { vec![("uri", link.as_str())] };
                if !folder.is_empty() {
                    pairs.push(("destination", &folder));
                }
                self.station(&api, "create", if newer { 2 } else { 3 }, &pairs, None)?;
                uris.push(link.clone());
            }
            torrent::Payload::File(data) | torrent::Payload::Nzb(data) => {
                let name = format!("{}.{}", order.name, if self.kind == "dst" { "torrent" } else { "nzb" });
                let mut pairs = if newer { vec![("type", "\"file\""), ("file", "[\"fileData\"]"), ("create_list", "false")] } else { vec![] };
                if !folder.is_empty() {
                    pairs.push(("destination", if newer { &quoted } else { &folder }));
                }
                self.station(&api, "create", 2, &pairs, Some((if newer { "fileData" } else { "file" }, &name, data)))?;
                uris.extend([name, order.name.to_owned()]);
            }
        }
        let all = self.station_list()?;
        let fresh: Vec<&Value> = all.iter().filter(|t| !before.contains(&t["id"])).collect();
        let named = fresh.iter().copied().chain(&all).find(|t| t["additional"]["detail"]["uri"].as_str().is_some_and(|u| uris.iter().any(|n| n == u)));
        let found = named.or(fresh.first().copied().filter(|_| fresh.len() == 1));
        Ok(found.and_then(|t| t["id"].as_str()).context("Failed to find the new task in Download Station")?.to_owned())
    }
    fn station_items(&self, ids: &[String]) -> Result<Found> {
        // The newer interface numbers what the older one names.
        const STATES: [&str; 12] =
            ["unknown", "waiting", "downloading", "paused", "finishing", "finished", "hash_checking", "seeding", "filehosting_waiting", "extracting", "error", "captcha_needed"];
        let mut out = Found::new();
        for t in self.station_list()? {
            let id = t["id"].as_str().unwrap_or_default().to_owned();
            let state = match &t["status"] {
                Value::String(s) => STATES.iter().find(|n| n.eq_ignore_ascii_case(s)).copied().unwrap_or("unknown").to_owned(),
                // Upstream takes a number it doesn't know for a download that is still going on.
                n => STATES.get(n.as_u64().unwrap_or(u64::MAX) as usize).copied().unwrap_or("other").to_owned(),
            };
            let transfer = &t["additional"]["transfer"];
            let (total, rate) = (whole(&t["size"]), whole(&transfer["speed_download"]));
            let left = total - whole(&transfer["size_downloaded"]).max(0);
            let mut item = Item::new(match state.as_str() {
                "unknown" | "waiting" | "filehosting_waiting" if total == 0 || left > 0 => State::Queued,
                "unknown" | "waiting" | "filehosting_waiting" | "finished" | "seeding" => State::Completed,
                "paused" => State::Paused,
                "error" => State::Failed,
                _ => State::Downloading,
            });
            progress(&mut item, total, left);
            item.eta = (rate > 0 && item.state == State::Downloading).then(|| left / rate);
            item.message = match state.as_str() {
                "extracting" => format!("Extracting: {}%", whole(&t["status_extra"]["unzip_progress"])),
                "error" => t["status_extra"]["error_detail"].as_str().unwrap_or_default().into(),
                _ => String::new(),
            };
            item.removable = self.kind == "dsn" || state == "finished";
            if matches!(item.state, State::Completed | State::Failed) && ids.contains(&id) {
                let folder = t["additional"]["detail"]["destination"].as_str().unwrap_or_default();
                item.output = join(&self.station_path(folder)?, t["title"].as_str().unwrap_or_default());
            }
            out.insert(id, item);
        }
        Ok(out)
    }

    // Freebox

    fn freebox(&self, ask: Request) -> Result<Value> {
        let session = self.id("freebox");
        // Used for a minute only, because a refused session pauses all requests.
        let token = kept(&session, 60, || {
            let login = self.freebox_reply(Request::get(self.at("/login")))?;
            let challenge = login["challenge"].as_str().context("The Freebox did not send a challenge")?;
            let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, self.login.pass.as_bytes());
            let password: String = ring::hmac::sign(&key, challenge.as_bytes()).as_ref().iter().map(|b| format!("{b:02x}")).collect();
            let body = json!({"app_id":self.login.user,"password":password});
            let v = self.freebox_reply(Request::post(self.at("/login/session")).json(&body))?;
            Ok(v["session_token"].as_str().context("The Freebox did not start a session")?.to_owned())
        })?;
        self.freebox_reply(ask.header("X-Fbx-App-Auth", &token)).inspect_err(|_| forget(&session))
    }
    fn freebox_reply(&self, ask: Request) -> Result<Value> {
        let reply = ask.send()?;
        if reply.status == 404 {
            return Err(outbound::refused("Unable to reach Freebox API. Verify 'API URL' setting for base URL and version."));
        }
        let mut v = reply.json().unwrap_or_default();
        if v["success"] == true {
            return Ok(v["result"].take());
        }
        let why = v["msg"].as_str().or(v["error_code"].as_str()).map(str::to_owned).unwrap_or(format!("HTTP {}", reply.status));
        Err(self.said(&why))
    }
    fn freebox_add(&self, order: &Order) -> Result<String> {
        let mut folder = self.text("directory").trim_end_matches('/').to_owned();
        if folder.is_empty() {
            let config = self.freebox(Request::get(self.at("/downloads/config/")))?;
            folder = unbase64(config["download_dir"].as_str().unwrap_or_default())?.trim_end_matches('/').to_owned();
            let category = self.of(order.group, "category");
            if !category.is_empty() {
                folder = format!("{folder}/{category}");
            }
        }
        let folder = base64(join(&folder, order.name).as_bytes());
        let ask = Request::post(self.at("/downloads/add"));
        let v = self.freebox(match order.payload {
            torrent::Payload::Magnet(link) => ask.form(&[("download_url", link), ("download_dir", &folder)]),
            torrent::Payload::File(data) => {
                ask.field("download_dir", &folder).upload("download_file", &format!("{}.torrent", order.name), "application/x-bittorrent", data.clone())
            }
            torrent::Payload::Nzb(_) => bail!("The Freebox takes torrents only"),
        })?;
        let id = v["id"].as_str().map(str::to_owned).or_else(|| v["id"].as_i64().map(|n| n.to_string())).context("The Freebox did not confirm the download")?;
        // The torrent is accepted at this point. The rest is best effort.
        let mut change = json!({});
        if self.on("paused") {
            change["status"] = json!("stopped");
        }
        if self.first(order) {
            change["queue_pos"] = json!("1");
        }
        if let Some(ratio) = order.ratio {
            change["stop_ratio"] = json!(ratio * 100.);
        }
        if change != json!({}) {
            logs::attempt("Setting the options of a download on the Freebox", self.freebox(Request::new("PUT", self.at(&format!("/downloads/{}", http::segment(&id)))).json(&change)));
        }
        Ok(id)
    }
    fn freebox_items(&self) -> Result<Found> {
        let v = self.freebox(Request::get(self.at("/downloads/")))?;
        // It leaves the list out when there is nothing in it.
        let mut out = Found::new();
        for t in list(&v).filter(|t| t["type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case("bt"))) {
            let state = t["status"].as_str().unwrap_or_default();
            let mut item = Item::new(match state {
                "stopped" | "stopping" => State::Paused,
                "queued" => State::Queued,
                "error" => State::Warning,
                "done" | "seeding" => State::Completed,
                _ => State::Downloading,
            });
            item.message = match state {
                "error" => format!("The Freebox reported the error {}", t["error"].as_str().unwrap_or("unknown")),
                "starting" | "downloading" | "retry" | "checking" => String::new(),
                other if item.state == State::Downloading => format!("Unknown download state: {other}"),
                _ => String::new(),
            };
            progress(&mut item, 10000, 10000 - whole(&t["rx_pct"]));
            item.eta = Some(whole(&t["eta"])).filter(|n| *n > 0 && item.state != State::Completed);
            // Each release was given a folder of its own.
            item.output = unbase64(t["download_dir"].as_str().unwrap_or_default())?;
            item.removable = state == "done";
            let id = t["id"].as_str().map(str::to_owned).unwrap_or_else(|| t["id"].to_string());
            out.insert(id, item);
        }
        Ok(out)
    }

    // NZBVortex

    fn vortex_reply(&self, ask: Request) -> Result<Value> {
        self.good(ask.send()?)?.json()
    }
    fn vortex(&self, path: &str, pairs: &[(&str, &str)], file: Option<(&str, &[u8])>) -> Result<Value> {
        let session = self.id("vortex");
        for _ in 0..2 {
            let id = kept(&session, 600, || {
                let nonce = self.vortex_reply(Request::get(self.at("/auth/nonce")))?;
                let nonce = nonce["authNonce"].as_str().context("NZBVortex did not send a nonce")?;
                let own = format!("slayarr-{}", now());
                let digest = ring::digest::digest(&ring::digest::SHA256, format!("{nonce}:{own}:{}", self.login.key).as_bytes());
                let query = [("nonce", nonce), ("cnonce", own.as_str()), ("hash", &base64(digest.as_ref()))];
                let v = self.vortex_reply(Request::get(http::with_query(&self.at("/auth/login"), &query)))?;
                if v["loginResult"].as_str().is_none_or(|r| r.eq_ignore_ascii_case("failed")) {
                    return Err(outbound::refused("Authentication failed, check your API Key"));
                }
                Ok(v["sessionId"].as_str().or(v["sessionID"].as_str()).context("NZBVortex did not start a session")?.to_owned())
            })?;
            let mut query = pairs.to_vec();
            query.push(("sessionid", &id));
            let url = http::with_query(&self.at(path), &query);
            let v = self.vortex_reply(match file {
                Some((name, data)) => Request::post(url).upload("name", name, "application/x-nzb", data.to_vec()),
                None => Request::get(url),
            })?;
            let result = v["result"].as_str().unwrap_or("ok").replace('_', "").to_lowercase();
            if result == "notloggedin" {
                forget(&session);
                continue;
            }
            if result != "ok" {
                return Err(self.said(&result));
            }
            return Ok(v);
        }
        Err(outbound::refused("Unable to stay signed in to NZBVortex"))
    }
    fn vortex_test(&self, app: &str) -> Result<()> {
        let level = self.vortex_reply(Request::get(self.at("/app/apilevel")))?;
        self.old("2.3", level["apilevel"].as_str().or(level["apiLevel"].as_str()).unwrap_or("0"))?;
        let groups = self.vortex("/group", &[], None)?;
        for wanted in self.wanted(app, "category") {
            ensure!(
                list(&groups["groups"]).any(|g| g["groupName"] == wanted),
                "Group {wanted} doesn't exist in NZBVortex. Create it there first."
            );
        }
        Ok(())
    }
    fn vortex_add(&self, order: &Order) -> Result<String> {
        let torrent::Payload::Nzb(data) = order.payload else { bail!("NZBVortex takes NZB files only") };
        let priority = self.priority(order).to_string();
        let mut query = vec![("priority", priority.as_str())];
        let category = self.of(order.group, "category");
        if !category.is_empty() {
            query.push(("groupname", category));
        }
        let v = self.vortex("/nzb/add", &query, Some((&format!("{}.nzb", order.name), data)))?;
        Ok(v["add_uuid"].as_str().context("NZBVortex did not confirm the download")?.to_owned())
    }
    fn vortex_items(&self) -> Result<Found> {
        // The limit counts for each group. Without one, it is for everything.
        let mut groups = [self.of("movie", "category"), self.of("tv", "category")].to_vec();
        groups.dedup();
        if groups.contains(&"") {
            groups = vec![""];
        }
        let mut all = vec![];
        for group in groups {
            let mut query = vec![("limitDone", "30")];
            if !group.is_empty() {
                query.insert(0, ("groupName", group));
            }
            let mut v = self.vortex("/nzb", &query, None)?;
            all.extend(v["nzbs"].as_array_mut().map(std::mem::take).context("Unexpected queue")?);
        }
        let mut out = Found::new();
        for t in &all {
            let state = whole(&t["state"]);
            let mut item = Item::new(match state {
                _ if t["isPaused"] == true => State::Paused,
                0 => State::Queued,
                20 => State::Completed,
                21 | 22 | 24 => State::Failed,
                _ => State::Downloading,
            });
            let total = whole(&t["totalDownloadSize"]);
            progress(&mut item, total, total - whole(&t["downloadedSize"]));
            item.encrypted = state == 5;
            let id = whole(&t["id"]);
            item.handle = id.to_string();
            let (folder, title) = (t["destinationPath"].as_str().unwrap_or_default(), t["uiTitle"].as_str().unwrap_or_default());
            if last(folder) == title {
                item.output = folder.into();
            } else if state == 20 {
                let files = self.vortex(&format!("/file/{id}"), &[], None)?;
                let names: Vec<_> = list(&files["files"]).filter_map(|f| f["fileName"].as_str()).collect();
                match names.as_slice() {
                    [one] => item.output = join(folder, one),
                    _ => {
                        item.state = State::Warning;
                        item.message = format!("Download contains multiple files and is not in a job folder: {folder}");
                    }
                }
            }
            out.insert(t["addUUID"].as_str().map_or_else(|| id.to_string(), str::to_owned), item);
        }
        Ok(out)
    }

    // rqbit

    fn rqbit_add(&self, order: &Order) -> Result<String> {
        let ask = Request::post(self.at("/torrents?overwrite=true"));
        let ask = match order.payload {
            torrent::Payload::Magnet(link) => ask.text("text/plain", link.as_str()),
            torrent::Payload::File(data) => ask.bytes("application/x-bittorrent", data.clone()),
            torrent::Payload::Nzb(_) => bail!("RQBit takes torrents only"),
        };
        // It answers a magnet link once it has the details of the torrent.
        let v = self.good(ask.seconds(120).send()?)?.json()?;
        Ok(v["details"]["info_hash"].as_str().context("RQBit did not confirm the download")?.to_uppercase())
    }
    fn rqbit_items(&self, goals: &Goals) -> Result<Found> {
        let v = self.good(Request::get(self.at("/torrents?with_stats=true")).send()?)?.json()?;
        let mut out = Found::new();
        for t in v["torrents"].as_array().context("Unexpected torrent list")? {
            let stats = &t["stats"];
            let state = stats["state"].as_str().unwrap_or_default();
            let mut item = Item::new(match state {
                _ if stats["finished"] == true => State::Completed,
                "live" | "initializing" => State::Downloading,
                _ => State::Paused,
            });
            item.message = stats["error"].as_str().unwrap_or_default().into();
            let (total, done) = (whole(&stats["total_bytes"]), whole(&stats["progress_bytes"]));
            progress(&mut item, total, total - done);
            let rate = (stats["live"]["download_speed"]["mbps"].as_f64().unwrap_or(0.) * 1048576.) as i64;
            item.eta = (rate > 0 && item.state != State::Completed).then(|| (total - done) / rate);
            let (folder, name) = (t["output_folder"].as_str().unwrap_or_default(), t["name"].as_str().unwrap_or_default());
            item.output = if last(folder) == name { folder.to_owned() } else { join(folder, name) };
            let hash = t["info_hash"].as_str().unwrap_or_default().to_uppercase();
            // It does not say when a download finished, so only a ratio can be met.
            let ratio = if done > 0 { whole(&stats["uploaded_bytes"]) as f64 / done as f64 } else { 0. };
            item.removable = item.state == State::Completed && met(goals.get(&hash), ratio, None);
            out.insert(hash, item);
        }
        Ok(out)
    }

    // Tribler

    fn tribler(&self, ask: Request) -> Result<Value> {
        self.good(ask.header("X-Api-Key", &self.login.key).send()?)?.json()
    }
    fn tribler_add(&self, order: &Order) -> Result<String> {
        let torrent::Payload::Magnet(link) = order.payload else {
            return Err(outbound::refused("Tribler does not support torrent files, only magnet links"));
        };
        let mut body = json!({"uri":link,"safe_seeding":self.on("safe"),"anon_hops":self.number("hops")});
        let (directory, category) = (self.of(order.group, "directory"), self.of(order.group, "category"));
        if !directory.is_empty() {
            body["destination"] = json!(directory);
        } else if !category.is_empty() {
            let config = self.tribler(Request::get(self.at("/settings")))?;
            body["destination"] = json!(join(config["settings"]["libtorrent"]["download_defaults"]["saveas"].as_str().unwrap_or_default(), category));
        }
        let v = self.tribler(Request::new("PUT", self.at("/downloads")).json(&body))?;
        Ok(v["infohash"].as_str().unwrap_or(order.hash).to_uppercase())
    }
    fn tribler_items(&self, ids: &[String]) -> Result<Found> {
        let config = self.tribler(Request::get(self.at("/settings")))?;
        let limits = &config["settings"]["libtorrent"]["download_defaults"];
        let v = self.tribler(Request::get(self.at("/downloads")))?;
        let mut out = Found::new();
        for t in v["downloads"].as_array().context("Unexpected download list")? {
            let hash = t["infohash"].as_str().unwrap_or_default().to_uppercase();
            let (state, total) = (t["status"].as_str().unwrap_or_default(), whole(&t["size"]));
            let done = t["progress"].as_f64().unwrap_or(0.);
            let error = t["error"].as_str().unwrap_or_default();
            let mut item = Item::new(match state {
                _ if !error.is_empty() => State::Warning,
                // Its details are still on their way.
                _ if total == 0 => State::Queued,
                "METADATA" | "ALLOCATING_DISKSPACE" => State::Queued,
                "STOPPED" if done < 1. => State::Paused,
                "SEEDING" | "STOPPED" => State::Completed,
                "STOPPED_ON_ERROR" => State::Failed,
                _ => State::Downloading,
            });
            item.message = error.into();
            progress(&mut item, 1000, 1000 - (done * 1000.) as i64);
            item.eta = Some(whole(&t["eta"])).filter(|n| (1..365 * 24 * 3600).contains(n) && item.state != State::Completed);
            item.removable = state == "STOPPED"
                && match limits["seeding_mode"].as_str() {
                    Some("ratio") => t["all_time_ratio"].as_f64().is_some_and(|r| r >= limits["seeding_ratio"].as_f64().unwrap_or(f64::MAX)),
                    Some("time") => t["time_added"].as_f64().is_some_and(|since| since + limits["seeding_time"].as_f64().unwrap_or(0.) < now() as f64),
                    Some("never") => true,
                    _ => false,
                };
            if item.state == State::Completed && ids.contains(&hash) {
                let files = self.tribler(Request::get(self.at(&format!("/downloads/{}/files", http::segment(&hash.to_lowercase())))))?;
                let names: Vec<_> = list(&files["files"]).filter_map(|f| f["name"].as_str()).collect();
                let name = if let [one] = names.as_slice() { one } else { t["name"].as_str().unwrap_or_default() };
                item.output = join(t["destination"].as_str().unwrap_or_default(), name);
            }
            out.insert(hash, item);
        }
        Ok(out)
    }

    // Folders that another program watches

    fn hole_test(&self) -> Result<()> {
        for name in ["drop", "watch"] {
            let folder = files::located(self.text(name))?;
            ensure!(folder.is_dir(), "The folder {} does not exist", folder.display());
            let probe = folder.join(format!(".slayarr-{}.tmp", now()));
            std::fs::write(&probe, "").and_then(|()| std::fs::remove_file(&probe)).with_context(|| format!("Can't write to the folder {}", folder.display()))?;
        }
        Ok(())
    }
    fn hole_add(&self, order: &Order) -> Result<String> {
        let folder = files::located(self.text("drop"))?;
        let (ending, data, inner) = match order.payload {
            torrent::Payload::Magnet(link) => {
                if !self.on("magnets") {
                    return Err(outbound::refused("Blackhole does not support magnet links."));
                }
                (self.text("magnet_ending").trim_matches('.'), link.as_bytes(), String::new())
            }
            torrent::Payload::File(data) => ("torrent", data.as_slice(), torrent::title(data).unwrap_or_default()),
            torrent::Payload::Nzb(data) => ("nzb", data.as_slice(), String::new()),
        };
        if self.kind == "pneu" && order.group == "tv" && episode::read(order.name).is_some_and(|i| i.full) {
            return Err(outbound::refused("Full season releases are not supported with Pneumatic."));
        }
        ensure!(!order.name.is_empty(), "The release has no title");
        write_whole(&folder, &format!("{}.{ending}", order.name), data)?;
        if self.kind == "pneu" {
            // Kodi plays this link, and its add-on then downloads what the NZB file names.
            let nzb = std::env::current_dir()?.join(&folder).join(format!("{}.{ending}", order.name));
            let link = format!("plugin://plugin.program.pneumatic/?mode=strm&type=add_file&nzb={}&nzbname={}", nzb.display(), order.name);
            write_whole(&files::located(self.text("watch"))?, &format!("{}.strm", order.name), link.as_bytes())?;
        }
        // The release is found again by these names.
        Ok(format!("{}|{}", order.name, client::file_name(&inner)))
    }
    fn hole_items(&self, ids: &[String]) -> Result<Found> {
        static SEEN: LazyLock<Mutex<HashMap<String, (Instant, Vec<(String, u64)>)>>> = LazyLock::new(Default::default);
        let watch = files::located(self.text("watch"))?;
        if self.kind == "pneu" {
            let mut out = Found::new();
            for id in ids {
                let link = watch.join(format!("{}.strm", id.split('|').next().unwrap_or_default()));
                if link.is_file() {
                    let mut item = Item::new(State::Completed);
                    item.output = std::env::current_dir()?.join(link).to_string_lossy().into_owned();
                    // Upstream can't remove these either.
                    item.removable = false;
                    out.insert(id.clone(), item);
                }
            }
            return Ok(out);
        }
        let mut here = vec![];
        for entry in std::fs::read_dir(&watch).with_context(|| format!("The folder {} can't be read", watch.display()))? {
            let entry = entry?;
            let (path, kind) = (entry.path(), entry.file_type()?);
            let name = if kind.is_dir() { path.file_name() } else if kind.is_file() && files::video(&path) { path.file_stem() } else { None };
            if let Some(name) = name.and_then(|n| n.to_str()) {
                here.push((client::file_name(name).to_lowercase(), path));
            }
        }
        let mut seen = SEEN.lock().map_err(|_| anyhow::anyhow!("Watch folder unavailable"))?;
        let mut out = Found::new();
        for id in ids {
            let names: Vec<_> = id.split('|').map(str::to_lowercase).filter(|n| !n.is_empty()).collect();
            // The name inside a torrent can end like the file it holds.
            let same = |own: &str| names.iter().any(|n| n == own || Path::new(n).file_stem().and_then(|s| s.to_str()) == Some(own) && files::video(Path::new(n)));
            let Some((_, path)) = here.iter().find(|(own, _)| same(own)) else {
                let mut item = Item::new(State::Queued);
                item.message = "Waiting for the download to appear in the watch folder".into();
                item.handle = "waiting".into();
                out.insert(id.clone(), item);
                continue;
            };
            // It is finished once nothing in it has changed for half a minute.
            let mut found = vec![];
            contents(path, &mut found)?;
            found.sort();
            let key = path.to_string_lossy().into_owned();
            let entry = seen.entry(key).or_insert_with(|| (Instant::now(), vec![]));
            if entry.1 != found {
                *entry = (Instant::now(), found);
            }
            let left = Duration::from_secs(30).saturating_sub(entry.0.elapsed()).as_secs() as i64;
            let mut item = Item::new(if left > 0 { State::Downloading } else { State::Completed });
            item.eta = (left > 0).then_some(left);
            item.output = std::env::current_dir()?.join(path).to_string_lossy().into_owned();
            out.insert(id.clone(), item);
        }
        seen.retain(|path, _| here.iter().any(|(_, p)| p.to_string_lossy() == path.as_str()) || !path.starts_with(&*watch.to_string_lossy()));
        Ok(out)
    }
}
/// Write a file that another program watches for. It must never see half of it.
fn write_whole(folder: &Path, name: &str, data: &[u8]) -> Result<()> {
    files::component(name)?;
    let (to, part) = (folder.join(name), folder.join(format!("{name}.part")));
    for path in [&to, &part] {
        ensure!(!path.is_symlink(), "Links are excluded");
    }
    if let Err(e) = std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, &to)) {
        let _ = std::fs::remove_file(&part);
        bail!("Could not write {}: {e}", to.display());
    }
    Ok(())
}
fn contents(path: &Path, out: &mut Vec<(String, u64)>) -> Result<()> {
    let meta = path.symlink_metadata()?;
    if meta.is_dir() {
        for entry in std::fs::read_dir(path)? {
            contents(&entry?.path(), out)?;
        }
    } else {
        let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        out.push((format!("{} {changed}", path.display()), meta.len()));
    }
    Ok(())
}
/// Whether a finished torrent seeded enough. Without a goal it never did.
fn met(goal: Option<&(Option<f64>, Option<i64>)>, ratio: f64, finished: Option<i64>) -> bool {
    let Some((want, minutes)) = goal else { return false };
    want.is_some_and(|want| ratio >= want) || minutes.zip(finished).is_some_and(|(minutes, since)| now() - since >= minutes * 60)
}
enum Arg<'a> {
    Text(&'a str),
    Data(&'a [u8]),
}
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
/// The text of an XML-RPC value, with or without its type.
fn content(value: roxmltree::Node) -> String {
    let inner = value.children().find(|n| n.is_element()).unwrap_or(value);
    inner.text().unwrap_or_default().to_owned()
}
fn scalar(reply: &str) -> Result<String> {
    let xml = roxmltree::Document::parse(reply)?;
    Ok(xml.descendants().find(|n| n.has_tag_name("value")).map(content).unwrap_or_default())
}
/// A list of rows, each a list of values.
fn table(reply: &str) -> Result<Vec<Vec<String>>> {
    let xml = roxmltree::Document::parse(reply)?;
    let outer = xml.descendants().find(|n| n.has_tag_name("data"));
    let rows = outer.into_iter().flat_map(|d| d.children()).filter(|n| n.has_tag_name("value"));
    Ok(rows
        .filter_map(|row| row.descendants().find(|n| n.has_tag_name("data")))
        .map(|data| data.children().filter(|n| n.has_tag_name("value")).map(content).collect())
        .collect())
}
fn unbase64(text: &str) -> Result<String> {
    let (mut out, mut held, mut bits) = (vec![], 0u32, 0);
    for b in text.bytes().filter(|b| !matches!(b, b'=' | b'\r' | b'\n')) {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => bail!("Unexpected folder name"),
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Ok(String::from_utf8(out)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answers_are_read() {
        for text in ["", "a", "ab", "/Disque dur/Téléchargements"] {
            assert_eq!(unbase64(&base64(text.as_bytes())).unwrap(), text);
        }
        assert!(unbase64("a*").is_err());
        assert!(version("4.0.5 (a6fe2a64aa)") >= version("4") && version("3.00 (bb6b5a062e)") < version("4"));
        assert!(version("0.9.8") >= version("0.9.0") && version("0.10.1") >= version("0.9.0"));
        let reply = "<methodResponse><params><param><value><array><data><value><array><data><value><string>AB</string></value><value><i8>7</i8></value><value/></data></array></value></data></array></value></param></params></methodResponse>";
        assert_eq!(table(reply).unwrap(), [["AB", "7", ""]]);
        assert_eq!(scalar("<methodResponse><params><param><value><i4>0</i4></value></param></params></methodResponse>").unwrap(), "0");
        assert!(met(Some(&(Some(1.), None)), 1.5, None) && !met(None, 9., Some(1)) && met(Some(&(None, Some(1))), 0., Some(1)));
        assert_eq!(words("a, b,,a"), ["a", "b"]);
    }
}
