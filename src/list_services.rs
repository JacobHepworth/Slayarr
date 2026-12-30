//! Import lists from Simkl, AniList and MDBList.
use super::*;
use fields::Input::{Flag, Key, Number, Pick, SignIn, Text};
use fields::{Choices, Field, Settings, field};
use http::Request;
use list_kinds::{Item, Kind, PLAIN, Reach, Unchanged};
use oauth::{ACCESS, CLIENT_ID, CLIENT_SECRET, EXPIRES, Proof, REDIRECT, REFRESH, Service, USER};

const SIMKL_API: &str = "https://api.simkl.com";
const SIMKL: Service = Service { name: "Simkl", authorize: "https://simkl.com/oauth2/authorize", token: "https://api.simkl.com/oauth2/token", proof: Proof::Hashed, json: false, secret: false, who: Some(|app, token| {
    let reply = simkl("users/settings", app, token).send()?;
    ensure!(reply.good(), "Simkl answered with HTTP {}", reply.status);
    Ok(reply.json()?["account"]["id"].to_string().trim_matches('"').to_owned())
}) };
const ANILIST: Service = Service { name: "AniList", authorize: "https://anilist.co/api/v2/oauth/authorize", token: "https://anilist.co/api/v2/oauth/token", proof: Proof::None, json: true, secret: true, who: None };
const ANILIST_API: &str = "https://graphql.anilist.co";
const MDBLIST_API: &str = "https://api.mdblist.com";

const STATES: Choices = &[(0, "Watching"), (1, "Plan to watch"), (2, "On hold"), (3, "Completed"), (4, "Dropped")];
const STATE: Field = field("listType", "List type", Pick(STATES)).help("What to read");
const SIMKL_SIGN: Field = field("signIn", "Sign in with Simkl", SignIn).or("\"startOAuth\"");
const SIMKL_USER: Kind = Kind {
    name: "SimklUserImport",
    title: "Simkl User Watchlist",
    group: ("simkl", 0),
    // Upstream reads every six hours. Simkl's rules allow a server one check a day.
    minutes: 1440,
    account: Some(&SIMKL),
    check: |s| SIMKL.check(s),
    fetch: simkl_list,
    action: |s, name, query, _| SIMKL.action(s, name, query),
    address: |_| Some(SIMKL_API.into()),
    ..PLAIN
};
const SERIES: Kind = Kind { app: "sonarr", ..PLAIN };
pub const KINDS: &[Kind] = &[
    Kind { app: "radarr", fields: &[CLIENT_ID, CLIENT_SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, STATE, field("movieType", "Film type", Pick(&[(0, "Films"), (1, "Anime")])).help("What to read"), SIMKL_SIGN], ..SIMKL_USER },
    Kind { app: "sonarr", fields: &[CLIENT_ID, CLIENT_SECRET, ACCESS, REFRESH, EXPIRES, REDIRECT, USER, STATE, field("showType", "Series type", Pick(&[(0, "Series"), (1, "Anime")])).help("What to read"), SIMKL_SIGN], ..SIMKL_USER },
    Kind {
        name: "AniListImport",
        title: "AniList List",
        minutes: 720,
        account: Some(&ANILIST),
        fields: &[
            CLIENT_ID,
            field("clientSecret", "Client secret", Key).needed().help("Of the same app"),
            ACCESS,
            REFRESH,
            EXPIRES,
            REDIRECT,
            field("username", "Username", Text).needed().help("Owner of the list"),
            field("importCurrent", "Watching", Flag).or("true").help("Read this part of the list"),
            field("importPlanning", "Plan to watch", Flag).or("true").help("Read this part of the list"),
            field("importCompleted", "Completed", Flag).help("Read this part of the list"),
            field("importDropped", "Dropped", Flag).help("Read this part of the list"),
            field("importPaused", "On hold", Flag).help("Read this part of the list"),
            field("importRepeating", "Watching again", Flag).help("Read this part of the list"),
            field("importFinished", "Ended series", Flag).or("true").help("Every episode has aired"),
            field("importReleasing", "Running series", Flag).or("true").help("New episodes are airing"),
            field("importUnreleased", "Upcoming series", Flag).help("Nothing has aired yet"),
            field("importCancelled", "Cancelled series", Flag).help("It will not be finished"),
            field("importHiatus", "Paused series", Flag).help("It takes a break"),
            field("signIn", "Sign in with AniList", SignIn).or("\"startOAuth\""),
        ],
        check: |s| {
            ANILIST.check(s)?;
            ensure!(PARTS.iter().any(|(key, _)| s.flag(key)), "Choose at least one part of the list");
            Ok(())
        },
        fetch: anilist,
        action: |s, name, query, _| ANILIST.action(s, name, query),
        address: |_| Some(ANILIST_API.into()),
        ..SERIES
    },
    Kind {
        name: "MDBListImport",
        title: "MDBList List",
        minutes: 360,
        fields: &[
            field("apiKey", "API key", Key).needed().help("From the preferences of your MDBList account"),
            field("listId", "List address", Text).needed().help("Such as https://mdblist.com/lists/username/list-name. Only its series are read"),
            field("limit", "Limit", Number).or("1000").help("Most titles to read"),
        ],
        check: |s| {
            place(&s.text("listId"))?;
            ensure!((1..=1000).contains(&s.number("limit")), "Limit must be from 1 to 1000");
            Ok(())
        },
        fetch: mdblist,
        address: |_| Some(MDBLIST_API.into()),
        ..SERIES
    },
];
/// The answer of a service that wants a signed-in app.
fn accepted(name: &str, reply: http::Reply) -> Result<Value> {
    ensure!(!matches!(reply.status, 401 | 403), "{name} refused access. Check the client ID, or sign in at {name} again.");
    ensure!(reply.good(), "{name} answered with HTTP {}", reply.status);
    reply.json()
}
/// Simkl gives IDs as text, others as numbers.
fn number(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok()).unwrap_or(0)
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().trim().to_owned()
}

