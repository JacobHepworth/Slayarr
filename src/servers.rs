//! Media servers: which folder of theirs has changed. Changes are gathered for a moment, as upstream
//! does, so that a season arriving at once is one update.
use super::*;
use fields::{Input, Settings, field};
use http::Request;
use messages::{Named, heading, message};
use services::{Kind, PLAIN};

/// The title of an update, and what its notices said about it.
pub struct Update {
    pub tv: bool,
    pub media: Value,
    pub info: Vec<Value>,
}
fn host(s: &Settings, most: i64) -> Result<()> {
    let host = s.text("host");
    ensure!(
        !host.is_empty() && !host.contains(['/', '@', '?', '#']) && !host.chars().any(|c| c.is_whitespace() || c.is_control()),
        "Host must be a host name or address, without http://"
    );
    ensure!((1..=most).contains(&s.number("port")), "Port must be between 1 and 65535");
    ensure!(!s.text("urlBase").contains("://"), "URL base must be a path");
    Ok(())
}
fn mapping(s: &Settings) -> Result<()> {
    ensure!(s.text("mapFrom").is_empty() == s.text("mapTo").is_empty(), "Enter both paths of the mapping, or neither");
    Ok(())
}
fn base(s: &Settings) -> String {
    let host = s.text("host");
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host };
    let path = s.text("urlBase");
    let path = path.trim_matches('/');
    format!("{}://{host}:{}{}{path}", if s.flag("useSsl") { "https" } else { "http" }, s.number("port"), if path.is_empty() { "" } else { "/" })
}
/// A path of Slayarr's as the media server knows it.
fn mapped(s: &Settings, path: &str) -> String {
    let (from, to) = (s.text("mapFrom"), s.text("mapTo"));
    if to.is_empty() {
        return path.into();
    }
    let slash = separator(&to);
    match path.strip_prefix(from.trim_end_matches('/')) {
        Some("") => to,
        Some(rest) if rest.starts_with('/') => format!("{}{slash}{}", to.trim_end_matches(slash), rest[1..].replace('/', slash)),
        _ => path.into(),
    }
}
fn separator(path: &str) -> &'static str {
    if path.contains('\\') { "\\" } else { "/" }
}
fn same(a: &str, b: &str) -> bool {
    let clean = |p: &str| {
        let short = p.trim_end_matches(['/', '\\']).to_owned();
        if p.contains('\\') { short.to_lowercase() } else { short }
    };
    clean(a) == clean(b)
}
const FROM: &str = "A folder as Slayarr sees it. Needed when the media server sees it somewhere else";
const TO: &str = "The same folder as the media server sees it";
/// Whether the event changed files of the title. Slayarr keeps the files of a title that is removed.
fn moved(n: &Value) -> bool {
    match n["event"].as_str().unwrap_or_default() {
        "download" | "complete" | "rename" | "fileDeleted" => true,
        "added" => n["tv"] == true,
        "deleted" => n["deletedFiles"] == true,
        _ => false,
    }
}

