//! Download client settings, and the choice of client for each release.
//! The first client of each type is stored under its short name ("qb"). Further ones add their ID ("qb-5").
use super::*;
use catalog::option;
use rusqlite::OptionalExtension;

pub struct Kind {
    pub key: &'static str,
    /// What the APIs call the type.
    pub name: &'static str,
    title: &'static str,
    contract: &'static str,
    pub protocol: &'static str,
    movies: &'static str,
    series: &'static str,
    /// Where it is normally reached.
    host: &'static str,
    port: u16,
    base: &'static str,
    /// What the requests add to the address that a person enters.
    route: &'static str,
}
const fn kind_of(key: &'static str, name: &'static str, title: &'static str, contract: &'static str, protocol: &'static str, categories: [&'static str; 2], address: (&'static str, u16, &'static str, &'static str)) -> Kind {
    Kind { key, name, title, contract, protocol, movies: categories[0], series: categories[1], host: address.0, port: address.1, base: address.2, route: address.3 }
}
const TORRENT: &str = "torrent";
const USENET: &str = "usenet";
const HERE: &str = "localhost";
/// The first four can each have a client under their short name, which is as old as Slayarr. The rest are always extra ones.
pub const KINDS: [Kind; 20] = [
    kind_of("sab", "Sabnzbd", "SABnzbd", "SabnzbdSettings", USENET, ["movies", "tv"], (HERE, 8080, "", "/api")),
    kind_of("aria", "Aria2", "Aria2", "Aria2Settings", TORRENT, ["", ""], (HERE, 6800, "/rpc", "")),
    kind_of("qb", "QBittorrent", "qBittorrent", "QBittorrentSettings", TORRENT, ["radarr", "tv-sonarr"], (HERE, 8080, "", "")),
    kind_of("nzb", "Nzbget", "NZBGet", "NzbgetSettings", USENET, ["Movies", "tv"], (HERE, 6789, "", "/jsonrpc")),
    kind_of("trans", "Transmission", "Transmission", "TransmissionSettings", TORRENT, ["radarr", "tv-sonarr"], (HERE, 9091, "/transmission/", "/rpc")),
    kind_of("vuze", "Vuze", "Vuze", "TransmissionSettings", TORRENT, ["radarr", "tv-sonarr"], (HERE, 9091, "/transmission/", "/rpc")),
    kind_of("deluge", "Deluge", "Deluge", "DelugeSettings", TORRENT, ["radarr", "tv-sonarr"], (HERE, 8112, "", "/json")),
    kind_of("rtor", "RTorrent", "rTorrent", "RTorrentSettings", TORRENT, ["radarr", "tv-sonarr"], (HERE, 8080, "RPC2", "")),
    kind_of("utor", "UTorrent", "uTorrent", "UTorrentSettings", TORRENT, ["radarr", "tv-sonarr"], (HERE, 8080, "", "/gui")),
    kind_of("flood", "Flood", "Flood", "FloodSettings", TORRENT, ["radarr", "sonarr"], (HERE, 3000, "", "/api")),
    kind_of("hadouken", "Hadouken", "Hadouken", "HadoukenSettings", TORRENT, ["radarr", "sonarr-tv"], (HERE, 7070, "", "/api")),
    kind_of("dst", "TorrentDownloadStation", "Download Station", "DownloadStationSettings", TORRENT, ["", ""], ("127.0.0.1", 5000, "", "/webapi")),
    kind_of("dsn", "UsenetDownloadStation", "Download Station", "DownloadStationSettings", USENET, ["", ""], ("127.0.0.1", 5000, "", "/webapi")),
    kind_of("freebox", "TorrentFreeboxDownload", "Freebox Download", "FreeboxDownloadSettings", TORRENT, ["", ""], ("mafreebox.freebox.fr", 443, "/api/v1/", "")),
    kind_of("vortex", "NzbVortex", "NZBVortex", "NzbVortexSettings", USENET, ["Movies", "TV Shows"], (HERE, 4321, "", "/api")),
    kind_of("rqbit", "RQBit", "RQBit", "RQbitSettings", TORRENT, ["", ""], (HERE, 3030, "/", "")),
    kind_of("tribler", "TriblerDownloadClient", "Tribler", "TriblerDownloadSettings", TORRENT, ["", ""], (HERE, 20100, "", "/api")),
    kind_of("hole", "TorrentBlackhole", "Torrent Blackhole", "TorrentBlackholeSettings", TORRENT, ["", ""], (HERE, 0, "", "")),
    kind_of("pneu", "Pneumatic", "Pneumatic", "PneumaticSettings", USENET, ["", ""], (HERE, 0, "", "")),
    kind_of("nzbhole", "UsenetBlackhole", "Usenet Blackhole", "UsenetBlackholeSettings", USENET, ["", ""], (HERE, 0, "", "")),
];
const SLOTS: usize = 4;
/// The password that Deluge itself starts with.
const DELUGE: &str = "deluge";
/// Clients that only watch folders have no address. This stands for the one they don't have.
const FOLDERS: &str = "http://localhost/";
/// Chosen when the release is sent, instead of a client fixed on the indexer.
pub const ANY: &str = "*";

