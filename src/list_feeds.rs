//! Import lists read from an address: RSS feeds, JSON files and CouchPotato.
use super::*;
use fields::Input::{Flag, Key, Number, Pick, Text, Url};
use fields::{Field, Settings, field};
use list_kinds::{Item, Kind, PLAIN, Reach};
use std::{sync::{LazyLock, Mutex}, time::Instant};

const PLEX_FEED: Kind = Kind {
    name: "PlexRssImport",
    title: "Plex Watchlist RSS",
    group: ("plex", 3),
    minutes: 360,
    fields: &[field("url", "URL", Url).needed().help("The feed address that Plex shows in the settings of your watchlist")],
    address: |s| Some(s.text("url")),
    ..PLAIN
};
const LINK: Field = field("link", "RSS link", Url).needed();
pub const KINDS: &[Kind] = &[
    Kind {
        name: "RSSImport",
        title: "RSS List",
        app: "radarr",
        group: ("advanced", 6),
        minutes: 720,
        fields: &[LINK.or("\"https://rss.yoursite.com\"").help("Address of an RSS feed of films")],
        address: |s| Some(s.text("link")),
        fetch: |s, reach| {
            let rows = rss(reach, &s.text("link"))?;
            Ok(rows.iter().filter_map(|row| listed(row.get("title").map_or("Unknown", String::as_str), row.get("link").map_or("", String::as_str))).collect())
        },
        ..PLAIN
    },
    Kind { app: "radarr", fetch: |s, reach| watchlist(s, reach, false), ..PLEX_FEED },
    Kind { app: "sonarr", group: ("plex", 1), fetch: |s, reach| watchlist(s, reach, true), ..PLEX_FEED },
    Kind {
        name: "StevenLuImport",
        title: "StevenLu Custom",
        app: "radarr",
        group: ("advanced", 6),
        minutes: 1440,
        fields: &[field("link", "URL", Url).needed().or("\"https://popular-movies-data.stevenlu.com/movies.json\"").help("A file in the format of StevenLu's popular movies list")],
        address: |s| Some(s.text("link")),
        fetch: |s, reach| popular(reach, &s.text("link")),
        ..PLAIN
    },
    // Radarr reads these through its own server. They are the same files, from where StevenLu publishes them.
    Kind {
        name: "StevenLu2Import",
        title: "StevenLu List",
        app: "radarr",
        // Upstream reads its copy every 12 hours. StevenLu asks for once a day at most.
        minutes: 1440,
        fields: &[
            field("source", "Rating source", Pick(&[(0, "Standard"), (1, "Imdb"), (2, "Metacritic"), (3, "RottenTomatoes")])).or("0").help("Whose ratings decide which films are listed"),
            field("minScore", "Minimum Score", Number).or("5").help("From 5 to 8. The standard list does not use it"),
        ],
        check: |s| {
            ensure!((5..=8).contains(&s.number("minScore")), "Minimum Score must be between 5 and 8");
            Ok(())
        },
        address: |s| Some(steven(s)),
        fetch: |s, reach| popular(reach, &steven(s)),
        ..PLAIN
    },
    Kind {
        name: "RadarrListImport",
        title: "Custom Lists",
        app: "radarr",
        group: ("advanced", 6),
        minutes: 720,
        fields: &[field("url", "List URL", Url).needed().help("Address of a JSON list of films with their TMDb IDs")],
        address: |s| Some(s.text("url")),
        fetch: |s, reach| {
            let reply = reach.open(&s.text("url"), JSON)?;
            let data = reply.json()?;
            if let Some(e) = data["errors"].get(0) {
                bail!("The list answered: {}. {}", e["title"].as_str().unwrap_or("Error"), e["detail"].as_str().unwrap_or_default());
            }
            Ok(array(&data)?.iter().filter_map(|f| f["id"].as_i64().filter(|n| *n > 0)).map(|tmdb| Item { tmdb, ..Item::default() }).collect())
        },
        ..PLAIN
    },
    Kind {
        name: "CustomImport",
        title: "Custom List",
        app: "sonarr",
        group: ("advanced", 6),
        minutes: 360,
        fields: &[field("baseUrl", "List URL", Url).needed().help("Address of a JSON list of series with their TVDB, TMDb or IMDb IDs")],
        address: |s| Some(s.text("baseUrl")),
        empty: true,
        fetch: |s, reach| {
            let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0);
            let data = reach.open(s.text("baseUrl").trim_end_matches('/'), JSON)?.json()?;
            // Upstream reads names in any case.
            let rows = array(&data)?.iter().map(|row| row.as_object().into_iter().flatten().map(|(k, v)| (k.to_ascii_lowercase(), v.clone())).collect::<HashMap<_, _>>());
            Ok(rows
                .map(|row| {
                    let get = |key: &str| row.get(key).unwrap_or(&Value::Null);
                    let tvdb = number(get("tvdbid"));
                    let title = get("title").as_str().filter(|t| !t.trim().is_empty()).map_or_else(|| format!("TvdbId: {tvdb}"), str::to_owned);
                    Item { title, tvdb, tmdb: number(get("tmdbid")), imdb: imdb(get("imdbid").as_str().unwrap_or_default()), ..Item::default() }
                })
                .collect())
        },
        ..PLAIN
    },
    Kind {
        name: "CouchPotatoImport",
        title: "CouchPotato",
        app: "radarr",
        group: ("program", 0),
        minutes: 30,
        fields: &[
            field("link", "CouchPotato URL", Url).needed().or("\"http://localhost\""),
            field("port", "CouchPotato port", Number).or("5050"),
            field("urlBase", "CouchPotato URL base", Text).help("Only behind a reverse proxy, for example couchpotato"),
            field("apiKey", "CouchPotato API key", Key).needed().help("In CouchPotato under Settings, General"),
            field("onlyActive", "Only wanted", Flag).or("true").help("Only add wanted films"),
        ],
        check: |s| {
            ensure!((1..=65535).contains(&s.number("port")), "CouchPotato port must be between 1 and 65535");
            Ok(())
        },
        address: |s| Some(couch(s)),
        fetch: |s, reach| {
            let status = if s.flag("onlyActive") { "?status=active" } else { "" };
            let data = reach.open(&format!("{}/api/{}/movie.list/{status}", couch(s), http::segment(&s.text("apiKey"))), JSON)?.json()?;
            if data["total"].as_i64().unwrap_or(0) == 0 {
                return Ok(vec![]);
            }
            // Films that CouchPotato has finished downloading are left out.
            let waiting = |f: &&Value| f["type"].is_string() && f["releases"].as_array().is_some_and(|all| !all.iter().any(|r| matches!(r["status"].as_str(), Some("done" | "seeding"))));
            Ok(array(&data["movies"])?
                .iter()
                .filter(waiting)
                .map(|f| Item { title: f["title"].as_str().unwrap_or_default().to_owned(), tmdb: f["info"]["tmdb_id"].as_i64().unwrap_or(0), imdb: imdb(f["info"]["imdb"].as_str().unwrap_or_default()), ..Item::default() })
                .collect())
        },
        ..PLAIN
    },
];
const JSON: &str = "application/json";
fn steven(s: &Settings) -> String {
    let score = s.number("minScore");
    let part = match s.number("source") {
        1 => format!("-imdb-min{score}"),
        2 => format!("-metacritic-min{}", score * 10),
        3 => format!("-rottentomatoes-min{}", score * 10),
        _ => String::new(),
    };
    format!("https://popular-movies-data.stevenlu.com/movies{part}.json")
}
fn popular(reach: &Reach, url: &str) -> Result<Vec<Item>> {
    static READ: LazyLock<Mutex<HashMap<String, (Instant, Value)>>> = LazyLock::new(Default::default);
    let mut read = READ.lock().map_err(|_| anyhow::anyhow!("List interrupted"))?;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    // StevenLu asks for one request a day, however often a person syncs or tests.
    let known = read.get(url).filter(|(when, _)| when.elapsed() < Duration::from_secs(86400)).map(|(_, data)| data.clone());
    let data = match known {
        Some(data) => data,
        None => {
            let data = reach.open(url, JSON)?.json()?;
            if url.starts_with("https://popular-movies-data.stevenlu.com/") {
                read.insert(url.to_owned(), (Instant::now(), data.clone()));
            }
            data
        }
    };
    Ok(array(&data)?.iter().map(|f| Item { title: text(&f["title"]), imdb: imdb(&text(&f["imdb_id"])), ..Item::default() }).collect())
}
fn couch(s: &Settings) -> String {
    let base = s.text("urlBase");
    let base = base.trim_matches('/');
    format!("{}:{}{}{base}", s.text("link").trim_end_matches('/'), s.number("port"), if base.is_empty() { "" } else { "/" })
}
pub fn array(data: &Value) -> Result<&Vec<Value>> {
    data.as_array().context("The list is not in the expected format")
}
/// The IMDb ID inside a text, or nothing.
pub fn imdb(text: &str) -> String {
    static ID: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)tt\d{7,8}").unwrap());
    ID.find(text).map(|m| m.as_str().to_ascii_lowercase()).unwrap_or_default()
}
/// The elements of each item of a feed, by name. The first of a name counts.
fn rss(reach: &Reach, url: &str) -> Result<Vec<HashMap<String, String>>> {
    let reply = reach.open(url, "application/rss+xml, text/rss+xml, application/rdf+xml, application/atom+xml, application/xml, text/xml")?;
    let text = entities(&reply.text());
    let options = roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: 200_000, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(text.trim_start_matches('\u{feff}').trim_start(), options).context("The address did not answer with an RSS feed")?;
    let channel = doc.root_element().children().find(|n| n.has_tag_name("channel"));
    Ok(channel
        .into_iter()
        .flat_map(|c| c.children().filter(|n| n.has_tag_name("item")))
        .map(|item| {
            let mut row = HashMap::new();
            for n in item.children().filter(|n| n.is_element() && n.tag_name().namespace().is_none()) {
                row.entry(n.tag_name().name().to_owned()).or_insert_with(|| n.text().unwrap_or_default().trim().to_owned());
            }
            row
        })
        .collect())
}
/// Feeds use names of characters that XML doesn't know.
fn entities(text: &str) -> String {
    static NAME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("&([A-Za-z]+);").unwrap());
    // HTML's names for the characters 160 to 255.
    const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";
    NAME.replace_all(text, |found: &regex::Captures| match &found[1] {
        "amp" | "lt" | "gt" | "quot" | "apos" => found[0].to_owned(),
        "ndash" => "–".into(),
        "mdash" => "—".into(),
        "hellip" => "…".into(),
        "lsquo" => "‘".into(),
        "rsquo" => "’".into(),
        name => match LATIN.split(' ').position(|n| n == name) {
            Some(at) => char::from(160 + at as u8).to_string(),
            None => format!("&amp;{name};"),
        },
    })
    .into_owned()
}
/// A film as a feed names it: "Title (year)", with IMDb's address or ID somewhere.
fn listed(title: &str, link: &str) -> Option<Item> {
    static YEAR: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^(.+?)[\s._\-(\[]+((?:18|19|20)\d\d)(?:\D|$)").unwrap());
    static BRACKETS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^(.+?)[\s._]*[(\[]((?:18|19|20)\d\d)[)\]]").unwrap());
    let small = title.to_lowercase();
    if ["tv series", "mini-series", "tv episode"].iter().any(|kind| small.contains(kind)) {
        return None;
    }
    let id = Some(imdb(title)).filter(|i| !i.is_empty()).unwrap_or_else(|| imdb(link));
    let (title, year) = BRACKETS.captures(title).or_else(|| YEAR.captures(title)).map_or_else(|| (title.to_owned(), 0), |c| (c[1].trim().to_owned(), c[2].parse().unwrap_or(0)));
    Some(Item { title, year, imdb: id, ..Item::default() })
}
/// One title of a Plex watchlist feed, whose identity is an address such as "tmdb://1".
fn watchlist(s: &Settings, reach: &Reach, tv: bool) -> Result<Vec<Item>> {
    let rows = rss(reach, &s.text("url"))?;
    let kind = if tv { "show" } else { "movie" };
    let mut out = vec![];
    for row in rows.iter().filter(|r| r.get("category").is_some_and(|c| c == kind)) {
        let guid = row.get("guid").map_or("", String::as_str);
        let id = |scheme: &str| guid.strip_prefix(scheme).and_then(|id| id.parse().ok()).unwrap_or(0);
        let item = Item { title: row.get("title").cloned().unwrap_or_else(|| "Unknown".into()), tmdb: id("tmdb://"), tvdb: if tv { id("tvdb://") } else { 0 }, imdb: if guid.starts_with("imdb://") { imdb(guid) } else { String::new() }, ..Item::default() };
        if item.tmdb > 0 || item.tvdb > 0 || !item.imdb.is_empty() {
            out.push(item);
        }
    }
    Ok(out)
}
