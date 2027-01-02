//! Indexer types with settings of their own, as Radarr and Sonarr offer them. Newznab and Torznab
//! share the requests in `indexer.rs`. Every other type builds its requests and reads its answers here.
use super::*;
use indexer::{Ask, Source};
use regex::Regex;
use rusqlite::OptionalExtension;
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

pub const MASK: &str = "********";
/// Shown when a test finds nothing, so that a wrong category or filter is noticed.
const EMPTY: &str = "Query successful, but no results in the configured categories were returned from your indexer. This may be an issue with the indexer or your indexer category settings.";

pub struct Kind {
    pub id: &'static str,
    pub name: &'static str,
    /// Offered for series, for films or for both.
    series: bool,
    films: bool,
    pub usenet: bool,
    pub search: bool,
    /// Sonarr treats dangerous files from these as failed downloads unless told otherwise.
    open: bool,
}
const fn kind_of(id: &'static str, name: &'static str) -> Kind {
    Kind { id, name, series: true, films: true, usenet: false, search: true, open: false }
}
pub const KINDS: &[Kind] = &[
    Kind { usenet: true, ..kind_of("Newznab", "Newznab") },
    kind_of("Torznab", "Torznab"),
    Kind { open: true, ..kind_of("Nyaa", "Nyaa") },
    Kind { open: true, search: false, ..kind_of("TorrentRssIndexer", "Torrent RSS Feed") },
    Kind { search: false, ..kind_of("IPTorrents", "IP Torrents") },
    Kind { films: false, search: false, ..kind_of("Torrentleech", "TorrentLeech") },
    Kind { films: false, usenet: true, open: true, ..kind_of("Fanzub", "Fanzub") },
    kind_of("FileList", "FileList"),
    kind_of("HDBits", "HDBits"),
    Kind { series: false, ..kind_of("TorrentPotato", "TorrentPotato") },
    Kind { series: false, ..kind_of("PassThePopcorn", "PassThePopcorn") },
    Kind { films: false, ..kind_of("BroadcastheNet", "BroadcasTheNet") },
];
pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}
impl Kind {
    pub fn newznab(&self) -> bool {
        matches!(self.id, "Newznab" | "Torznab")
    }
    /// The two apps don't agree on every name.
    fn title(&self, tv: bool) -> &'static str {
        if self.id == "FileList" && !tv { "FileList.io" } else { self.name }
    }
    /// Seconds between two requests.
    fn gap(&self) -> u64 {
        match self.id {
            "PassThePopcorn" => 4,
            "BroadcastheNet" => 5,
            _ => 2,
        }
    }
    pub fn offered(&self, tv: bool) -> bool {
        if tv { self.series } else { self.films }
    }
}

enum Input {
    Text,
    /// Never shown again once saved.
    Secret,
    Password,
    User,
    Check,
    Whole,
    Ratio,
    Pick(Vec<(i64, String)>),
    Many(Vec<(i64, String)>),
    /// Category numbers the indexer lists itself.
    Categories,
}
struct Field {
    name: &'static str,
    label: &'static str,
    input: Input,
    value: Value,
    advanced: bool,
}
fn field(name: &'static str, label: &'static str, input: Input, value: Value) -> Field {
    Field { name, label, input, value, advanced: false }
}
impl Input {
    fn hidden(&self) -> bool {
        matches!(self, Input::Secret | Input::Password)
    }
}
impl Field {
    fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }
    fn show(&self, order: usize, value: &Value) -> Value {
        let hidden = self.input.hidden() && value.as_str().is_some_and(|s| !s.is_empty());
        let mut row = json!({"order":order,"name":self.name,"label":self.label,"advanced":self.advanced,"isFloat":matches!(self.input, Input::Ratio),"privacy":"normal","value":if hidden { json!(MASK) } else { value.clone() }});
        row["type"] = json!(match &self.input {
            Input::Text => "textbox",
            Input::Secret => {
                row["privacy"] = json!("apiKey");
                "textbox"
            }
            Input::Password => {
                row["privacy"] = json!("password");
                "password"
            }
            Input::User => {
                row["privacy"] = json!("userName");
                "textbox"
            }
            Input::Check => "checkbox",
            Input::Whole | Input::Ratio => "number",
            Input::Pick(list) | Input::Many(list) => {
                row["selectOptions"] = list.iter().enumerate().map(|(n, (value, name))| json!({"value":value,"name":name,"order":n})).collect();
                "select"
            }
            Input::Categories => {
                row["selectOptionsProviderAction"] = json!("newznabCategories");
                "select"
            }
        });
        row
    }
    /// A value from the API, or from a form on the web page, which only sends text.
    fn read(&self, v: &Value) -> Result<Value> {
        let text = v.as_str().map(str::trim);
        let bad = || format!("Invalid value for {}", self.label);
        Ok(match &self.input {
            _ if v.is_null() || text == Some("") => match self.value {
                Value::String(_) => json!(""),
                Value::Bool(_) => json!(false),
                Value::Number(_) => json!(0),
                Value::Array(_) => json!([]),
                _ => Value::Null,
            },
            Input::Text | Input::Secret | Input::Password | Input::User => json!(text.with_context(bad)?),
            Input::Check => json!(v.as_bool().or(match text {
                Some("1" | "true") => Some(true),
                Some("0" | "false") => Some(false),
                _ => None,
            }).with_context(bad)?),
            Input::Whole => json!(v.as_i64().or_else(|| text?.parse().ok()).with_context(bad)?),
            Input::Pick(list) => json!(v
                .as_i64()
                .or_else(|| text?.parse().ok())
                .filter(|n| list.iter().any(|(id, _)| id == n))
                .with_context(bad)?),
            Input::Ratio => json!(v.as_f64().or_else(|| text?.parse().ok()).filter(|n: &f64| n.is_finite()).with_context(bad)?),
            Input::Many(_) | Input::Categories => {
                let list = match text {
                    Some(text) => text.split(',').map(|n| n.trim().parse::<i64>().ok()).collect::<Option<Vec<_>>>(),
                    None => v.as_array().and_then(|a| a.iter().map(Value::as_i64).collect()),
                };
                json!(list.with_context(bad)?)
            }
        })
    }
}
fn choices(list: &[(i64, &str)]) -> Vec<(i64, String)> {
    list.iter().map(|(n, s)| (*n, (*s).to_owned())).collect()
}
fn site(label: &'static str, url: &str) -> Field {
    field("baseUrl", label, Input::Text, json!(url))
}
/// The settings of a type, with their first values.
fn fields(kind: &Kind, tv: bool) -> Vec<Field> {
    let standard = || field("animeStandardFormatSearch", "Anime Standard Format Search", Input::Check, json!(false));
    let mut out = vec![];
    match kind.id {
        "Newznab" | "Torznab" => {
            out.push(site("URL", ""));
            out.push(field("apiPath", "API Path", Input::Text, json!("/api")).advanced());
            out.push(field("apiKey", "API Key", Input::Secret, json!("")));
            let own: &[i64] = if tv { &[5030, 5040] } else { &[2000, 2010, 2020, 2030, 2040, 2045, 2050, 2060] };
            out.push(field("categories", "Categories", Input::Categories, json!(own)));
            if tv {
                out.push(field("animeCategories", "Anime Categories", Input::Categories, json!([])));
                out.push(standard());
            }
            out.push(field("additionalParameters", "Additional Parameters", Input::Text, json!("")).advanced());
            if !tv {
                out.push(field("removeYear", "Remove Year", Input::Check, json!(false)).advanced());
            }
        }
        "Nyaa" => {
            out.push(site("Website URL", ""));
            if tv {
                out.push(standard());
            }
            out.push(field("additionalParameters", "Additional Parameters", Input::Text, json!("&cats=1_0&filter=1")).advanced());
        }
        "TorrentRssIndexer" => {
            out.push(site("Full RSS Feed URL", ""));
            out.push(field("cookie", "Cookie", Input::Text, json!("")));
            out.push(field("allowZeroSize", "Allow Zero Size", Input::Check, json!(false)));
        }
        "IPTorrents" => out.push(site("Feed URL", "")),
        "Torrentleech" => {
            out.push(site("Website URL", "http://rss.torrentleech.org"));
            out.push(field("apiKey", "API Key", Input::Secret, json!("")));
        }
        "Fanzub" => {
            out.push(site("RSS URL", "http://fanzub.com/rss/"));
            out.push(standard());
        }
        "FileList" => {
            out.push(field("username", "Username", Input::User, json!("")));
            out.push(field("passkey", "Passkey", Input::Secret, json!("")));
            out.push(site("API URL", "https://filelist.io").advanced());
            let (own, list): (&[i64], &[(i64, &str)]) = if tv {
                (&[23, 21, 27], &[(24, "Anime"), (15, "Animation"), (27, "TV 4K"), (21, "TV HD"), (23, "TV SD"), (13, "Sport"), (28, "RO Dubbed")])
            } else {
                (&[1, 4, 19, 6], &[(24, "Anime"), (15, "Animation"), (1, "Movies SD"), (2, "Movies DVD"), (3, "Movies DVD-RO"), (4, "Movies HD"), (19, "Movies HD-RO"), (6, "Movies 4K"), (20, "Movies Blu-Ray"), (26, "Movies 4K Blu-Ray"), (25, "Movies 3D"), (28, "RO Dubbed"), (7, "XXX")])
            };
            out.push(field("categories", "Categories", Input::Many(choices(list)), json!(own)));
            if tv {
                out.push(field("animeCategories", "Anime Categories", Input::Many(choices(list)), json!([])));
            }
        }
        "HDBits" => {
            out.push(site("API URL", "https://hdbits.org").advanced());
            out.push(field("username", "Username", Input::User, json!("")));
            out.push(field("apiKey", "API Key", Input::Secret, json!("")));
            let own: &[i64] = if tv { &[2, 3] } else { &[1] };
            let list = [(1, "Movie"), (2, "TV"), (3, "Documentary"), (4, "Music"), (5, "Sport"), (6, "Audio Track"), (7, "XXX"), (8, "Misc/Demo")];
            out.push(field("categories", "Categories", Input::Many(choices(&list)), json!(own)));
            let codecs = [(1, "H.264"), (2, "MPEG-2"), (3, "VC-1"), (4, "XviD"), (5, "HEVC")];
            out.push(field("codecs", "Codecs", Input::Many(choices(&codecs)), json!([])).advanced());
            let mediums = [(1, "Blu-ray/HD DVD"), (3, "Encode"), (4, "Capture"), (5, "Remux"), (6, "WEB-DL")];
            out.push(field("mediums", "Mediums", Input::Many(choices(&mediums)), json!([])).advanced());
        }
        "TorrentPotato" => {
            out.push(site("API URL", "http://127.0.0.1").advanced());
            out.push(field("user", "Username", Input::User, json!("")));
            out.push(field("passkey", "Passkey", Input::Password, json!("")));
        }
        "PassThePopcorn" => {
            out.push(site("API URL", "https://passthepopcorn.me").advanced());
            out.push(field("aPIUser", "API User", Input::User, json!("")));
            out.push(field("aPIKey", "API Key", Input::Password, json!("")));
        }
        "BroadcastheNet" => {
            out.push(site("API URL", "https://api.broadcasthe.net/").advanced());
            out.push(field("apiKey", "API Key", Input::Secret, json!("")));
        }
        _ => (),
    }
    if !kind.usenet {
        out.push(field("minimumSeeders", "Minimum Seeders", Input::Whole, json!(1)).advanced());
        out.push(field("seedCriteria.seedRatio", "Seed Ratio", Input::Ratio, Value::Null));
        out.push(field("seedCriteria.seedTime", "Seed Time", Input::Whole, Value::Null).advanced());
        if tv {
            let goals = choices(&[(0, "Use Standard Goals"), (1, "Use Season Pack Goals")]);
            out.push(field("seedCriteria.seasonPackSeedGoal", "Seeding Goal for Season Packs", Input::Pick(goals), json!(0)).advanced());
            out.push(field("seedCriteria.seasonPackSeedRatio", "Season Pack Seed Ratio", Input::Ratio, Value::Null).advanced());
            out.push(field("seedCriteria.seasonPackSeedTime", "Season Pack Seed Time", Input::Whole, Value::Null).advanced());
        }
        out.push(field("rejectBlocklistedTorrentHashesWhileGrabbing", "Reject Blocklisted Torrent Hashes While Grabbing", Input::Check, json!(false)).advanced());
        if tv {
            out.push(field("rejectTorrentFilesWithBlockedExtensionsWhileGrabbing", "Reject Torrent Files with Blocked Extensions", Input::Check, json!(false)).advanced());
        }
    }
    out.push(field("multiLanguages", "Multi Languages", Input::Many(languages::names()), json!([])).advanced());
    let mut files = choices(&[(0, "Executables"), (1, "Potentially Dangerous")]);
    if tv {
        files.push((2, "User Defined Extensions".into()));
    }
    out.push(field("failDownloads", "Fail Downloads", Input::Many(files), json!([])).advanced());
    if !kind.usenet && !tv {
        let flags = profiles::app_flags(false).into_iter().map(|(n, name)| (n as i64, name.to_owned())).collect();
        out.push(field("requiredFlags", "Required Flags", Input::Many(flags), json!([])).advanced());
    }
    out
}

