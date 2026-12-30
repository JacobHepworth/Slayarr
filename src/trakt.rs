//! Trakt: import lists, and a collection there that follows the library.
use super::*;
use fields::Input::{Hidden, Number, Pick, SignIn, Text};
use fields::{Choices, Field, Settings, field};
use http::Request;
use list_kinds::{Item, PLAIN, Reach};
use oauth::{ACCESS, CLIENT_ID, EXPIRES, Proof, REDIRECT, REFRESH, Service};

const API: &str = "https://api.trakt.tv";
const TRAKT: Service = Service { name: "Trakt", authorize: "https://trakt.tv/oauth/authorize", token: "https://api.trakt.tv/oauth/token", proof: Proof::None, json: true, secret: true, who: Some(who) };
fn request(method: &'static str, path: &str, app: &str, token: &str) -> Request {
    Request::new(method, format!("{API}/{path}")).https_only().header("Accept", "application/json").header("trakt-api-version", "2").header("trakt-api-key", app.trim()).header("Authorization", &format!("Bearer {token}"))
}
fn who(app: &str, token: &str) -> Result<String> {
    let reply = request("GET", "users/settings", app, token).send()?;
    ensure!(reply.status != 401, "The access token is invalid. Sign in at Trakt again.");
    ensure!(reply.good(), "Trakt answered with HTTP {}", reply.status);
    Ok(reply.json()?["user"]["ids"]["slug"].as_str().context("Trakt didn't say whose account this is")?.to_owned())
}

const SECRET: Field = field("clientSecret", "Client secret", fields::Input::Key).needed().help("Of the same app");
const USER: Field = field("authUser", "Account", Hidden);
const SIGN_IN: Field = field("signIn", "Sign in with Trakt", SignIn).or("\"startOAuth\"");
const LIMIT: Field = field("limit", "Limit", Number).or("100").help("Most titles to read");
const EXTRA: Field = field("traktAdditionalParameters", "Additional parameters", Text).help("More parameters of the Trakt API, such as runtimes=5-20");
const YEARS: Field = field("years", "Years", Text).help("A year or a range, such as 2010-2020");
const RATING: Field = field("rating", "Rating", Text).help("A range from 0 to 100, such as 60-100");
const GENRES: Field = field("genres", "Genres", Text).help("Trakt's short names, separated by commas");
const USERNAME: Field = field("username", "Username", Text).needed().help("Owner of the list");
const LIST: Field = field("listname", "List name", Text).needed().help("The list must be public or yours");
const SMART: Field = field("smartListId", "Smart list slug", Text).needed().help("The last part of the list's address. The list must be public or yours");
const WHOSE: Field = field("username", "Username", Text).help("Empty means your own account");
const SORT: Field = field("traktWatchSorting", "Watchlist order", Pick(&[(0, "Rank"), (1, "Date added"), (2, "Title"), (3, "Release date")])).help("Only for a watchlist");
const KIND: &str = "What to read";
const OWN: Choices = &[(0, "Watchlist"), (1, "Watched"), (2, "Collection")];
const FILMS: Choices = &[(0, "Trending"), (1, "Popular"), (2, "Anticipated"), (3, "Box office"), (4, "Most watched this week"), (5, "Most watched this month"), (7, "Most watched ever"), (8, "Recommended this week"), (9, "Recommended this month"), (11, "Recommended ever")];
const SHOWS: Choices = &[(0, "Trending"), (1, "Popular"), (2, "Anticipated"), (3, "Most watched this week"), (4, "Most watched this month"), (6, "Most watched ever"), (7, "Recommended this week"), (8, "Recommended this month"), (10, "Recommended ever")];
/// The address behind each choice, for both kinds.
fn popular(choice: i64, tv: bool) -> &'static str {
    match choice {
        0 => "trending",
        1 => "popular",
        2 => "anticipated",
        3 if !tv => "boxoffice",
        n => match if tv { n + 1 } else { n } {
            4 => "watched/weekly",
            5 => "watched/monthly",
            7 => "watched/all",
            8 => "recommended/weekly",
            9 => "recommended/monthly",
            _ => "recommended/all",
        },
    }
}