fn simkl(path: &str, app: &str, token: &str) -> Request {
    let url = http::with_query(&format!("{SIMKL_API}/{path}"), &[("client_id", app.trim()), ("app-name", "slayarr"), ("app-version", env!("CARGO_PKG_VERSION"))]);
    Request::get(url).https_only().header("Accept", "application/json").header("simkl-api-key", app.trim()).header("Authorization", &format!("Bearer {token}"))
}
fn simkl_list(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let films = s.fields.iter().any(|f| f.name == "movieType");
    let anime = s.number(if films { "movieType" } else { "showType" }) == 1;
    let ask = |path: &str| accepted("Simkl", reach.send(simkl(path, &s.text("clientId"), &s.text("accessToken")))?);
    let (group, log) = if anime { ("anime", "anime") } else if films { ("movies", "movies") } else { ("shows", "tv_shows") };
    if let Some(since) = reach.since {
        let last = ask("sync/activities")?[log]["all"].as_str().and_then(oauth::epoch);
        if last.is_some_and(|last| last < since - 7200) {
            return Err(Unchanged.into());
        }
    }
    let state = ["watching", "plantowatch", "hold", "completed", "dropped"][s.number("listType").clamp(0, 4) as usize];
    let data = ask(&format!("sync/all-items/{group}/{state}"))?;
    let mut out = vec![];
    for row in data[group].as_array().into_iter().flatten() {
        let title = if row["movie"].is_object() { &row["movie"] } else { &row["show"] };
        let ids = &title["ids"];
        let item = Item { title: text(&title["title"]), year: number(&title["year"]), tmdb: number(&ids["tmdb"]), tvdb: if films { 0 } else { number(&ids["tvdb"]) }, imdb: text(&ids["imdb"]), anime: anime && !films, ..Item::default() };
        let kind = row["anime_type"].as_str().unwrap_or_default();
        let wanted = match (anime, films) {
            (false, _) => true,
            (true, true) => kind == "movie" && item.tmdb > 0,
            (true, false) => matches!(kind, "tv" | "ona" | "ova" | "special") && (item.tmdb > 0 || item.tvdb > 0 || !item.imdb.is_empty() || number(&ids["mal"]) > 0),
        };
        if wanted {
            out.push(item);
        }
    }
    Ok(out)
}