/// Saved settings of one indexer: its type, whether it is for series, and the value of each field.
#[derive(Clone)]
pub struct Settings {
    pub kind: &'static Kind,
    pub tv: bool,
    body: Value,
    /// Only known during a feed check.
    pub last: Option<Last>,
}
impl Settings {
    fn text(&self, name: &str) -> &str {
        self.body[name].as_str().unwrap_or_default()
    }
    pub fn on(&self, name: &str) -> bool {
        self.body[name] == true
    }
    pub fn whole(&self, name: &str) -> Option<i64> {
        self.body[name].as_i64()
    }
    pub fn ratio(&self, name: &str) -> Option<f64> {
        self.body[name].as_f64()
    }
    pub fn list(&self, name: &str) -> Vec<i64> {
        self.body[name].as_array().into_iter().flatten().filter_map(Value::as_i64).collect()
    }
    fn base(&self) -> &str {
        self.text("baseUrl").trim_end_matches('/')
    }
    fn read(kind: &'static Kind, tv: bool, given: &Value, old: Option<&Settings>) -> Result<Self> {
        let mut body = json!({});
        let sent = |name: &str| given.as_array().into_iter().flatten().find(|f| f["name"] == name).map(|f| &f["value"]);
        for f in fields(kind, tv) {
            body[f.name] = match sent(f.name) {
                None => f.value,
                Some(v) if v == MASK && f.input.hidden() => {
                    old.map_or(json!(MASK), |s| s.body[f.name].clone())
                }
                Some(v) => f.read(v)?,
            };
        }
        let out = Self { kind, tv, body, last: None };
        out.check()?;
        Ok(out)
    }
    /// What the site wants to see before it gives a torrent file.
    pub fn download_headers(&self, url: &str) -> Vec<(&'static str, String)> {
        match self.kind.id {
            "PassThePopcorn" => vec![("ApiUser", self.text("aPIUser").to_owned()), ("ApiKey", self.text("aPIKey").to_owned())],
            // The cookie belongs to the site of the feed.
            "TorrentRssIndexer" if host(url) == host(self.base()) && !self.text("cookie").trim().is_empty() => {
                vec![("Cookie", self.text("cookie").trim().to_owned())]
            }
            _ => vec![],
        }
    }
    fn check(&self) -> Result<()> {
        let url = self.text("baseUrl");
        let host = url.split_once("://").map_or("", |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
        ensure!(
            url.to_ascii_lowercase().starts_with("http") && valid(url) && !host.is_empty(),
            "Base Url: must be valid URL that starts with http(s)://"
        );
        if self.kind.newznab() {
            static EXTRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(&.+?=.+?)+").unwrap());
            let extra = self.text("additionalParameters");
            ensure!(extra.trim().is_empty() || EXTRA.is_match(extra), "Additional Parameters: must look like &name=value");
            ensure!(!self.text("apiPath").contains("://"), "Api Path: must be a valid URL path (ie: '/api')");
            ensure!(
                !self.list("categories").is_empty() || !self.list("animeCategories").is_empty(),
                "Categories must be provided"
            );
        }
        match self.kind.id {
            "IPTorrents" => {
                static FEED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:/|t\.)rss\?.+$").unwrap());
                static DIRECT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:/|t\.)rss\?.+;download(?:;|$)").unwrap());
                ensure!(FEED.is_match(url), "Base Url: use the address of an RSS feed made on the site");
                ensure!(DIRECT.is_match(url), "Use Direct Download Url (;download)");
            }
            "Torrentleech" | "HDBits" | "BroadcastheNet" => ensure!(!self.text("apiKey").is_empty(), "Api Key must not be empty"),
            "FileList" => {
                ensure!(!self.text("username").is_empty(), "Username must not be empty");
                ensure!(!self.text("passkey").is_empty(), "Passkey must not be empty");
                ensure!(
                    !self.list("categories").is_empty() || !self.list("animeCategories").is_empty(),
                    "Categories must be provided"
                );
            }
            "PassThePopcorn" => {
                ensure!(!self.text("aPIUser").is_empty(), "API User must not be empty");
                ensure!(!self.text("aPIKey").is_empty(), "API Key must not be empty");
            }
            _ => (),
        }
        ensure!(self.whole("minimumSeeders").unwrap_or(0) >= 0, "Minimum Seeders cannot be negative");
        Ok(())
    }
    /// The address kept with the indexer. For Newznab and Torznab it is complete but for the search.
    fn endpoint(&self) -> String {
        if !self.kind.newznab() {
            return self.text("baseUrl").to_owned();
        }
        let path = self.text("apiPath").trim_end_matches('/');
        let slash = if path.is_empty() || path.starts_with('/') { "" } else { "/" };
        let mut url = format!("{}{slash}{path}?extended=1{}", self.base(), self.text("additionalParameters"));
        if !self.text("apiKey").is_empty() {
            url += &format!("&apikey={}", encode(self.text("apiKey")));
        }
        url
    }
    /// The categories to search, or nothing when this indexer isn't set up for the question.
    pub fn categories(&self, anime: bool, everything: bool) -> Option<String> {
        let mut list = if anime && !everything { vec![] } else { self.list("categories") };
        if anime || everything {
            list.extend(self.list("animeCategories"));
        }
        list.dedup();
        (!list.is_empty()).then(|| list.iter().map(i64::to_string).collect::<Vec<_>>().join(","))
    }
    /// Languages of a release that only says it has several.
    pub fn languages(&self, title: &str) -> Vec<i64> {
        if languages::several(title, self.tv) { self.list("multiLanguages") } else { vec![] }
    }
    fn json(&self) -> Value {
        fields(self.kind, self.tv).iter().enumerate().map(|(n, f)| f.show(n, self.body.get(f.name).unwrap_or(&f.value))).collect()
    }
}
pub fn row(r: &rusqlite::Row, at: usize) -> rusqlite::Result<Option<Settings>> {
    let Some(name) = r.get::<_, Option<String>>(at)? else { return Ok(None) };
    let (tv, body): (bool, String) = (r.get(at + 1)?, r.get(at + 2)?);
    Ok(kind(&name).map(|kind| Settings { kind, tv, body: serde_json::from_str(&body).unwrap_or_default(), last: None }))
}
pub fn settings(db: &Connection, source: &str) -> Result<Option<Settings>> {
    Ok(db
        .prepare_cached("SELECT kind,tv,body FROM indexer_settings WHERE source=?")?
        .query_row([source], |r| row(r, 0))
        .optional()?
        .flatten())
}
pub fn all(db: &Connection) -> Result<HashMap<String, Settings>> {
    let rows = db
        .prepare_cached("SELECT source,kind,tv,body FROM indexer_settings")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, row(r, 1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows.into_iter().filter_map(|(name, s)| Some((name, s?))).collect())
}
/// The type an API body asks for, unless it is a plain feed.
pub fn asked(v: &Value, tv: bool) -> Result<Option<&'static Kind>> {
    match v["implementation"].as_str() {
        None | Some("Generic") => Ok(None),
        Some(id) => kind(id).filter(|k| k.offered(tv)).map(Some).context("Unsupported indexer type"),
    }
}
/// Create or change an indexer. Fields left out get their first value, and a hidden key is kept.
pub fn save(db: &Connection, id: Option<i64>, kind: &'static Kind, tv: bool, v: &Value) -> Result<i64> {
    let (name, old) = match id {
        Some(id) => {
            let name = indexer::name_for(db, id)?;
            let old = settings(db, &name)?;
            (name, old)
        }
        None => {
            let name = v["name"].as_str().context("Give the source a name")?.trim().to_owned();
            ensure!(
                !db.prepare_cached("SELECT 1 FROM providers WHERE name=? COLLATE NOCASE")?.exists([&name])?,
                "Duplicate indexer"
            );
            (name, None)
        }
    };
    ensure!(old.as_ref().is_none_or(|s| s.kind.id == kind.id), "The type of an indexer cannot be changed");
    let new = Settings::read(kind, tv, &v["fields"], old.as_ref())?;
    let url = new.endpoint();
    if old.as_ref().is_none_or(|s| s.endpoint() != url) {
        let enabled: bool = db
            .query_row("SELECT enabled FROM providers WHERE name=?", [&name], |r| r.get(0))
            .optional()?
            .unwrap_or(true);
        indexer::configure(db, &name, &url)?;
        db.execute("UPDATE providers SET enabled=? WHERE name=?", params![enabled, name])?;
    }
    db.execute(
        "INSERT OR REPLACE INTO indexer_settings(source,kind,tv,body) VALUES(?,?,?,?)",
        params![name, kind.id, tv, new.body.to_string()],
    )?;
    if !kind.usenet {
        indexer::seed_goal(db, &name, new.ratio("seedCriteria.seedRatio"), new.whole("seedCriteria.seedTime"))?;
    }
    Ok(db.query_row("SELECT id FROM effective_sources WHERE name=?", [&name], |r| r.get(0))?)
}
/// Gives the search settings of the web page the categories that a typed indexer keeps with its own.
pub fn show_categories(db: &Connection, rows: &mut Value) -> Result<()> {
    for row in rows.as_array_mut().into_iter().flatten() {
        let source = row["title"].as_str().unwrap_or_default();
        if let Some(s) = settings(db, source)?.filter(|s| s.kind.newznab()) {
            let list: Vec<_> = s.body["categories"].as_array().into_iter().flatten().map(Value::to_string).collect();
            row["cats"] = json!(list.join(","));
        }
    }
    Ok(())
}
/// Categories edited in the search settings of the web page.
pub fn set_categories(db: &Connection, source: &str, categories: &str) -> Result<()> {
    if let Some(s) = settings(db, source)?.filter(|s| s.kind.newznab()) {
        let mut body = s.body;
        body["categories"] = categories.split(',').filter_map(|n| n.parse::<i64>().ok()).collect();
        db.execute("UPDATE indexer_settings SET body=? WHERE source=?", params![body.to_string(), source])?;
    }
    Ok(())
}
fn describe(row: &mut Value, kind: &Kind, tv: bool) {
    row["implementation"] = json!(kind.id);
    row["implementationName"] = json!(kind.title(tv));
    row["configContract"] = json!(format!("{}Settings", kind.id));
    row["supportsRss"] = json!(true);
    row["supportsSearch"] = json!(kind.search);
    row["protocol"] = json!(if kind.usenet { "usenet" } else { "torrent" });
}
/// Turn the plain view of an indexer into that of its type. Its seeding goals are already in it.
pub fn dress(row: &mut Value, s: &Settings) {
    let goals: Vec<_> = row["fields"].as_array().into_iter().flatten().filter(|f| f["name"].as_str().is_some_and(|n| n.starts_with("seedCriteria."))).cloned().collect();
    describe(row, s.kind, s.tv);
    row["fields"] = s.json();
    for goal in goals {
        if let Some(f) = row["fields"].as_array_mut().into_iter().flatten().find(|f| f["name"] == goal["name"]) {
            f["value"] = goal["value"].clone();
        }
    }
}
/// Indexers that only need a key: name, address, path and categories where they differ from the usual.
fn presets(kind: &Kind, tv: bool) -> Vec<(&'static str, &'static str, &'static str, &'static [i64])> {
    match kind.id {
        "Torznab" => vec![("Jackett", "http://localhost:9117/api/v2.0/indexers/YOURINDEXER/results/torznab/", "", &[])],
        "Newznab" => {
            let finder: &[i64] = if tv { &[5030, 5040, 5045] } else { &[2030, 2040, 2045, 2050, 2060, 2070] };
            let mut all: Vec<(_, _, _, &[i64])> = vec![
                ("DOGnzb", "https://api.dognzb.cr", "", &[]),
                ("DrunkenSlug", "https://drunkenslug.com", "", &[]),
                if tv { ("Nzb.life", "https://api.nzb.life", "", &[]) } else { ("Nzb.su", "https://api.nzb.su", "", &[]) },
                ("NZBCat", "https://nzb.cat", "", &[]),
                ("NZBFinder.ws", "https://nzbfinder.ws", "", finder),
                ("NZBgeek", "https://api.nzbgeek.info", "", &[]),
                ("nzbplanet.net", "https://api.nzbplanet.net", "", &[]),
                ("SimplyNZBs", "https://simplynzbs.com", "", &[]),
                ("Tabula Rasa", "https://www.tabula-rasa.pw", "/api/v1/api", &[]),
            ];
            if !tv {
                all.push(("Usenet Crawler", "https://www.usenet-crawler.com", "", &[]));
            }
            all
        }
        _ => vec![],
    }
}
impl Settings {
    /// Doubts about settings that would work.
    pub fn doubts(&self) -> Result<()> {
        let (ratio, short, long) = if self.kind.id == "BroadcastheNet" { (1.0, 24 * 60, 5 * 24 * 60) } else { (0.0, 0, 0) };
        for name in ["seedCriteria.seedRatio", "seedCriteria.seasonPackSeedRatio"] {
            if let Some(n) = self.ratio(name) {
                ensure!(n > 0.0, "{name}: Should be greater than zero");
                ensure!(n >= ratio, "{name}: Under {ratio:.1} leads to H&R");
            }
        }
        for (name, least) in [("seedCriteria.seedTime", short), ("seedCriteria.seasonPackSeedTime", long)] {
            if let Some(n) = self.whole(name) {
                ensure!(n > 0, "{name}: Should be greater than zero");
                ensure!(n >= least, "{name}: Under {least} leads to H&R");
            }
        }
        Ok(())
    }
    /// As the APIs show it, for a page that has its own way to show the rest.
    pub fn describe(&self) -> Value {
        let mut row = json!({});
        describe(&mut row, self.kind, self.tv);
        row["fields"] = self.json();
        providers::shown(json!([row]), if self.tv { "sonarr" } else { "radarr" }, false)[0].take()
    }
    /// Everything saved, secrets included, to see whether an edit changed it.
    pub fn stored(&self) -> String {
        self.body.to_string()
    }
    /// New settings end the pause after a refused sign-in.
    pub fn saved(&self) -> Result<()> {
        outbound::settings_saved(&self.endpoint())
    }
}
pub fn schema(tv: bool) -> Vec<Value> {
    KINDS
        .iter()
        .filter(|k| k.offered(tv))
        .map(|kind| {
            let mut row = json!({"name":"","priority":25,"tags":[],"enableRss":true,"enableAutomaticSearch":kind.search,"enableInteractiveSearch":kind.search,"downloadClientId":0});
            describe(&mut row, kind, tv);
            row["fields"] = fields(kind, tv)
                .iter()
                .enumerate()
                .map(|(n, f)| f.show(n, &f.value))
                .collect();
            if tv && kind.open {
                for f in row["fields"].as_array_mut().into_iter().flatten().filter(|f| f["name"] == "failDownloads") {
                    f["value"] = json!([0, 1]);
                }
            }
            if tv {
                row["seasonSearchMaximumSingleEpisodeAge"] = json!(0);
            }
            let known: Vec<_> = presets(kind, tv).into_iter().map(|(name, url, path, categories)| {
                let mut known = row.clone();
                known["name"] = json!(name);
                for f in known["fields"].as_array_mut().into_iter().flatten() {
                    match f["name"].as_str() {
                        Some("baseUrl") => f["value"] = json!(url),
                        Some("apiPath") if !path.is_empty() => f["value"] = json!(path),
                        Some("categories") if !categories.is_empty() => f["value"] = json!(categories),
                        _ => (),
                    }
                }
                known
            }).collect();
            row["presets"] = providers::shown(Value::Array(known), if tv { "sonarr" } else { "radarr" }, false);
            row
        })
        .collect()
}

