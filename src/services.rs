//! The services a connection can use: their settings, and how each is told about an event.
//! Formats follow what Radarr and Sonarr send, so existing receivers and scripts keep working.
use super::*;
use fields::{Field, Input, Settings, field};
use http::Request;

pub struct Kind {
    pub name: &'static str,
    pub title: &'static str,
    /// "radarr" when only films use it.
    pub app: &'static str,
    pub events: &'static [&'static str],
    /// Events that Sonarr's version handles and Radarr's doesn't.
    pub not_films: &'static [&'static str],
    pub fields: &'static [Field],
    /// Where the person signs in for this connection, through an app of their own.
    pub account: Option<&'static oauth::Service>,
    pub check: fn(&Settings) -> Result<()>,
    pub test: fn(&Settings) -> Result<()>,
    pub send: fn(&Settings, &Value) -> Result<()>,
    /// What an event means for the server's library, or nothing when that stays as it is.
    pub refresh: fn(&Settings, &Value) -> Option<Value>,
    /// Brings the library up to date for titles whose events are over.
    pub update: fn(&Settings, &[servers::Update]) -> Result<()>,
    /// Where requests go, to lift a pause when the person tries again.
    pub address: fn(&Settings) -> Option<String>,
    pub action: fn(&Settings, &str, &Fields) -> Result<Value>,
}
const MESSAGES: &[&str] = &["grab", "download", "complete", "added", "deleted", "fileDeleted", "health", "restored", "update", "manual", "request"];
pub const EVERYTHING: &[&str] = &["grab", "download", "complete", "rename", "added", "deleted", "fileDeleted", "health", "restored", "update", "manual", "request"];
pub const PLAIN: Kind = Kind {
    name: "",
    title: "",
    app: "",
    events: MESSAGES,
    not_films: &["complete"],
    fields: &[],
    account: None,
    check: |_| Ok(()),
    test: |_| Ok(()),
    send: |_, _| Ok(()),
    refresh: |_, _| None,
    update: |_, _| Ok(()),
    address: |_| None,
    action: |_, _, _| Ok(Value::Null),
};
pub const KINDS: &[Kind] = &[
    WEBHOOK,
    local::EMAIL,
    local::SCRIPT,
    messages::APPRISE,
    messages::DISCORD,
    messages::GOTIFY,
    messages::JOIN,
    messages::MAILGUN,
    messages::NOTIFIARR,
    messages::NTFY,
    messages::PROWL,
    messages::PUSHBULLET,
    messages::PUSHCUT,
    messages::PUSHOVER,
    messages::PUSHSAFER,
    messages::SENDGRID,
    messages::SIGNAL,
    messages::SIMPLEPUSH,
    messages::SLACK,
    messages::TELEGRAM,
    messages::TWITTER,
    servers::PLEX,
    servers::EMBY,
    servers::KODI,
    servers::SYNOLOGY,
    trakt::COLLECTION,
];
pub fn kind(name: &str) -> Result<&'static Kind> {
    KINDS.iter().find(|k| k.name == name).with_context(|| format!("Unsupported connection type {name}"))
}