pub const PLEX: Kind = Kind {
    name: "PlexServer",
    title: "Plex Media Server",
    events: &["download", "complete", "rename", "added", "deleted", "fileDeleted"],
    not_films: &["complete", "added"],
    fields: &[
        field("server", "Server", Input::Choose("servers")).help("Pick one of your servers after signing in, or enter its address below"),
        field("host", "Host", Input::Text).needed(),
        field("port", "Port", Input::Number).or("32400"),
        field("useSsl", "Use SSL", Input::Flag).help("Connect to Plex over HTTPS"),
        field("urlBase", "URL base", Input::Text).help("Path in front of Plex's own addresses, such as /plex"),
        field("authToken", "Auth token", Input::Key),
        field("signIn", "Sign in with plex.tv", Input::SignIn).or("\"startOAuth\""),
        field("updateLibrary", "Update library", Input::Flag).or("true"),
        field("mapFrom", "Map paths from", Input::Text).help(FROM),
        field("mapTo", "Map paths to", Input::Text).help(TO),
    ],
    check: |s| host(s, 65535).and_then(|_| mapping(s)),
    test: |s| {
        plex::keep_alive(&s.text("authToken"));
        ensure!(!sections(s)?.is_empty(), "Plex needs at least one library with films or series");
        Ok(())
    },
    send: |s, n| {
        if moved(n) {
            plex::keep_alive(&s.text("authToken"));
        }
        Ok(())
    },
    refresh: |s, n| (moved(n) && s.flag("updateLibrary")).then_some(Value::Null),
    update: |s, all| {
        let version = ask_plex(s, "identity", &[])?["version"].as_str().unwrap_or_default().to_owned();
        ensure!(!version.starts_with("1.3.0."), "Plex Media Server {version} can't update a single folder. Upgrade it to 1.3.1 or later");
        let sections = sections(s)?;
        for one in all {
            let (Some(path), Some(root)) = (one.media["path"].as_str(), one.media["root"].as_str()) else { continue };
            let inside = path.strip_prefix(root).unwrap_or(path).trim_matches('/');
            let root = mapped(s, root);
            let mine: Vec<_> = sections.iter().filter(|x| x.tv == one.tv).collect();
            // One location is enough for a section that has the folder. When none has it, each is tried.
            let mut places: Vec<_> = mine.iter().filter_map(|x| Some((&x.key, x.paths.iter().find(|p| same(p, &root))?))).collect();
            if places.is_empty() {
                places = mine.iter().flat_map(|x| x.paths.iter().map(|p| (&x.key, p))).collect();
            }
            for (key, place) in places {
                let slash = separator(place);
                let folder = format!("{}{slash}{}", place.trim_end_matches(slash), inside.replace('/', slash));
                ask_plex(s, &format!("library/sections/{key}/refresh"), &[("path", &folder)])?;
            }
        }
        Ok(())
    },
    address: |s| Some(base(s)),
    action: |s, name, query| plex::account(name, &s.text("authToken"), query),
    ..PLAIN
};
struct Section {
    key: String,
    tv: bool,
    paths: Vec<String>,
}
fn ask_plex(s: &Settings, path: &str, more: &[(&str, &str)]) -> Result<Value> {
    let reply = Request::get(plex::address(&format!("{}/{path}", base(s)), &s.text("authToken"), more)?).header("Accept", "application/json").send()?;
    ensure!(reply.status != 401, "Plex rejected the auth token");
    ensure!(reply.good(), "Unable to connect to Plex Media Server (HTTP {})", reply.status);
    if reply.body.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    let mut body = reply.json()?;
    // Old servers have no container around the answer.
    let body = if body["MediaContainer"].is_null() { body } else { body["MediaContainer"].take() };
    ensure!(body["error"].as_str().is_none_or(str::is_empty), "{}", body["error"].as_str().unwrap_or_default());
    Ok(body)
}
fn sections(s: &Settings) -> Result<Vec<Section>> {
    let found = ask_plex(s, "library/sections", &[])?;
    let rows = found["Directory"].as_array().or(found["_children"].as_array());
    Ok(rows
        .into_iter()
        .flatten()
        .filter(|d| d["type"] == "movie" || d["type"] == "show")
        .map(|d| Section {
            key: d["key"].as_str().map_or_else(|| d["key"].to_string(), str::to_owned),
            tv: d["type"] == "show",
            paths: d["Location"].as_array().or(d["_children"].as_array()).into_iter().flatten().filter_map(|l| l["path"].as_str().map(str::to_owned)).collect(),
        })
        .collect())
}

