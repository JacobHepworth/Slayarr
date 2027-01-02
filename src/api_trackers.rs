//! Trackers Prowlarr, Radarr and Sonarr support in code because they have an API or feed of their own.
use super::*;
use site::{Ask, Found, Source, factors, words};

pub enum Api {
    Btn,
    FileList,
    HdBits,
    Popcorn,
    Potato,
    /// A feed. The setting named here ends its address.
    Feed(&'static str),
    Nyaa,
    Fanzub,
    /// Gazelle sites: signing in with an account, or a key sent with this prefix.
    Gazelle(Option<&'static str>),
    Avistaz,
    SpeedApp,
    BeyondHd,
    Knaben,
    SubsPlease,
    TorrentDay,
}
pub struct Tracker {
    pub key: &'static str,
    pub name: &'static str,
    pub base: &'static str,
    pub fields: &'static [Field],
    api: Api,
    pub usenet: bool,
    /// The address is a feed's own, so it is kept exactly as entered.
    pub feed: bool,
}
/// Name, label, type and default.
type Field = (&'static str, &'static str, &'static str, &'static str);
const ACCOUNT: &[Field] = &[("username", "Username", "text", ""), ("password", "Password", "password", "")];
const KEY: &[Field] = &[("apiKey", "API key", "password", "")];
const PASSKEY: &[Field] = &[("username", "Username", "text", ""), ("passkey", "Passkey", "password", "")];
const PID: &[Field] = &[("username", "Username", "text", ""), ("password", "Password", "password", ""), ("pid", "PID", "password", "")];

const fn tracker(key: &'static str, name: &'static str, base: &'static str, fields: &'static [Field], api: Api) -> Tracker {
    Tracker { key, name, base, fields, api, usenet: false, feed: false }
}
pub const ALL: &[Tracker] = &[
    tracker("alpharatio", "AlphaRatio", "https://alpharatio.cc/", ACCOUNT, Api::Gazelle(None)),
    tracker("avistaz", "AvistaZ", "https://avistaz.to/", PID, Api::Avistaz),
    tracker("beyondhd", "BeyondHD", "https://beyond-hd.me/", &[("apiKey", "API key", "password", ""), ("rssKey", "RSS key", "password", "")], Api::BeyondHd),
    tracker("broadcasthenet", "BroadcasTheNet", "https://api.broadcasthe.net/", KEY, Api::Btn),
    tracker("brokenstones", "BrokenStones", "https://brokenstones.is/", ACCOUNT, Api::Gazelle(None)),
    tracker("cgpeers", "CGPeers", "https://cgpeers.to/", ACCOUNT, Api::Gazelle(None)),
    tracker("cinemaz", "CinemaZ", "https://cinemaz.to/", PID, Api::Avistaz),
    tracker("dicmusic", "DICMusic", "https://dicmusic.com/", ACCOUNT, Api::Gazelle(None)),
    tracker("exoticaz", "ExoticaZ", "https://exoticaz.to/", PID, Api::Avistaz),
    Tracker { usenet: true, feed: true, ..tracker("fanzub", "Fanzub", "http://fanzub.com/rss/", &[], Api::Fanzub) },
    tracker("filelist", "FileList", "https://filelist.io/", &[("username", "Username", "text", ""), ("passkey", "Passkey", "password", ""), ("categories", "Categories", "text", "1,4,19,6,20,26,21,23,27,24,15")], Api::FileList),
    tracker("greatposterwall", "GreatPosterWall", "https://greatposterwall.com/", ACCOUNT, Api::Gazelle(None)),
    tracker("hdbits", "HDBits", "https://hdbits.org/", PASSKEY, Api::HdBits),
    Tracker { feed: true, ..tracker("iptorrents", "IPTorrents", "", &[], Api::Feed("")) },
    tracker("knaben", "Knaben", "https://api.knaben.org/v1/", &[], Api::Knaben),
    tracker("libble", "Libble", "https://libble.me/", ACCOUNT, Api::Gazelle(None)),
    tracker("nyaa", "Nyaa", "https://nyaa.si/", &[("additionalParameters", "Additional parameters", "text", "&cats=1_0&filter=1")], Api::Nyaa),
    tracker("orpheus", "Orpheus", "https://orpheus.network/", KEY, Api::Gazelle(Some("token "))),
    tracker("passthepopcorn", "PassThePopcorn", "https://passthepopcorn.me/", &[("apiUser", "API user", "text", ""), ("apiKey", "API key", "password", "")], Api::Popcorn),
    tracker("privatehd", "PrivateHD", "https://privatehd.to/", PID, Api::Avistaz),
    tracker("redacted", "Redacted", "https://redacted.sh/", KEY, Api::Gazelle(Some(""))),
    tracker("secretcinema", "Secret Cinema", "https://secret-cinema.pw/", ACCOUNT, Api::Gazelle(None)),
    tracker("speedapp", "SpeedApp", "https://speedapp.io/", &[("username", "Email", "text", ""), ("password", "Password", "password", "")], Api::SpeedApp),
    tracker("subsplease", "SubsPlease", "https://subsplease.org/", &[], Api::SubsPlease),
    tracker("torrentday", "TorrentDay", "https://torrentday.com/", &[("cookie", "Cookie", "password", "")], Api::TorrentDay),
    tracker("torrentleech", "TorrentLeech (RSS)", "http://rss.torrentleech.org/", KEY, Api::Feed("apiKey")),
    Tracker { feed: true, ..tracker("torrentpotato", "TorrentPotato", "http://127.0.0.1/", &[("user", "Username", "text", ""), ("passkey", "Passkey", "password", "")], Api::Potato) },
    Tracker { feed: true, ..tracker("torrentrss", "Torrent RSS Feed", "", &[("cookie", "Cookie", "password", "")], Api::Feed("")) },
];
pub fn find(key: &str) -> Result<&'static Tracker> {
    ALL.iter().find(|t| t.key.eq_ignore_ascii_case(key) || t.name.eq_ignore_ascii_case(key)).context("Unknown indexer type")
}
/// Results per page, for trackers that can be asked for the next one.
pub fn page_size(t: &Tracker) -> usize {
    match t.api {
        Api::Btn | Api::HdBits | Api::SpeedApp | Api::BeyondHd | Api::Knaben => 100,
        Api::Avistaz => 50,
        _ => 0,
    }
}
pub fn caps(t: &Tracker) -> Value {
    let mut tv = vec!["q", "season", "ep"];
    let mut movie = vec!["q"];
    match t.api {
        Api::Btn => tv.push("tvdbid"),
        Api::HdBits => {
            tv.push("tvdbid");
            movie.push("imdbid");
        }
        Api::FileList => {
            tv.push("imdbid");
            movie.push("imdbid");
        }
        Api::Popcorn | Api::Potato => movie.push("imdbid"),
        _ => (),
    }
    json!({
        "modes":{"search":["q"],"tv-search":tv,"movie-search":movie},
        "categories":[{"id":2000,"name":"Movies"},{"id":5000,"name":"TV"}],
    })
}
fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().map(|n| n as u64)).or_else(|| v.as_str()?.trim().parse().ok())
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
/// Sites say yes as true, 1 or "yes".
fn yes(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes"),
        _ => false,
    }
}
fn form(fields: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
}
fn need(s: &Source, keys: &[&str]) -> Result<()> {
    ensure!(keys.iter().all(|k| !s.text(k).is_empty()), "Complete the settings of {} first", s.name);
    Ok(())
}
fn header(name: &str, value: impl Into<String>) -> (String, String) {
    (name.into(), value.into())
}
/// What each request has to carry, signing in first where that is needed.
pub fn headers(s: &Source, t: &Tracker) -> Result<Vec<(String, String)>> {
    let json = header("Accept", "application/json");
    Ok(match &t.api {
        Api::Popcorn => {
            need(s, &["apiUser", "apiKey"])?;
            vec![header("ApiUser", s.text("apiUser")), header("ApiKey", s.text("apiKey"))]
        }
        Api::Gazelle(Some(prefix)) => {
            need(s, &["apiKey"])?;
            vec![header("Authorization", format!("{prefix}{}", s.text("apiKey")))]
        }
        Api::Gazelle(None) => {
            if s.cookies().is_empty() {
                sign_in(s)?;
            }
            vec![]
        }
        // The token is kept with the session, so that a sign-in serves many requests.
        Api::Avistaz | Api::SpeedApp => {
            let own = || s.cookies().into_iter().find(|(k, _)| k == "slayarr_token").map(|(_, v)| v);
            let until = s.cookies().into_iter().find(|(k, _)| k == "slayarr_until").and_then(|(_, v)| v.parse::<i64>().ok());
            let own = || own().filter(|_| until.is_some_and(|t| t > dates::now()));
            let token = match own() {
                Some(token) => token,
                None => {
                    need(s, &["username", "password"])?;
                    let (path, body, kind) = if matches!(t.api, Api::Avistaz) {
                        need(s, &["pid"])?;
                        ("api/v1/jackett/auth", form(&[("username", s.text("username")), ("password", s.text("password")), ("pid", s.text("pid"))]), "application/x-www-form-urlencoded")
                    } else {
                        ("api/login", json!({"username":s.text("username"),"password":s.text("password")}).to_string(), "application/json")
                    };
                    let reply = s.send(&Ask {
                        headers: vec![json.clone(), header("Content-Type", kind)],
                        body: Some(body),
                        ..Ask::get(&format!("{}{path}", s.base))
                    })?;
                    let answer = reply.json()?;
                    let token = text(&answer["token"]);
                    let lasts = number(&answer["expiry"]).unwrap_or(3600).clamp(120, 86400) as i64 - 60;
                    ensure!(!token.is_empty(), "Sign-in failed for {}. Check the account.", s.name);
                    s.set_cookies(&format!("slayarr_token={token}; slayarr_until={}", dates::now() + lasts))?;
                    token
                }
            };
            vec![json, header("Authorization", format!("Bearer {token}"))]
        }
        Api::TorrentDay | Api::Feed(_) if !s.text("cookie").is_empty() => {
            s.set_cookies(s.text("cookie"))?;
            vec![]
        }
        _ => vec![],
    })
}
fn sign_in(s: &Source) -> Result<()> {
    need(s, &["username", "password"])?;
    let body = form(&[("username", s.text("username")), ("password", s.text("password")), ("keeplogged", "1"), ("login", "Log in")]);
    let reply = s.send(&Ask { body: Some(body), follow: false, ..Ask::get(&format!("{}login.php", s.base)) })?;
    let refused = reply.redirect().is_none_or(|to| to.contains("login"));
    if refused {
        site::sign_out(&s.name);
        bail!("Sign-in failed for {}. Check the account.", s.name);
    }
    logs::later(format!("Signed in to {}", s.name));
    Ok(())
}
/// What to look for besides the words.
struct Want {
    /// With its letters, as in "tt1254207".
    imdb: Option<String>,
    tvdb: Option<i64>,
    season: Option<String>,
    ep: Option<String>,
    offset: usize,
}
impl Want {
    fn new(f: &Fields) -> Self {
        let get = |k: &str| f.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
        Self {
            imdb: get("imdbid").map(|s| format!("tt{}", s.trim_start_matches("tt"))),
            tvdb: get("tvdbid").and_then(|s| s.parse().ok()),
            season: get("season").map(str::to_owned),
            ep: get("ep").map(str::to_owned),
            offset: get("offset").and_then(|n| n.parse().ok()).unwrap_or(0),
        }
    }
    /// Series that air daily are asked for by year and "month/day".
    fn daily(&self) -> bool {
        self.ep.as_deref().is_some_and(|e| e.contains('/'))
    }
}
pub fn search(s: &Source, t: &Tracker, f: &Fields) -> Result<(Vec<Value>, bool)> {
    let want = Want::new(f);
    let q = words(&format!("{} {}", f.get("q").map_or("", String::as_str), site::episode(f)));
    // Feeds only list what is new.
    if matches!(t.api, Api::Feed(_)) && !q.is_empty() {
        return Ok((vec![], false));
    }
    let result = ask(s, t, &q, &want);
    let found = match result {
        // A session may have ended. Sign in once more, unless the tracker refused.
        Err(e) if matches!(t.api, Api::Gazelle(None) | Api::Avistaz | Api::SpeedApp) && !s.cookies().is_empty() && !e.is::<outbound::Refused>() && !e.is::<limits::Reached>() => {
            site::sign_out(&s.name);
            ask(s, t, &q, &want)?
        }
        other => other?,
    };
    let size = page_size(t);
    let full = size > 0 && found.len() >= size;
    Ok((found.into_iter().filter_map(|r| r.row(s)).collect(), full))
}
fn ask(s: &Source, t: &Tracker, q: &str, want: &Want) -> Result<Vec<Found>> {
    let base = s.base.as_str();
    let mut headers = headers(s, t)?;
    let get = |url: String, headers: Vec<(String, String)>| {
        s.budget.take()?;
        s.send(&Ask { headers, ..Ask::get(&url) })
    };
    let post = |url: String, mut headers: Vec<(String, String)>, body: Value| {
        headers.extend([header("Content-Type", "application/json"), header("Accept", "application/json")]);
        s.budget.take()?;
        s.send(&Ask { headers, body: Some(body.to_string()), ..Ask::get(&url) })?.json()
    };
    let rows = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let date = |v: &Value| dates::any(&text(v));
    let mut out = vec![];
    let page = want.offset / page_size(t).max(1);
    match &t.api {
        Api::Btn => {
            need(s, &["apiKey"])?;
            let two = |v: &str| v.parse::<u32>().map_or(v.to_owned(), |n| format!("{n:02}"));
            let terms = match (want.tvdb, want.season.as_deref(), want.ep.as_deref()) {
                (Some(id), Some(_), Some(_)) if want.daily() => vec![json!({"tvdb":id.to_string(),"category":"Episode","name":q})],
                (Some(id), Some(season), Some(ep)) => {
                    let mark = if ep.parse::<u32>().is_ok_and(|n| n < 100) { "%" } else { "" };
                    vec![json!({"tvdb":id.to_string(),"category":"Episode","name":format!("S{}%E{mark}{}%", two(season), two(ep))})]
                }
                (Some(id), Some(season), None) => vec![
                    json!({"tvdb":id.to_string(),"category":"Season","name":format!("Season {season}%")}),
                    json!({"tvdb":id.to_string(),"category":"Episode","name":format!("S{}E%", two(season))}),
                ],
                (Some(id), ..) => vec![json!({"tvdb":id.to_string()})],
                _ if q.is_empty() => vec![json!({"age":"<=86400"})],
                _ => vec![json!({"search":q.replace(' ', "%")})],
            };
            let mut found = vec![];
            for terms in terms {
                let v = post(base.into(), headers.clone(), json!({"jsonrpc":"2.0","id":"slayarr","method":"getTorrents","params":[s.text("apiKey"), terms, 100, want.offset]}))?;
                ensure!(v["error"].is_null(), "{} returned an error: {}", s.name, text(&v["error"]["message"]));
                found.extend(v["result"]["torrents"].as_object().into_iter().flat_map(|o| o.values().cloned()));
            }
            for r in found {
                let mut flags = vec!["freeleech"];
                match text(&r["Origin"]).to_ascii_uppercase().as_str() {
                    "INTERNAL" => flags.push("internal"),
                    "SCENE" => flags.push("scene"),
                    _ => (),
                }
                out.push(Found {
                    title: text(&r["ReleaseName"]).replace('\\', ""),
                    url: text(&r["DownloadURL"]).replacen("http://", "https://", 1),
                    size: number(&r["Size"]).unwrap_or(0),
                    seeders: number(&r["Seeders"]),
                    leechers: number(&r["Leechers"]),
                    date: number(&r["Time"]).map(|n| n as i64),
                    flags,
                    category: "5000".into(),
                    ..Found::default()
                });
            }
        }
        Api::FileList => {
            need(s, &["username", "passkey"])?;
            let (user, key) = (s.text("username"), s.text("passkey"));
            let mut url = format!("{base}api.php?{}", form(&[("action", if q.is_empty() { "latest-torrents" } else { "search-torrents" }), ("category", s.text("categories"))]));
            if let Some(id) = &want.imdb {
                // Dates can't be asked for by ID. The search is then repeated by name.
                if want.daily() {
                    return Ok(out);
                }
                url += &format!("&{}", form(&[("type", "imdb"), ("query", id)]));
                for (key, value) in [("season", &want.season), ("episode", &want.ep)] {
                    if let Some(value) = value {
                        url += &format!("&{}", form(&[(key, value)]));
                    }
                }
            } else if !q.is_empty() {
                url += &format!("&{}", form(&[("type", "name"), ("query", q)]));
            }
            headers.push(header("Accept", "application/json"));
            headers.push(header("Authorization", format!("Basic {}", http::base64(format!("{user}:{key}").as_bytes()))));
            for r in rows(&get(url, headers)?.json()?) {
                let mut flags = vec![];
                if yes(&r["freeleech"]) {
                    flags.push("freeleech");
                }
                if yes(&r["internal"]) {
                    flags.push("internal");
                }
                out.push(Found {
                    title: text(&r["name"]),
                    url: format!("{base}download.php?{}", form(&[("id", &text(&r["id"])), ("passkey", key)])),
                    size: number(&r["size"]).unwrap_or(0),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["leechers"]),
                    date: date(&r["upload_date"]),
                    flags,
                    category: text(&r["category"]),
                    ..Found::default()
                });
            }
        }
        Api::HdBits => {
            need(s, &["username", "passkey"])?;
            let mut body = json!({"username":s.text("username"),"passkey":s.text("passkey"),"limit":100});
            if page > 0 {
                body["page"] = json!(page);
            }
            if let Some(id) = want.tvdb {
                body["tvdb"] = json!({"id":id});
                if want.daily() {
                    body["search"] = json!(q.replace('.', "-"));
                } else {
                    for (key, value) in [("season", &want.season), ("episode", &want.ep)] {
                        if let Some(n) = value.as_deref().and_then(|v| v.parse::<u32>().ok()) {
                            body["tvdb"][key] = json!(n);
                        }
                    }
                }
            } else if let Some(id) = want.imdb.as_deref().and_then(|v| v.strip_prefix("tt")?.parse::<u64>().ok()) {
                body["imdb"] = json!({"id":id});
            } else if !q.is_empty() {
                body["search"] = json!(q);
            }
            let v = post(format!("{base}api/torrents"), headers, body)?;
            ensure!(v["status"] == 0, "{} returned an error: {}", s.name, text(&v["message"]));
            for r in rows(&v["data"]) {
                let mut flags = vec![];
                if yes(&r["freeleech"]) {
                    flags.push("freeleech");
                }
                if r["type_origin"] == 1 {
                    flags.push("internal");
                }
                out.push(Found {
                    title: text(&r["name"]),
                    url: format!("{base}download.php?{}", form(&[("id", &text(&r["id"])), ("passkey", s.text("passkey"))])),
                    size: number(&r["size"]).unwrap_or(0),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["leechers"]),
                    date: number(&r["utadded"]).map(|n| n as i64).or_else(|| date(&r["added"])),
                    flags,
                    ..Found::default()
                });
            }
        }
        Api::Popcorn => {
            headers.push(header("Accept", "application/json"));
            let url = format!("{base}torrents.php?action=advanced&json=noredirect&grouping=0&order_by=time&order_way=desc&{}", form(&[("searchstr", want.imdb.as_deref().unwrap_or(q))]));
            for movie in rows(&get(url, headers)?.json()?["Movies"]) {
                for r in rows(&movie["Torrents"]) {
                    let mut flags = vec![];
                    for (key, flag) in [("GoldenPopcorn", "golden"), ("Checked", "approved"), ("Scene", "scene")] {
                        if yes(&r[key]) {
                            flags.push(flag);
                        }
                    }
                    match text(&r["FreeleechType"]).to_ascii_uppercase().as_str() {
                        "FREELEECH" | "NEUTRAL LEECH" => flags.push("freeleech"),
                        "HALF LEECH" => flags.push("halfleech"),
                        _ => (),
                    }
                    out.push(Found {
                        title: text(&r["ReleaseName"]),
                        url: format!("{base}torrents.php?action=download&id={}", text(&r["Id"])),
                        size: number(&r["Size"]).unwrap_or(0),
                        seeders: number(&r["Seeders"]),
                        leechers: number(&r["Leechers"]),
                        date: date(&r["UploadTime"]),
                        flags,
                        category: "2000".into(),
                        ..Found::default()
                    });
                }
            }
        }
        Api::Potato => {
            headers.push(header("Accept", "application/json"));
            let sep = if base.contains('?') { '&' } else { '?' };
            let url = format!("{base}{sep}{}", form(&[("passkey", s.text("passkey")), ("user", s.text("user")), match &want.imdb {
                Some(id) => ("imdbid", id),
                None => ("search", if q.is_empty() { "-" } else { q }),
            }]));
            for r in rows(&get(url, headers)?.json()?["results"]) {
                out.push(Found {
                    title: text(&r["release_name"]),
                    url: text(&r["download_url"]),
                    size: number(&r["size"]).unwrap_or(0).saturating_mul(1_000_000),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["leechers"]),
                    date: date(&r["publish_date"]),
                    category: "2000".into(),
                    ..Found::default()
                });
            }
        }
        Api::Feed(key) => {
            let url = if key.is_empty() {
                base.to_owned()
            } else {
                need(s, &[key])?;
                format!("{base}{}", s.text(key))
            };
            out = feed(&get(url, headers)?.text(), false)?;
        }
        Api::Nyaa => {
            let mut url = format!("{base}?page=rss{}", s.text("additionalParameters"));
            if !q.is_empty() {
                url += &format!("&{}", form(&[("term", q)]));
            }
            out = feed(&get(url, headers)?.text(), false)?;
        }
        Api::Fanzub => {
            let mut url = format!("{base}?cat=anime&max=100");
            if !q.is_empty() {
                url += &format!("&{}", form(&[("q", q)]));
            }
            out = feed(&get(url, headers)?.text(), true)?;
        }
        Api::Gazelle(key) => {
            headers.push(header("Accept", "application/json"));
            let v = get(format!("{base}ajax.php?action=browse&order_by=time&order_way=desc&{}", form(&[("searchstr", q)])), headers)?.json()?;
            ensure!(v["status"] == "success", "{} returned an error: {}", s.name, text(&v["error"]));
            let page = if key.is_some() { "ajax.php" } else { "torrents.php" };
            for group in rows(&v["response"]["results"]) {
                let mut name = dom::html(&text(&group["groupName"])).text(0);
                let artist = dom::html(&text(&group["artist"])).text(0);
                if !artist.is_empty() {
                    name = format!("{artist} - {name}");
                }
                if let Some(year) = number(&group["groupYear"]).filter(|n| *n > 0) {
                    name += &format!(" ({year})");
                }
                // Sites without several versions of a title list the torrent itself.
                let versions = group["torrents"].as_array().cloned().unwrap_or_else(|| vec![group.clone()]);
                for r in versions {
                    let detail = ["format", "encoding", "media", "codec", "source", "resolution", "container"]
                        .iter()
                        .map(|k| text(&r[*k]))
                        .filter(|v| !v.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let own = text(&r["fileName"]);
                    let free = ["isFreeleech", "isNeutralLeech", "isPersonalFreeleech"].iter().any(|k| yes(&r[*k]));
                    out.push(Found {
                        title: if own.is_empty() { format!("{name} {detail}") } else { own },
                        url: format!("{base}{page}?action=download&id={}", text(&r["torrentId"])),
                        size: number(&r["size"]).unwrap_or(0),
                        seeders: number(&r["seeders"]),
                        leechers: number(&r["leechers"]),
                        date: date(&r["time"]).or_else(|| date(&group["groupTime"])),
                        flags: if free { vec!["freeleech"] } else { vec![] },
                        category: text(&group["category"]),
                        ..Found::default()
                    });
                }
            }
        }
        Api::Avistaz => {
            let url = format!("{base}api/v1/jackett/torrents?in=1&type=0&limit=50&page={}&{}", page + 1, form(&[("search", q)]));
            for r in rows(&get(url, headers)?.json()?["data"]) {
                out.push(Found {
                    title: text(&r["file_name"]),
                    url: text(&r["download"]),
                    size: number(&r["file_size"]).unwrap_or(0),
                    seeders: number(&r["seed"]),
                    leechers: number(&r["leech"]),
                    date: date(&r["created_at"]),
                    flags: factors(r["download_multiply"].as_f64(), r["upload_multiply"].as_f64()),
                    ..Found::default()
                });
            }
        }
        Api::SpeedApp => {
            let url = format!("{base}api/torrent?itemsPerPage=100&page={}&sort=torrent.createdAt&direction=desc&{}", page + 1, form(&[("search", q)]));
            for r in rows(&get(url, headers)?.json()?) {
                out.push(Found {
                    title: text(&r["name"]),
                    url: format!("{base}api/torrent/{}/download", text(&r["id"])),
                    size: number(&r["size"]).unwrap_or(0),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["leechers"]),
                    date: date(&r["created_at"]),
                    flags: factors(r["download_volume_factor"].as_f64(), r["upload_volume_factor"].as_f64()),
                    category: text(&r["category"]["name"]),
                    ..Found::default()
                });
            }
        }
        Api::BeyondHd => {
            need(s, &["apiKey", "rssKey"])?;
            let mut body = json!({"action":"search","rsskey":s.text("rssKey"),"page":page + 1});
            if !q.is_empty() {
                body["search"] = json!(q);
            }
            let v = post(format!("{base}api/torrents/{}", s.text("apiKey")), headers, body)?;
            ensure!(v["success"] != false && v["status_code"] != 0, "{} returned an error: {}", s.name, text(&v["status_message"]));
            for r in rows(&v["results"]) {
                let mut flags = factors(if yes(&r["freeleech"]) || yes(&r["limited"]) { Some(0.) } else if yes(&r["promo50"]) { Some(0.5) } else { None }, None);
                if yes(&r["internal"]) {
                    flags.push("internal");
                }
                out.push(Found {
                    title: text(&r["name"]),
                    url: text(&r["download_url"]),
                    size: number(&r["size"]).unwrap_or(0),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["leechers"]),
                    date: date(&r["created_at"]),
                    flags,
                    category: text(&r["category"]),
                    ..Found::default()
                });
            }
        }
        Api::Knaben => {
            let mut body = json!({"order_by":"date","order_direction":"desc","from":want.offset,"size":100,"hide_unsafe":true});
            if !q.is_empty() {
                body["search_type"] = json!("100%");
                body["search_field"] = json!("title");
                body["query"] = json!(q);
            }
            for r in rows(&post(base.trim_end_matches('/').to_owned(), headers, body)?["hits"]) {
                let link = text(&r["link"]);
                out.push(Found {
                    title: text(&r["title"]),
                    url: if link.is_empty() { text(&r["magnetUrl"]) } else { link },
                    size: number(&r["bytes"]).unwrap_or(0),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["peers"]),
                    date: date(&r["date"]),
                    category: text(&r["category"]),
                    ..Found::default()
                });
            }
        }
        Api::SubsPlease => {
            let url = if q.is_empty() {
                format!("{base}api/?f=latest&tz=UTC")
            } else {
                format!("{base}api/?f=search&tz=UTC&{}", form(&[("s", q)]))
            };
            let v = get(url, headers)?.json()?;
            for r in v.as_object().into_iter().flat_map(|o| o.values()) {
                for d in rows(&r["downloads"]) {
                    let magnet = text(&d["magnet"]);
                    let size = magnet.split('&').find_map(|p| p.strip_prefix("xl=")).and_then(|n| n.parse().ok());
                    out.push(Found {
                        title: format!("[SubsPlease] {} - {} ({}p)", text(&r["show"]), text(&r["episode"]), text(&d["res"])),
                        url: magnet,
                        size: size.unwrap_or(0),
                        date: date(&r["release_date"]),
                        category: "5070".into(),
                        ..Found::default()
                    });
                }
            }
        }
        Api::TorrentDay => {
            need(s, &["cookie"])?;
            let films_and_series = "96;25;11;5;3;21;22;44;13;29;28;27;14;24;26;7;34;2;31;33;46;82";
            for r in rows(&get(format!("{base}t.json?{films_and_series};{}", form(&[("q", q)])), headers)?.json()?) {
                let id = text(&r["t"]);
                out.push(Found {
                    title: text(&r["name"]),
                    url: format!("{base}download.php/{id}/{id}.torrent"),
                    size: number(&r["size"]).unwrap_or(0),
                    seeders: number(&r["seeders"]),
                    leechers: number(&r["leechers"]),
                    date: number(&r["ctime"]).map(|n| n as i64),
                    flags: factors(r["download-multiplier"].as_f64(), None),
                    category: text(&r["c"]),
                    ..Found::default()
                });
            }
        }
    }
    Ok(out)
}
/// Feeds put size and seeders in different places: the enclosure, elements of their own or the description.
fn feed(xml: &str, usenet: bool) -> Result<Vec<Found>> {
    let dom = dom::xml(xml).context("The feed is not readable. Check its address and your account.")?;
    let size = regex::Regex::new(r"(?i)\b(\d+(?:[.,]\d+)*\s*[KMGT]i?B)\b")?;
    let people = |word: &str| regex::Regex::new(&format!(r"(?i){word}\D{{0,3}}(\d+)|(\d+)\s+{word}"));
    let (seeds, leeches) = (people("seed(?:er)?s?")?, people("(?:leech(?:er)?|peer)s?")?);
    let mut out = vec![];
    for item in dom.select(0, &dom::Selector::new("item")?) {
        let own = |name: &str| dom.children(item).find(|n| dom.name(*n).eq_ignore_ascii_case(name));
        let field = |name: &str| own(name).map(|n| dom.text(n).trim().to_owned()).unwrap_or_default();
        let enclosure = |name: &str| own("enclosure").and_then(|n| dom.attr(n, name)).unwrap_or_default().to_owned();
        let about = field("description");
        let count = |name: &str, re: &regex::Regex| {
            field(name).parse().ok().or_else(|| {
                let c = re.captures(&about)?;
                c.get(1).or(c.get(2))?.as_str().parse().ok()
            })
        };
        let mut bytes = [enclosure("length"), field("contentLength")].iter().find_map(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if bytes == 0 {
            let written = [field("size"), about.clone()];
            bytes = written
                .iter()
                .find_map(|v| v.parse().ok().or_else(|| size.captures(v).map(|c| site::bytes(&c[1]))))
                .unwrap_or(0);
        }
        let link = [enclosure("url"), field("link"), field("magnetURI")].into_iter().find(|u| valid(u)).unwrap_or_default();
        out.push(Found {
            title: field("title"),
            url: link,
            size: bytes,
            seeders: count("seeders", &seeds),
            leechers: count("leechers", &leeches),
            date: dates::any(&field("pubDate")),
            category: field("category"),
            usenet,
            ..Found::default()
        });
    }
    Ok(out)
}