/// The types and forms behind the web page.
pub fn page(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let tv = get("library") == "series";
    if path == "indexer-types" {
        return Ok([false, true]
            .into_iter()
            .flat_map(|tv| KINDS.iter().filter(move |k| k.offered(tv)).map(move |k| json!({"kind":k.id,"name":k.title(tv),"library":if tv {"series"} else {"movie"}})))
            .collect());
    }
    let saved = settings(db, get("title"))?;
    if path == "indexer-form" {
        if let Some(s) = saved {
            return Ok(json!({"kind":s.kind.id,"library":if s.tv {"series"} else {"movie"},"fields":s.json()}));
        }
        if get("kind").is_empty() {
            return Ok(Value::Null);
        }
        let row = schema(tv).into_iter().find(|r| r["implementation"] == get("kind")).context("Unknown indexer type")?;
        return Ok(json!({"kind":row["implementation"],"library":get("library"),"fields":row["fields"]}));
    }
    let given: Value = f.iter().filter(|(k, _)| !matches!(k.as_str(), "kind" | "library" | "title" | "name" | "test")).map(|(k, v)| json!({"name":k,"value":v})).collect();
    let name = if get("name").trim().is_empty() { get("title") } else { get("name") };
    let trial = providers::Trial::page(f, saved.is_none());
    let body = json!({"name":name,"implementation":get("kind"),"fields":given});
    let app = if tv { "sonarr" } else { "radarr" };
    if saved.is_some() {
        let id: i64 = db.query_row("SELECT id FROM effective_sources WHERE name=?", [get("title")], |r| r.get(0))?;
        indexer::library_write(db, app, "v3", &Method::Put, &[&id.to_string()], &body, trial)?;
    } else {
        indexer::library_write(db, app, "v3", &Method::Post, &[], &body, trial)?;
    }
    Ok(json!({"message":format!("Saved {name}")}))
}