pub const EMBY: Kind = Kind {
    name: "MediaBrowser",
    title: "Emby / Jellyfin",
    events: &["grab", "download", "complete", "rename", "added", "deleted", "fileDeleted", "health", "restored", "update"],
    not_films: &["complete", "added"],
    fields: &[
        field("host", "Host", Input::Text).needed(),
        field("port", "Port", Input::Number).or("8096"),
        field("useSsl", "Use SSL", Input::Flag).help("Connect to Emby or Jellyfin over HTTPS"),
        field("urlBase", "URL base", Input::Text).help("Path in front of the server's own addresses, such as /emby"),
        field("apiKey", "API key", Input::Key).needed(),
        field("notify", "Send notifications", Input::Flag).help("Through the notification services set up in Emby. Jellyfin doesn't support this"),
        field("updateLibrary", "Update library", Input::Flag).or("true").help("After an import, a rename or a deletion"),
        field("mapFrom", "Map paths from", Input::Text).help(FROM),
        field("mapTo", "Map paths to", Input::Text).help(TO),
    ],
    check: |s| host(s, 65535).and_then(|_| mapping(s)),
    test: |s| {
        let reply = emby(s, "GET", "System/Configuration").send()?;
        ensure!(reply.status != 401, "The API key is wrong");
        ensure!(reply.good(), "Unable to connect to the server (HTTP {})", reply.status);
        if s.flag("notify") {
            let reply = note(s, "Test from Slayarr", "Your settings work.")?;
            ensure!(reply.status != 404, "This server doesn't support notifications. Turn off \"Send notifications\"");
            ensure!(reply.good(), "The server refused the notification (HTTP {})", reply.status);
        }
        Ok(())
    },
    send: |s, n| {
        let quiet = n["event"] == "rename" || n["event"] == "deleted" && n["tv"] != true && !moved(n);
        if s.flag("notify") && !quiet {
            let reply = note(s, &heading(n, Named::Always, false), message(n))?;
            ensure!(reply.good(), "The server refused the notification (HTTP {})", reply.status);
        }
        Ok(())
    },
    refresh: |s, n| {
        // Sonarr also reports a series whose files stay.
        let changed = moved(n) || n["event"] == "deleted" && n["tv"] == true;
        (changed && s.flag("updateLibrary")).then(|| {
            json!(match n["event"].as_str().unwrap_or_default() {
                "rename" => "Modified",
                "deleted" | "fileDeleted" => "Deleted",
                _ => "Created",
            })
        })
    },
    update: |s, all| {
        for one in all {
            let mut paths = known_paths(s, one)?;
            if let Some(path) = one.media["path"].as_str() {
                let path = mapped(s, path);
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            // Different changes at once are for the server to work out.
            let kind = if one.info.len() == 1 { one.info[0].clone() } else { Value::Null };
            for path in paths {
                let body = services::without_nulls(json!({"Updates":[{"Path":path,"UpdateType":kind}]}));
                emby(s, "POST", "Library/Media/Updated").json(&body).ok()?;
            }
        }
        Ok(())
    },
    address: |s| Some(base(s)),
    ..PLAIN
};
fn emby(s: &Settings, method: &'static str, path: &str) -> Request {
    let key = s.text("apiKey");
    Request::new(method, format!("{}/{path}", base(s)))
        .header("Accept", "application/json")
        .header("X-MediaBrowser-Token", &key)
        .header("Authorization", &format!("MediaBrowser Token=\"{key}\""))
}
fn note(s: &Settings, title: &str, text: &str) -> Result<http::Reply> {
    emby(s, "POST", "Notifications/Admin").json(&json!({"Name":title,"Description":text})).send()
}
/// Folders in which the server has this title: those with its ID or else those with its name.
fn known_paths(s: &Settings, one: &Update) -> Result<Vec<String>> {
    let kind = if one.tv { "Series" } else { "Movie" };
    let query = [("recursive", "true"), ("includeItemTypes", kind), ("fields", "Path,ProviderIds"), ("years", &one.media["year"].to_string())];
    let found = emby(s, "GET", &http::with_query("Items", &query)).ok()?.json()?;
    let text = |v: &Value| v.as_str().map_or_else(|| v.as_i64().filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default(), str::to_owned);
    let media = &one.media;
    let ids = if one.tv { &[("Tvdb", "tvdbId"), ("Imdb", "imdbId"), ("Tmdb", "tmdbId")][..] } else { &[("Tmdb", "tmdbId"), ("Imdb", "imdbId")][..] };
    let (mut by_id, mut by_name) = (vec![], vec![]);
    for item in found["Items"].as_array().into_iter().flatten() {
        let Some(path) = item["Path"].as_str() else { continue };
        let matches = ids.iter().any(|(theirs, ours)| {
            let id = text(&item["ProviderIds"][*theirs]);
            !id.is_empty() && id != "0" && id == text(&media[*ours])
        });
        let list = if matches { &mut by_id } else if item["Name"] == media["title"] { &mut by_name } else { continue };
        if !list.iter().any(|p| p == path) {
            list.push(path.to_owned());
        }
    }
    Ok(if by_id.is_empty() { by_name } else { by_id })
}

pub const KODI: Kind = Kind {
    name: "Xbmc",
    title: "Kodi",
    events: services::EVERYTHING,
    not_films: &["complete", "added"],
    fields: &[
        field("host", "Host", Input::Text).needed(),
        field("port", "Port", Input::Number).or("8080"),
        field("useSsl", "Use SSL", Input::Flag).help("Connect to Kodi over HTTPS"),
        field("urlBase", "URL base", Input::Text).or("\"/jsonrpc\"").help("Path of Kodi's JSON-RPC service"),
        field("username", "Username", Input::User),
        field("password", "Password", Input::Password),
        field("displayTime", "Display time", Input::Number).or("5").help("Seconds that a notification stays on screen"),
        field("notify", "Show notifications", Input::Flag),
        field("updateLibrary", "Update library", Input::Flag).help("After an import or a rename"),
        field("cleanLibrary", "Clean library", Input::Flag).help("Remove missing files from the library after an update"),
        field("alwaysUpdate", "Always update", Input::Flag).help("Also while a video is playing"),
    ],
    check: |s| {
        host(s, 65535)?;
        ensure!(s.number("displayTime") >= 2, "Display time must be at least 2 seconds");
        Ok(())
    },
    test: |s| show(s, "Test Notification", "Your settings work."),
    send: |s, n| {
        let title = match n["event"].as_str().unwrap_or_default() {
            "grab" => "Slayarr - Grabbed".into(),
            "download" => "Slayarr - Downloaded".into(),
            "complete" => "Slayarr - Imported".into(),
            "added" => "Slayarr - Added".into(),
            "fileDeleted" => "Slayarr - Deleted".into(),
            "deleted" if moved(n) => "Slayarr - Deleted".into(),
            "rename" | "deleted" => return Ok(()),
            "manual" => heading(n, Named::Never, false),
            _ => heading(n, Named::Always, false),
        };
        if s.flag("notify") { show(s, &title, message(n)) } else { Ok(()) }
    },
    refresh: |s, n| {
        let clean = n["event"] != "download" || n["replaced"].as_array().is_some_and(|a| !a.is_empty());
        (moved(n) && (s.flag("updateLibrary") || s.flag("cleanLibrary"))).then(|| json!(clean))
    },
    update: |s, all| {
        for one in all {
            if s.flag("updateLibrary") && !playing(s)? {
                let folder = if one.tv { series_folder(s, &one.media)? } else { film_folder(s, &one.media)? };
                kodi(s, "VideoLibrary.Scan", folder.map_or(json!([]), |f| json!([f])))?;
            }
            if s.flag("cleanLibrary") && one.info.contains(&json!(true)) && !playing(s)? {
                kodi(s, "VideoLibrary.Clean", json!([]))?;
            }
        }
        Ok(())
    },
    address: |s| Some(base(s)),
    ..PLAIN
};
fn kodi(s: &Settings, method: &str, params: Value) -> Result<Value> {
    let mut request = Request::post(base(s)).header("Accept", "application/json").json(&json!({"jsonrpc":"2.0","method":method,"params":params,"id":"slayarr"}));
    let user = s.text("username");
    if !user.trim().is_empty() {
        request = request.basic(&user, &s.text("password"));
    }
    let mut answer = request.ok()?.json()?;
    if !answer["error"].is_null() {
        bail!("Kodi reported error {}: {}", answer["error"]["code"], answer["error"]["message"].as_str().unwrap_or_default());
    }
    Ok(answer["result"].take())
}
fn show(s: &Settings, title: &str, text: &str) -> Result<()> {
    kodi(s, "GUI.ShowNotification", json!([title, text, "info", s.number("displayTime") * 1000]))?;
    Ok(())
}
fn playing(s: &Settings) -> Result<bool> {
    Ok(!s.flag("alwaysUpdate") && kodi(s, "Player.GetActivePlayers", json!([]))?.as_array().is_some_and(|all| all.iter().any(|p| p["type"] == "video")))
}
fn series_folder(s: &Settings, media: &Value) -> Result<Option<String>> {
    let found = kodi(s, "VideoLibrary.GetTvShows", json!([["file", "imdbnumber"]]))?;
    let tvdb = media["tvdbId"].as_i64().filter(|n| *n > 0);
    let mut shows = found["tvshows"].as_array().into_iter().flatten();
    let own = shows.find(|x| x["label"] == media["title"] || tvdb.is_some() && x["imdbnumber"].as_str().and_then(|n| n.parse().ok()) == tvdb);
    Ok(own.and_then(|x| x["file"].as_str()).map(str::to_owned))
}
/// The folder in which Kodi has the film. None when it has none, or several that look right.
fn film_folder(s: &Settings, media: &Value) -> Result<Option<String>> {
    // Kodi 17 speaks version 8 and is the first with several IDs for a film.
    let several = kodi(s, "JSONRPC.Version", json!([]))?["version"]["major"].as_i64().unwrap_or(0) >= 8;
    let wanted = if several { &["file", "imdbnumber", "uniqueid"][..] } else { &["file", "imdbnumber"] };
    let found = kodi(s, "VideoLibrary.GetMovies", json!([wanted]))?;
    let mut folders: Vec<&str> = found["movies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| same_film(x, media))
        .filter_map(|x| kodi_folder(x["file"].as_str()?))
        .filter(|f| last_two(f).is_some_and(|a| last_two(media["path"].as_str().unwrap_or_default()).is_some_and(|b| a == b)))
        .collect();
    folders.sort_unstable();
    folders.dedup();
    Ok(if folders.len() == 1 { Some(folders[0].to_owned()) } else { None })
}
fn same_film(theirs: &Value, media: &Value) -> bool {
    let (tmdb, imdb) = (media["tmdbId"].as_i64().unwrap_or(0), media["imdbId"].as_str().filter(|i| !i.is_empty()));
    let ids = &theirs["uniqueid"];
    if tmdb > 0 && let Some(id) = ids["tmdb"].as_str().and_then(|i| i.parse::<i64>().ok()) {
        return id == tmdb;
    }
    if let (Some(own), Some(id)) = (imdb, ids["imdb"].as_str()) {
        return id == own;
    }
    imdb.is_some_and(|own| theirs["imdbnumber"] == own)
}
const SLASHES: [char; 2] = ['/', '\\'];
fn above(path: &str) -> Option<&str> {
    path.rfind(SLASHES).filter(|i| *i > 0).map(|i| &path[..=i])
}
/// The folder of a file, with its last slash. Discs and films in parts have forms of their own.
fn kodi_folder(file: &str) -> Option<&str> {
    let stack = file.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("stack://"));
    let file = if stack { file[8..].split(" , ").next().unwrap_or_default() } else { file };
    let folder = above(file)?;
    let name = folder.trim_end_matches(SLASHES);
    let last = name.rsplit(SLASHES).next().unwrap_or_default();
    if last.eq_ignore_ascii_case("BDMV") || last.eq_ignore_ascii_case("VIDEO_TS") { above(name) } else { Some(folder) }
}
fn last_two(path: &str) -> Option<[String; 2]> {
    let mut parts = path.split(SLASHES).filter(|p| !p.is_empty()).map(str::to_lowercase).rev();
    let last = parts.next()?;
    Some([parts.next()?, last])
}

pub const SYNOLOGY: Kind = Kind {
    name: "SynologyIndexer",
    title: "Synology Indexer",
    events: PLEX.events,
    not_films: PLEX.not_films,
    fields: &[field("updateLibrary", "Update library", Input::Flag).or("true").help("Runs synoindex, which must be available in the container as /usr/syno/bin/synoindex")],
    test: |_| synology(&["--help"], true).map_err(|_| anyhow::anyhow!("synoindex must be available in the container as /usr/syno/bin/synoindex")),
    send: |s, n| {
        if !s.flag("updateLibrary") || !moved(n) {
            return Ok(());
        }
        let folder = n["media"]["path"].as_str().unwrap_or_default();
        let run = |option: &str, path: &str| if path.is_empty() { Ok(()) } else { synology(&[option, path], false) };
        let file = |f: &Value| f["path"].as_str().unwrap_or_default().to_owned();
        match n["event"].as_str().unwrap_or_default() {
            "download" => {
                for old in n["replaced"].as_array().into_iter().flatten() {
                    run("-d", &file(old))?;
                }
                run("-a", &file(&n["file"]))
            }
            "fileDeleted" => run("-d", &file(&n["file"])),
            "deleted" => run("-D", folder),
            _ => run("-R", folder),
        }
    },
    ..PLAIN
};
/// synoindex is silent when all is well.
fn synology(args: &[&str], chatty: bool) -> Result<()> {
    let out = process("/usr/syno/bin/synoindex").args(args).stdin(std::process::Stdio::null()).output().context("synoindex can't be started")?;
    let said = if out.stderr.is_empty() && !chatty { &out.stdout } else { &out.stderr };
    ensure!(said.is_empty(), "synoindex returned an error: {}", String::from_utf8_lossy(said).trim());
    Ok(())
}

#[test]
fn folders_as_other_programs_write_them() {
    for (file, folder) in [
        ("/films/Sintel (2010)/Sintel.mkv", Some("/films/Sintel (2010)/")),
        ("C:\\Films\\Sintel (2010)\\bdmv\\index.bdmv", Some("C:\\Films\\Sintel (2010)\\")),
        ("stack:///films/Sintel (2010)/a-cd1.mkv , /films/Sintel (2010)/a-cd2.mkv", Some("/films/Sintel (2010)/")),
        ("smb://nas/films/Sintel (2010)/VIDEO_TS/VIDEO_TS.IFO", Some("smb://nas/films/Sintel (2010)/")),
        ("Sintel.mkv", None),
    ] {
        assert_eq!(kodi_folder(file), folder, "{file}");
    }
    let media = json!({"tmdbId":101,"imdbId":"tt1","title":"Sintel"});
    for (theirs, same) in [
        (json!({"imdbnumber":"tt1"}), true),
        (json!({"imdbnumber":"101"}), false),
        (json!({"imdbnumber":"tt1","uniqueid":{"imdb":"tt1","tmdb":"102"}}), false),
        (json!({"uniqueid":{"imdb":"tt2","tmdb":"101"}}), true),
        (json!({"uniqueid":{"imdb":"tt1","tmdb":"x"}}), true),
        (json!({"uniqueid":{"imdb":"tt2"},"imdbnumber":"tt1"}), false),
    ] {
        assert_eq!(same_film(&theirs, &media), same, "{theirs}");
    }
    let stored = json!({"mapFrom":"/app/media/","mapTo":"D:\\Video"});
    let s = Settings { fields: PLEX.fields, stored: &stored };
    assert_eq!(mapped(&s, "/app/media/Movies/Sintel"), "D:\\Video\\Movies\\Sintel");
    assert_eq!(mapped(&s, "/app/media2/x"), "/app/media2/x");
    assert!(same("D:\\Video\\", "d:\\video"));
}
