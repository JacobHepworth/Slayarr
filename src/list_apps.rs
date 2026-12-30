//! Another Radarr, Sonarr or Slayarr as an import list.
use super::*;
use fields::Input::{Flag, Key, Numbers, Paths, Url};
use fields::{Field, Settings, field};
use http::Request;
use list_feeds::array;
use list_kinds::{Item, Kind, PLAIN, Reach};

const ADDRESS: Field = field("baseUrl", "Full URL", Url).needed().help("Address of the other installation, with its port and URL base");
const API_KEY: Field = field("apiKey", "API key", Key).needed().help("API key of the other installation");
const PROFILES: Field = field("profileIds", "Quality profiles", Numbers("getProfiles")).help("Only titles with one of these profiles");
const TAGS: Field = field("tagIds", "Tags", Numbers("getTags")).help("Only titles with one of these tags");
const ROOTS: Field = field("rootFolderPaths", "Root folders", Paths("getRootFolders")).help("Only titles in one of these folders");
const APP: Kind = Kind { group: ("program", 0), address: |s| Some(s.text("baseUrl")), empty: true, action: choices, ..PLAIN };
pub const KINDS: &[Kind] = &[
    Kind { name: "RadarrImport", title: "Radarr", app: "radarr", minutes: 15, fields: &[ADDRESS, API_KEY, PROFILES, TAGS, ROOTS], fetch: films, ..APP },
    Kind {
        name: "SonarrImport",
        title: "Sonarr",
        app: "sonarr",
        minutes: 5,
        fields: &[
            ADDRESS,
            API_KEY,
            field("syncSeasonMonitoring", "Sync season monitoring", Flag).help("Monitor the seasons that are monitored there, whatever this list says about monitoring"),
            PROFILES,
            TAGS,
            ROOTS,
            field("languageProfileIds", "Language profiles", Numbers("getLanguageProfiles")).help("Only series with one of these profiles"),
        ],
        fetch: series,
        ..APP
    },
];
fn ask(s: &Settings, path: &str, reach: &Reach) -> Result<Value> {
    let url = format!("{}/api/v3/{path}", s.text("baseUrl").trim_end_matches('/'));
    let reply = reach.send(Request::get(url).header("Accept", "application/json").header("X-Api-Key", &s.text("apiKey")))?;
    ensure!(reply.status != 401, "API Key is invalid");
    ensure!(!(300..400).contains(&reply.status), "The URL is invalid. Is its URL base missing?");
    ensure!(reply.good(), "The other installation answered with HTTP {}", reply.status);
    reply.json()
}
/// Whether a title passes the filters. An empty filter lets everything through.
fn passes(s: &Settings, row: &Value, folder: &str) -> bool {
    let number = |filter: &str, key: &str| {
        let all = s.numbers(filter);
        all.is_empty() || row[key].as_i64().is_some_and(|n| all.contains(&n))
    };
    let tags = s.numbers("tagIds");
    let roots = s.words("rootFolderPaths");
    let place = row[folder].as_str().unwrap_or_default().to_lowercase();
    number("profileIds", "qualityProfileId")
        && number("languageProfileIds", "languageProfileId")
        && (tags.is_empty() || row["tags"].as_array().into_iter().flatten().filter_map(Value::as_i64).any(|t| tags.contains(&t)))
        && (roots.is_empty() || roots.iter().any(|r| place.contains(&r.to_lowercase())))
}
fn films(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let data = ask(s, "movie?excludeLocalCovers=true", reach)?;
    Ok(array(&data)?.iter().filter(|row| passes(s, row, "path")).map(|row| item(row)).collect())
}
fn series(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let data = ask(s, "series", reach)?;
    let seasons = |row: &Value| {
        let all = row["seasons"].as_array().into_iter().flatten();
        all.filter_map(|n| Some((n["seasonNumber"].as_i64()?, n["monitored"] == true))).collect()
    };
    Ok(array(&data)?
        .iter()
        .filter(|row| passes(s, row, "rootFolderPath"))
        .map(|row| Item { tvdb: row["tvdbId"].as_i64().unwrap_or(0), seasons: if s.flag("syncSeasonMonitoring") { seasons(row) } else { vec![] }, ..item(row) })
        .collect())
}
fn item(row: &Value) -> Item {
    Item { title: row["title"].as_str().unwrap_or_default().to_owned(), year: row["year"].as_i64().unwrap_or(0), tmdb: row["tmdbId"].as_i64().unwrap_or(0), ..Item::default() }
}
fn choices(s: &Settings, name: &str, _: &Fields, reach: &Reach) -> Result<Value> {
    if s.text("apiKey").trim().is_empty() {
        return Ok(json!({"devices":[]}));
    }
    let (path, label, key) = match name {
        "getProfiles" => ("qualityprofile", "name", "id"),
        "getLanguageProfiles" => ("languageprofile", "name", "id"),
        "getTags" => ("tag", "label", "id"),
        "getRootFolders" => ("rootfolder", "path", "path"),
        _ => return Ok(Value::Null),
    };
    let data = ask(s, path, reach)?;
    let mut options: Vec<_> = array(&data)?.iter().map(|row| json!({"value":row[key],"name":row[label]})).collect();
    options.sort_by_cached_key(|o| o["name"].as_str().unwrap_or_default().to_lowercase());
    Ok(json!({"options":options}))
}
