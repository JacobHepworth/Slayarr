//! Reads a running Radarr or Sonarr through its API, as the tables that one of its backups has, for `migrate`.
use super::*;
use http::Request;
use migrate::{App, RADARR, SONARR, Tables, UNUSED};

/// What the APIs give in place of passwords and keys.
pub const MASK: &str = trackers::MASK;
/// Tables that one answer fills. A route that an older version lacks leaves its table empty.
const LISTS: [(&str, &str); 13] = [
    ("Tags", "tag"),
    ("CustomFormats", "customformat"),
    ("QualityDefinitions", "qualitydefinition"),
    ("QualityProfiles", "qualityprofile"),
    ("RemotePathMappings", "remotepathmapping"),
    ("DownloadClients", "downloadclient"),
    ("Indexers", "indexer"),
    ("DelayProfiles", "delayprofile"),
    ("AutoTagging", "autotagging"),
    ("CustomFilters", "customfilter"),
    ("Metadata", "metadata"),
    ("Notifications", "notification"),
    ("ImportLists", "importlist"),
];
const SECTIONS: [&str; 7] = ["indexer", "downloadclient", "mediamanagement", "ui", "host", "importlist", "metadata"];
/// The settings of the host section that a database has. The others belong to that server alone.
const HOST: [&str; 11] = [
    "proxyEnabled", "proxyType", "proxyHostname", "proxyPort", "proxyUsername", "proxyBypassFilter", "proxyBypassLocalAddresses", "certificateValidation", "backupInterval",
    "backupRetention", "trustCgnatIpAddresses",
];
const PAGE: usize = 500;