const PARTS: [(&str, &str); 6] = [("importCurrent", "CURRENT"), ("importPlanning", "PLANNING"), ("importCompleted", "COMPLETED"), ("importDropped", "DROPPED"), ("importPaused", "PAUSED"), ("importRepeating", "REPEATING")];
const STAGES: [(&str, &str); 5] = [("importFinished", "FINISHED"), ("importReleasing", "RELEASING"), ("importUnreleased", "NOT_YET_RELEASED"), ("importCancelled", "CANCELLED"), ("importHiatus", "HIATUS")];
const LISTED: &str = "query($id:String,$statusType:[MediaListStatus],$page:Int){Page(page:$page){pageInfo{hasNextPage} mediaList(userName:$id,type:ANIME,status_in:$statusType){media{id status title{userPreferred romaji} startDate{year}}}}}";
fn anilist(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let chosen = |all: &[(&str, &'static str)]| all.iter().filter(|(key, _)| s.flag(key)).map(|(_, word)| *word).collect::<Vec<_>>();
    let (parts, stages) = (chosen(&PARTS), chosen(&STAGES));
    reach.pages(2, |page| {
        let body = json!({"query":LISTED,"variables":{"id":s.text("username"),"statusType":parts,"page":page}});
        let reply = reach.send(Request::post(ANILIST_API).https_only().header("Accept", "application/json").header("Authorization", &format!("Bearer {}", s.text("accessToken"))).json(&body))?;
        ensure!(reply.status != 404, "AniList doesn't know this user");
        let data = accepted("AniList", reply)?;
        let page = &data["data"]["Page"];
        let rows = page["mediaList"].as_array().context("AniList sent no list")?;
        let wanted = rows.iter().map(|row| &row["media"]).filter(|m| m["status"].as_str().is_some_and(|word| stages.contains(&word)));
        let name = |m: &Value| ["userPreferred", "romaji"].iter().map(|key| text(&m["title"][key])).find(|t| !t.is_empty()).unwrap_or_default();
        Ok((wanted.map(|m| Item { title: name(m), year: number(&m["startDate"]["year"]), anime: true, ..Item::default() }).collect(), page["pageInfo"]["hasNextPage"] == true))
    })
}

/// The owner and the name of a list, from its address.
fn place(url: &str) -> Result<(String, String)> {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let mut parts = path.split_once("lists/").map_or("", |(_, rest)| rest).split('/').filter(|p| !p.is_empty());
    let fine = |p: &&str| p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    match (parts.next().filter(fine), parts.next().filter(fine)) {
        (Some(user), Some(list)) => Ok((user.into(), list.into())),
        _ => bail!("This is not the address of an MDBList list"),
    }
}
fn mdblist(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let (user, list) = place(&s.text("listId"))?;
    let limit = s.number("limit").to_string();
    let url = http::with_query(&format!("{MDBLIST_API}/lists/{user}/{list}/items"), &[("mediatype", "show"), ("sort", "added"), ("sortorder", "asc"), ("limit", &limit), ("apikey", s.text("apiKey").trim())]);
    let reply = reach.send(Request::get(url).https_only().header("Accept", "application/json"))?;
    match reply.status {
        401 | 403 => bail!("MDBList refused access. Check the API key and whether you may see this list."),
        404 => bail!("The list was not found at MDBList"),
        _ => ensure!(reply.good(), "MDBList answered with HTTP {}", reply.status),
    }
    let data = reply.json()?;
    let either = |row: &Value, name: &str| if row["ids"][name].is_null() { row[format!("{name}_id")].clone() } else { row["ids"][name].clone() };
    let items = data["shows"].as_array().into_iter().flatten().map(|row| Item { title: text(&row["title"]), year: number(&row["release_year"]), tmdb: number(&either(row, "tmdb")), tvdb: number(&either(row, "tvdb")), imdb: text(&either(row, "imdb")), ..Item::default() });
    Ok(items.filter(|i| i.tmdb > 0 || i.tvdb > 0 || !i.imdb.is_empty()).collect())
}
#[test]
fn mdblist_addresses_name_their_list() {
    assert_eq!(place("https://mdblist.com/lists/some_one/best-shows/?sort=1").unwrap(), ("some_one".into(), "best-shows".into()));
    assert!(place("https://mdblist.com/lists/someone").is_err());
    assert!(place("lists/a b/c").is_err());
}