/// What one search is after.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    Recent,
    /// Words typed on the search page.
    Text,
    Film,
    Episode { season: i64, episode: i64 },
    Season(i64),
    Day(String),
    Year(String),
    Anime { absolute: Option<i64>, season: i64, episode: i64 },
    AnimeSeason(i64),
    /// Special episodes by name. The names are in `titles`.
    Special,
}
/// One search as the upstream searches describe it.
#[derive(Clone, Debug)]
pub struct Criteria {
    pub want: Want,
    pub titles: Vec<String>,
    /// Those of `titles` that stand for just this season.
    pub own: Vec<String>,
    pub year: Option<i64>,
    pub imdb: String,
    pub tvdb: Option<i64>,
    /// Season, number and name of each episode, for trackers that are asked about each one.
    pub episodes: Vec<(i64, i64, String)>,
}
impl Criteria {
    fn bare(want: Want, titles: Vec<String>) -> Self {
        Self { want, titles, own: vec![], year: None, imdb: String::new(), tvdb: None, episodes: vec![] }
    }
    /// A search typed on the web page, or everything new when it is empty.
    pub fn typed(q: &str) -> Self {
        let q = q.trim();
        if q.is_empty() { Self::bare(Want::Recent, vec![]) } else { Self::bare(Want::Text, vec![q.to_owned()]) }
    }
    /// Titles without punctuation, joined by plus signs.
    fn clean(&self) -> Vec<String> {
        distinct(self.titles.iter().map(|t| clean(t)).collect())
    }
}
fn distinct(list: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    list.into_iter().filter(|s| !s.is_empty() && seen.insert(s.to_lowercase())).collect()
}
pub fn clean(title: &str) -> String {
    let title = title.trim();
    let title = match title.get(..4) {
        Some(start) if start.eq_ignore_ascii_case("the ") => &title[4..],
        _ => title,
    };
    let kept = title.replace('&', "and").replace(['\'', '.', '`', '´', '‘', '’'], "");
    let words = kept.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("+");
    words.chars().map(|c| tokens::plain_letter(c).map_or(c.to_string(), str::to_owned)).collect()
}
/// The searches for one wish, as the generic indexers' questions in `automation::queries`.
pub fn criteria(db: &Connection, wish: &automation::Wish) -> Result<Vec<Criteria>> {
    use automation::{Wish, place};
    let mids = match wish {
        Wish::Feed => return Ok(vec![Criteria::typed("")]),
        Wish::Title(mid) | Wish::Left(mid, _) => std::slice::from_ref(mid),
        Wish::Season(mids) => mids,
    };
    let to = place(db, *mids.first().context("Nothing to search for")?)?;
    let film = to.kind == "movie";
    let body: Value = db
        .prepare_cached("SELECT body FROM metadata WHERE kind=? AND tmdb=?")?
        .query_row(params![if film { "movie" } else { "series" }, to.tmdb], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let known = |want, titles: Vec<String>| Criteria {
        imdb: body["imdb"].as_str().unwrap_or_default().to_owned(),
        tvdb: body["tvdb"].as_i64().filter(|n| *n > 0),
        ..Criteria::bare(want, distinct(titles))
    };
    if film || to.series.is_empty() {
        static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+?)[ ._]*[(\[]?((?:18|19|20)\d\d)[)\]]?$").unwrap());
        let (name, year) = match YEAR.captures(&to.title) {
            Some(c) => (c[1].to_owned(), c[2].parse().ok()),
            None => (to.title.clone(), None),
        };
        let mut titles = vec![name, body["original"].as_str().unwrap_or_default().to_owned()];
        let profile: i64 = db.query_row("SELECT target FROM media WHERE id=?", [mids[0]], |r| r.get(0))?;
        let wanted = quality::wanted_languages(db, profile)?;
        let translated = body["names"].as_object().into_iter().flatten().filter(|(code, _)| film && languages::of_code(code).is_some_and(|n| wanted.contains(&n)));
        titles.extend(translated.filter_map(|(_, title)| title.as_str()).map(str::to_owned));
        let mut c = known(Want::Film, titles);
        c.year = year;
        return Ok(vec![c]);
    }
    let names = scene::names_of(db, &to.series)?;
    let named = |season: i64, want| {
        let mut titles = vec![to.series.clone()];
        titles.extend(names.iter().filter(|n| n.season < 0 || n.season == season).map(|n| n.title.clone()));
        let mut c = known(want, titles);
        c.own = names.iter().filter(|n| n.season == season && !n.title.eq_ignore_ascii_case(&to.series)).map(|n| n.title.clone()).collect();
        c
    };
    // The season and episode each release calls itself.
    let mut numbered = vec![];
    for mid in mids {
        let row = scene::of(db, *mid)?;
        let own = place(db, *mid)?;
        numbered.push((*mid, row.season.unwrap_or(own.season), row.episode.unwrap_or(own.episode), row.absolute, own));
    }
    let every = || numbered.iter().map(|n| (n.1, n.2, n.4.subtitle.clone())).collect::<Vec<_>>();
    let single = |season, episode| named(season, Want::Episode { season, episode });
    if to.season == 0 {
        let mut words = vec![];
        for (.., own) in numbered.iter().filter(|n| !n.4.subtitle.trim().is_empty()) {
            words.extend(named(0, Want::Special).clean().iter().map(|t| format!("{t} {}", clean(&own.subtitle))));
        }
        let mut out = vec![];
        if !words.is_empty() {
            out.push(Criteria { episodes: every(), ..known(Want::Special, words) });
        }
        out.extend(numbered.iter().map(|n| single(n.1, n.2)));
        return Ok(out);
    }
    let season = matches!(wish, Wish::Season(_));
    let kind = resolve::kind(db, &to.series)?;
    if kind == resolve::Kind::Anime {
        let episodes = resolve::episodes(db, &to.series)?;
        let counted = resolve::absolute(&episodes);
        let mut out = vec![];
        let mut singles = true;
        if season {
            let mut seen = std::collections::BTreeSet::new();
            out.extend(numbered.iter().filter(|n| seen.insert(n.1)).map(|n| named(n.1, Want::AnimeSeason(n.1))));
            // Once everything is out, a season pack is the better answer.
            let soon: String = db.query_row("SELECT date('now','+1 day')", [], |r| r.get(0))?;
            singles = episodes.iter().any(|e| e.season == to.season && (e.air.is_empty() || e.air > soon));
        }
        if singles {
            out.extend(numbered.iter().map(|(mid, season, episode, absolute, _)| {
                named(*season, Want::Anime { absolute: absolute.or(counted.get(mid).copied()), season: *season, episode: *episode })
            }));
        }
        return Ok(out);
    }
    if kind == resolve::Kind::Daily {
        let mut years = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (.., own) in &numbered {
            if let Some(year) = own.air.get(..4) {
                years.entry(year.to_owned()).or_default().push(own.air.clone());
            }
        }
        if !years.is_empty() {
            return Ok(years
                .into_iter()
                .map(|(year, days)| {
                    let want = match days.as_slice() {
                        [day] => Want::Day(day.clone()),
                        _ => Want::Year(year.clone()),
                    };
                    let own = numbered.iter().filter(|n| n.4.air.starts_with(&year)).map(|n| (n.1, n.2, String::new())).collect();
                    Criteria { episodes: own, ..named(to.season, want) }
                })
                .collect());
        }
    }
    let mut groups = std::collections::BTreeMap::<i64, Vec<i64>>::new();
    for n in &numbered {
        groups.entry(n.1).or_default().push(n.2);
    }
    let parts = groups.len() > 1;
    Ok(groups
        .into_iter()
        .map(|(number, list)| {
            if !season || parts && list.len() == 1 { single(number, list[0]) } else { named(number, Want::Season(number)) }
        })
        .collect())
}