type List = list_kinds::Kind;
const BASE: List = List { group: ("trakt", 0), minutes: 720, account: Some(&TRAKT), action: |s, name, query, _| TRAKT.action(s, name, query), address: |_| Some(API.into()), ..PLAIN };
const FILM: List = List { app: "radarr", ..BASE };
const SHOW: List = List { app: "sonarr", ..BASE };
pub const LISTS: &[List] = &[
    List {
        name: "TraktListImport",
        title: "Trakt List",
        fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, USERNAME, LIST, EXTRA, LIMIT, SIGN_IN],
        check: checked,
        fetch: |s, reach| films(s, reach, &format!("users/{}/lists/{}/items/movies", http::segment(s.text("username").trim()), slug(&s.text("listname"), "-")), false),
        ..FILM
    },
    List {
        name: "TraktPopularImport",
        title: "Trakt Popular List",
        fields: &[
            CLIENT_ID,
            SECRET,
            ACCESS,
            REFRESH,
            EXPIRES,
            REDIRECT,
            USER,
            field("traktListType", "List type", Pick(FILMS)).or("1").help(KIND),
            RATING.or("\"0-100\""),
            field("certification", "Certification", Text).or("\"NR,G,PG,PG-13,R,NC-17\"").help("Any of NR, G, PG, PG-13, R and NC-17, separated by commas"),
            GENRES,
            YEARS,
            EXTRA,
            LIMIT,
            SIGN_IN,
        ],
        check: |s| {
            let given = s.text("certification");
            ensure!(given.is_empty() || given.split(',').all(|c| ["NR", "G", "PG", "PG-13", "R", "NC-17"].contains(&c.trim().to_uppercase().as_str())), "Certification is not valid");
            checked(s)
        },
        fetch: |s, reach| films(s, reach, &format!("movies/{}", popular(s.number("traktListType"), false)), true),
        ..FILM
    },
    List {
        name: "TraktSmartListImport",
        title: "Trakt Smart List",
        fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, SMART, EXTRA, LIMIT, SIGN_IN],
        check: smart,
        fetch: |s, reach| films(s, reach, &format!("smart-lists/{}/items/movies", s.text("smartListId")), false),
        ..FILM
    },
    List {
        name: "TraktUserImport",
        title: "Trakt User",
        fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, field("traktListType", "List type", Pick(OWN)).help(KIND), SORT, WHOSE, EXTRA, LIMIT, SIGN_IN],
        check: checked,
        fetch: |s, reach| films(s, reach, &own(s, "movies"), false),
        ..FILM
    },
    List {
        name: "TraktListImport",
        title: "Trakt List",
        fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, USERNAME, LIST, YEARS, RATING, GENRES, EXTRA, LIMIT, SIGN_IN],
        check: checked_series,
        fetch: |s, reach| shows(s, reach, &format!("users/{}/lists/{}/items/show,season,episode", http::segment(s.text("username").trim()), slug(&s.text("listname"), ""))),
        ..SHOW
    },
    List {
        name: "TraktPopularImport",
        title: "Trakt Popular List",
        fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, field("traktListType", "List type", Pick(SHOWS)).or("1").help(KIND), YEARS, RATING, GENRES, EXTRA, LIMIT, SIGN_IN],
        check: checked_series,
        fetch: |s, reach| shows(s, reach, &format!("shows/{}", popular(s.number("traktListType"), true))),
        ..SHOW
    },
    List {
        name: "TraktSmartListImport",
        title: "Trakt Smart List",
        fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, SMART, RATING, GENRES, EXTRA, LIMIT, SIGN_IN],
        check: |s| smart(s).and_then(|_| checked_series(s)),
        fetch: |s, reach| shows(s, reach, &format!("smart-lists/{}/items/shows", s.text("smartListId"))),
        ..SHOW
    },
    List {
        name: "TraktUserImport",
        title: "Trakt User",
        fields: &[
            CLIENT_ID,
            SECRET,
            ACCESS,
            REFRESH,
            EXPIRES,
            REDIRECT,
            USER,
            field("traktListType", "List type", Pick(OWN)).help(KIND),
            field("traktWatchedListType", "Watched series", Pick(&[(0, "All"), (1, "In progress"), (2, "Completely watched")])).help("Only for the list of watched series"),
            SORT,
            WHOSE,
            YEARS,
            RATING,
            GENRES,
            EXTRA,
            LIMIT,
            SIGN_IN,
        ],
        check: checked_series,
        fetch: |s, reach| shows(s, reach, &own(s, "shows")),
        ..SHOW
    },
];
fn own(s: &Settings, what: &str) -> String {
    let (given, me) = (s.text("username"), s.text("authUser"));
    let user = http::segment(if given.trim().is_empty() { me.trim() } else { given.trim() });
    match s.number("traktListType") {
        0 => format!("users/{user}/watchlist/{what}/{}", ["rank", "added", "title", "released"][s.number("traktWatchSorting").clamp(0, 3) as usize]),
        1 => format!("users/{user}/watched/{what}"),
        _ => format!("users/{user}/collection/{what}"),
    }
}
/// The name of a list as its address has it. `other` stands for what an address can't hold.
fn slug(name: &str, other: &str) -> String {
    let mut out = String::new();
    for c in name.trim().to_lowercase().chars().map(episode::unaccented) {
        match c {
            c if c.is_whitespace() => out.push('-'),
            'a'..='z' | '0'..='9' | '-' | '_' => out.push(c),
            _ => out.push_str(other),
        }
    }
    let mut short = String::new();
    for c in out.trim_matches(['-', '_']).chars() {
        if c != '-' || !short.ends_with('-') {
            short.push(c);
        }
    }
    short
}
fn range(text: &str, one: impl Fn(&str) -> Option<i64>) -> Option<(i64, i64)> {
    let (from, to) = text.split_once('-').unwrap_or((text, text));
    Some((one(from)?, one(to)?)).filter(|(from, to)| from <= to)
}
fn digits(text: &str) -> Option<i64> {
    (!text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
}
fn checked(s: &Settings) -> Result<()> {
    TRAKT.check(s)?;
    ensure!(s.number("limit") > 0, "Limit must be above zero");
    let (years, rating) = (s.text("years"), s.text("rating"));
    ensure!(years.is_empty() || range(&years, |t| digits(t).filter(|y| *y >= 1000)).is_some(), "Years must be a year or a range such as 2010-2020");
    ensure!(rating.is_empty() || rating.contains('-') && range(&rating, |t| digits(t).filter(|n| *n <= 100)).is_some(), "Rating must be a range from 0 to 100, such as 60-100");
    Ok(())
}
fn checked_series(s: &Settings) -> Result<()> {
    checked(s)?;
    ensure!(extra(s).iter().all(|(key, _)| !["extended", "genres", "ratings", "years", "limit", "page"].contains(&key.to_lowercase().as_str())), "Additional parameters can't include genres, ratings, years, limit, page or extended");
    Ok(())
}
fn smart(s: &Settings) -> Result<()> {
    checked(s)?;
    ensure!(s.text("smartListId").bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "This is not the slug of a Trakt smart list");
    Ok(())
}
fn extra(s: &Settings) -> Vec<(String, String)> {
    form_urlencoded::parse(s.text("traktAdditionalParameters").trim_start_matches(['?', '&']).as_bytes()).into_owned().filter(|(key, value)| !key.is_empty() && !value.is_empty()).collect()
}
fn read(s: &Settings, reach: &Reach, path: &str, pairs: &[(&str, String)]) -> Result<Vec<Value>> {
    let more = extra(s);
    let all: Vec<_> = pairs.iter().map(|(k, v)| (*k, v.as_str())).chain(more.iter().map(|(k, v)| (k.as_str(), v.as_str()))).filter(|(_, v)| !v.is_empty()).collect();
    let reply = reach.send(request("GET", &http::with_query(path, &all), &s.text("clientId"), &s.text("accessToken")))?;
    match reply.status {
        401 | 403 => bail!("Trakt refused access. Check the client ID, or sign in at Trakt again."),
        404 => bail!("The list was not found at Trakt"),
        _ => ensure!(reply.good(), "Trakt answered with HTTP {}", reply.status),
    }
    Ok(list_feeds::array(&reply.json()?)?.clone())
}
fn item(row: &Value) -> Item {
    let ids = &row["ids"];
    let number = |v: &Value| v.as_i64().unwrap_or(0);
    Item { title: row["title"].as_str().unwrap_or_default().to_owned(), year: number(&row["year"]), tmdb: number(&ids["tmdb"]), tvdb: number(&ids["tvdb"]), imdb: ids["imdb"].as_str().unwrap_or_default().to_owned(), ..Item::default() }
}
fn films(s: &Settings, reach: &Reach, path: &str, filtered: bool) -> Result<Vec<Item>> {
    let mut pairs = vec![("limit", s.number("limit").to_string())];
    if filtered {
        let plain = |key: &str| s.text(key).to_lowercase();
        pairs.extend([("years", plain("years")), ("genres", plain("genres")), ("ratings", plain("rating")), ("certifications", plain("certification"))]);
    }
    // Popular films come without the wrapping that says why they are listed.
    Ok(read(s, reach, path, &pairs)?.iter().map(|row| item(if row["movie"].is_object() { &row["movie"] } else { row })).collect())
}
const PAGE: i64 = 250;
fn shows(s: &Settings, reach: &Reach, path: &str) -> Result<Vec<Item>> {
    let limit = s.number("limit").clamp(1, 1000);
    let watched = path.ends_with("/watched/shows");
    let mut found = reach.pages(5, |page| {
        let mut pairs = vec![("limit", limit.min(PAGE).to_string()), ("page", page.to_string()), ("years", s.text("years")), ("ratings", s.text("rating")), ("genres", s.text("genres").to_lowercase())];
        if watched {
            pairs.push(("extended", "full".into()));
        }
        let rows = read(s, reach, path, &pairs)?;
        let more = rows.len() as i64 >= PAGE && page as i64 * PAGE < limit;
        let wanted = |row: &&Value| {
            let seen: i64 = row["seasons"].as_array().into_iter().flatten().filter(|n| n["number"].as_i64() > Some(0)).map(|n| n["episodes"].as_array().map_or(0, Vec::len) as i64).sum();
            let aired = row["show"]["aired_episodes"].as_i64().unwrap_or(0);
            match s.number("traktWatchedListType") {
                1 if watched => seen < aired,
                2 if watched => seen == aired,
                _ => true,
            }
        };
        Ok((rows.iter().filter(wanted).map(|row| item(if row["show"].is_object() { &row["show"] } else { row })).collect(), more))
    })?;
    found.truncate(limit as usize);
    Ok(found)
}

pub const COLLECTION: services::Kind = services::Kind {
    name: "Trakt",
    title: "Trakt",
    events: &["download", "complete", "added", "deleted", "fileDeleted"],
    not_films: &["complete", "added"],
    fields: &[CLIENT_ID, SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, SIGN_IN],
    account: Some(&TRAKT),
    check: |s| TRAKT.check(s),
    test: |s| who(&s.text("clientId"), &s.text("accessToken")).map(|_| ()),
    send: follow,
    address: |_| Some(API.into()),
    action: |s, name, query| TRAKT.action(s, name, query),
    ..services::PLAIN
};
/// Adds to the collection what arrived in the library, and takes out what left it.
fn follow(s: &Settings, n: &Value) -> Result<()> {
    let (tv, media, event) = (n["tv"] == true, &n["media"], n["event"].as_str().unwrap_or_default());
    let mut one = json!({"title":media["title"],"year":media["year"],"ids":{"imdb":media["imdbId"].as_str().unwrap_or_default()}});
    let id = if tv { "tvdb" } else { "tmdb" };
    one["ids"][id] = media[format!("{id}Id")].clone();
    let post = |path: &str, one: &Value| -> Result<()> {
        let body = json!({if tv { "shows" } else { "movies" }: [one]});
        request("POST", path, &s.text("clientId"), &s.text("accessToken")).json(&body).ok()?;
        Ok(())
    };
    let seasons = |file: &Value, numbers: &Value, about: Value| -> Value {
        let numbers = numbers.as_array().into_iter().flatten();
        let first = numbers.clone().next().map_or(json!(0), |e| e["seasonNumber"].clone());
        let all: Vec<_> = numbers
            .map(|e| {
                let mut row = about.clone();
                row["number"] = e["episodeNumber"].clone();
                row
            })
            .collect();
        json!([{"number":file["season"].as_i64().map_or(first, |n| json!(n)),"episodes":all}])
    };
    const ADD: &str = "sync/collection";
    const REMOVE: &str = "sync/collection/remove";
    match event {
        "download" if !tv => {
            for (key, value) in described(&n["file"], tv, &n["time"]).as_object().into_iter().flatten() {
                one[key] = value.clone();
            }
            post(ADD, &one)
        }
        "download" => {
            one["seasons"] = seasons(&n["file"], &n["episodes"], described(&n["file"], tv, &n["time"]));
            post(ADD, &one)
        }
        "complete" => n["files"].as_array().into_iter().flatten().try_for_each(|file| {
            let mut one = one.clone();
            one["seasons"] = seasons(file, &file["episodes"], described(file, tv, &n["time"]));
            post(ADD, &one)
        }),
        "added" if tv => post(ADD, &one),
        "fileDeleted" if tv => {
            one["seasons"] = seasons(&n["file"], &n["episodes"], json!({}));
            post(REMOVE, &one)
        }
        "fileDeleted" | "deleted" => post(REMOVE, &one),
        _ => Ok(()),
    }
}
/// A file in Trakt's words. What is unknown, or unknown to Trakt, is left out.
fn described(file: &Value, tv: bool, time: &Value) -> Value {
    let (picture, info) = (&file["picture"], &file["mediaInfo"]);
    let scan = if picture["interlaced"] == true { "i" } else { "p" };
    let resolution = match picture["resolution"].as_i64().unwrap_or(0) {
        2160 => "uhd_4k".into(),
        720 => "hd_720p".into(),
        1080 => format!("hd_1080{scan}"),
        n @ (576 | 480) => format!("sd_{n}{scan}"),
        _ => String::new(),
    };
    let source = match picture["source"].as_str().unwrap_or_default() {
        "bluray" | "blurayRaw" => "bluray",
        "web" | "webdl" | "webrip" | "webRip" => "digital",
        "dvd" => "dvd",
        "tv" | "television" | "televisionRaw" => if tv { "vhs" } else { "dvd" },
        _ => "",
    };
    let hdr = match info["videoDynamicRangeType"].as_str().unwrap_or_default() {
        "DV" | "DV SDR" => "dolby_vision",
        "HDR10" | "DV HDR10" => "hdr10",
        "HDR10Plus" | "DV HDR10Plus" => "hdr10_plus",
        "HLG" | "DV HLG" => "hlg",
        _ => "",
    };
    let audio = match info["audioCodec"].as_str().unwrap_or_default() {
        "AC3" => "dolby_digital",
        "EAC3" => "dolby_digital_plus",
        "EAC3 Atmos" => "dolby_digital_plus_atmos",
        "TrueHD" => "dolby_truehd",
        "TrueHD Atmos" => "dolby_atmos",
        "DTS" | "DTS-ES" => "dts",
        "DTS-HD MA" => "dts_ma",
        "DTS-HD HRA" => "dts_hr",
        "DTS-X" => "dts_x",
        "MP3" => "mp3",
        "MP2" => "mp2",
        "Vorbis" => "ogg",
        "Opus" => "ogg_opus",
        "WMA" => "wma",
        "AAC" => "aac",
        "PCM" => "lpcm",
        "FLAC" => "flac",
        _ => "",
    };
    let channels = info["audioChannels"].as_f64().filter(|n| *n > 0.0).map(|n| format!("{n:.1}")).unwrap_or_default();
    let mut out = json!({"collected_at":time});
    for (key, value) in [("resolution", resolution.as_str()), ("media_type", source), ("hdr", hdr), ("audio", audio), ("audio_channels", &channels)] {
        if !value.is_empty() {
            out[key] = json!(value);
        }
    }
    out
}
#[test]
fn list_names_become_addresses() {
    assert_eq!(slug(" My List: 1 ", "-"), "my-list-1");
    assert_eq!(slug("Été -- d'or!", ""), "ete-dor");
}