struct Server<'a> {
    app: &'static App,
    address: &'a str,
    key: &'a str,
}
/// Why curl got no answer, by its exit code, and what the person can do.
fn unreachable(address: &str, code: i32) -> String {
    let (scheme, rest) = address.split_once("://").unwrap_or(("http", address));
    let at = rest.split('/').next().unwrap_or_default().rsplit('@').next().unwrap_or_default();
    let name = at.rsplit_once(':').map_or(at, |(name, _)| name);
    if outbound::proxied(address) {
        return format!("{at} can't be reached through the proxy. Add it to the ignored addresses of the proxy under Settings, General");
    }
    match code {
        6 => format!("The name {name} is not known here. Use the IP address of that computer"),
        7 if name == "localhost" || name.starts_with("127.") => {
            format!("Nothing answers at {at}. Slayarr runs in a container, where this address is Slayarr itself. Use the IP address of the computer, such as 192.168.1.10")
        }
        7 => format!("Nothing answers at {at}. Is the program running, and is the port right?"),
        28 => format!("{at} took too long to answer. A firewall may be in the way, or the address may be wrong"),
        60 => format!("The certificate of {at} is not trusted. Use http://, or change Certificate Validation under Settings, General"),
        _ if scheme.eq_ignore_ascii_case("https") => format!("There is no secure connection to {at}. Try http:// instead"),
        _ => format!("{at} broke off the connection. If it only takes secure ones, use https:// and that port"),
    }
}
/// The answer, or nothing when there is no such route.
fn ask(address: &str, key: &str, path: &str) -> Result<Option<Value>> {
    let request = Request::get(format!("{address}/api/{path}")).header("Accept", "application/json").header("X-Api-Key", key);
    // A library can be large, and the person typed this key just now.
    let reply = request.personal().seconds(300).most(512 << 20).send().map_err(|e| match outbound::silence(&e) {
        Some(code) => anyhow::anyhow!(unreachable(address, code)),
        None => e,
    })?;
    headway::advance(headway::REQUEST);
    match reply.status {
        404 => Ok(None),
        401 | 403 => bail!("The API key was refused. It is under Settings, General in Radarr and Sonarr"),
        300..=399 => bail!("This address leads somewhere else. Is its URL base missing?"),
        status => {
            ensure!(reply.good(), "The server answered with HTTP {status} to {}", path.split('?').next().unwrap_or_default());
            reply.json().map(Some)
        }
    }
}
/// With `whole`, everything there is. Otherwise only the titles and root folders.
pub fn fetch(address: &str, key: &str, whole: bool) -> Result<(&'static App, Tables)> {
    let (address, key) = (address.trim().trim_end_matches('/'), key.trim());
    ensure!(valid(address) && address.starts_with("http"), "Use an address that starts with http:// or https://");
    ensure!(!key.is_empty(), "Enter the API key. It is under Settings, General in Radarr and Sonarr");
    // What every import asks for. The rest is known later.
    headway::expect(28.0 * headway::REQUEST + headway::SETTINGS);
    headway::step("Connecting");
    // Somebody is trying this address now, perhaps after starting the server.
    outbound::settings_saved(address)?;
    let status = match ask(address, key, "v3/system/status") {
        Err(e) if e.to_string().contains("isn't JSON") => None,
        other => other?,
    };
    let status = status.context("There is no Radarr or Sonarr at this address. Is its URL base missing?")?;
    let app = [&RADARR, &SONARR].into_iter().find(|a| status["appName"] == a.name).context("This is not Radarr or Sonarr. Check the address")?;
    ensure!(status["migrationVersion"].as_i64().is_some_and(|n| n >= app.served), "This {0} is too old to be read. Update {0} and try again", app.name);
    headway::step(format!("Reading titles from {}", app.name));
    let server = Server { app, address, key };
    let mut out = Tables::new();
    out.insert("VersionInfo", vec![json!({"version":status["migrationVersion"]})]);
    out.insert("RootFolders", server.list("rootfolder")?);
    if app.tv {
        out.insert("Series", server.list("series")?);
    } else {
        server.films(&mut out, whole)?;
    }
    if whole {
        let titles = out.get(app.titles).map_or(0, Vec::len) as f64;
        headway::expect(titles * (migrate::weight(app) + if app.tv { headway::REQUEST } else { 0.0 }));
        // First what shows how much there is.
        headway::step(format!("Reading history and settings from {}", app.name));
        server.rest(&mut out)?;
        if app.tv {
            server.episodes(&mut out)?;
        }
    }
    Ok((app, out))
}
impl Server<'_> {
    fn ask(&self, path: &str) -> Result<Option<Value>> {
        ask(self.address, self.key, path)
    }
    fn list(&self, path: &str) -> Result<Vec<Value>> {
        rows(self.ask(&format!("v3/{path}"))?)
    }
    /// Every row of a list that comes in pages, the oldest first, so that new ones don't move the others.
    fn paged(&self, name: &str) -> Result<Vec<Value>> {
        let mut out = vec![];
        for page in 1.. {
            let Some(mut data) = self.ask(&format!("v3/{name}?page={page}&pageSize={PAGE}&sortKey=date&sortDirection=ascending"))? else { break };
            let more = rows(Some(data["records"].take()))?;
            let last = more.is_empty();
            if page == 1 {
                let all = data["totalRecords"].as_u64().unwrap_or(0) as f64;
                let size = more.len().max(1) as f64;
                headway::expect(all * headway::PAST + ((all / size).ceil() - 1.0).max(0.0) * headway::REQUEST);
            }
            out.extend(more);
            if last || out.len() as u64 >= data["totalRecords"].as_u64().unwrap_or(0) {
                break;
            }
        }
        Ok(out)
    }
    fn films(&self, out: &mut Tables, whole: bool) -> Result<()> {
        // Titles are otherwise in the language that was chosen there.
        let mut films = self.list("movie?excludeLocalCovers=true&languageId=1")?;
        let (mut about, mut files, mut without) = (vec![], vec![], vec![]);
        for film in &mut films {
            let mut info = json!({});
            for name in ["id", "tmdbId", "title", "year", "inCinemas", "digitalRelease", "physicalRelease"] {
                info[name] = film[name].clone();
            }
            about.push(info);
            film["movieMetadataId"] = film["id"].clone();
            match film["movieFile"].take() {
                Value::Null if film["hasFile"] == true => without.push(format!("movieId={}", film["id"])),
                Value::Null => (),
                file => files.push(plain(file)),
            }
        }
        if whole {
            headway::expect(without.len().div_ceil(100) as f64 * headway::REQUEST);
            for some in without.chunks(100) {
                files.extend(self.list(&format!("moviefile?{}", some.join("&")))?);
            }
        }
        out.extend([("Movies", films), ("MovieMetadata", about), ("MovieFiles", files)]);
        Ok(())
    }
    fn episodes(&self, out: &mut Tables) -> Result<()> {
        let (mut episodes, mut files) = (vec![], vec![]);
        let series = out.get("Series").map_or(&[][..], Vec::as_slice);
        for (n, show) in series.iter().enumerate() {
            headway::step(format!("Reading episodes: {} of {} series", n + 1, series.len()));
            let mut known = std::collections::HashSet::new();
            let mut missing = false;
            for mut episode in self.list(&format!("episode?seriesId={}&includeEpisodeFile=true", show["id"]))? {
                let id = episode["episodeFileId"].as_i64().unwrap_or(0);
                match episode["episodeFile"].take() {
                    Value::Null => missing |= id > 0,
                    // One file can have several episodes.
                    file if known.insert(id) => files.push(plain(file)),
                    _ => (),
                }
                episodes.push(episode);
            }
            if missing {
                headway::expect(headway::REQUEST);
                let all = self.list(&format!("episodefile?seriesId={}", show["id"]))?;
                files.extend(all.into_iter().filter(|f| f["id"].as_i64().is_some_and(|id| known.insert(id))));
            }
        }
        out.extend([("Episodes", episodes), ("EpisodeFiles", files)]);
        Ok(())
    }
    fn rest(&self, out: &mut Tables) -> Result<()> {
        for (table, route) in LISTS {
            out.insert(table, self.list(route)?);
        }
        let (table, route, _) = self.app.exclusions;
        out.insert(table, self.list(route)?);
        // Version 3 names only the first indexer of a rule in Sonarr.
        let newer = if self.app.tv { self.ask("v5/releaseprofile")? } else { None };
        out.insert("ReleaseProfiles", if newer.is_some() { rows(newer)? } else { self.list("releaseprofile")? });
        if !self.app.tv {
            out.insert("Collections", self.list("collection")?);
        }
        let mut config = vec![];
        for section in SECTIONS {
            let all = self.ask(&format!("v3/config/{section}"))?.unwrap_or_default();
            for (name, value) in all.as_object().into_iter().flatten() {
                // The password of the proxy is hidden, and the import says so.
                let kept = section != "host" || HOST.contains(&name.as_str()) || name == "proxyPassword" && value == MASK;
                if kept && name != "id" && !value.is_null() {
                    config.push(json!({"key":name,"value":value}));
                }
            }
        }
        out.insert("Config", config);
        out.insert("NamingConfig", self.ask("v3/config/naming")?.map(plain).into_iter().collect());
        for (table, route) in [("History", "history"), ("Blocklist", "blocklist")] {
            out.insert(table, self.paged(route)?);
        }
        Ok(())
    }
}
fn rows(data: Option<Value>) -> Result<Vec<Value>> {
    match data {
        None => Ok(vec![]),
        Some(Value::Array(all)) => Ok(all.into_iter().map(plain).collect()),
        Some(_) => bail!("The server sent an answer that isn't a list"),
    }
}
/// The names that the API has for the numbers of a column, in their order.
fn names(column: &str) -> Option<&'static [&'static str]> {
    Some(match column {
        "minimumAvailability" => &["tba", "announced", "inCinemas", "released"],
        "seriesType" => &["standard", "daily", "anime"],
        "monitorNewItems" => &["all", "none"],
        "releaseType" => &["unknown", "singleEpisode", "multiEpisode", "seasonPack", "multiSeasonPack"],
        "protocol" | "preferredProtocol" => &["unknown", "usenet", "torrent"],
        "colonReplacementFormat" => &["delete", "dash", "spaceDash", "spaceDashSpace", "smart"],
        _ => return None,
    })
}
/// The number of what happened, which differs between the two. Those left out are in no import.
fn happened(name: &str) -> i64 {
    match name {
        "grabbed" => 1,
        "seriesFolderImported" => 2,
        "downloadFolderImported" => 3,
        "downloadFailed" => 4,
        "episodeFileDeleted" => 5,
        "movieFileDeleted" | "episodeFileRenamed" => 6,
        "movieFileRenamed" => 8,
        _ => 0,
    }
}
/// A resource of the API as a row of the database.
fn plain(v: Value) -> Value {
    let Value::Object(all) = v else { return v };
    let ignored = if all.contains_key("movieId") { 9 } else { 7 };
    let mut out = serde_json::Map::new();
    for (name, value) in all {
        if value.is_null() || UNUSED.contains(&name.as_str()) {
            continue;
        }
        let value = match (name.as_str(), value) {
            // A file has a quality with its revision, and everything else only the quality.
            ("quality", v) if v["quality"].is_object() => json!({"quality":v["quality"]["id"],"revision":v["revision"]}),
            ("quality" | "language", v) if v.is_object() => v["id"].clone(),
            ("languages", Value::Array(all)) => all.iter().map(|l| l["id"].clone()).collect(),
            ("items", Value::Array(all)) => all.into_iter().map(plain).collect(),
            ("specifications", Value::Array(all)) => all.into_iter().map(condition).collect(),
            ("fields", v) => {
                out.insert("settings".into(), settings(&v));
                continue;
            }
            ("eventType", Value::String(s)) => json!(if s == "downloadIgnored" { ignored } else { happened(&s) }),
            (column, Value::String(s)) => match names(column) {
                Some(all) => match all.iter().position(|n| n.eq_ignore_ascii_case(&s)) {
                    Some(n) => json!(n),
                    None => continue,
                },
                None => json!(s),
            },
            (_, v) => v,
        };
        out.insert(name, value);
    }
    out.into()
}
fn settings(fields: &Value) -> Value {
    let all = fields.as_array().into_iter().flatten().filter(|f| !f["value"].is_null());
    all.filter_map(|f| Some((f["name"].as_str()?.to_owned(), f["value"].clone()))).collect::<serde_json::Map<_, _>>().into()
}
fn condition(v: Value) -> Value {
    let mut body = settings(&v["fields"]);
    for name in ["name", "negate", "required"] {
        body[name] = v[name].clone();
    }
    json!({"type":v["implementation"],"body":body})
}