fn encode(s: &str) -> String {
    form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
/// Search words, where a plus sign already stands for a space.
fn term(s: &str) -> String {
    s.split([' ', '+']).filter(|w| !w.is_empty()).map(encode).collect::<Vec<_>>().join("+")
}
/// The requests for one search. A later group is only asked when the groups before it found nothing.
fn plan(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    match s.kind.id {
        "Nyaa" => nyaa(s, c),
        "Fanzub" => fanzub(s, c),
        "FileList" => filelist(s, c),
        "HDBits" => hdbits(s, c),
        "TorrentPotato" => potato(s, c),
        "PassThePopcorn" => popcorn(s, c),
        "BroadcastheNet" => broadcast(s, c),
        // The rest only has a feed with what is new.
        _ if c.want != Want::Recent => vec![],
        "TorrentRssIndexer" => {
            let mut ask = Ask::get(s.text("baseUrl").trim().trim_end_matches('/').to_owned());
            let cookie = s.text("cookie").trim();
            if !cookie.is_empty() {
                ask.headers.push(("Cookie", cookie.to_owned()));
            }
            vec![vec![ask]]
        }
        "IPTorrents" => vec![vec![Ask::get(s.text("baseUrl").to_owned())]],
        "Torrentleech" => vec![vec![Ask::get(format!("{}/{}", s.base(), encode(s.text("apiKey"))))]],
        _ => vec![],
    }
}
fn nyaa(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let base = format!("{}/?page=rss{}", s.base(), s.text("additionalParameters"));
    let standard = s.on("animeStandardFormatSearch");
    let mut words = vec![];
    if c.want == Want::Recent {
        return vec![vec![Ask::get(base)]];
    }
    for title in &c.titles {
        match c.want {
            Want::Film => words.push(c.year.map_or(title.clone(), |y| format!("{title} {y}"))),
            Want::Text | Want::Special => words.push(title.clone()),
            Want::Episode { season, episode } if standard && season > 0 && episode > 0 => {
                words.push(format!("{title} s{season:02}e{episode:02}"));
            }
            Want::Season(season) if standard && season > 0 => words.push(format!("{title} s{season:02}")),
            Want::Anime { absolute, season, episode } => {
                if let Some(n) = absolute.filter(|n| *n > 0) {
                    words.push(format!("{title} {n}"));
                    if n < 10 {
                        words.push(format!("{title} {n:02}"));
                    }
                }
                if standard && season > 0 && episode > 0 {
                    words.push(format!("{title} s{season:02}e{episode:02}"));
                }
            }
            Want::AnimeSeason(_) if c.own.iter().any(|o| o.eq_ignore_ascii_case(title)) => words.push(title.clone()),
            Want::AnimeSeason(season) if standard && season > 0 => words.push(format!("{title} s{season:02}")),
            _ => (),
        }
    }
    vec![words.iter().map(|w| Ask::get(format!("{base}&term={}", term(w)))).collect()]
}
fn fanzub(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let base = format!("{}?cat=anime&max=100", s.text("baseUrl"));
    if c.want == Want::Recent {
        return vec![vec![Ask::get(base)]];
    }
    let standard = s.on("animeStandardFormatSearch");
    let mut ends = vec![];
    match c.want {
        Want::Season(season) | Want::AnimeSeason(season) if standard && season > 0 => ends.push(format!("S{season:02}")),
        Want::Anime { absolute, season, episode } => {
            ends.extend(absolute.map(|n| format!("{n:02}")));
            if standard && season > 0 && episode > 0 {
                ends.push(format!("S{season:02}E{episode:02}"));
            }
        }
        Want::Text => ends.push(String::new()),
        _ => (),
    }
    let words: Vec<_> = ends
        .iter()
        .flat_map(|end| {
            c.clean().into_iter().flat_map(move |t| {
                let title = t.replace('+', " ");
                [format!("\"{title} {end}\""), format!("\"{title} - {end}\"")]
            })
        })
        .collect();
    if words.is_empty() {
        return vec![];
    }
    let words = if c.want == Want::Text { c.clean().join(" ").replace('+', " ") } else { words.join("|") };
    vec![vec![Ask::get(format!("{base}&q={}", encode(&words).replace('+', "%20")))]]
}
/// Encoded with every space as %20.
fn escaped(s: &str) -> String {
    encode(s).replace('+', "%20")
}
fn filelist(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let ask = |action: &str, mut cats: Vec<i64>, rest: String| {
        let mut seen = std::collections::HashSet::new();
        cats.retain(|n| seen.insert(*n));
        let cats: Vec<_> = cats.iter().map(i64::to_string).collect();
        (!cats.is_empty()).then(|| Ask {
            login: Some(format!("{}:{}", s.text("username"), s.text("passkey"))),
            headers: vec![("Accept", "application/json".into())],
            ..Ask::get(format!("{}/api.php?action={action}&category={}{rest}", s.base(), cats.join(",")))
        })
    };
    let (own, anime) = (s.list("categories"), s.list("animeCategories"));
    let search = |cats: &[i64], kind: &str, words: &str, rest: &str| ask("search-torrents", cats.to_vec(), format!("&type={kind}&query={words}{rest}"));
    let by_id = |cats: &[i64], rest: &str| {
        let known = !c.imdb.is_empty();
        known.then(|| search(cats, "imdb", &encode(&c.imdb), rest)).flatten().into_iter().collect::<Vec<_>>()
    };
    let by_name = |cats: &[i64], rest: &str| c.titles.iter().filter_map(|t| search(cats, "name", &escaped(t.trim()), rest)).collect::<Vec<_>>();
    match c.want {
        Want::Recent => vec![ask("latest-torrents", [own, anime].concat(), String::new()).into_iter().collect()],
        Want::Text => vec![by_name(&[own, anime].concat(), "")],
        Want::Film if !c.imdb.is_empty() => vec![by_id(&own, "")],
        Want::Film => vec![c.year.into_iter().flat_map(|year| c.clean().into_iter().filter_map(move |t| search(&s.list("categories"), "name", &format!("{}+{year}", term(&t)), ""))).collect()],
        Want::Episode { season, episode } => {
            let rest = format!("&season={season}&episode={episode}");
            vec![by_id(&own, &rest), by_name(&own, &rest)]
        }
        Want::Season(season) => {
            let rest = format!("&season={season}");
            vec![by_id(&own, &rest), by_name(&own, &rest)]
        }
        Want::Anime { absolute, season, episode } => {
            let counted = format!("&season=0&episode={}", absolute.unwrap_or(0));
            let placed = format!("&season={season}&episode={episode}");
            vec![by_id(&anime, &counted), by_id(&anime, &placed), by_name(&anime, &counted), by_name(&anime, &placed)]
        }
        Want::AnimeSeason(season) => {
            let rest = format!("&season={season}");
            vec![by_id(&anime, &rest), by_name(&anime, &rest)]
        }
        Want::Day(_) | Want::Year(_) | Want::Special => vec![],
    }
}
fn hdbits(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let mut body = json!({"username":s.text("username"),"passkey":s.text("apiKey"),"category":s.list("categories"),"codec":s.list("codecs"),"medium":s.list("mediums"),"limit":100});
    let mut show = |rest: Value| {
        let Some(id) = c.tvdb else { return false };
        body["tvdb"] = rest;
        body["tvdb"]["id"] = json!(id);
        true
    };
    let ready = match &c.want {
        Want::Recent => true,
        Want::Text => {
            body["search"] = json!(c.titles[0]);
            true
        }
        Want::Film => match number(&c.imdb) {
            Some(id) => {
                body["imdb"] = json!({"id":id});
                true
            }
            None => false,
        },
        Want::Episode { season, episode } => show(json!({"season":season,"episode":episode})),
        Want::Season(season) | Want::AnimeSeason(season) => show(json!({"season":season})),
        Want::Day(day) => show(json!({})) && {
            body["search"] = json!(day);
            true
        },
        Want::Year(year) => show(json!({})) && {
            body["search"] = json!(format!("{year}-"));
            true
        },
        // Upstream prepares this search but never sends it.
        Want::Anime { .. } | Want::Special => false,
    };
    if !ready {
        return vec![];
    }
    vec![vec![Ask { body: Some(body.to_string()), ..Ask::get(format!("{}/api/torrents", s.base())) }]]
}
fn potato(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let first = || c.titles.first().cloned().unwrap_or_default();
    let words = match c.want {
        Want::Recent => "search=-".to_owned(),
        Want::Film if !c.imdb.is_empty() => format!("imdbid={}", encode(&c.imdb)),
        Want::Film => format!("search={}", escaped(&format!("{} {}", first(), c.year.unwrap_or(0)))),
        Want::Text => format!("search={}", escaped(&first())),
        _ => return vec![],
    };
    let url = format!("{}?passkey={}&user={}&{words}", s.text("baseUrl"), escaped(s.text("passkey")), escaped(s.text("user")));
    vec![vec![Ask { headers: vec![("Accept", "application/json".into())], ..Ask::get(url) }]]
}
fn popcorn(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let words = match c.want {
        Want::Recent => vec![String::new()],
        Want::Film if !c.imdb.is_empty() => vec![encode(&c.imdb)],
        Want::Film => c.year.into_iter().flat_map(|year| c.clean().into_iter().map(move |t| format!("{}&year={year}", term(&t)))).collect(),
        Want::Text => vec![term(&c.titles[0])],
        _ => vec![],
    };
    let ask = |words: String| Ask {
        headers: vec![("Accept", "application/json".into()), ("ApiUser", s.text("aPIUser").to_owned()), ("ApiKey", s.text("aPIKey").to_owned())],
        ..Ask::get(format!("{}/torrents.php?action=advanced&json=noredirect&grouping=0&order_by=time&order_way=desc&searchstr={words}", s.base()))
    };
    vec![words.into_iter().map(ask).collect()]
}
fn broadcast(s: &Settings, c: &Criteria) -> Vec<Vec<Ask>> {
    let ask = |query: Value| Ask {
        body: Some(json!({"jsonrpc":"2.0","method":"getTorrents","params":[s.text("apiKey"),query,PAGE,0],"id":"slayarr"}).to_string()),
        ..Ask::get(format!("{}/", s.base()))
    };
    if c.want == Want::Recent {
        let last = s.last.as_ref().and_then(|l| l.guid.strip_prefix("BTN-")?.parse::<i64>().ok()).filter(|n| *n > 0);
        let newer = last.map(|n| ask(json!({"Id":format!(">={}", n - 100)})));
        return vec![newer.into_iter().collect(), vec![ask(json!({"Age":"<=86400"}))]];
    }
    let Some(tvdb) = c.tvdb else { return vec![] };
    let of = |category: &str, name: String| ask(json!({"Tvdb":tvdb.to_string(),"Category":category,"Name":name}));
    let season = |n: i64| of("Season", format!("Season {n}%"));
    let each = || c.episodes.iter().map(|(s, e, _)| of("Episode", format!("S{s:02}E{e:02}"))).collect::<Vec<_>>();
    match &c.want {
        // Some names have a zero more or less than usual.
        Want::Episode { season, episode } => vec![vec![of("Episode", if (1..100).contains(episode) { format!("S{season:02}%E%{episode:02}%") } else { format!("S{season:02}%E{episode:02}%") })]],
        Want::Season(n) | Want::AnimeSeason(n) => vec![vec![season(*n), of("Episode", format!("S{n:02}E%"))]],
        Want::Anime { season: n, episode, .. } => {
            let any = if (1..100).contains(episode) { "%" } else { "" };
            vec![vec![of("Episode", format!("S{n:02}E{any}{episode:02}")), season(*n)]]
        }
        Want::Day(day) => vec![vec![of("Episode", day.replace('-', "."))], each()],
        Want::Year(year) => vec![vec![of("Episode", format!("{year}%"))], each()],
        Want::Special => vec![c.episodes.iter().filter(|e| !e.2.trim().is_empty()).map(|e| of("Episode", format!("%{}%", clean(&e.2)))).collect()],
        Want::Recent | Want::Text | Want::Film => vec![],
    }
}
/// Results on a full page, for trackers that are read page by page.
const PAGE: usize = 100;
/// The same request for a later page, if this tracker has pages.
fn page_of(s: &Settings, ask: &Ask, page: usize) -> Option<Ask> {
    if s.kind.id != "BroadcastheNet" || page >= 10 {
        return None;
    }
    let mut body: Value = serde_json::from_str(ask.body.as_deref()?).ok()?;
    body["params"][3] = json!(page * PAGE);
    Some(Ask { body: Some(body.to_string()), ..ask.clone() })
}

/// A number that may be written as text. Some IDs start with letters.
fn whole(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}
/// The number in an IMDb ID.
pub fn number(imdb: &str) -> Option<i64> {
    imdb.trim().trim_start_matches("tt").parse().ok().filter(|n| *n > 0)
}
fn truth(v: &Value) -> bool {
    v == true || whole(v).is_some_and(|n| n != 0) || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))
}
struct Found<'a> {
    row: &'a Value,
    names: [&'static str; 4],
    guid: String,
    url: String,
    info: String,
    date: String,
    flags: Vec<&'static str>,
}
impl Found<'_> {
    /// `names` are those of the title, size, seeders and leechers.
    fn item(self) -> Result<Value> {
        let [title, size, seeds, leeches] = self.names.map(|n| &self.row[n]);
        let seeds = whole(seeds).unwrap_or(0);
        let title = title.as_str().context("A release has no name")?;
        Ok(json!({"title":title,"url":self.url,"guid":self.guid,"info":self.info,"date":self.date,"bytes":whole(size).unwrap_or(0).max(0),"seeders":seeds,"peers":seeds + whole(leeches).unwrap_or(0),"flags":self.flags.join(","),"category":""}))
    }
}
fn text_of(v: &Value) -> String {
    v.as_str().map_or_else(|| if v.is_null() { String::new() } else { v.to_string() }, str::to_owned)
}
/// The answer of a tracker with an API of its own.
fn records(s: &Settings, ask: &Ask, text: &str) -> Result<Vec<Value>> {
    let v: Value = serde_json::from_str(text).context("Indexer responded with something other than JSON")?;
    let list = |v: &Value| v.as_array().cloned().context("Indexer API call response missing result data");
    let mut out = vec![];
    match s.kind.id {
        "FileList" => {
            for row in list(&v)? {
                let id = text_of(&row["id"]);
                let flags = [("freeleech", "freeleech"), ("internal", "internal")].into_iter().filter(|(k, _)| truth(&row[*k])).map(|f| f.1).collect();
                let mut item = Found {
                    names: ["name", "size", "seeders", "leechers"],
                    guid: format!("FileList-{id}"),
                    url: format!("{}/download.php?id={}&passkey={}", s.base(), encode(&id), escaped(s.text("passkey"))),
                    info: format!("{}/details.php?id={}", s.base(), encode(&id)),
                    date: text_of(&row["upload_date"]),
                    flags,
                    row: &row,
                }.item()?;
                item["imdb"] = json!(row["imdb"].as_str().and_then(number));
                out.push(item);
            }
        }
        "HDBits" => {
            let status = whole(&v["status"]).context("Indexer API call response missing result data")?;
            ensure!(status == 0, "HDBits API request returned status code {status}: {}", v["message"].as_str().unwrap_or_default());
            for row in list(&v["data"])? {
                let id = text_of(&row["id"]);
                let mut flags = vec![];
                if row["freeleech"] == "yes" {
                    flags.push("freeleech");
                }
                if whole(&row["type_origin"]) == Some(1) {
                    flags.push("internal");
                }
                // The time zone comes without a colon.
                static ZONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([+-]\d\d)(\d\d)$").unwrap());
                let date = text_of(&row["added"]);
                let date = if date.contains('T') { ZONE.replace(&date, "$1:$2").into_owned() } else { date };
                let mut item = Found {
                    names: ["name", "size", "seeders", "leechers"],
                    guid: format!("HDBits-{id}"),
                    url: format!("{}/download.php?id={}&passkey={}", s.base(), encode(&id), escaped(s.text("apiKey"))),
                    info: format!("{}/details.php?id={}", s.base(), encode(&id)),
                    date,
                    flags,
                    row: &row,
                }.item()?;
                item["hash"] = row["hash"].clone();
                if s.tv {
                    item["tvdb"] = json!(whole(&row["tvdb"]["id"]));
                } else {
                    item["imdb"] = json!(whole(&row["imdb"]["id"]));
                }
                out.push(item);
            }
        }
        "TorrentPotato" => {
            for row in list(&v["results"])? {
                let url = text_of(&row["download_url"]);
                let mut item = Found {
                    names: ["release_name", "", "seeders", "leechers"],
                    guid: format!("potato-{}", torrent::magnet(&url).unwrap_or(url.clone())),
                    url,
                    info: text_of(&row["details_url"]),
                    date: text_of(&row["publish_date"]),
                    flags: vec![],
                    row: &row,
                }.item()?;
                item["bytes"] = json!(whole(&row["size"]).unwrap_or(0).max(0) * 1_000_000);
                out.push(item);
            }
        }
        "PassThePopcorn" => {
            if matches!(text_of(&v["TotalResults"]).trim(), "" | "0") || v["Movies"].is_null() {
                return Ok(out);
            }
            for film in list(&v["Movies"])? {
                for row in list(&film["Torrents"])? {
                    let id = text_of(&row["Id"]);
                    let mut flags = vec![];
                    for (name, flag) in [("GoldenPopcorn", "golden"), ("Checked", "approved"), ("Scene", "scene")] {
                        if truth(&row[name]) {
                            flags.push(flag);
                        }
                    }
                    match text_of(&row["FreeleechType"]).to_ascii_lowercase().as_str() {
                        "freeleech" | "neutral leech" => flags.push("freeleech"),
                        "half leech" => flags.push("halfleech"),
                        _ => (),
                    }
                    let mut item = Found {
                        names: ["ReleaseName", "Size", "Seeders", "Leechers"],
                        guid: format!("PassThePopcorn-{id}"),
                        url: format!("{}/torrents.php?action=download&id={}", s.base(), encode(&id)),
                        info: format!("{}/torrents.php?id={}&torrentid={}", s.base(), encode(&text_of(&film["GroupId"])), encode(&id)),
                        date: text_of(&row["UploadTime"]),
                        flags,
                        row: &row,
                    }.item()?;
                    item["imdb"] = json!(film["ImdbId"].as_str().and_then(number));
                    out.push(item);
                }
            }
        }
        _ => {
            ensure!(v["error"].is_null() && v["result"].is_object(), "Indexer API call returned an error [{}]", text_of(&v["error"]["message"]));
            let found = &v["result"]["torrents"];
            if whole(&v["result"]["results"]) == Some(0) {
                return Ok(out);
            }
            let scheme = ask.url.split("://").next().unwrap_or("https");
            for row in found.as_object().into_iter().flat_map(|o| o.values()) {
                let id = text_of(&row["TorrentID"]);
                let mut flags = vec!["freeleech"];
                match text_of(&row["Origin"]).to_ascii_lowercase().as_str() {
                    "internal" => flags.push("internal"),
                    "scene" => flags.push("scene"),
                    _ => (),
                }
                if row["Tags"].as_array().is_some_and(|t| t.iter().any(|t| t == "Subtitles")) {
                    flags.push("subtitles");
                }
                let link = text_of(&row["DownloadURL"]);
                let time = whole(&row["Time"]).unwrap_or(0).max(0);
                let mut item = Found {
                    names: ["ReleaseName", "Size", "Seeders", "Leechers"],
                    guid: format!("BTN-{id}"),
                    url: link.split_once("://").map_or(link.clone(), |(_, rest)| format!("{scheme}://{rest}")),
                    info: format!("{scheme}://broadcasthe.net/torrents.php?id={}&torrentid={}", encode(&text_of(&row["GroupID"])), encode(&id)),
                    date: httpdate::fmt_http_date(std::time::UNIX_EPOCH + Duration::from_secs(time as u64)),
                    flags,
                    row,
                }.item()?;
                item["title"] = json!(text_of(&row["ReleaseName"]).replace('\\', ""));
                item["hash"] = row["InfoHash"].clone();
                item["tvdb"] = json!(whole(&row["TvdbID"]).filter(|n| *n > 0));
                item["imdb"] = json!(row["ImdbID"].as_str().and_then(number));
                item["stamp"] = json!(time);
                out.push(item);
            }
        }
    }
    Ok(out)
}
/// The newest release of the last feed check.
#[derive(Clone)]
pub struct Last {
    pub stamp: i64,
    pub url: String,
    pub guid: String,
}
pub fn remember(db: &Connection, source: &str, rows: &[Value]) -> Result<()> {
    if let Some(row) = rows.iter().filter(|r| r["stamp"].is_i64()).max_by_key(|r| r["stamp"].as_i64()) {
        db.execute(
            "INSERT OR REPLACE INTO indexer_recent(source,stamp,url,guid) VALUES(?,?,?,?)",
            params![source, row["stamp"].as_i64(), row["url"].as_str(), row["guid"].as_str().unwrap_or_default()],
        )?;
    }
    Ok(())
}
pub fn last(db: &Connection, source: &str) -> Result<Option<Last>> {
    Ok(db
        .prepare_cached("SELECT stamp,url,guid FROM indexer_recent WHERE source=?")?
        .query_row([source], |r| Ok(Last { stamp: r.get(0)?, url: r.get(1)?, guid: r.get(2)? }))
        .optional()?)
}
/// Feeds of any origin. How one is written is found out once, and again when it is tested.
fn any_feed(s: &Settings, ask: &Ask, text: &str, fresh: bool) -> Result<Vec<Value>> {
    static KNOWN: LazyLock<Mutex<HashMap<String, (Instant, Rss)>>> = LazyLock::new(Default::default);
    let key = s.body.to_string();
    let known = || KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let kept = known().get(&key).filter(|(at, _)| !fresh && at.elapsed() < Duration::from_secs(7 * 86400)).map(|(_, r)| *r);
    let reader = match kept {
        Some(reader) => reader,
        None => {
            let reader = recognise(s, ask, text)?;
            known().insert(key, (Instant::now(), reader));
            reader
        }
    };
    reader.read(ask, text)
}
const EZRSS: Rss = Rss { guid_info: true, enclosure: true, seeds: "seeds", hash: "infoHash", size: "contentLength", magnet: "magnetURI", ..PLAIN };
fn recognise(s: &Settings, ask: &Ask, text: &str) -> Result<Rss> {
    /// Anything smaller is not the size of a video.
    const LEAST: u64 = 2 << 20;
    let zero = s.on("allowZeroSize");
    let sized = |rows: &[Value]| {
        ensure!(zero || rows.iter().all(|r| r["bytes"] != 0), "Feed doesn't contain the release content size.");
        ensure!(rows.iter().all(|r| r["bytes"] == 0 || r["bytes"].as_u64() >= Some(LEAST)), "Size of one more releases lower than 2 MB, feed must contain release content size.");
        Ok(())
    };
    let read = |reader: &Rss| {
        let rows = reader.read(ask, text)?;
        ensure!(!rows.is_empty(), "Empty feed, cannot check if feed is parsable.");
        ensure!(rows.iter().all(|r| r["title"] != ""), "Feed contains releases without title.");
        ensure!(rows.iter().all(|r| r["url"].as_str().is_some_and(valid)), "Failed to find a valid download url in the feed.");
        let ids: Vec<_> = rows.iter().filter_map(|r| r["guid"].as_str()).collect();
        ensure!(ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len(), "Feed contains releases with same guid, rejecting malformed rss feed.");
        Ok(rows)
    };
    if text.contains("http://xmlns.ezrss.it/0.1/") {
        let rows = read(&EZRSS);
        if let Ok([only]) = rows.as_deref() {
            ensure!(only["title"] != "No items exist - Try again later", "No results were found");
        }
        if rows.is_ok_and(|rows| sized(&rows).is_ok()) {
            return Ok(EZRSS);
        }
    }
    let mut reader = Rss { enclosure: first_has_enclosure(text), enclosure_size: true, seeds_text: true, ..PLAIN };
    let rows = read(&reader)?;
    reader.seeds_text = rows.iter().any(|r| r["seeders"].is_u64());
    let good = |r: &Value| r["bytes"].as_u64() >= Some(LEAST);
    if rows.iter().all(good) {
        return Ok(reader);
    }
    reader.enclosure_size = false;
    for name in ["size", "Size"] {
        reader.size = name;
        if read(&reader)?.iter().all(good) {
            return Ok(reader);
        }
    }
    reader.size = "";
    reader.size_text = true;
    let rows = read(&reader)?;
    if rows.iter().filter(|r| good(r)).count() > rows.len() / 2 {
        return Ok(reader);
    }
    reader.size_text = false;
    sized(&read(&reader)?)?;
    Ok(reader)
}
fn first_has_enclosure(text: &str) -> bool {
    let item = text.split("<item").nth(1).unwrap_or_default();
    item.split("</item>").next().unwrap_or_default().contains("<enclosure")
}
fn answer(s: &Settings, ask: &Ask, text: &str, fresh: bool) -> Result<Vec<Value>> {
    match s.kind.id {
        "Nyaa" => Rss { guid_info: true, size: "size", hash: "infoHash", peers: "leechers", sum: true, seeds: "seeders", ..PLAIN }.read(ask, text),
        "TorrentRssIndexer" => any_feed(s, ask, text, fresh),
        "IPTorrents" => Rss { size_text: true, ..PLAIN }.read(ask, text),
        "Torrentleech" => Rss { guid_info: true, seeds_text: true, ..PLAIN }.read(ask, text),
        "Fanzub" => Rss { enclosure: true, enclosure_size: true, usenet: true, ..PLAIN }.read(ask, text),
        _ => records(s, ask, text),
    }
}