enum Input {
    Text,
    Path,
    Number,
    /// Words separated by commas.
    List,
    Flag,
    /// Any number of the choices, stored with commas in between.
    Many(&'static [(i64, &'static str)]),
    Choice(&'static [(i64, &'static str)]),
}
struct Setting {
    api: &'static str,
    option: &'static str,
    /// "radarr" or "sonarr" when only that application has the setting.
    app: &'static str,
    label: &'static str,
    kinds: &'static [&'static str],
    input: Input,
    /// What applies until something is saved.
    initial: &'static str,
}
const SAB: &[(i64, &str)] = &[(-100, "Default"), (-2, "Paused"), (-1, "Low"), (0, "Normal"), (1, "High"), (2, "Force")];
const NZB: &[(i64, &str)] = &[(-100, "Very low"), (-50, "Low"), (0, "Normal"), (50, "High"), (100, "Very high"), (900, "Force")];
const QB: &[(i64, &str)] = &[(0, "Last"), (1, "First")];
const fn field(
    api: &'static str,
    option: &'static str,
    app: &'static str,
    label: &'static str,
    kinds: &'static [&'static str],
    input: Input,
) -> Setting {
    Setting { api, option, app, label, kinds, input, initial: "" }
}
const fn start(mut setting: Setting, initial: &'static str) -> Setting {
    setting.initial = initial;
    setting
}
const RTOR: &[(i64, &str)] = &[(0, "Do not download"), (1, "Low"), (2, "Normal"), (3, "High")];
const RTOR_SERIES: &[(i64, &str)] = &[(0, "Very low"), (1, "Low"), (2, "Normal"), (3, "High")];
const VORTEX: &[(i64, &str)] = &[(-1, "Low"), (0, "Normal"), (1, "High")];
const LAST_FIRST: &[&str] = &["qb", "trans", "vuze", "deluge", "utor"];
const FILM_TAGS: &[(i64, &str)] = &[(0, "Collection"), (1, "Quality"), (2, "Languages"), (3, "Release group"), (4, "Year"), (5, "Indexer"), (6, "Studio")];
const SERIES_TAGS: &[(i64, &str)] = &[(0, "Title slug"), (1, "Quality"), (2, "Languages"), (3, "Release group"), (4, "Year"), (5, "Indexer"), (6, "Network")];
const SETTINGS: &[Setting] = &[
    field("movieCategory", "movie_category", "radarr", "Movie category", &["qb", "sab", "nzb", "trans", "vuze", "deluge", "rtor", "utor"], Input::Text),
    field("tvCategory", "tv_category", "sonarr", "Series category", &["qb", "sab", "nzb", "trans", "vuze", "deluge", "rtor", "utor", "tribler"], Input::Text),
    field("movieImportedCategory", "movie_imported", "radarr", "Movie category after import", &["qb", "trans", "vuze", "deluge", "rtor", "utor"], Input::Text),
    field("tvImportedCategory", "tv_imported", "sonarr", "Series category after import", &["qb", "trans", "vuze", "deluge", "rtor", "utor"], Input::Text),
    field("recentMoviePriority", "movie_recent", "radarr", "Recent movie priority", LAST_FIRST, Input::Choice(QB)),
    field("olderMoviePriority", "movie_older", "radarr", "Older movie priority", LAST_FIRST, Input::Choice(QB)),
    field("recentTvPriority", "tv_recent", "sonarr", "Recent episode priority", LAST_FIRST, Input::Choice(QB)),
    field("olderTvPriority", "tv_older", "sonarr", "Older episode priority", LAST_FIRST, Input::Choice(QB)),
    start(field("recentMoviePriority", "movie_recent", "radarr", "Recent movie priority", &["sab"], Input::Choice(SAB)), "-100"),
    start(field("olderMoviePriority", "movie_older", "radarr", "Older movie priority", &["sab"], Input::Choice(SAB)), "-100"),
    start(field("recentTvPriority", "tv_recent", "sonarr", "Recent episode priority", &["sab"], Input::Choice(SAB)), "-100"),
    start(field("olderTvPriority", "tv_older", "sonarr", "Older episode priority", &["sab"], Input::Choice(SAB)), "-100"),
    field("recentMoviePriority", "movie_recent", "radarr", "Recent movie priority", &["nzb"], Input::Choice(NZB)),
    field("olderMoviePriority", "movie_older", "radarr", "Older movie priority", &["nzb"], Input::Choice(NZB)),
    field("recentTvPriority", "tv_recent", "sonarr", "Recent episode priority", &["nzb"], Input::Choice(NZB)),
    field("olderTvPriority", "tv_older", "sonarr", "Older episode priority", &["nzb"], Input::Choice(NZB)),
    field("initialState", "state", "", "Initial state", &["qb"], Input::Choice(&[(0, "Started"), (1, "Force started"), (2, "Stopped")])),
    field("sequentialOrder", "sequential", "", "Sequential order", &["qb"], Input::Flag),
    field("firstAndLast", "ends_first", "", "First and last pieces first", &["qb"], Input::Flag),
    field("contentLayout", "layout", "", "Content layout", &["qb"], Input::Choice(&[(0, "Default"), (1, "Original"), (2, "Subfolder")])),
    field("addPaused", "paused", "", "Add paused", &["nzb"], Input::Flag),
    field("directory", "directory", "", "Directory", &["aria"], Input::Text),
    start(field("recentMoviePriority", "movie_recent", "radarr", "Recent movie priority", &["rtor"], Input::Choice(RTOR)), "2"),
    start(field("olderMoviePriority", "movie_older", "radarr", "Older movie priority", &["rtor"], Input::Choice(RTOR)), "2"),
    field("recentMoviePriority", "movie_recent", "radarr", "Recent movie priority", &["vortex"], Input::Choice(VORTEX)),
    field("olderMoviePriority", "movie_older", "radarr", "Older movie priority", &["vortex"], Input::Choice(VORTEX)),
    field("recentPriority", "movie_recent", "radarr", "Recent movie priority", &["freebox"], Input::Choice(QB)),
    field("olderPriority", "movie_older", "radarr", "Older movie priority", &["freebox"], Input::Choice(QB)),
    field("tvCategory", "movie_category", "radarr", "Movie category", &["dst", "dsn", "vortex"], Input::Text),
    field("category", "movie_category", "radarr", "Movie category", &["hadouken", "freebox"], Input::Text),
    field("tags", "movie_category", "radarr", "Movie tags", &["flood"], Input::List),
    field("postImportTags", "movie_imported", "radarr", "Movie tags after import", &["flood"], Input::List),
    field("additionalTags", "movie_extra", "radarr", "More movie tags", &["flood"], Input::Many(FILM_TAGS)),
    field("movieDirectory", "movie_directory", "radarr", "Movie directory", &["trans", "vuze", "rtor"], Input::Text),
    field("tvDirectory", "movie_directory", "radarr", "Movie directory", &["dst", "dsn"], Input::Text),
    start(field("recentTvPriority", "tv_recent", "sonarr", "Recent episode priority", &["rtor"], Input::Choice(RTOR_SERIES)), "2"),
    start(field("olderTvPriority", "tv_older", "sonarr", "Older episode priority", &["rtor"], Input::Choice(RTOR_SERIES)), "2"),
    field("recentTvPriority", "tv_recent", "sonarr", "Recent episode priority", &["vortex"], Input::Choice(VORTEX)),
    field("olderTvPriority", "tv_older", "sonarr", "Older episode priority", &["vortex"], Input::Choice(VORTEX)),
    field("recentPriority", "tv_recent", "sonarr", "Recent episode priority", &["freebox"], Input::Choice(QB)),
    field("olderPriority", "tv_older", "sonarr", "Older episode priority", &["freebox"], Input::Choice(QB)),
    field("tvCategory", "tv_category", "sonarr", "Series category", &["dst", "dsn", "vortex"], Input::Text),
    field("category", "tv_category", "sonarr", "Series category", &["hadouken", "freebox"], Input::Text),
    field("tags", "tv_category", "sonarr", "Series tags", &["flood"], Input::List),
    field("postImportTags", "tv_imported", "sonarr", "Series tags after import", &["flood"], Input::List),
    field("additionalTags", "tv_extra", "sonarr", "More series tags", &["flood"], Input::Many(SERIES_TAGS)),
    field("tvDirectory", "tv_directory", "sonarr", "Series directory", &["trans", "vuze", "rtor", "tribler"], Input::Text),
    field("tvDirectory", "tv_directory", "sonarr", "Series directory", &["dst", "dsn"], Input::Text),
    field("addPaused", "paused", "", "Add paused", &["trans", "vuze", "deluge", "freebox"], Input::Flag),
    field("addPaused", "paused", "radarr", "Add movies paused", &["flood"], Input::Flag),
    start(field("startOnAdd", "start", "sonarr", "Start series on add", &["flood"], Input::Flag), "1"),
    field("addStopped", "paused", "", "Add stopped", &["rtor"], Input::Flag),
    field("intialState", "state", "", "Initial state", &["utor"], Input::Choice(&[(0, "Start"), (1, "Force start"), (2, "Pause"), (3, "Stop")])),
    field("downloadDirectory", "directory", "", "Download directory", &["deluge"], Input::Text),
    field("completedDirectory", "completed", "", "Move completed directory", &["deluge"], Input::Text),
    field("destination", "directory", "", "Destination", &["flood"], Input::Text),
    field("destinationDirectory", "directory", "", "Destination", &["freebox"], Input::Text),
    start(field("anonymityLevel", "hops", "", "Anonymity level", &["tribler"], Input::Number), "1"),
    start(field("safeSeeding", "safe", "", "Safe seeding", &["tribler"], Input::Flag), "1"),
    field("torrentFolder", "drop", "", "Torrent folder", &["hole"], Input::Path),
    field("nzbFolder", "drop", "", "NZB folder", &["nzbhole", "pneu"], Input::Path),
    field("strmFolder", "watch", "", "Strm folder", &["pneu"], Input::Path),
    field("watchFolder", "watch", "", "Watch folder", &["hole", "nzbhole"], Input::Path),
    field("saveMagnetFiles", "magnets", "", "Save magnet files", &["hole"], Input::Flag),
    start(field("magnetFileExtension", "magnet_ending", "", "Magnet file extension", &["hole"], Input::Text), ".magnet"),
    start(field("readOnly", "read_only", "", "Read only", &["hole"], Input::Flag), "1"),
];
impl Setting {
    /// An application only has its own settings, so some names mean different things in each.
    fn fits(&self, app: &str) -> bool {
        self.app.is_empty() || app.is_empty() || app == self.app
    }
    /// The page shows the settings of both applications, where a name may stand only once.
    fn shown(&self, kind: &Kind, app: &str) -> &'static str {
        let twice = app.is_empty() && SETTINGS.iter().any(|s| s.api == self.api && s.option != self.option && s.kinds.contains(&kind.key));
        if twice { self.option } else { self.api }
    }
    fn find(kind: &Kind, name: &str, app: &str) -> Option<&'static Setting> {
        let own = || SETTINGS.iter().filter(|s| s.kinds.contains(&kind.key));
        own()
            .find(|s| s.shown(kind, app) == name && s.fits(app))
            .or_else(|| own().find(|s| s.api == name))
    }
}