const WEBHOOK: Kind = Kind {
    name: "Webhook",
    title: "Webhook",
    events: EVERYTHING,
    fields: &[
        field("url", "Webhook URL", Input::Url).needed(),
        field("method", "Method", Input::Pick(&[(1, "POST"), (2, "PUT")])).help("Which HTTP method to use"),
        field("username", "Username", Input::User),
        field("password", "Password", Input::Password),
        field("headers", "Headers", Input::Pairs),
    ],
    test: |s| post_webhook(s, &webhook_test()),
    send: |s, n| post_webhook(s, &payload(n)),
    address: |s| Some(s.text("url")),
    ..PLAIN
};
fn post_webhook(s: &Settings, body: &Value) -> Result<()> {
    let method = if s.number("method") == 2 { "PUT" } else { "POST" };
    let mut request = Request::new(method, s.text("url")).header("Accept", "application/json").json(body);
    let (user, password) = (s.text("username"), s.text("password"));
    if !user.trim().is_empty() || !password.trim().is_empty() {
        request = request.basic(&user, &password);
    }
    for pair in s.get("headers").as_array().into_iter().flatten() {
        request = request.header(pair["key"].as_str().unwrap_or_default(), pair["value"].as_str().unwrap_or_default());
    }
    request.ok()?;
    Ok(())
}
pub fn webhook_test() -> Value {
    json!({"eventType":"Test","instanceName":"Slayarr","applicationUrl":"",
        "movie":{"id":1,"title":"Test Title","year":1970,"releaseDate":"1970-01-01","folderPath":"C:\\testpath","tmdbId":0,"tags":["test-tag"]},
        "remoteMovie":{"tmdbId":1234,"imdbId":"5678","title":"Test title","year":1970},
        "series":{"id":1,"title":"Test Title","path":"C:\\testpath","tvdbId":1234,"tvMazeId":0,"tmdbId":0,"type":"standard","year":0,"tags":["test-tag"]},
        "episodes":[{"id":123,"episodeNumber":1,"seasonNumber":1,"title":"Test title","seriesId":0,"tvdbId":0}],
        "release":{"quality":"Test Quality","qualityVersion":1,"releaseGroup":"Test Group","releaseTitle":"Test Title","indexer":"Test Indexer","size":9999999,"customFormatScore":0}})
}
/// Upstream leaves out what has no value.
pub fn without_nulls(v: Value) -> Value {
    match v {
        Value::Object(map) => map.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, without_nulls(v))).collect(),
        Value::Array(all) => all.into_iter().map(without_nulls).collect(),
        other => other,
    }
}
fn movie_body(m: &Value) -> Value {
    json!({"id":m["id"],"title":m["title"],"year":m["year"],"releaseDate":m["releaseDate"],"folderPath":m["path"],"tmdbId":m["tmdbId"],"imdbId":m["imdbId"],"overview":m["overview"],"genres":m["genres"],"images":m["images"],"tags":m["tags"],"originalLanguage":m["language"]})
}
fn series_body(m: &Value) -> Value {
    json!({"id":m["id"],"title":m["title"],"titleSlug":slug(m["title"].as_str().unwrap_or_default()),"path":m["path"],"tvdbId":m["tvdbId"],"tvMazeId":0,"tmdbId":m["tmdbId"],"imdbId":m["imdbId"],"malIds":[],"aniListIds":[],"type":m["type"],"year":m["year"],"genres":m["genres"],"images":m["images"],"tags":m["tags"],"originalLanguage":m["language"]})
}
pub fn slug(title: &str) -> String {
    let plain: String = title.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    plain.split_whitespace().collect::<Vec<_>>().join("-")
}
fn episode_bodies(n: &Value) -> Value {
    n["episodes"].as_array().into_iter().flatten().map(|e| {
        let mut row = e.clone();
        row["tvdbId"] = json!(0);
        row
    }).collect()
}
fn file_body(f: &Value, tv: bool) -> Value {
    let flags = f["flags"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    json!({"id":f["id"],"relativePath":f["relativePath"],"path":f["path"],"quality":f["quality"],"qualityVersion":f["qualityVersion"],"releaseGroup":f["releaseGroup"],"sceneName":f["sceneName"],
        "indexerFlags":if tv{Value::Null}else if flags.is_empty(){json!("0")}else{json!(flags)},"size":f["size"],"dateAdded":f["dateAdded"],"languages":f["languages"],"mediaInfo":f["mediaInfo"],
        "sourcePath":f["sourcePath"],"recycleBinPath":f["recycleBinPath"],"previousRelativePath":f["previousRelativePath"],"previousPath":f["previousPath"]})
}
fn files_body(v: &Value, tv: bool) -> Value {
    v.as_array().into_iter().flatten().map(|f| file_body(f, tv)).collect()
}
/// "singleEpisode", "multiEpisode" or "seasonPack", as Sonarr names what a release holds.
pub fn release_type(n: &Value) -> &'static str {
    let title = n["release"]["title"].as_str().unwrap_or_default();
    match n["episodes"].as_array().map_or(0, Vec::len) {
        _ if episode::read(title).is_some_and(|i| i.full) => "seasonPack",
        0 => "unknown",
        1 => "singleEpisode",
        _ => "multiEpisode",
    }
}
fn grabbed_release(n: &Value) -> Value {
    let r = &n["release"];
    let flags = if r.is_null() { &n["file"]["flags"] } else { &r["flags"] };
    let mut out = json!({"releaseTitle":r["title"],"indexer":r["indexer"],"size":r["size"],"indexerFlags":flags});
    if n["tv"] == true {
        out["releaseType"] = json!(release_type(n));
    } else if r.is_null() {
        out["size"] = json!(0);
    }
    out
}
pub fn payload(n: &Value) -> Value {
    languages::outward(body_of(n), n["tv"] == true)
}
fn body_of(n: &Value) -> Value {
    let tv = n["tv"] == true;
    let media = &n["media"];
    let event = n["event"].as_str().unwrap_or_default();
    let name = match (event, tv) {
        ("grab", _) => "Grab",
        ("download" | "complete", _) => "Download",
        ("rename", _) => "Rename",
        ("added", false) => "MovieAdded",
        ("added", true) => "SeriesAdd",
        ("deleted", false) => "MovieDelete",
        ("deleted", true) => "SeriesDelete",
        ("fileDeleted", false) => "MovieFileDelete",
        ("fileDeleted", true) => "EpisodeFileDelete",
        ("health", _) => "Health",
        ("restored", _) => "HealthRestored",
        ("update", _) => "ApplicationUpdate",
        ("request", _) => "Request",
        _ => "ManualInteractionRequired",
    };
    let mut out = json!({"eventType":name,"instanceName":"Slayarr","applicationUrl":""});
    let mut put = |fields: Value| out.as_object_mut().unwrap().extend(fields.as_object().cloned().unwrap_or_default());
    if tv {
        put(json!({"series":series_body(media)}));
        if n["episodes"].is_array() && event != "rename" {
            put(json!({"episodes":episode_bodies(n)}));
        }
    } else if !media.is_null() {
        put(json!({"movie":movie_body(media)}));
        if matches!(event, "grab" | "download") {
            put(json!({"remoteMovie":{"tmdbId":media["tmdbId"],"imdbId":media["imdbId"],"title":media["title"],"year":media["year"]}}));
        }
    }
    let client = json!({"downloadClient":n["client"],"downloadClientType":n["clientType"],"downloadId":n["downloadId"]});
    let file = if tv { "episodeFile" } else { "movieFile" };
    let r = &n["release"];
    match event {
        "grab" => {
            put(client);
            put(json!({"release":{"quality":r["quality"],"qualityVersion":r["qualityVersion"],"releaseGroup":r["group"],"releaseTitle":r["title"],"indexer":r["indexer"],"size":r["size"],"customFormatScore":r["score"],"customFormats":r["formats"],"languages":r["languages"],"indexerFlags":r["flags"]},"customFormatInfo":n["formats"]}));
        }
        "download" => {
            put(client);
            let old = files_body(&n["replaced"], tv);
            let upgrade = old.as_array().is_some_and(|a| !a.is_empty());
            put(json!({file:file_body(&n["file"], tv),"isUpgrade":upgrade,"customFormatInfo":n["formats"],"release":grabbed_release(n)}));
            if upgrade {
                put(json!({"deletedFiles":old}));
            }
        }
        "complete" => {
            put(client);
            let files = files_body(&n["files"], tv);
            put(json!({"fileCount":files.as_array().map(Vec::len),"episodeFiles":files,"release":grabbed_release(n),"sourcePath":n["sourcePath"],"destinationPath":n["destinationPath"]}));
        }
        "rename" => put(json!({if tv {"renamedEpisodeFiles"} else {"renamedMovieFiles"}:files_body(&n["renamed"], tv)})),
        "added" if !tv => put(json!({"addMethod":n["addMethod"]})),
        "deleted" => {
            put(json!({"deletedFiles":n["deletedFiles"]}));
            if !tv {
                put(json!({"movieFolderSize":0}));
            }
        }
        "fileDeleted" => put(json!({file:file_body(&n["file"], tv),"deleteReason":n["reason"]})),
        "health" | "restored" => put(n["health"].clone()),
        "request" => put(json!({"message":n["message"],"request":n["request"]})),
        "update" => put(json!({"message":n["message"],"previousVersion":n["previousVersion"],"newVersion":n["newVersion"]})),
        "manual" => {
            put(client);
            put(json!({"downloadInfo":{"quality":r["quality"],"qualityVersion":r["qualityVersion"],"title":r["title"],"size":r["size"]},"downloadStatus":n["status"],"downloadStatusMessages":n["statusMessages"],"customFormatInfo":n["formats"],"release":grabbed_release(n)}));
        }
        _ => (),
    }
    without_nulls(out)
}