/// Wait between two requests to the same tracker.
fn pace(s: &Settings) {
    wait_for(&host(s.base()), s.kind.gap());
}
pub fn host(url: &str) -> String {
    url.split(['/', '?', '#']).nth(2).unwrap_or_default().to_lowercase()
}
pub fn wait_for(host: &str, seconds: u64) {
    static LAST: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
    let gap = Duration::from_secs(seconds);
    let now = Instant::now();
    let turn = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let turn = last.get(host).map_or(now, |t| (*t + gap).max(now));
        last.insert(host.to_owned(), turn);
        turn
    };
    std::thread::sleep(turn - now);
}
fn fetch(s: &Settings, port: Option<u16>, ask: &Ask, fresh: bool) -> Result<Vec<Value>> {
    pace(s);
    let data = indexer::send(port, ask)?;
    answer(s, ask, &String::from_utf8_lossy(&data), fresh)
}
/// Whether a feed check has reached what it saw last time, or a search has results enough.
pub fn enough(recent: bool, last: Option<&Last>, rows: &[Value], count: usize) -> bool {
    const MOST: usize = 1000;
    if !recent {
        return count >= MOST;
    }
    let Some(last) = last else { return true };
    let oldest = rows.iter().filter_map(|r| r["stamp"].as_i64()).min().unwrap_or(0);
    let day_ago = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) - 86400;
    oldest < last.stamp || rows.iter().any(|r| r["url"] == last.url.as_str()) || count >= MOST && oldest < day_ago
}
/// Every release found, and the failure that ended the search early, if one did.
pub fn run(source: &Source, s: &Settings, all: &[Criteria]) -> (Vec<Value>, Option<anyhow::Error>) {
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    for c in all {
        for tier in plan(s, c) {
            let before = out.len();
            for first in tier {
                let mut next = Some(first.clone());
                let (mut page, mut count) = (0, 0);
                while let Some(ask) = next.take() {
                    if source.budget.take().is_err() {
                        return (out, None);
                    }
                    let rows = match fetch(s, source.port, &ask, false) {
                        Ok(rows) => rows,
                        Err(e) => return (out, Some(e)),
                    };
                    count += rows.len();
                    page += 1;
                    if rows.len() >= PAGE && !enough(c.want == Want::Recent, s.last.as_ref(), &rows, count) {
                        next = page_of(s, &first, page);
                    }
                    out.extend(rows.into_iter().filter_map(|mut item| {
                        let url = item["url"].as_str().filter(|u| valid(u))?.to_owned();
                        let key = item["guid"].as_str().map_or(url, str::to_owned);
                        if !seen.insert(key) {
                            return None;
                        }
                        let title = item["title"].as_str()?.to_owned();
                        item["source"] = json!(source.name);
                        item["quality"] = json!(library::parse(&title).2);
                        item["protocol"] = json!(if s.kind.usenet { "usenet" } else { "torrent" });
                        Some(item)
                    }));
                }
            }
            if out.len() > before {
                break;
            }
        }
    }
    (out, None)
}
/// Ask for the newest releases with settings that may not be saved yet.
pub fn test(db: &Connection, id: Option<i64>, kind: &'static Kind, tv: bool, v: &Value) -> Result<()> {
    let name = id.map(|id| indexer::name_for(db, id)).transpose()?;
    let old = name.as_deref().map(|n| settings(db, n)).transpose()?.flatten();
    let s = Settings::read(kind, tv, &v["fields"], old.as_ref())?;
    let port = name.as_deref().map(|n| indexer_proxy::port(db, n)).transpose()?.flatten();
    outbound::settings_saved(&s.endpoint())?;
    check(&s, port)?;
    if let Some(name) = name {
        db.execute("UPDATE indexer_policy SET fail_streak=0,retry_after=0 WHERE source=?", [name])?;
    }
    Ok(())
}
pub fn check(s: &Settings, port: Option<u16>) -> Result<usize> {
    let found = if s.kind.newznab() {
        let f = Fields::from([("cat".to_owned(), s.categories(false, true).unwrap_or_default())]);
        feed(&indexer::xml(port, &s.endpoint(), &f)?, "")?.len()
    } else {
        let ask = plan(s, &Criteria::typed("")).into_iter().flatten().next().context("No rss feed query available. This may be an issue with the indexer or your indexer category settings.")?;
        fetch(s, port, &ask, true)?.len()
    };
    ensure!(found > 0, EMPTY);
    Ok(found)
}