pub fn kind(key: &str) -> Result<&'static Kind> {
    let base = key.split('-').next().unwrap_or_default();
    KINDS.iter().find(|k| k.key == base).context("Unknown client")
}
/// Every client slot, as (ID, key). Slots of the first four may be empty.
fn slots(db: &Connection) -> Result<Vec<(i64, String)>> {
    let mut all: Vec<_> = KINDS[..SLOTS].iter().enumerate().map(|(i, k)| (i as i64 + 1, k.key.to_owned())).collect();
    all.extend(
        db.prepare_cached("SELECT id,kind||'-'||id FROM extra_clients ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    );
    Ok(all)
}
/// Configured clients, as (ID, key).
pub fn configured(db: &Connection) -> Result<Vec<(i64, String)>> {
    let mut all = slots(db)?;
    let mut empty = vec![];
    for (id, key) in &all {
        if option(db, key)?.is_empty() {
            empty.push(*id);
        }
    }
    all.retain(|(id, _)| !empty.contains(id));
    Ok(all)
}
pub fn known(db: &Connection, key: &str) -> Result<bool> {
    Ok(slots(db)?.iter().any(|(_, k)| k == key))
}
pub fn key(db: &Connection, id: i64) -> Result<String> {
    slots(db)?.into_iter().find(|(n, _)| *n == id).map(|(_, k)| k).context("Unknown client")
}
pub fn enabled(db: &Connection, key: &str) -> Result<bool> {
    Ok(option(db, &format!("{key}_disabled"))? != "1")
}
pub fn label(db: &Connection, key: &str) -> Result<String> {
    let name = option(db, &format!("{key}_name"))?;
    Ok(if name.is_empty() { kind(key)?.title.to_owned() } else { name })
}
fn priority(db: &Connection, key: &str) -> Result<i64> {
    Ok(option(db, &format!("{key}_priority"))?.parse().unwrap_or(1))
}
pub fn tags(db: &Connection, key: &str) -> Result<Vec<i64>> {
    Ok(tags::read(&option(db, &format!("{key}_tags"))?))
}
/// IDs of the clients with a tag.
pub fn tagged(db: &Connection, id: i64) -> Result<Vec<i64>> {
    let mut found = vec![];
    for (client, key) in configured(db)? {
        if tags(db, &key)?.contains(&id) {
            found.push(client);
        }
    }
    Ok(found)
}
pub fn text(db: &Connection, key: &str, name: &str) -> Result<String> {
    option(db, &format!("{key}_{name}"))
}
pub fn number(db: &Connection, key: &str, name: &str) -> Result<i64> {
    let base = kind(key)?;
    let setting = SETTINGS.iter().find(|s| s.option == name && s.kinds.contains(&base.key));
    Ok(text(db, key, name)?.parse().unwrap_or(setting.and_then(|s| s.initial.parse().ok()).unwrap_or(0)))
}
fn set(db: &Connection, key: &str, name: &str, value: &str) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", params![format!("{key}_{name}"), value])?;
    Ok(())
}
/// Where a client is reached. It is stored as one address, and shown the way the originals do.
#[derive(Clone, PartialEq)]
struct Address {
    host: String,
    port: u16,
    ssl: bool,
    base: String,
}
impl Kind {
    /// Only watches folders.
    pub fn folders(&self) -> bool {
        matches!(self.key, "hole" | "nzbhole" | "pneu")
    }
    fn address(&self, url: &str) -> Address {
        if url.is_empty() {
            return Address { host: self.host.into(), port: self.port, ssl: matches!(self.key, "freebox" | "vortex"), base: self.base.into() };
        }
        let (scheme, rest) = url.split_once("://").unwrap_or(("http", ""));
        let ssl = scheme == "https";
        let (place, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, port) = match place.rsplit_once(':').filter(|(_, p)| p.bytes().all(|c| c.is_ascii_digit())) {
            Some((host, port)) => (host, port.parse().unwrap_or(0)),
            None if place.is_empty() => (self.host, self.port),
            None => (place, if ssl { 443 } else { 80 }),
        };
        let path = path.trim_end_matches('/');
        let base = if self.key == "aria" {
            // aria2 answers JSON next to the XML address that the originals use.
            path.strip_suffix("/jsonrpc").map_or(path.to_owned(), |p| format!("{p}/rpc"))
        } else {
            path.strip_suffix(self.route).unwrap_or(path).trim_matches('/').to_owned()
        };
        Address { host: host.trim_matches(['[', ']']).into(), port, ssl, base }
    }
    fn url(&self, a: &Address) -> Result<String> {
        ensure!(
            !a.host.is_empty() && a.host.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b':')),
            "Host must be a name or address without http://"
        );
        ensure!(a.port > 0, "Port must be between 1 and 65535");
        ensure!(!a.base.contains(['?', '#', '@', ' ']) && !a.base.contains("://"), "Invalid URL base");
        let host = if a.host.contains(':') { format!("[{}]", a.host) } else { a.host.clone() };
        let base = a.base.trim_matches('/');
        let base = if self.key == "aria" { base.strip_suffix("rpc").filter(|b| b.is_empty() || b.ends_with('/')).map_or(base.to_owned(), |b| format!("{b}jsonrpc")) } else { base.to_owned() };
        let slash = if base.is_empty() { "" } else { "/" };
        Ok(format!("{}://{host}:{}{slash}{base}{}", if a.ssl { "https" } else { "http" }, a.port, self.route))
    }
}
/// How to sign in: with a key, or with a name and password.
#[derive(Clone, Default)]
pub struct Login {
    pub key: String,
    pub user: String,
    pub pass: String,
}
impl Login {
    /// A key is stored as it is, "name:password" for NZBGet, and anything else as JSON.
    pub fn read(stored: &str) -> Self {
        let body = stored.starts_with('{').then(|| serde_json::from_str::<Value>(stored).ok()).flatten();
        match body {
            Some(v) => {
                let part = |name: &str| v[name].as_str().unwrap_or_default().to_owned();
                Self { key: part("key"), user: part("user"), pass: part("pass") }
            }
            None => Self { key: stored.into(), ..Self::default() },
        }
    }
    fn of(kind: &Kind, stored: &str) -> Self {
        match stored.split_once(':').filter(|_| kind.key == "nzb") {
            Some((user, pass)) => Self { key: String::new(), user: user.into(), pass: pass.into() },
            None => Self::read(stored),
        }
    }
    fn store(&self, kind: &Kind) -> Result<String> {
        if kind.key == "nzb" {
            ensure!(!self.user.contains(':'), "The username can't contain a colon");
            return Ok(format!("{}:{}", self.user, self.pass));
        }
        if self.user.is_empty() && self.pass.is_empty() {
            return Ok(self.key.clone());
        }
        ensure!(kind.key != "qb" || self.key.is_empty(), "Username and password must be empty when using API Key.");
        Ok(json!({"key":self.key,"user":self.user,"pass":self.pass}).to_string())
    }
    fn part(&mut self, field: &str) -> Option<&mut String> {
        match field {
            "apiKey" | "secretToken" => Some(&mut self.key),
            "username" | "appId" => Some(&mut self.user),
            "password" | "appToken" => Some(&mut self.pass),
            _ => None,
        }
    }
}
const ADDRESS: [&str; 6] = ["host", "port", "useSsl", "urlBase", "rpcPath", "apiUrl"];
const LOGIN: [&str; 6] = ["apiKey", "username", "password", "secretToken", "appId", "appToken"];
fn connection(kind: &Kind, url: &str, stored: &str) -> Vec<Value> {
    if kind.folders() {
        return vec![];
    }
    let a = kind.address(url);
    let login = Login::of(kind, stored);
    let hide = |s: &str| if s.is_empty() { "" } else { trackers::MASK };
    let host = json!({"name":"host","label":"Host","type":"textbox","value":a.host});
    let port = json!({"name":"port","label":"Port","type":if kind.key == "aria" { "number" } else { "textbox" },"value":a.port});
    let ssl = json!({"name":"useSsl","label":"Use SSL","type":"checkbox","value":a.ssl});
    let user = json!({"name":"username","label":"Username","type":"textbox","privacy":"userName","value":login.user});
    let pass = json!({"name":"password","label":"Password","type":"password","value":hide(&login.pass)});
    if kind.key == "aria" {
        return vec![host, port, json!({"name":"rpcPath","label":"XML RPC Path","type":"textbox","value":a.base}), ssl, json!({"name":"secretToken","label":"Secret Token","type":"password","value":hide(&login.key)})];
    }
    let base = json!({"name":"urlBase","label":"URL Base","type":"textbox","advanced":true,"value":a.base});
    let key = json!({"name":"apiKey","label":"API Key","type":"textbox","privacy":"apiKey","value":hide(&login.key)});
    match kind.key {
        "nzb" | "trans" | "vuze" | "rtor" | "utor" | "flood" | "hadouken" => vec![host, port, ssl, base, user, pass],
        // Nothing is saved yet, so there is nothing to hide.
        "deluge" if url.is_empty() => vec![host, port, ssl, base, json!({"name":"password","label":"Password","type":"password","value":DELUGE})],
        "deluge" => vec![host, port, ssl, base, pass],
        "dst" | "dsn" => vec![host, port, ssl, user, pass],
        "freebox" => vec![
            host,
            port,
            ssl,
            json!({"name":"apiUrl","label":"API URL","type":"textbox","advanced":true,"value":a.base}),
            json!({"name":"appId","label":"App ID","type":"textbox","value":login.user}),
            json!({"name":"appToken","label":"App Token","type":"password","privacy":"password","value":hide(&login.pass)}),
        ],
        "vortex" => vec![host, port, base, key],
        "rqbit" => vec![host, port, ssl, base],
        "tribler" => vec![host, port, ssl, base, key],
        _ => vec![host, port, ssl, base, key, user, pass],
    }
}
/// Save the address and the sign-in, given in the way of the originals or as one address and secret.
fn connect(db: &Connection, kind: &Kind, key: &str, v: &Value, create: bool) -> Result<()> {
    let old = option(db, key)?;
    let mut url = providers::field(v, "endpoint")?.map(str::to_owned);
    let mut address = kind.address(&old);
    let mut asked = false;
    for item in v["fields"].as_array().into_iter().flatten() {
        let (name, value) = (item["name"].as_str().unwrap_or_default(), &item["value"]);
        if !ADDRESS.contains(&name) {
            continue;
        }
        asked |= name == "host";
        let text = value.as_str().map(str::trim);
        match name {
            "host" => address.host = text.context("Host must not be empty")?.trim_matches(['[', ']']).into(),
            "port" => address.port = value.as_u64().or_else(|| text?.parse().ok()).and_then(|n| n.try_into().ok()).context("Port must be between 1 and 65535")?,
            "useSsl" => address.ssl = value.as_bool().unwrap_or(matches!(text, Some("1" | "true"))),
            _ => address.base = text.unwrap_or_default().into(),
        }
    }
    if url.is_none() && (create && asked || !create && address != kind.address(&old)) {
        url = Some(kind.url(&address)?);
    }
    if create && kind.folders() {
        url = Some(FOLDERS.into());
    }
    ensure!(!create || url.is_some(), "Provide an endpoint");
    let before = Login::of(kind, &text(db, key, "key")?);
    let moved = url.as_ref().is_some_and(|url| *url != old);
    if let Some(url) = &url {
        endpoint(db, key, url)?;
    }
    if let Some(secret) = providers::field(v, "credential")? {
        return set(db, key, "key", secret);
    }
    let mut login = if !moved {
        before
    } else if create {
        // What a new client starts with.
        Login::of(kind, &text(db, key, "key")?)
    } else {
        Login::default()
    };
    let mut given = false;
    for item in v["fields"].as_array().into_iter().flatten() {
        let name = item["name"].as_str().unwrap_or_default();
        let Some(part) = login.part(name) else { continue };
        given = true;
        let value = item["value"].as_str().unwrap_or_default();
        ensure!(!value.chars().any(char::is_control), "Invalid field value");
        if value != trackers::MASK {
            *part = value.to_owned();
        } else {
            ensure!(!part.is_empty(), "Enter the password or key again, because the address changed");
        }
    }
    if given {
        set(db, key, "key", &login.store(kind)?)?;
    }
    Ok(())
}
/// Everything saved about a client, to see whether an edit changed it.
pub fn saved(db: &Connection, key: &str) -> Result<Vec<(String, String)>> {
    Ok(db
        .prepare_cached("SELECT name,value FROM options WHERE name=?1 OR substr(name,1,length(?1)+1)=?1||'_' ORDER BY name")?
        .query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
/// What an edit has to pass before it is kept.
pub fn check(db: &Connection, app: &str, key: &str, before: &[(String, String)], trial: providers::Trial) -> Result<Vec<providers::Check>> {
    if !enabled(db, key)? {
        return Ok(vec![]);
    }
    let category = if app == "sonarr" { "tv_category" } else { "movie_category" };
    ensure!(
        !trial.warn || app.is_empty() || !matches!(kind(key)?.key, "sab" | "nzb" | "rtor" | "vortex") || !text(db, key, category)?.is_empty(),
        "A category is recommended"
    );
    Ok(if trial.ask && saved(db, key)? != before { vec![providers::Check::Client(client::probe(db, key, app)?)] } else { vec![] })
}
fn options(list: &[(i64, &str)]) -> Value {
    list.iter().enumerate().map(|(i, (value, name))| json!({"value":value,"name":name,"order":i})).collect()
}
impl Kind {
    /// What a text field holds in a new client.
    fn first(&self, s: &Setting) -> &'static str {
        match s.option {
            "movie_category" => self.movies,
            "tv_category" => self.series,
            _ => s.initial,
        }
    }
}
/// Settings as the API shows them. An empty `app` lists the settings of both applications.
fn fields(db: &Connection, kind: &Kind, key: Option<&str>, app: &str) -> Result<Vec<Value>> {
    let (url, secret) = match key {
        Some(k) => (option(db, k)?, text(db, k, "key")?),
        None => Default::default(),
    };
    let mut out = connection(kind, &url, &secret);
    for s in SETTINGS {
        if !s.kinds.contains(&kind.key) || !s.fits(app) {
            continue;
        }
        let stored = key.map(|k| text(db, k, s.option)).transpose()?;
        let mut row = json!({"name":s.shown(kind, app),"label":s.label});
        if app.is_empty() {
            row["app"] = json!(s.app);
        }
        match &s.input {
            Input::Text | Input::Path => {
                row["type"] = json!(if matches!(s.input, Input::Path) { "path" } else { "textbox" });
                row["value"] = json!(stored.unwrap_or_else(|| kind.first(s).to_owned()));
            }
            Input::Number => {
                row["type"] = json!("number");
                row["value"] = json!(stored.and_then(|v| v.parse::<i64>().ok()).unwrap_or(s.initial.parse().unwrap_or(0)));
            }
            Input::List => {
                row["type"] = json!("tag");
                let words = stored.unwrap_or_else(|| kind.first(s).to_owned());
                // The page has one text field for them.
                row["value"] = if app.is_empty() { json!(words) } else { json!(adapters::words(&words)) };
            }
            Input::Many(list) => {
                row["type"] = json!("select");
                let chosen = stored.unwrap_or_default();
                row["value"] = json!(adapters::words(&chosen).iter().filter_map(|n| n.parse().ok()).collect::<Vec<i64>>());
                row["selectOptions"] = options(list);
            }
            Input::Flag => {
                row["type"] = json!("checkbox");
                row["value"] = json!(stored.filter(|v| !v.is_empty()).as_deref().unwrap_or(s.initial) == "1");
            }
            Input::Choice(list) => {
                row["type"] = json!("select");
                row["value"] = json!(stored.and_then(|v| v.parse().ok()).unwrap_or(s.initial.parse().unwrap_or(0)));
                row["selectOptions"] = options(list);
            }
        }
        out.push(row);
    }
    Ok(out)
}
pub fn list(db: &Connection, schema: bool, app: &str) -> Result<Value> {
    let base = |kind: &Kind| {
        json!({"implementation":kind.name,"implementationName":kind.title,"configContract":kind.contract,"name":kind.title,"enable":false,"priority":1,"protocol":kind.protocol,"tags":[],"removeCompletedDownloads":true,"removeFailedDownloads":true})
    };
    let mut all = vec![];
    if schema {
        for kind in KINDS.iter().filter(|k| k.key != "tribler" || app != "radarr") {
            let mut row = base(kind);
            row["fields"] = json!(fields(db, kind, None, app)?);
            all.push(row);
        }
        return Ok(providers::shown(Value::Array(all), app, true));
    }
    for (id, key) in configured(db)? {
        let kind = kind(&key)?;
        let mut row = base(kind);
        row["id"] = json!(id);
        row["name"] = json!(label(db, &key)?);
        row["enable"] = json!(enabled(db, &key)?);
        row["priority"] = json!(priority(db, &key)?);
        row["tags"] = json!(tags(db, &key)?);
        row["removeCompletedDownloads"] = json!(number(db, &key, "remove_completed")? == 1);
        row["removeFailedDownloads"] = json!(number(db, &key, "remove_failed")? == 1);
        row["fields"] = json!(fields(db, kind, Some(&key), app)?);
        if app.is_empty() {
            row["key"] = json!(key);
            let names = db.prepare_cached("SELECT coalesce(group_concat(a.label,', '),'') FROM json_each(?) t JOIN api_ids a ON a.id=t.value AND a.domain='tag'")?.query_row([row["tags"].to_string()], |r| r.get::<_, String>(0))?;
            row["tagNames"] = json!(names);
        }
        all.push(row);
    }
    all.sort_by_key(|v| v["priority"].as_i64());
    Ok(providers::shown(Value::Array(all), app, false))
}
/// Fields of a new client for the web page.
pub fn form(db: &Connection, name: &str) -> Result<Value> {
    Ok(json!(fields(db, kind(name)?, None, "")?))
}
/// The slot for a new client: the type's first one, or an extra one when that is taken.
pub fn add(db: &Connection, implementation: &str) -> Result<i64> {
    let at = KINDS
        .iter()
        .position(|k| k.name == implementation)
        .context("Unsupported client")?;
    if at < SLOTS && option(db, KINDS[at].key)?.is_empty() {
        return Ok(at as i64 + 1);
    }
    Ok(db.query_row(
        "INSERT INTO extra_clients(id,kind) SELECT max(4,coalesce((SELECT seq FROM sqlite_sequence WHERE name='extra_clients'),0))+1,? RETURNING id",
        [KINDS[at].key],
        |r| r.get(0),
    )?)
}
pub fn endpoint(db: &Connection, key: &str, url: &str) -> Result<()> {
    ensure!(known(db, key)?, "Unknown client");
    ensure!(
        url.is_empty()
            || valid(url)
                && url.starts_with("http")
                && !url.contains('@')
                && !url.chars().any(char::is_control),
        "Use HTTP(S) and enter credentials separately"
    );
    let old = option(db, key)?;
    if old != url {
        ensure!(!db.prepare_cached("SELECT 1 FROM transfers t JOIN jobs j ON j.id=t.job WHERE t.client=? AND j.state='Queued' AND (t.remote IS NOT NULL OR t.status IN ('Sending','Unconfirmed'))")?.exists([key])?,"Resolve active transfers before changing this endpoint");
        db.execute("DELETE FROM options WHERE name=?", [format!("{key}_key")])?;
        if old.is_empty() {
            let kind = kind(key)?;
            if kind.key == "deluge" {
                set(db, key, "key", &Login { pass: DELUGE.into(), ..Login::default() }.store(kind)?)?;
            }
            // Clients saved before these settings existed keep leaving downloads alone.
            set(db, key, "remove_completed", "1")?;
            set(db, key, "remove_failed", "1")?;
            for s in SETTINGS.iter().filter(|s| s.kinds.contains(&kind.key) && matches!(s.input, Input::Text | Input::List)) {
                if !kind.first(s).is_empty() {
                    set(db, key, s.option, kind.first(s))?;
                }
            }
        }
    }
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", [key, url])?;
    Ok(())
}
/// A category as qBittorrent accepts it: no backslash, no empty part.
fn category(kind: &Kind, value: &str) -> Result<()> {
    ensure!(
        value.is_empty()
            || value.len() <= 200 && !value.chars().any(char::is_control)
                && (kind.key != "qb" || !value.contains('\\') && value.split('/').all(|p| !p.is_empty())),
        "Category can not contain '\\' or '//', or start or end with '/'"
    );
    Ok(())
}
fn store(db: &Connection, app: &str, kind: &Kind, key: &str, v: &Value) -> Result<()> {
    for item in v["fields"].as_array().into_iter().flatten() {
        let name = item["name"].as_str().context("Unsupported provider field")?;
        if matches!(name, "endpoint" | "credential") || ADDRESS.contains(&name) || LOGIN.contains(&name) {
            continue;
        }
        let setting = Setting::find(kind, name, app).context("Unsupported provider field")?;
        let value = &item["value"];
        let value = match &setting.input {
            Input::Text | Input::Path => {
                let value = value.as_str().unwrap_or_default().trim();
                category(kind, value)?;
                value.to_owned()
            }
            Input::Number => {
                let n = value.as_i64().or_else(|| value.as_str()?.trim().parse().ok());
                n.filter(|n| *n >= 0).with_context(|| format!("Enter a whole number for {name}"))?.to_string()
            }
            Input::List => {
                let given = match value.as_array() {
                    Some(all) => all.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
                    None => value.as_str().unwrap_or_default().to_owned(),
                };
                ensure!(given.len() <= 1000 && !given.chars().any(char::is_control), "Invalid {name}");
                adapters::words(&given).join(",")
            }
            Input::Many(list) => {
                let given = match value.as_array() {
                    Some(all) => all.iter().filter_map(|n| n.as_i64().or_else(|| n.as_str()?.parse().ok())).collect::<Vec<_>>(),
                    None => adapters::words(value.as_str().unwrap_or_default()).iter().filter_map(|n| n.parse().ok()).collect(),
                };
                ensure!(given.iter().all(|n| list.iter().any(|c| c.0 == *n)), "Unsupported value for {name}");
                given.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
            }
            Input::Flag => {
                let on = value.as_bool().or(match value.as_str() {
                    Some("1") => Some(true),
                    Some("0") => Some(false),
                    _ => None,
                });
                i64::from(on.context("Expected true or false")?).to_string()
            }
            Input::Choice(list) => value
                .as_i64()
                .or_else(|| value.as_str()?.parse().ok())
                .filter(|n| list.iter().any(|c| c.0 == *n))
                .with_context(|| format!("Unsupported value for {name}"))?
                .to_string(),
        };
        set(db, key, setting.option, &value)?;
    }
    Ok(())
}
/// Settings that upstream refuses, for the applications that the edit is about.
fn rules(db: &Connection, app: &str, kind: &Kind, key: &str) -> Result<()> {
    let get = |name: &str| text(db, key, name);
    for (own, group) in [("radarr", "movie"), ("sonarr", "tv")] {
        if !app.is_empty() && app != own {
            continue;
        }
        let category = get(&format!("{group}_category"))?;
        let directory = get(&if kind.key == "freebox" { "directory".to_owned() } else { format!("{group}_directory") })?;
        match kind.key {
            "trans" | "vuze" | "dst" | "dsn" | "freebox" | "tribler" => ensure!(
                category.strip_prefix('.').unwrap_or(&category).chars().all(|c| c.is_ascii_alphabetic() || c == '-'),
                "Allowed characters a-z and -"
            ),
            "deluge" => {
                let imported = get(&format!("{group}_imported"))?;
                let fine = |s: &str| s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                ensure!(fine(&category) && fine(&imported), "Allowed characters a-z, 0-9 and -");
            }
            "utor" => ensure!(!category.is_empty(), "Category must not be empty"),
            "flood" => {
                let tags = adapters::words(&category);
                ensure!(
                    !adapters::words(&get(&format!("{group}_imported"))?).iter().any(|t| tags.contains(t)),
                    "Post-Import Tags must not include any tags in the Tags list."
                );
            }
            _ => (),
        }
        if matches!(kind.key, "dst" | "dsn" | "freebox" | "tribler") {
            ensure!(category.is_empty() || directory.is_empty(), "Cannot use Category and Directory");
        }
        if matches!(kind.key, "dst" | "dsn") {
            ensure!(!directory.starts_with('/'), "Cannot start with /");
        }
    }
    let login = Login::of(kind, &get("key")?);
    match kind.key {
        "hadouken" => ensure!(!login.user.is_empty() && !login.pass.is_empty(), "Username and password must not be empty."),
        "freebox" => ensure!(!login.user.is_empty() && !login.pass.is_empty(), "App ID and App Token must not be empty."),
        "vortex" | "tribler" => ensure!(!login.key.is_empty(), "API Key is required"),
        "hole" | "nzbhole" | "pneu" => {
            for name in ["drop", "watch"] {
                let folder = files::located(&get(name)?).map_err(|_| anyhow::anyhow!("Choose folders that exist, outside the library"))?;
                ensure!(!roots::Shelves::load(db)?.near(&folder), "{} is a library folder", folder.display());
            }
            let folder = files::located(&get("watch")?)?;
            // The importer deletes finished downloads, and must never be pointed at everything.
            ensure!(folder != files::downloads(), "Choose a watch folder of its own");
            ensure!(kind.key != "hole" || !get("magnet_ending")?.is_empty(), "Magnet file extension must not be empty");
            ensure!(!get("magnet_ending")?.contains(['/', '\\']), "Invalid magnet file extension");
        }
        _ => (),
    }
    Ok(())
}
pub fn edit(db: &Connection, app: &str, id: i64, v: &Value, create: bool, delete: bool) -> Result<()> {
    let key = &key(db, id)?;
    let kind = kind(key)?;
    ensure!(
        option(db, key)?.is_empty() == create,
        "Client already exists or is not configured"
    );
    if delete {
        // An indexer that names this client keeps doing so, and waits until it is changed.
        endpoint(db, key, "")?;
        db.execute("DELETE FROM options WHERE name=?1 OR substr(name,1,length(?1)+1)=?1||'_'", [key])?;
        db.execute("DELETE FROM extra_clients WHERE id=?", [id])?;
        return Ok(());
    }
    ensure!(
        v.get("id").is_none_or(|n| n == id || create && n == 0),
        "Client ID mismatch"
    );
    ensure!(
        v.get("implementation").is_none_or(|n| n == kind.name),
        "Client implementation mismatch"
    );
    ensure!(v.is_object(), "Expected provider configuration");
    connect(db, kind, key, v, create)?;
    store(db, app, kind, key, v)?;
    rules(db, app, kind, key)?;
    if let Some(p) = v.get("priority") {
        let n = p
            .as_i64()
            .filter(|n| (1..=50).contains(n))
            .context("Choose a priority from 1 to 50")?;
        set(db, key, "priority", &n.to_string())?;
    }
    if let Some(list) = v.get("tags") {
        set(db, key, "tags", &tags::chosen(db, list)?)?;
    }
    for (name, stored) in [("removeCompletedDownloads", "remove_completed"), ("removeFailedDownloads", "remove_failed")] {
        if let Some(on) = v.get(name) {
            let on = on.as_bool().context("Expected true or false")?;
            set(db, key, stored, if on { "1" } else { "0" })?;
        }
    }
    providers::save_name(db, key, v)?;
    let name = label(db, key)?;
    for (other, other_key) in configured(db)? {
        ensure!(
            other == id || !label(db, &other_key)?.eq_ignore_ascii_case(&name),
            "Client name should be unique"
        );
    }
    if create || v.get("enable").is_some() {
        let on = v
            .get("enable")
            .map(|n| n.as_bool().context("Enable must be boolean"))
            .transpose()?
            .unwrap_or(false);
        set(db, key, "disabled", if on { "0" } else { "1" })?;
    }
    Ok(())
}
pub fn configure_ui(db: &mut Connection, f: &Fields) -> Result<Value> {
    let name = f.get("kind").context("Missing client")?;
    let add_one = f.get("add").is_some_and(|v| v == "1");
    ensure!(f.get("endpoint").is_none_or(|e| !e.trim().is_empty()), "Enter an endpoint or use Remove");
    let base = kind(name)?;
    let known = ["endpoint", "credential"].into_iter().chain(ADDRESS).chain(LOGIN);
    let settings: Vec<_> = known
        .chain(SETTINGS.iter().filter(|s| s.kinds.contains(&base.key)).map(|s| s.shown(base, "")))
        .filter_map(|api| Some(json!({"name":api,"value":f.get(api)?})))
        .collect();
    let mut body = json!({"name":f.get("label").context("Missing client name")?,"enable":f.get("enable").is_some_and(|v|v=="1"),"priority":f.get("priority").context("Missing priority")?.parse::<i64>()?,"fields":settings});
    for (name, api) in [("remove_completed", "removeCompletedDownloads"), ("remove_failed", "removeFailedDownloads")] {
        if let Some(on) = f.get(name) {
            body[api] = json!(on == "1");
        }
    }
    let edited = |tx: &Connection| {
        let (id, create) = if add_one {
            (add(tx, base.name)?, true)
        } else {
            let slot = slots(tx)?.into_iter().find(|s| &s.1 == name).context("Unknown client")?;
            (slot.0, option(tx, name)?.is_empty())
        };
        let mut body = body.clone();
        if let Some(names) = f.get("tags") {
            body["tags"] = json!(tags::read(&tags::typed(tx, names)?));
        }
        let key = key(tx, id)?;
        let before = saved(tx, &key)?;
        edit(tx, "", id, &body, create, false)?;
        anyhow::Ok((key, before, create))
    };
    if f.get("probe").is_some_and(|v| v == "1") {
        // Only written for as long as it takes to read the settings back.
        let tx = db.transaction()?;
        let probe = client::probe(&tx, &edited(&tx)?.0, "")?;
        tx.rollback()?;
        probe.run()?;
        return Ok(json!({"message":"The client answered"}));
    }
    let url = providers::tried(db, |tx| {
        let (key, before, create) = edited(tx)?;
        Ok((option(tx, &key)?, check(tx, "", &key, &before, providers::Trial::page(f, create))?))
    })?;
    outbound::settings_saved(&url)?;
    Ok(json!({"message":"Client saved"}))
}
/// The client a release goes to. `fixed` is the one its indexer names, if any. An empty protocol
/// means the feed did not say, which only matters when no client is named.
pub fn pick(db: &Connection, protocol: &str, title: &[i64], fixed: Option<&str>) -> Result<String> {
    let mut found = vec![];
    for (id, key) in configured(db)? {
        let same = kind(&key)?.protocol == protocol || protocol.is_empty() && fixed.is_some();
        if same && enabled(db, &key)? {
            found.push((id, tags(db, &key)?, key));
        }
    }
    ensure!(!found.is_empty(), "{protocol} download client isn't configured yet");
    let tagged = found.iter().any(|c| tags::meet(&c.1, title));
    found.retain(|c| if tagged { tags::meet(&c.1, title) } else { c.1.is_empty() });
    ensure!(
        !found.is_empty(),
        "No download client was found without tags or a matching tag"
    );
    if let Some(fixed) = fixed {
        ensure!(
            found.iter().any(|c| c.2 == fixed),
            "The download client chosen for this indexer is not available"
        );
        return Ok(fixed.to_owned());
    }
    let mut ready = vec![];
    for (id, _, key) in &found {
        if outbound::available(&option(db, key)?).is_ok() {
            ready.push((priority(db, key)?, *id, key));
        }
    }
    let first = ready
        .iter()
        .map(|c| c.0)
        .min()
        .context("All download clients are unavailable after recent failures")?;
    ready.retain(|c| c.0 == first);
    // Clients that share a priority take turns.
    let state = format!("last_client:{protocol}");
    let last: i64 = db
        .query_row("SELECT CAST(value AS INTEGER) FROM task_state WHERE name=?", [&state], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    let (_, id, key) = ready.iter().find(|c| c.1 > last).unwrap_or(&ready[0]);
    db.execute("INSERT OR REPLACE INTO task_state VALUES(?,?)", params![state, id.to_string()])?;
    Ok(key.to_string())
}
/// What a queued release tells a client: movie or series, and whether it came out recently.
pub struct Purpose {
    pub group: &'static str,
    pub recent: bool,
}
pub fn purpose(db: &Connection, job: i64) -> Result<Purpose> {
    // For a film each kind of release counts. A pack is recent when any of its episodes is.
    let (title, kind, recent): (String, Option<String>, bool) = db.query_row(
        "SELECT coalesce(j.title,''),m.kind,CASE m.kind WHEN 'movie' THEN EXISTS(SELECT 1 FROM film_release r WHERE r.id=m.id AND (unixepoch(r.physical)>=unixepoch('now','-21 days') OR unixepoch(r.digital)>=unixepoch('now','-21 days') OR unixepoch(r.cinema)>=unixepoch('now','-120 days'))) ELSE EXISTS(SELECT 1 FROM job_media g JOIN media e ON e.id=g.media_id WHERE g.job=j.id AND e.air<>'' AND date(e.air)>=date('now','-14 days')) END FROM jobs j LEFT JOIN media m ON m.id=j.media_id WHERE j.id=?",
        [job],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let kind = kind.unwrap_or_else(|| library::parse(&title).0);
    Ok(Purpose { group: if kind == "episode" { "tv" } else { "movie" }, recent })
}
impl Purpose {
    pub fn category(&self, db: &Connection, key: &str) -> Result<String> {
        text(db, key, &format!("{}_category", self.group))
    }
    pub fn priority(&self, db: &Connection, key: &str) -> Result<i64> {
        number(db, key, &format!("{}_{}", self.group, if self.recent { "recent" } else { "older" }))
    }
}
/// A client with everything its requests need, so that nothing is locked while they run.
pub fn open(db: &Connection, key: &str) -> Result<adapters::Client> {
    let kind = kind(key)?;
    let mut settings = HashMap::new();
    for s in SETTINGS.iter().filter(|s| s.kinds.contains(&kind.key)) {
        let stored = text(db, key, s.option)?;
        let unset = stored.is_empty() && !matches!(s.input, Input::Text | Input::Path | Input::List);
        settings.insert(s.option, if unset { s.initial.to_owned() } else { stored });
    }
    Ok(adapters::Client { kind: kind.key, name: kind.title, url: option(db, key)?, login: Login::of(kind, &text(db, key, "key")?), settings })
}
