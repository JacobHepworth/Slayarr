//! Files beside the media that describe it to players: Kodi, Emby, Plex, Roksbox and WDTV.
//! Titles that changed wait in `to_write`. Triggers in the schema put them there. What was written is
//! remembered in `written`, so that a renamed video takes its files along and nothing is written twice.
use super::*;
use fields::{Field, Input, Settings, field};
use rusqlite::OptionalExtension;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Instant,
};

struct Kind {
    app: &'static str,
    name: &'static str,
    label: &'static str,
    fields: &'static [Field],
}
const YES: &str = "true";
const KINDS: [Kind; 8] = [
    Kind {
        app: "radarr",
        name: "XbmcMetadata",
        label: "Kodi (XBMC) / Emby",
        fields: &[
            field("movieMetadata", "Movie Metadata", Input::Flag).or(YES).help("Describes the film in full in an .nfo file"),
            field("useMovieNfo", "Use movie.nfo", Input::Flag).help("Names the file movie.nfo instead of after the video"),
            field("movieMetadataLanguage", "Movie Metadata Language", Input::Number).or("1").help("Used in the .nfo file where TMDB has it"),
            field("movieMetadataURL", "Movie Metadata URL", Input::Flag).help("Adds the addresses of the film at TMDB and IMDb"),
            field("addCollectionName", "Movie Collection Name", Input::Flag).or(YES).help("Names the collection in the .nfo file"),
            field("movieImages", "Movie Images", Input::Flag).or(YES).help("fanart.jpg, poster.jpg"),
        ],
    },
    Kind {
        app: "radarr",
        name: "MediaBrowserMetadata",
        label: "Emby (Legacy)",
        fields: &[field("movieMetadata", "Movie Metadata", Input::Flag).or(YES).help("movie.xml")],
    },
    Kind { app: "radarr", name: "RoksboxMetadata", label: "Roksbox", fields: FILM },
    Kind { app: "radarr", name: "WdtvMetadata", label: "WDTV", fields: FILM },
    Kind {
        app: "sonarr",
        name: "XbmcMetadata",
        label: "Kodi (XBMC) / Emby",
        fields: &[
            field("seriesMetadata", "Series Metadata", Input::Flag).or(YES).help("Describes the series in full in tvshow.nfo"),
            field("seriesMetadataEpisodeGuide", "Series Metadata Episode Guide", Input::Flag).help("Adds the numbers that Kodi finds episodes by to tvshow.nfo"),
            field("seriesMetadataUrl", "Series Metadata URL", Input::Flag).help("Adds the address of the series at TheTVDB to tvshow.nfo"),
            field("episodeMetadata", "Episode Metadata", Input::Flag).or(YES).help("<filename>.nfo"),
            field("episodeImageThumb", "Episode Metadata Image Thumbs", Input::Flag).help("Adds the address of the picture to <filename>.nfo"),
            field("seriesImages", "Series Images", Input::Flag).or(YES).help("fanart.jpg, poster.jpg"),
            field("seasonImages", "Season Images", Input::Flag).or(YES).help("season##-poster.jpg, season-specials-poster.jpg"),
            field("episodeImages", "Episode Images", Input::Flag).or(YES).help("<filename>-thumb.jpg"),
        ],
    },
    Kind {
        app: "sonarr",
        name: "PlexMetadata",
        label: "Plex",
        fields: &[
            field("seriesPlexMatchFile", "Series Plex Match File", Input::Flag).or(YES).help("Creates .plexmatch in the folder of the series"),
            field("episodeMappings", "Episode Mappings", Input::Flag).help("Lists the episodes of every file in .plexmatch"),
        ],
    },
    Kind { app: "sonarr", name: "RoksboxMetadata", label: "Roksbox", fields: SHOW },
    Kind { app: "sonarr", name: "WdtvMetadata", label: "WDTV", fields: SHOW },
];
const FILM: &[Field] = &[
    field("movieMetadata", "Movie Metadata", Input::Flag).or(YES).help("<filename>.xml"),
    field("movieImages", "Movie Images", Input::Flag).or(YES),
];
const SHOW: &[Field] = &[
    field("episodeMetadata", "Episode Metadata", Input::Flag).or(YES).help("<filename>.xml"),
    field("seriesImages", "Series Images", Input::Flag).or(YES),
    field("seasonImages", "Season Images", Input::Flag).or(YES),
    field("episodeImages", "Episode Images", Input::Flag).or(YES),
];
struct Writer {
    id: i64,
    kind: &'static Kind,
    name: String,
    enabled: bool,
    stored: Value,
    tags: Value,
}
impl Writer {
    fn settings(&self) -> Settings<'_> {
        Settings { fields: self.kind.fields, stored: &self.stored }
    }
    fn on(&self, name: &str) -> bool {
        self.settings().flag(name)
    }
}
fn kind(app: &str, name: &str) -> Result<&'static Kind> {
    KINDS.iter().find(|k| k.app == app && k.name == name).context("Unknown kind of metadata")
}
fn load(db: &Connection, app: &str) -> Result<Vec<Writer>> {
    let rows = db
        .prepare_cached("SELECT id,kind,name,enabled,settings,tags FROM writers WHERE app=? ORDER BY id")?
        .query_map([app], |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, name, label, enabled, settings, tags)| {
            Ok(Writer { id, kind: kind(app, &name)?, name: label, enabled, stored: serde_json::from_str(&settings)?, tags: serde_json::from_str(&tags)? })
        })
        .collect()
}
fn resource(w: &Writer) -> Value {
    let mut fields = fields::schema(w.kind.fields, &w.stored, w.kind.app);
    for f in fields.as_array_mut().into_iter().flatten() {
        if f["name"] == "movieMetadataLanguage" {
            f["type"] = json!("select");
            let own = languages::resources(false);
            let own = own.as_array().into_iter().flatten().filter(|l| l["id"] != 0 && l["id"] != languages::ANY);
            f["selectOptions"] = own.enumerate().map(|(n, l)| json!({"value":l["id"],"name":l["name"],"order":n})).collect();
        }
        f["advanced"] = json!(matches!(f["name"].as_str(), Some("movieMetadataURL" | "addCollectionName")));
    }
    let mut out = json!({"id":w.id,"name":w.name,"enable":w.enabled,"implementation":w.kind.name,"implementationName":w.kind.label,"configContract":format!("{}Settings",w.kind.name),
        "infoLink":format!("https://wiki.servarr.com/{}/supported#{}",w.kind.app,w.kind.name.to_lowercase()),"tags":w.tags,"fields":fields});
    if w.kind.name == "MediaBrowserMetadata" {
        out["message"] = json!({"message":"This kind of metadata is outdated and may be removed.","type":"warning"});
    }
    out
}
pub fn list(db: &Connection, tv: bool) -> Result<Value> {
    Ok(load(db, app(tv))?.iter().map(resource).collect())
}
pub fn schema(tv: bool) -> Value {
    let fresh = |kind| {
        let mut row = resource(&Writer { id: 0, kind, name: String::new(), enabled: false, stored: json!({}), tags: json!([]) });
        row["presets"] = json!([]);
        row
    };
    KINDS.iter().filter(|k| k.app == app(tv)).map(fresh).collect()
}
fn app(tv: bool) -> &'static str {
    if tv { "sonarr" } else { "radarr" }
}
pub fn write(db: &mut Connection, method: &Method, app: &str, version: &str, tail: &[&str], v: &Value) -> Result<(Value, u16)> {
    let modern = app == "radarr" || version == "v5";
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let find = |id: &str| -> Result<Writer> {
        let id = id.parse::<i64>().context("Invalid metadata ID")?;
        load(&tx, app)?.into_iter().find(|w| w.id == id).context("Unknown metadata")
    };
    let (mut own, status) = match (method, tail) {
        (Method::Delete, [id]) => {
            tx.execute("DELETE FROM writers WHERE id=?", [find(id)?.id])?;
            tx.commit()?;
            return Ok(if version == "v5" { (Value::Null, 204) } else { (json!({}), 200) });
        }
        (Method::Post, []) => {
            let kind = kind(app, v["implementation"].as_str().unwrap_or_default())?;
            (Writer { id: 0, kind, name: String::new(), enabled: false, stored: json!({}), tags: json!([]) }, 201)
        }
        (Method::Put, [id]) => (find(id)?, 202),
        _ => bail!("Unsupported metadata action"),
    };
    ensure!(v.get("implementation").is_none_or(|i| i.is_null() || i == own.kind.name), "Metadata type mismatch");
    if let Some(name) = v.get("name") {
        own.name = name.as_str().unwrap_or_default().trim().to_owned();
    }
    ensure!(!own.name.is_empty() && own.name.len() <= 120, "Enter a name");
    ensure!(!load(&tx, app)?.iter().any(|w| w.id != own.id && w.name.eq_ignore_ascii_case(&own.name)), "Should be unique");
    if let Some(on) = v.get("enable") {
        own.enabled = on.as_bool().context("Expected boolean enable")?;
    }
    if let Some(tags) = v.get("tags").filter(|t| !t.is_null()) {
        own.tags = json!(tags::read(&tags::chosen(&tx, tags)?));
    }
    own.stored = fields::merge(own.kind.fields, &own.stored, v, app)?;
    let language = languages::from_app(own.settings().number("movieMetadataLanguage"), false);
    ensure!(own.kind.fields[0].name != "movieMetadata" || language.is_some_and(|id| id != languages::ANY) || own.kind.name != "XbmcMetadata", "Unknown language");
    if own.id == 0 {
        own.id = tx.query_row("INSERT INTO writers(app,kind,name) VALUES(?,?,?) RETURNING id", params![app, own.kind.name, own.name], |r| r.get(0))?;
    }
    tx.execute("UPDATE writers SET name=?,enabled=?,settings=?,tags=? WHERE id=?", params![own.name, own.enabled, own.stored.to_string(), own.tags.to_string(), own.id])?;
    if own.enabled {
        everything(&tx, app)?;
    }
    tx.commit()?;
    Ok((resource(&own), if modern || status == 201 { status } else { 202 }))
}
/// Look at every title of one library again.
fn everything(db: &Connection, app: &str) -> Result<()> {
    db.execute(
        if app == "radarr" {
            "INSERT OR REPLACE INTO to_write(app,title) SELECT 'radarr',id FROM media WHERE kind='movie' AND path IS NOT NULL"
        } else {
            "INSERT OR REPLACE INTO to_write(app,title) SELECT DISTINCT 'sonarr',d.series FROM details d JOIN media m ON m.id=d.media_id WHERE d.series IS NOT NULL AND m.path IS NOT NULL"
        },
        [],
    )?;
    Ok(())
}
/// One element of an XML document.
struct Node {
    name: &'static str,
    marks: Vec<(&'static str, String)>,
    text: Option<String>,
    inside: Vec<Node>,
}
fn node(name: &'static str, text: impl Into<Text>) -> Node {
    Node { name, marks: vec![], text: text.into().0, inside: vec![] }
}
fn group(name: &'static str, inside: Vec<Node>) -> Node {
    Node { name, marks: vec![], text: None, inside }
}
/// An element that is empty, with or without an end tag of its own, or has this text.
struct Text(Option<String>);
impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self(Some(s.into()))
    }
}
impl From<String> for Text {
    fn from(s: String) -> Self {
        Self(Some(s))
    }
}
impl From<i64> for Text {
    fn from(n: i64) -> Self {
        Self(Some(n.to_string()))
    }
}
impl From<()> for Text {
    fn from((): ()) -> Self {
        Self(None)
    }
}
impl From<&Value> for Text {
    fn from(v: &Value) -> Self {
        Self(match v {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            v => Some(plain(v)),
        })
    }
}
/// A number without needless decimals.
fn plain(v: &Value) -> String {
    v.as_i64().map(|n| n.to_string()).or_else(|| v.as_f64().map(|n| n.to_string())).unwrap_or_else(|| v.to_string())
}
impl Node {
    fn with(mut self, mark: &'static str, value: impl Into<String>) -> Self {
        self.marks.push((mark, value.into()));
        self
    }
    fn print(&self, depth: usize, out: &mut String) {
        let pad = "  ".repeat(depth);
        out.push_str(&format!("{pad}<{}", self.name));
        for (mark, value) in &self.marks {
            out.push_str(&format!(" {mark}=\"{}\"", escape(value).replace('"', "&quot;")));
        }
        if !self.inside.is_empty() {
            out.push_str(">\n");
            for node in &self.inside {
                node.print(depth + 1, out);
            }
            out.push_str(&format!("{pad}</{}>\n", self.name));
        } else if let Some(text) = &self.text {
            out.push_str(&format!(">{}</{}>\n", escape(text), self.name));
        } else {
            out.push_str(" />\n");
        }
    }
    fn text(&self) -> String {
        let mut out = String::new();
        self.print(0, &mut out);
        out
    }
}
fn escape(s: &str) -> String {
    // XML has no way to write other control characters.
    let s: String = s.chars().filter(|c| (!c.is_control() || matches!(c, '\n' | '\t' | '\r')) && !matches!(c, '\u{fffe}' | '\u{ffff}')).collect();
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
const DECLARED: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\n";

/// A file that belongs beside a title.
struct Sheet {
    /// What it is, to find an earlier one that has another name.
    what: String,
    /// The first title in the video it describes, or 0 for the whole film or series.
    mid: i64,
    path: PathBuf,
    body: Body,
}
enum Body {
    Text(String),
    /// The name of an image at TMDB.
    Image(String),
}
/// A video of a title and what is known about it.
struct Video {
    mid: i64,
    path: PathBuf,
    info: Option<Value>,
    release: String,
    episodes: Vec<Value>,
}
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
fn words(list: &Value) -> Vec<&str> {
    list.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}
/// The name at TMDB of one image of a title.
fn picture(row: &Value, cover: Option<&str>) -> Option<String> {
    let all = || row["images"].as_array().into_iter().flatten();
    let own = |cover: &str| all().find(|i| i["coverType"] == cover);
    let image = match cover {
        Some(cover) => own(cover),
        // Players that show one picture get the poster, or else whatever there is.
        None => own("poster").or_else(|| all().next()),
    };
    Some(image?["remoteUrl"].as_str()?.rsplit('/').next()?.to_owned())
}
fn tag_names(db: &Connection, tags: &Value) -> Result<Vec<String>> {
    Ok(db
        .prepare_cached("SELECT t.label FROM json_each(?) j JOIN api_ids t ON t.id=j.value AND t.domain='tag' ORDER BY t.id")?
        .query_map([if tags.is_array() { tags.to_string() } else { "[]".into() }], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Kodi keeps whether something was watched in the file itself.
fn watched(path: &Path) -> &'static str {
    match fs::read_to_string(path) {
        Ok(text) if text.contains("<watched>true</watched>") => "true",
        _ => "false",
    }
}
fn streams(video: &Video, tv: bool) -> Option<Node> {
    let info = video.info.as_ref()?;
    let shown = probe::resource(info, &video.release);
    let size = |key: &str| info[key].as_f64().unwrap_or(0.0) as f32;
    let seconds = info["seconds"].as_f64().unwrap_or(0.0);
    let ratio = size("width") / size("height");
    let mut picture = vec![
        node("aspect", if ratio.is_nan() { "NaN".into() } else { ratio.to_string() }),
        node("bitrate", &info["bitrate"]),
        node("codec", if tv { &info["codec"] } else { &shown["videoCodec"] }),
        node("framerate", &info["fps"]),
        node("height", &info["height"]),
        node("scantype", &shown["scanType"]),
        node("width", &info["width"]),
    ];
    if tv || seconds > 0.0 {
        picture.push(node("duration", (seconds / 60.0).to_string()));
        picture.push(node("durationinseconds", (seconds.round() as i64).to_string()));
    }
    match info["range"].as_str().unwrap_or_default() {
        "" => picture.push(node("hdrtype", "")),
        "HLG" => picture.push(node("hdrtype", "hlg")),
        "HDR10" | "HDR10Plus" | "PQ" => picture.push(node("hdrtype", "hdr10")),
        range if range.starts_with("DV") => picture.push(node("hdrtype", "dolbyvision")),
        _ => (),
    }
    let mut parts = vec![group("video", picture)];
    let list = |v: &Value, key: &str| v[key].as_array().cloned().unwrap_or_default();
    for (raw, shown) in list(info, "audio").iter().zip(list(&shown, "audioStreams")) {
        parts.push(group("audio", vec![
            node("bitrate", &raw["bitrate"]),
            node("channels", &raw["channels"]),
            if tv { node("codec", sound(raw)) } else { node("codec", &shown["codec"]) },
            node("language", &raw["language"]),
        ]));
    }
    for raw in list(info, "subtitles") {
        parts.push(group("subtitle", vec![node("language", &raw["language"])]));
    }
    Some(group("fileinfo", vec![group("streamdetails", parts)]))
}
/// Kodi's own names of sound formats.
fn sound(stream: &Value) -> String {
    let codec = stream["codec"].as_str().unwrap_or_default();
    match (codec, stream["profile"].as_str().unwrap_or_default()) {
        ("dts", "DTS-HD HRA") => "dtshd_hra",
        ("dts", "DTS-HD MA") => "dtshd_ma",
        ("dts", "DTS-HD MA + DTS:X") => "dtshd_ma_x",
        ("dts", "DTS-HD MA + DTS:X IMAX") => "dtshd_ma_x_imax",
        ("truehd", "Dolby TrueHD + Dolby Atmos") => "truehd_atmos",
        ("eac3", "Dolby Digital Plus + Dolby Atmos") => "eac3_ddp_atmos",
        ("aac", "LC") => "aac_lc",
        ("aac", "HE-AAC") => "he_aac",
        ("aac", "HE-AACv2") => "he_aac_v2",
        ("aac", "SSR") => "aac_ssr",
        ("aac", "LTP") => "aac_ltp",
        _ => codec,
    }
    .into()
}
fn original(leaf: &str) -> String {
    format!("https://image.tmdb.org/t/p/original/{}", leaf.trim_start_matches('/'))
}

/// Everything that is known about a film or series, and the videos it has.
struct Subject {
    app: &'static str,
    title: String,
    folder: PathBuf,
    row: Value,
    /// What TMDB says, as it is stored.
    body: Value,
    videos: Vec<Video>,
}
fn subject(db: &Connection, app: &'static str, title: &str) -> Result<Option<Subject>> {
    let tv = app == "sonarr";
    let id: Option<i64> = if tv {
        db.prepare_cached("SELECT id FROM api_ids WHERE domain='series' AND label=? COLLATE NOCASE")?.query_row([title], |r| r.get(0)).optional()?
    } else {
        db.prepare_cached("SELECT id FROM media WHERE id=? AND kind='movie'")?.query_row([title], |r| r.get(0)).optional()?
    };
    let Some(id) = id else { return Ok(None) };
    let row = compat::read(db, &format!("/{app}/api/v3/{}/{id}", if tv { "series" } else { "movie" }))?;
    let folder = if tv {
        folders::series(db, Path::new("media"), title)?
    } else {
        let stored: String = db.prepare_cached("SELECT title FROM media WHERE id=?")?.query_row([id], |r| r.get(0))?;
        folders::film(db, Path::new("media"), Some(id), &stored)?
    };
    let tmdb = row["tmdbId"].as_i64().unwrap_or(0);
    let body = tmdb::cached(db, if tv { "series" } else { "movie" }, tmdb)?;
    let mut videos: Vec<Video> = vec![];
    let sql = if tv {
        "SELECT m.id,m.path,json_object('id',m.id,'tmdb',d.external_id,'season',d.season,'episode',d.episode,'title',coalesce(d.subtitle,''),'plot',d.summary,'air',m.air,'still',x.still) FROM media m JOIN details d ON d.media_id=m.id LEFT JOIN episode_extra x ON x.media_id=m.id WHERE d.series=? COLLATE NOCASE AND m.path IS NOT NULL AND d.season IS NOT NULL AND d.episode IS NOT NULL ORDER BY d.season,d.episode"
    } else {
        "SELECT id,path,'null' FROM media WHERE id=? AND path IS NOT NULL"
    };
    let found = db
        .prepare_cached(sql)?
        .query_map([title], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (mid, path, episode) in found {
        let episode = serde_json::from_str(&episode)?;
        let path = PathBuf::from(path);
        match videos.iter_mut().find(|v| v.path == path) {
            Some(video) => video.episodes.push(episode),
            // Files elsewhere are left alone.
            None if path.starts_with(&folder) => {
                let raw = path.to_string_lossy().into_owned();
                videos.push(Video { mid, info: probe::known(db, &raw)?, release: quality::release_name(db, &raw)?, path, episodes: vec![episode] });
            }
            None => (),
        }
    }
    Ok(Some(Subject { app, title: title.into(), folder, row, body, videos }))
}
impl Subject {
    fn text(&self, key: &str) -> &str {
        self.row[key].as_str().unwrap_or_default()
    }
    fn number(&self, key: &str) -> i64 {
        self.row[key].as_i64().unwrap_or(0)
    }
    fn day(&self, key: &str) -> Option<&str> {
        self.row[key].as_str()?.get(..10)
    }
    /// The files that one writer wants.
    fn sheets(&self, db: &Connection, w: &Writer) -> Result<Vec<Sheet>> {
        let mut out = vec![];
        let mut add = |what: &str, mid: i64, path: PathBuf, body: Body| out.push(Sheet { what: what.into(), mid, path, body });
        let folder_name = self.folder.file_name().unwrap_or_default().to_string_lossy();
        let one = match w.kind.name {
            "RoksboxMetadata" => Some(format!("{folder_name}.jpg")),
            "WdtvMetadata" => Some("folder.jpg".into()),
            _ => None,
        };
        let covers: Vec<(String, String)> = match &one {
            Some(name) => picture(&self.row, None).map(|leaf| (name.clone(), leaf)).into_iter().collect(),
            None => ["poster", "fanart"].iter().filter_map(|c| Some((format!("{c}.jpg"), picture(&self.row, Some(c))?))).collect(),
        };
        if self.app == "radarr" {
            if w.kind.name != "MediaBrowserMetadata" && w.on("movieImages") {
                for (name, leaf) in covers {
                    add(&format!("image {name}"), 0, self.folder.join(&name), Body::Image(leaf));
                }
            }
            for video in &self.videos {
                let path = match w.kind.name {
                    "XbmcMetadata" if w.on("useMovieNfo") => video.path.with_file_name("movie.nfo"),
                    "XbmcMetadata" => video.path.with_extension("nfo"),
                    "MediaBrowserMetadata" => self.folder.join("movie.xml"),
                    _ => video.path.with_extension("xml"),
                };
                let text = match w.kind.name {
                    "XbmcMetadata" => self.kodi_film(db, w, video, &path)?,
                    _ if !w.on("movieMetadata") => String::new(),
                    "MediaBrowserMetadata" => self.emby_film(),
                    "RoksboxMetadata" => group("video", vec![
                        node("title", self.text("title")),
                        node("genre", words(&self.row["genres"]).join(" / ")),
                        node("description", &self.row["overview"]),
                        node("length", self.number("runtime")),
                    ])
                    .text(),
                    _ => group("details", vec![
                        node("id", self.number("id")),
                        node("title", self.text("title")),
                        node("genre", words(&self.row["genres"]).join(" / ")),
                        node("overview", &self.row["overview"]),
                    ])
                    .text(),
                };
                if !text.is_empty() {
                    add("movie", video.mid, path, Body::Text(text.trim_matches('\n').into()));
                }
            }
            return Ok(out);
        }
        if w.kind.name == "PlexMetadata" {
            if w.on("seriesPlexMatchFile") {
                add("series", 0, self.folder.join(".plexmatch"), Body::Text(self.plex(w)));
            }
            return Ok(out);
        }
        if w.kind.name == "XbmcMetadata" {
            let text = self.kodi_series(db, w)?;
            if !text.is_empty() {
                add("series", 0, self.folder.join("tvshow.nfo"), Body::Text(text));
            }
        }
        if w.on("seriesImages") {
            for (name, leaf) in covers {
                add(&format!("image {name}"), 0, self.folder.join(&name), Body::Image(leaf));
            }
        }
        if w.on("seasonImages") {
            for (season, leaf) in self.body["season_posters"].as_object().into_iter().flatten() {
                let (Ok(season), Some(leaf)) = (season.parse::<i64>(), leaf.as_str()) else { continue };
                let path = match &one {
                    None if season == 0 => self.folder.join("season-specials-poster.jpg"),
                    None => self.folder.join(format!("season{season:02}-poster.jpg")),
                    Some(name) => {
                        let Some(home) = self.season_folder(season)? else { continue };
                        let own = home.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        home.join(if name == "folder.jpg" { name.clone() } else { format!("{own}.jpg") })
                    }
                };
                add(&format!("season {season}"), 0, path, Body::Image(leaf.trim_start_matches('/').into()));
            }
        }
        for video in &self.videos {
            if w.on("episodeMetadata") {
                let path = video.path.with_extension(if one.is_none() { "nfo" } else { "xml" });
                let text = match w.kind.name {
                    "XbmcMetadata" => self.kodi_episodes(w, video, &path),
                    "RoksboxMetadata" => video.episodes.iter().map(|e| self.roksbox(e)).collect(),
                    _ => video.episodes.iter().map(|e| self.wdtv(e)).collect(),
                };
                add("episode", video.mid, path, Body::Text(text.trim_matches('\n').into()));
            }
            if w.on("episodeImages")
                && let Some(still) = video.episodes[0]["still"].as_str()
            {
                let path = match w.kind.name {
                    "XbmcMetadata" => video.path.with_file_name(format!("{}-thumb.jpg", video.path.file_stem().unwrap_or_default().to_string_lossy())),
                    "RoksboxMetadata" => video.path.with_extension("jpg"),
                    _ => video.path.with_extension("metathumb"),
                };
                add("still", video.mid, path, Body::Image(still.trim_start_matches('/').into()));
            }
        }
        Ok(out)
    }
    /// The folder of a season, by the names that Roksbox and WDTV understand.
    fn season_folder(&self, season: i64) -> Result<Option<PathBuf>> {
        static SEASON: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)^season (\d+)|(specials)").unwrap());
        if !self.folder.is_dir() {
            return Ok(None);
        }
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let number = SEASON.captures(&name).and_then(|c| c.get(1).map_or(Some(0), |n| n.as_str().parse().ok()));
            if entry.file_type()?.is_dir() && number == Some(season) {
                return Ok(Some(entry.path()));
            }
        }
        Ok(None)
    }
    fn emby_film(&self) -> String {
        let added = self.text("added");
        // Month first, and both a 24-hour clock and its half of the day, as this format has it.
        let time = |from: usize, to: usize| added.get(from..to).unwrap_or("00");
        let half = if time(11, 13) < "12" { "AM" } else { "PM" };
        let added = format!("{}/{}/{} {} {half}", time(5, 7), time(8, 10), added.get(..4).unwrap_or("0001"), added.get(11..19).unwrap_or("00:00:00"));
        group("Movie", vec![
            node("id", &self.row["imdbId"]),
            node("Status", capital(self.text("status"))),
            node("Added", added),
            node("LockData", "false"),
            node("Overview", &self.row["overview"]),
            node("LocalTitle", self.text("title")),
            node("Rating", self.row["ratings"]["tmdb"]["value"].as_f64().unwrap_or(0.0).to_string()),
            node("ProductionYear", self.number("year")),
            node("RunningTime", self.number("runtime")),
            node("IMDB", &self.row["imdbId"]),
            group("Genres", words(&self.row["genres"]).into_iter().map(|g| node("Genre", g)).collect()),
        ])
        .text()
    }
    fn kodi_film(&self, db: &Connection, w: &Writer, video: &Video, path: &Path) -> Result<String> {
        let mut text = String::new();
        let tmdb = self.number("tmdbId");
        let imdb = self.text("imdbId");
        if w.on("movieMetadata") {
            let wanted = match w.settings().number("movieMetadataLanguage") {
                languages::ORIGINAL => self.row["originalLanguage"]["id"].as_i64(),
                id => Some(id),
            };
            let code = wanted.and_then(|id| languages::from_app(id, false)).and_then(languages::iso).unwrap_or_default();
            // TMDB lists a variety of a language under the language itself.
            let own = |key: &str| {
                let short = code.split('-').next().unwrap_or_default();
                [code, short].iter().find_map(|c| self.body[key][*c].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            };
            let title = own("names").unwrap_or_else(|| self.text("title").into());
            let rating = &self.row["ratings"]["tmdb"];
            let rated = rating["votes"].as_i64().unwrap_or(0) > 0;
            let mut out = vec![node("title", title.as_str()), node("originaltitle", &self.row["originalTitle"]), node("sorttitle", titles::sort_title(&title))];
            if rated {
                let one = group("rating", vec![node("value", &rating["value"]), node("votes", &rating["votes"])]);
                out.push(group("ratings", vec![one.with("name", "themoviedb").with("max", "10").with("default", "true")]));
                out.push(node("rating", &rating["value"]));
            }
            for name in ["userrating", "top250", "outline"] {
                out.push(node(name, ()));
            }
            out.push(node("plot", own("plots").map_or_else(|| Text::from(&self.row["overview"]), Text::from)));
            out.push(node("tagline", ()));
            out.push(node("runtime", self.number("runtime")));
            if let Some(leaf) = picture(&self.row, Some("poster")) {
                out.push(node("thumb", original(&leaf)).with("aspect", "poster").with("preview", original(&leaf)));
            }
            if let Some(leaf) = picture(&self.row, Some("fanart")) {
                out.push(group("fanart", vec![node("thumb", original(&leaf)).with("preview", original(&leaf))]));
            }
            if !self.text("certification").is_empty() {
                out.push(node("mpaa", self.text("certification")));
            }
            out.push(node("playcount", ()));
            out.push(node("lastplayed", ()));
            out.push(node("id", tmdb));
            out.push(node("uniqueid", tmdb).with("type", "tmdb").with("default", "true"));
            if !imdb.is_empty() {
                out.push(node("uniqueid", imdb).with("type", "imdb"));
            }
            out.extend(words(&self.row["genres"]).into_iter().map(|g| node("genre", g)));
            out.push(node("country", ()));
            let collection = &self.row["collection"];
            if w.on("addCollectionName") && collection["title"].as_str().is_some_and(|s| !s.is_empty()) {
                out.push(group("set", vec![node("name", &collection["title"]), node("overview", ())]).with("tmdbcolid", plain(&collection["tmdbId"])));
            }
            out.extend(tag_names(db, &self.row["tags"])?.into_iter().map(|t| node("tag", t)));
            out.push(node("status", capital(self.text("status"))));
            let mut people = db.prepare_cached("SELECT name,role,job,position,photo,crew FROM credits WHERE tmdb=? ORDER BY crew,position,id")?;
            let people = people
                .query_map([tmdb], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, i64>(3)?, r.get::<_, Option<String>>(4)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (name, job) in [("credits", "Screenplay"), ("director", "Director")] {
                out.extend(people.iter().filter(|p| p.2.as_deref() == Some(job)).map(|p| node(name, p.0.as_str())));
            }
            if let Some(day) = self.day("inCinemas") {
                out.push(node("premiered", day));
            }
            out.push(node("year", self.number("year")));
            out.push(node("studio", &self.row["studio"]));
            out.push(node("trailer", format!("plugin://plugin.video.youtube/play/?video_id={}", self.text("youTubeTrailerId"))));
            out.push(node("watched", watched(path)));
            if let Some(streams) = streams(video, false) {
                out.push(streams);
                for (name, role, _, position, photo) in &people {
                    let Some(role) = role else { continue };
                    let mut actor = vec![node("name", name.as_str()), node("role", role.as_str()), node("order", *position)];
                    actor.extend(photo.as_ref().map(|p| node("thumb", original(p))));
                    out.push(group("actor", actor));
                }
            }
            text = format!("{DECLARED}{}", group("movie", out).text());
        }
        if w.on("movieMetadataURL") {
            text.push_str(&format!("https://www.themoviedb.org/movie/{tmdb}\nhttps://www.imdb.com/title/{imdb}\n"));
        }
        Ok(text)
    }
    fn kodi_series(&self, db: &Connection, w: &Writer) -> Result<String> {
        let mut text = String::new();
        let (tvdb, tmdb, imdb) = (self.number("tvdbId"), self.number("tmdbId"), self.text("imdbId"));
        if w.on("seriesMetadata") {
            let mut out = vec![node("title", self.text("title"))];
            let code = self.row["originalLanguage"]["id"].as_i64().and_then(|id| languages::from_app(id, true)).map_or("", languages::three_letters);
            if !code.is_empty() {
                out.push(node("originallanguage", code));
            }
            if self.row["ratings"]["votes"].as_i64().unwrap_or(0) > 0 {
                out.push(node("rating", &self.row["ratings"]["value"]));
            }
            out.push(node("plot", &self.row["overview"]));
            out.push(node("mpaa", &self.row["certification"]));
            // Slayarr knows series by their number at TMDB, and not all of them have one at TheTVDB.
            out.push(node("id", if tvdb > 0 { tvdb } else { tmdb }));
            if tvdb > 0 {
                out.push(node("uniqueid", tvdb).with("type", "tvdb").with("default", "true"));
            }
            if !imdb.is_empty() {
                out.push(node("uniqueid", imdb).with("type", "imdb"));
            }
            if tmdb > 0 {
                let own = node("uniqueid", tmdb).with("type", "tmdb");
                out.push(if tvdb > 0 { own } else { own.with("default", "true") });
            }
            out.extend(words(&self.row["genres"]).into_iter().map(|g| node("genre", g)));
            out.extend(tag_names(db, &self.row["tags"])?.into_iter().map(|t| node("tag", t)));
            out.push(node("status", capital(self.text("status"))));
            if let Some(day) = self.day("firstAired") {
                out.push(node("premiered", day));
            }
            if self.text("status") == "ended"
                && let Some(day) = self.day("lastAired")
            {
                out.push(node("enddate", day));
            }
            out.push(node("studio", &self.row["network"]));
            for person in self.body["cast"].as_array().into_iter().flatten() {
                let mut actor = vec![node("name", &person["name"]), node("role", &person["role"])];
                actor.extend(person["photo"].as_str().map(|p| node("thumb", original(p))));
                out.push(group("actor", actor));
            }
            for season in self.row["seasons"].as_array().into_iter().flatten() {
                if season["title"].as_str().is_some_and(|s| !s.trim().is_empty()) {
                    out.push(node("namedseason", &season["title"]).with("number", plain(&season["seasonNumber"])));
                }
            }
            if w.on("seriesMetadataEpisodeGuide") {
                let mut guide = vec![];
                for (key, value) in [("tvdb", tvdb), ("tmdb", tmdb)] {
                    if value > 0 {
                        guide.push(format!("\"{key}\":\"{value}\""));
                    }
                }
                if !imdb.is_empty() {
                    guide.push(format!("\"imdb\":{}", json!(imdb)));
                }
                out.push(node("episodeguide", format!("{{{}}}", guide.join(","))));
            }
            text = format!("{DECLARED}{}", group("tvshow", out).text()).trim_end().into();
        }
        if w.on("seriesMetadataUrl") && tvdb > 0 {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!("https://www.thetvdb.com/?tab=series&id={tvdb}"));
        }
        Ok(text)
    }
    fn kodi_episodes(&self, w: &Writer, video: &Video, path: &Path) -> String {
        let seen = watched(path);
        let mut text = DECLARED.replace("utf-8", "UTF-8");
        for e in &video.episodes {
            let mut out = vec![node("title", &e["title"]), node("season", &e["season"]), node("episode", &e["episode"]), node("aired", &e["air"]), node("plot", &e["plot"])];
            if let Some(id) = e["tmdb"].as_i64() {
                out.push(node("uniqueid", id).with("type", "tmdb").with("default", "true"));
            }
            out.push(node("uniqueid", &e["id"]).with("type", "sonarr"));
            match e["still"].as_str() {
                None => out.push(node("thumb", ())),
                Some(leaf) if w.on("episodeImageThumb") => out.push(node("thumb", original(leaf))),
                _ => (),
            }
            out.push(node("watched", seen));
            out.extend(streams(video, true));
            text.push_str(&group("episodedetails", out).text());
        }
        text
    }
    fn cast(&self, most: usize, between: &str) -> String {
        let all = self.body["cast"].as_array().into_iter().flatten().take(most);
        all.map(|p| format!("{} - {}", p["name"].as_str().unwrap_or_default(), p["role"].as_str().unwrap_or_default())).collect::<Vec<_>>().join(between)
    }
    fn roksbox(&self, e: &Value) -> String {
        const KNOWN: [&str; 15] = ["G", "NC-17", "PG", "PG-13", "R", "UR", "UNRATED", "NR", "TV-Y", "TV-Y7", "TV-Y7-FV", "TV-G", "TV-PG", "TV-14", "TV-MA"];
        let rating = self.text("certification").to_uppercase();
        group("video", vec![
            node("title", format!("{} - {}x{} - {}", self.text("title"), e["season"], e["episode"], e["title"].as_str().unwrap_or_default())),
            node("year", &e["air"]),
            node("genre", words(&self.row["genres"]).join(" / ")),
            node("actors", self.cast(3, " , ")),
            node("description", &e["plot"]),
            node("length", self.number("runtime")),
            node("mpaa", if KNOWN.contains(&rating.as_str()) { rating } else { "UNRATED".into() }),
        ])
        .text()
    }
    fn wdtv(&self, e: &Value) -> String {
        let (season, episode) = (e["season"].as_i64().unwrap_or(0), e["episode"].as_i64().unwrap_or(0));
        let (series, title) = (self.text("title"), e["title"].as_str().unwrap_or_default());
        group("details", vec![
            node("id", self.number("id")),
            node("title", format!("{series} - {season}x{episode:02} - {title}")),
            node("series_name", series),
            node("episode_name", title),
            node("season_number", format!("{season:02}")),
            node("episode_number", format!("{episode:02}")),
            node("firstaired", &e["air"]),
            node("genre", words(&self.row["genres"]).join(" / ")),
            node("actor", self.cast(usize::MAX, " / ")),
            node("overview", &e["plot"]),
        ])
        .text()
    }
    fn plex(&self, w: &Writer) -> String {
        let mut text = format!("Title: {}\nYear: {}\nTvdbId: {}\nImdbId: {}\n", self.text("title"), self.number("year"), self.number("tvdbId"), self.text("imdbId"));
        if w.on("episodeMappings") {
            for video in &self.videos {
                let number = |e: &Value| e["episode"].as_i64().unwrap_or(0);
                let season = video.episodes[0]["season"].as_i64().unwrap_or(0);
                let which = if season == 0 {
                    format!("SP{:02}", number(&video.episodes[0]))
                } else {
                    format!("S{season:02}{}", video.episodes.iter().map(|e| format!("E{:02}", number(e))).collect::<Vec<_>>().join("-"))
                };
                let file = video.path.strip_prefix(&self.folder).unwrap_or(&video.path);
                text.push_str(&format!("Episode: {which}: {}\n", file.display()));
            }
        }
        text
    }
}

/// Says inside a JPEG picture that it came from TMDB. The picture itself stays as it is.
fn credited(data: Vec<u8>) -> Vec<u8> {
    const CREDIT: &[u8] = b"Image from TMDB (https://www.themoviedb.org). This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB.";
    if !data.starts_with(&[0xff, 0xd8, 0xff]) {
        return data;
    }
    // Headers of the format itself have to stay in front.
    let mut at = 2;
    while let [0xff, 0xe0..=0xef, high, low, ..] = data[at..] {
        let next = at + 2 + u16::from_be_bytes([high, low]) as usize;
        if next >= data.len() {
            break;
        }
        at = next;
    }
    let mut out = data[..at].to_vec();
    out.extend([0xff, 0xfe]);
    out.extend((CREDIT.len() as u16 + 2).to_be_bytes());
    out.extend(CREDIT);
    out.extend(&data[at..]);
    out
}
#[test]
fn pictures_name_their_source() {
    let picture = [&[0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2][..], &[0xff, 0xdb, 0, 3, 9]].concat();
    let out = credited(picture.clone());
    assert_eq!((&out[..8], &out[8..10], &out[out.len() - 5..]), (&picture[..8], &[0xff, 0xfe][..], &picture[8..]));
    assert_eq!(out.len(), picture.len() + 2 + u16::from_be_bytes([out[10], out[11]]) as usize);
    assert_eq!(credited(b"\x89PNG".to_vec()), b"\x89PNG");
}
fn hash(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}
/// Whether a file was written by a program of this kind, and not brought by a release.
fn ours(path: &Path) -> bool {
    static OWN: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("<(movie|tvshow|episodedetails|artist|album|musicvideo|video|details|Movie)>").unwrap());
    path.file_name().is_some_and(|n| n == ".plexmatch")
        || path.metadata().is_ok_and(|m| m.len() <= 10 << 20) && fs::read(path).is_ok_and(|d| OWN.is_match(&String::from_utf8_lossy(&d)))
}
/// Delete a file that Slayarr wrote, unless something changed it since.
fn unwrite(path: &str, hashed: &str) -> bool {
    let path = Path::new(path);
    !path.is_symlink() && fs::read(path).is_ok_and(|d| hash(&d) == hashed) && fs::remove_file(path).is_ok()
}
fn note(db: &Connection, text: String) -> Result<()> {
    db.execute("INSERT INTO events(note) SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM events WHERE note=?1 AND stamp>datetime('now','-1 day'))", [text])?;
    Ok(())
}
fn put(db: &Connection, w: &Writer, title: &str, sheet: &Sheet, fetched: Option<i64>) -> Result<bool> {
    let name = sheet.path.file_name().and_then(|s| s.to_str()).context("Unsupported filename")?;
    let home = files::scoped(&sheet.path.parent().context("Missing folder")?.to_string_lossy())?;
    files::component(name)?;
    let to = home.join(name);
    let raw = to.to_string_lossy().into_owned();
    ensure!(!to.is_symlink(), "Links are excluded");
    let guard = || library::FILE_CHANGES.lock().map_err(|_| anyhow::anyhow!("Media operation interrupted"));
    let key = params![w.id, title, sheet.what, sheet.mid];
    let known: Option<(String, String)> = db
        .prepare_cached("SELECT path,hash FROM written WHERE writer=? AND title=? AND what=? AND mid=?")?
        .query_row(key, |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let mut last = String::new();
    if let Some((old, hashed)) = known {
        last = hashed;
        // The video has another name now.
        let _guard = guard()?;
        if old != raw && Path::new(&old).is_file() && !to.exists() && !Path::new(&old).is_symlink() {
            fs::rename(&old, &to)?;
        }
    }
    let data = match &sheet.body {
        // As upstream, a picture that is there stays, whoever brought it.
        Body::Image(_) if to.exists() => {
            db.execute("UPDATE written SET path=? WHERE writer=? AND title=? AND what=? AND mid=?", params![raw, w.id, title, sheet.what, sheet.mid])?;
            return Ok(false);
        }
        Body::Image(leaf) => credited(covers::original(db, leaf)?),
        Body::Text(text) => text.as_bytes().to_vec(),
    };
    let new = hash(&data);
    // A text is as old as what TMDB said.
    let since = fetched.filter(|_| matches!(sheet.body, Body::Text(_)));
    let _guard = guard()?;
    let fresh = to.exists() && last == new;
    if !fresh {
        if to.exists() && last.is_empty() && !ours(&to) {
            // A file that came with a release keeps its contents under another name.
            let aside = home.join(format!("{name}-orig"));
            ensure!(!aside.exists() && !aside.is_symlink(), "{} is in the way", to.display());
            fs::rename(&to, &aside)?;
        }
        let part = home.join(format!("{name}.partial"));
        ensure!(!part.is_symlink(), "Links are excluded");
        if let Err(e) = fs::write(&part, &data).and_then(|()| fs::rename(&part, &to)) {
            let _ = fs::remove_file(&part);
            return Err(e.into());
        }
        attributes::permit(db, [to.as_path()])?;
    }
    db.prepare_cached("INSERT OR REPLACE INTO written(writer,title,what,mid,path,hash,image,stamp) VALUES(?,?,?,?,?,?,?,coalesce(?,unixepoch()))")?
        .execute(params![w.id, title, sheet.what, sheet.mid, raw, new, matches!(sheet.body, Body::Image(_)), since])?;
    Ok(!fresh)
}
/// Write what one title needs. An image that can't be had now is reported at the end.
fn serve(db: &Connection, app: &'static str, title: &str) -> Result<usize> {
    let gone = db
        .prepare_cached("SELECT t.path,t.hash FROM written t JOIN writers w ON w.id=t.writer AND w.app=? LEFT JOIN media m ON m.id=t.mid WHERE t.title=? AND t.mid>0 AND m.path IS NULL")?
        .query_map([app, title], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (path, hashed) in gone {
        // Its video left the library.
        let _guard = library::FILE_CHANGES.lock().map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
        if unwrite(&path, &hashed) || !Path::new(&path).exists() {
            db.execute("DELETE FROM written WHERE path=?", [&path])?;
        }
    }
    let Some(subject) = subject(db, app, title)? else { return Ok(0) };
    if !subject.folder.is_dir() {
        return Ok(0);
    }
    let fetched: Option<i64> = db
        .prepare_cached("SELECT fetched FROM tmdb_fetched WHERE kind=? AND tmdb=?")?
        .query_row(params![if app == "sonarr" { "series" } else { "movie" }, subject.number("tmdbId")], |r| r.get(0))
        .optional()?;
    let (mut count, mut later) = (0, None);
    for w in load(db, app)?.iter().filter(|w| w.enabled) {
        for sheet in subject.sheets(db, w)? {
            match put(db, w, &subject.title, &sheet, fetched) {
                Ok(new) => count += new as usize,
                Err(e) => {
                    let lost = e.is::<outbound::Gone>();
                    note(db, format!("Could not write {}. {e:#}", sheet.path.display()))?;
                    if !lost {
                        later = Some(e);
                    }
                    // The other pictures would wait for the same thing.
                    if matches!(sheet.body, Body::Image(_)) && outbound::remaining().unwrap_or(1) > 0 {
                        break;
                    }
                }
            }
        }
    }
    match later {
        Some(e) if count == 0 => Err(e),
        Some(_) => {
            db.execute("INSERT OR REPLACE INTO to_write(app,title,due) VALUES(?,?,unixepoch()+600)", params![app, title])?;
            Ok(count)
        }
        None => Ok(count),
    }
}
/// TMDB allows no copy of its texts and images for longer than this.
/// Texts are written again with what is known now. Those that nothing writes any more go a day later.
fn expire(db: &Connection) -> Result<()> {
    let old = db
        .prepare_cached("SELECT DISTINCT t.path,t.hash FROM written t LEFT JOIN writers w ON w.id=t.writer WHERE t.stamp<unixepoch()-180*86400 AND (t.image=1 OR coalesce(w.enabled,0)=0 OR t.stamp<unixepoch()-181*86400)")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    db.execute("INSERT OR IGNORE INTO to_write(app,title) SELECT w.app,t.title FROM written t JOIN writers w ON w.id=t.writer AND w.enabled=1 WHERE t.image=0 AND t.stamp<unixepoch()-180*86400", [])?;
    for (path, hashed) in old {
        let _guard = library::FILE_CHANGES.lock().map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
        // An unreachable disk keeps the entry, so that the picture goes once it is back.
        if unwrite(&path, &hashed) || Path::new(&path).parent().is_some_and(Path::is_dir) {
            db.execute("INSERT OR REPLACE INTO to_write(app,title) SELECT w.app,t.title FROM written t JOIN writers w ON w.id=t.writer AND w.enabled=1 WHERE t.path=?", [&path])?;
            db.execute("DELETE FROM written WHERE path=?", [&path])?;
        }
    }
    Ok(())
}
/// Folders of deleted titles in which only Slayarr's own files are left go too.
fn leftovers(db: &Connection) -> Result<()> {
    let rows = db
        .prepare_cached("SELECT DISTINCT t.path,t.hash FROM written t JOIN writers w ON w.id=t.writer WHERE CASE w.app WHEN 'radarr' THEN NOT EXISTS(SELECT 1 FROM media WHERE id=CAST(t.title AS INTEGER)) ELSE NOT EXISTS(SELECT 1 FROM details WHERE series=t.title) END")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    for folder in rows.keys().filter_map(|p| Path::new(p).parent()).collect::<std::collections::BTreeSet<_>>() {
        let Ok(inside) = fs::read_dir(folder) else { continue };
        let inside: Vec<_> = inside.flatten().map(|e| e.path().to_string_lossy().into_owned()).collect();
        if inside.iter().all(|p| rows.contains_key(p)) {
            let _guard = library::FILE_CHANGES.lock().map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
            for path in &inside {
                if unwrite(path, &rows[path]) {
                    db.execute("DELETE FROM written WHERE path=?", [path])?;
                }
            }
            let _ = fs::remove_dir(folder);
        }
    }
    Ok(())
}
/// Write the files of titles that changed. Nothing to do gives no note.
pub fn work(db: &Connection) -> Result<Option<String>> {
    let started = Instant::now();
    expire(db)?;
    leftovers(db)?;
    let (mut titles, mut files) = (0, 0);
    while started.elapsed() < Duration::from_secs(60) {
        let next: Option<(String, String)> = db
            .prepare_cached("DELETE FROM to_write WHERE (app,title)=(SELECT app,title FROM to_write WHERE due<=unixepoch() ORDER BY due,app,title LIMIT 1) RETURNING app,title")?
            .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((app, title)) = next else { break };
        let app = self::app(app == "sonarr");
        titles += 1;
        match serve(db, app, &title) {
            Ok(n) => files += n,
            Err(e) => {
                note(db, format!("Metadata files were not written. {e:#}"))?;
                db.execute("INSERT OR REPLACE INTO to_write(app,title,due) VALUES(?,?,unixepoch()+3600)", params![app, title])?;
            }
        }
    }
    Ok((titles > 0).then(|| format!("Wrote {files} metadata files for {titles} titles")))
}
#[cfg(test)]
#[test]
fn xml_is_written_as_players_expect() {
    let film = group("movie", vec![node("title", "A & <B>"), node("empty", ""), node("none", ()), node("id", 5).with("type", "a\"b"), node("rating", &json!(7.5)), node("bell", "a\u{7}b")]);
    let text = film.text();
    assert_eq!(text, "<movie>\n  <title>A &amp; &lt;B&gt;</title>\n  <empty></empty>\n  <none />\n  <id type=\"a&quot;b\">5</id>\n  <rating>7.5</rating>\n  <bell>ab</bell>\n</movie>\n");
    assert!(roxmltree::Document::parse(&text).is_ok());
    assert_eq!(capital("inCinemas"), "InCinemas");
}