/// How a tracker's feed differs from plain RSS. Elements are found by name, whatever their namespace.
#[derive(Clone, Copy)]
struct Rss {
    /// The page of the release is in `guid`.
    guid_info: bool,
    /// The download is the enclosure instead of `link`.
    enclosure: bool,
    enclosure_size: bool,
    size_text: bool,
    seeds_text: bool,
    size: &'static str,
    seeds: &'static str,
    peers: &'static str,
    /// `peers` only counts those who are still downloading.
    sum: bool,
    hash: &'static str,
    magnet: &'static str,
    usenet: bool,
}
const PLAIN: Rss = Rss { guid_info: false, enclosure: false, enclosure_size: false, size_text: false, seeds_text: false, size: "", seeds: "", peers: "", sum: false, hash: "", magnet: "", usenet: false };
impl Rss {
    fn read(&self, ask: &Ask, text: &str) -> Result<Vec<Value>> {
        let text = entities(text);
        let options = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: 150000, ..Default::default() };
        let doc = roxmltree::Document::parse_with_options(&text, options).context("Indexer responded with something other than a feed")?;
        let channel = doc.root_element().children().find(|n| n.has_tag_name("channel"));
        channel.into_iter().flat_map(|c| c.children()).filter(|n| n.has_tag_name("item")).map(|item| self.item(ask, item)).collect()
    }
    fn item(&self, ask: &Ask, item: roxmltree::Node) -> Result<Value> {
        let own = |name: &str| item.children().find(|n| n.tag_name().name() == name).map(content).unwrap_or_default();
        let deep = |name: &str| {
            if name.is_empty() {
                return None;
            }
            item.descendants().find(|n| n.is_element() && n.tag_name().name() == name).map(content)
        };
        let about = own("description");
        let date = own("pubDate");
        ensure!(!date.is_empty(), "Rss feed must have a pubDate element with a valid publish date.");
        let enclosures: Vec<_> = item.children().filter(|n| n.tag_name().name() == "enclosure").collect();
        let enclosure = enclosures.iter().find(|n| self.usenet || n.attribute("type").is_some_and(|t| t.starts_with("application/x-bittorrent")));
        let link = if self.enclosure { enclosure.and_then(|n| n.attribute("url")).unwrap_or_default().to_owned() } else { own("link") };
        let mut url = absolute(&ask.url, &link);
        let magnet = deep(self.magnet).filter(|m| m.starts_with("magnet:"));
        if url.is_empty() {
            url = magnet.clone().unwrap_or_default();
        }
        let mut bytes = 0;
        if self.enclosure_size {
            bytes = enclosure.and_then(|n| n.attribute("length")?.trim().parse().ok()).unwrap_or(0);
        } else if self.size_text {
            bytes = size(&about);
        }
        if bytes == 0 {
            bytes = deep(self.size).map_or(0, |s| size(&s));
        }
        let whole = |s: Option<String>| s.and_then(|s| s.trim().parse::<u64>().ok());
        let (mut seeds, mut peers) = (None, None);
        if self.seeds_text {
            let (s, l, p) = (count(&about, "seeder"), count(&about, "leecher"), count(&about, "peer"));
            seeds = s.or_else(|| Some(p?.saturating_sub(l?)));
            peers = p.or_else(|| Some(s? + l?));
        }
        seeds = seeds.or_else(|| whole(deep(self.seeds)));
        peers = peers.or_else(|| Some(whole(deep(self.peers))? + if self.sum { seeds? } else { 0 }));
        let hash = deep(self.hash).or_else(|| torrent::magnet(magnet.as_deref().unwrap_or(&url)));
        let title = html(&own("title"));
        let guid = own("guid");
        Ok(json!({"title":if title.is_empty() { "Unknown".into() } else { title },"url":url,"guid":Some(&guid).filter(|g| !g.is_empty()),"info":if self.guid_info { absolute(&ask.url, &guid) } else { String::new() },"date":date,"bytes":bytes,"seeders":seeds,"peers":peers,"hash":hash,"flags":"","category":own("category")}))
    }
}
fn content(n: roxmltree::Node) -> String {
    n.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect::<String>().trim().to_owned()
}
/// A link as the feed gives it, which may be relative to the feed.
pub fn absolute(base: &str, link: &str) -> String {
    let link = link.trim().replace(' ', "%20");
    if link.is_empty() || link.starts_with("magnet:") || link.contains("://") {
        return link;
    }
    let Some((scheme, rest)) = base.split_once("://") else { return String::new() };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let host = rest.split('/').next().unwrap_or_default();
    if let Some(other) = link.strip_prefix("//") {
        format!("{scheme}://{other}")
    } else if link.starts_with('/') {
        format!("{scheme}://{host}{link}")
    } else {
        let folder = rest.rsplit_once('/').map_or(host, |(folder, _)| folder);
        format!("{scheme}://{folder}/{link}")
    }
}
/// The first size in a text, such as "1.3 GiB". Trackers write GB for binary sizes too.
fn size(text: &str) -> u64 {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)((?:\d+,)*\d+(?:\.\d{1,3})?)\W?([KMG])i?B").unwrap());
    let text = text.trim();
    if let Ok(n) = text.parse() {
        return n;
    }
    for c in SIZE.captures_iter(text) {
        let all = c.get(0).unwrap();
        let before = text[..all.start()].trim_end_matches(|c: char| c.is_ascii_digit());
        let after = text[all.end()..].chars().next();
        if before.ends_with('.') || after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '/')) {
            continue;
        }
        let power = match &c[2].to_ascii_lowercase()[..] {
            "k" => 1,
            "m" => 2,
            _ => 3,
        };
        return (c[1].replace(',', "").parse::<f64>().unwrap_or(0.) * 1024f64.powi(power)).round() as u64;
    }
    0
}
/// "Seeders: 5" or "5 seeders".
fn count(text: &str, what: &str) -> Option<u64> {
    let found = Regex::new(&format!(r"(?i){what}s?:\s+(\d+)|(\d+)\s+{what}s?")).ok()?.captures(text)?;
    found.get(1).or(found.get(2))?.as_str().parse().ok()
}
const LETTERS: &[(&str, char)] = &[
    ("nbsp", '\u{a0}'), ("eacute", 'é'), ("egrave", 'è'), ("ecirc", 'ê'), ("euml", 'ë'), ("agrave", 'à'), ("aacute", 'á'),
    ("acirc", 'â'), ("atilde", 'ã'), ("auml", 'ä'), ("aring", 'å'), ("aelig", 'æ'), ("ccedil", 'ç'), ("iacute", 'í'),
    ("icirc", 'î'), ("iuml", 'ï'), ("ntilde", 'ñ'), ("oacute", 'ó'), ("ocirc", 'ô'), ("otilde", 'õ'), ("ouml", 'ö'),
    ("oslash", 'ø'), ("uacute", 'ú'), ("ugrave", 'ù'), ("ucirc", 'û'), ("uuml", 'ü'), ("szlig", 'ß'), ("ndash", '–'),
    ("mdash", '—'), ("lsquo", '‘'), ("rsquo", '’'), ("ldquo", '“'), ("rdquo", '”'), ("hellip", '…'), ("bull", '•'),
    ("middot", '·'), ("copy", '©'), ("reg", '®'), ("trade", '™'), ("times", '×'), ("deg", '°'),
];
/// Feeds use names from HTML that XML doesn't know, and characters it doesn't allow.
fn entities(text: &str) -> String {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&([A-Za-z]+);").unwrap());
    let fixed = NAME.replace_all(text.trim_start_matches('\u{feff}').trim_start(), |c: &regex::Captures| {
        if matches!(&c[1], "amp" | "lt" | "gt" | "quot" | "apos") {
            return c[0].to_owned();
        }
        LETTERS.iter().find(|(name, _)| *name == &c[1]).map_or(String::new(), |(_, letter)| letter.to_string())
    });
    fixed.chars().filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r')).collect()
}
/// Titles are often escaped twice.
fn html(text: &str) -> String {
    if !text.contains('&') {
        return text.trim().to_owned();
    }
    let mut out = entities(text);
    for (name, letter) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&#039;", "'"), ("&amp;", "&")] {
        out = out.replace(name, letter);
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_and_counts_are_found_in_text() {
        assert_eq!(size("1536"), 1536);
        assert_eq!(size("Size: 1.5 GiB; 3 files"), 1610612736);
        assert_eq!(size("1,024.5 MB"), 1074266112);
        assert_eq!(size("Speed 5 MB/s, size 2 KB"), 2048);
        assert_eq!(size("nothing"), 0);
        let text = "Seeders: 12 / 3 leechers";
        assert_eq!((count(text, "seeder"), count(text, "leecher"), count(text, "peer")), (Some(12), Some(3), None));
    }
    #[test]
    fn links_are_completed_from_the_feed() {
        let base = "https://example.invalid/feed/rss?key=1";
        assert_eq!(absolute(base, "/get/1"), "https://example.invalid/get/1");
        assert_eq!(absolute(base, "get 1"), "https://example.invalid/feed/get%201");
        assert_eq!(absolute(base, "//other.invalid/1"), "https://other.invalid/1");
        assert_eq!(absolute(base, "magnet:?xt=urn:btih:1"), "magnet:?xt=urn:btih:1");
    }
    #[test]
    fn titles_are_cleaned_for_searching() {
        assert_eq!(clean("The Daily Dweebs"), "Daily+Dweebs");
        assert_eq!(clean("Caminandes: Llama & Friend's Café"), "Caminandes+Llama+and+Friends+Cafe");
        assert_eq!(html("Tom &amp;amp; Co&nbsp;"), "Tom &amp; Co");
    }
}
