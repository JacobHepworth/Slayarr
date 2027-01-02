//! Health checks that need more than one look at the database: what the clients say about themselves,
//! indexers that are left alone, folders and titles that are gone. compat.rs has the simple ones.
use super::*;
use rusqlite::OptionalExtension;
use std::{path::Path, sync::LazyLock};

/// How long an answer of a client counts, as upstream repeats its checks.
const AGAIN: i64 = 6 * 3600;

/// One problem. `only` names the application that has it, or is empty for both.
struct Finding {
    id: i64,
    source: &'static str,
    level: &'static str,
    message: String,
    reason: &'static str,
    wiki: &'static str,
    only: &'static str,
}
/// Ask each client where it leaves downloads and whether it removes or sorts them. This talks to the
/// network, so the schedule does it and the checks read what is kept.
pub fn look(db: &Connection, all: bool) -> Result<Option<String>> {
    let mut asked = 0;
    let clients = clients::configured(db)?;
    let known = json!(clients.iter().map(|(_, key)| key).collect::<Vec<_>>()).to_string();
    db.execute("DELETE FROM client_facts WHERE client NOT IN (SELECT value FROM json_each(?))", [known])?;
    for (_, key) in clients {
        if !clients::enabled(db, &key)? {
            db.execute("DELETE FROM client_facts WHERE client=?", [&key])?;
            continue;
        }
        let settings = ring::digest::digest(&ring::digest::SHA256, json!(clients::saved(db, &key)?).to_string().as_bytes());
        let settings: String = settings.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let fresh = db
            .prepare_cached("SELECT 1 FROM client_facts WHERE client=? AND settings=? AND looked>unixepoch()-? AND body NOT LIKE '%\"error\"%'")?
            .exists(params![key, settings, AGAIN])?;
        let url = catalog::option(db, &key)?;
        // A client that is left alone for a while has a message of its own.
        if fresh && !all || outbound::available(&url).is_err() {
            continue;
        }
        asked += 1;
        let facts = client::facts(db, &key).unwrap_or_else(|e| json!({"error":logs::redact(&e.to_string())}));
        db.execute("INSERT OR REPLACE INTO client_facts(client,settings,looked,body) VALUES(?,?,unixepoch(),?)", params![key, settings, facts.to_string()])?;
    }
    let proxy = if preferences::flag(db, "proxy")? {
        if preferences::flag(db, "proxy_wireguard")? {
            match wireguard::health_check(db)? {
                Some((problem, true)) => format!("wg_err:{problem}"),
                Some((problem, false)) => format!("wg_warn:{problem}"),
                None => String::new(),
            }
        } else {
            let host = preferences::text(db, "proxy_host")?;
            let port = preferences::whole(db, "proxy_port")? as u16;
            let found = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)).is_ok_and(|mut all| all.next().is_some());
            if found { String::new() } else { host }
        }
    } else {
        String::new()
    };
    db.execute("INSERT OR REPLACE INTO task_state(name,value) VALUES('lost_proxy',?)", [proxy])?;
    live::note(db, "health", 0, "sync")?;
    Ok((asked > 0).then(|| format!("Checked {asked} download clients")))
}
/// A title that TMDB no longer has.
pub fn gone(db: &Connection, kind: &str, tmdb: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM gone_titles WHERE kind=? AND tmdb=?")?.exists(params![kind, tmdb])?)
}
/// The folders with titles that are on a drive which can only be read.
fn read_only(db: &Connection, tv: bool) -> Result<Vec<String>> {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") else { return Ok(vec![]) };
    // Spaces in a mounted folder are written as \040.
    let mut places: Vec<(String, bool)> = mounts
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let folder = parts.nth(1)?.replace("\\040", " ");
            let locked = parts.nth(1)?.split(',').any(|o| o == "ro");
            Some((folder, locked))
        })
        .collect();
    places.sort_by_key(|(folder, _)| std::cmp::Reverse(folder.len()));
    let here = std::env::current_dir()?;
    let mut out = vec![];
    let kind = if tv { "episode" } else { "movie" };
    let sql = "SELECT DISTINCT substr(path,1,instr(substr(path,7),'/')+5) FROM media WHERE path LIKE 'media/%' AND kind=?";
    for folder in db.prepare_cached(sql)?.query_map([kind], |r| r.get::<_, String>(0))? {
        let folder = folder?;
        let full = here.join(&folder);
        let mount = places.iter().find(|(place, _)| full.starts_with(Path::new(place)));
        if mount.is_some_and(|(_, locked)| *locked) && !out.contains(&folder) {
            out.push(folder);
        }
    }
    Ok(out)
}
fn names(db: &Connection, sql: &str) -> Result<Vec<String>> {
    Ok(db.prepare_cached(sql)?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}
fn found(db: &Connection) -> Result<Vec<Finding>> {
    let mut out: Vec<Finding> = vec![];
    let mut say = |id, source, level, message: String, reason, wiki, only| out.push(Finding { id, source, level, message, reason, wiki, only });

    let key = catalog::option(db, "api_key")?;
    if !key.is_empty() && key.len() < 20 {
        say(50, "ApiKeyValidationCheck", "warning", "The API key is shorter than 20 characters. Choose a longer one in Settings.".into(), "minimumApiKeyLength", "invalid-api-key", "");
    }
    if catalog::option(db, "auto")? != "1" {
        say(51, "ImportMechanismCheck", "warning", "Automatic import of completed downloads is off".into(), "importMechanismHandlingDisabled", "completed-download-handling-is-disabled", "");
    }
    let proxy: Option<String> = db.prepare_cached("SELECT value FROM task_state WHERE name='lost_proxy'")?.query_row([], |r| r.get(0)).optional()?;
    if let Some(raw) = proxy.filter(|h| !h.is_empty()) {
        if let Some(problem) = raw.strip_prefix("wg_warn:") {
            say(52, "ProxyCheck", "warning", format!("WireGuard proxy issue ({problem}); falling back to direct connections because the kill switch is off"), "proxyResolveIp", "proxy-failed-resolve-ip", "");
        } else if let Some(problem) = raw.strip_prefix("wg_err:") {
            say(52, "ProxyCheck", "error", format!("WireGuard proxy issue ({problem}); requests are blocked by the kill switch"), "proxyResolveIp", "proxy-failed-resolve-ip", "");
        } else {
            say(52, "ProxyCheck", "error", format!("The address of the proxy {raw} can't be found"), "proxyResolveIp", "proxy-failed-resolve-ip", "");
        }
    }

    // Indexers. One that failed is left alone for a while, and `since` is when that began.
    const ON: &str = "FROM effective_sources s LEFT JOIN indexer_policy p ON p.source=s.name WHERE s.enabled";
    let count = |sql: &str| -> Result<i64> { Ok(db.prepare_cached(sql)?.query_row([], |r| r.get(0))?) };
    let on = count(&format!("SELECT count(*) {ON}"))?;
    for (id, source, late, reasons) in [
        (6, "IndexerStatusCheck", false, ["indexerStatusUnavailable", "indexerStatusAllUnavailable"]),
        (53, "IndexerLongTermStatusCheck", true, ["indexerLongTermStatusUnavailable", "indexerLongTermStatusAllUnavailable"]),
    ] {
        let paused = names(db, &format!("SELECT s.name {ON} AND p.retry_after>unixepoch() AND coalesce((SELECT since FROM indexer_trouble t WHERE t.source=s.name),unixepoch()){}unixepoch()-21600 ORDER BY s.name COLLATE NOCASE", if late { "<=" } else { ">" }))?;
        if !paused.is_empty() {
            let every = paused.len() as i64 == on;
            let time = if late { " for more than 6 hours" } else { "" };
            let message = if every { format!("All indexers are unavailable due to failures{time}") } else { format!("Indexers unavailable due to failures{time}: {}", paused.join(", ")) };
            say(id, source, if every { "error" } else { "warning" }, message, reasons[every as usize], "indexers-are-unavailable-due-to-failures", "");
        }
    }
    for (id, source, column, message, reason, wiki) in [
        (54, "IndexerRssCheck", "s.rss", "All indexers with RSS are paused because of recent errors", "indexerRssNoIndexersAvailable", "indexers-are-unavailable-due-to-failures"),
        (55, "IndexerSearchCheck", "(s.automatic OR s.interactive)", "All indexers that can search are paused because of recent errors", "indexerSearchNoAvailableIndexers", "indexers-are-unavailable-due-to-failures"),
    ] {
        let able = count(&format!("SELECT count(*) {ON} AND {column}"))?;
        if able > 0 && count(&format!("SELECT count(*) {ON} AND {column} AND coalesce(p.retry_after,0)<=unixepoch()"))? == 0 {
            say(id, source, "warning", message.into(), reason, wiki, "");
        }
    }
    let jackett = names(db, "SELECT name FROM providers WHERE enabled=1 AND (url LIKE '%/torznab/all/api%' OR url LIKE '%/api/v2.0/indexers/all/results/torznab%') ORDER BY name COLLATE NOCASE")?;
    if !jackett.is_empty() {
        say(56, "IndexerJackettAllCheck", "warning", format!("Indexers that use Jackett's unsupported \"all\" address: {}", jackett.join(", ")), "indexerJackettAll", "jackett-all-endpoint-used", "");
    }
    let mut astray = vec![];
    let mut st = db.prepare_cached("SELECT r.provider,r.client FROM routes r JOIN providers p ON p.name=r.provider WHERE p.enabled=1 AND r.client<>'' ORDER BY p.name COLLATE NOCASE")?;
    let clients = clients::configured(db)?;
    for row in st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (name, client) = row?;
        if !clients.iter().any(|(_, key)| *key == client) || !clients::enabled(db, &client)? {
            astray.push(name);
        }
    }
    if !astray.is_empty() {
        say(57, "IndexerDownloadClientCheck", "warning", format!("Indexers whose own download client is missing or disabled: {}", astray.join(", ")), "indexerDownloadClient", "invalid-indexer-download-client-setting", "");
    }

    // Download clients.
    let mut enabled = vec![];
    for (_, key) in &clients {
        if clients::enabled(db, key)? {
            enabled.push(key.as_str());
        }
    }
    if enabled.is_empty() {
        say(11, "DownloadClientCheck", "warning", "No download client is available".into(), "downloadClientCheckNoneAvailable", "no-download-client-is-available", "");
    }
    let mut resting = vec![];
    let mut once = std::collections::HashSet::new();
    for key in &enabled {
        let name = clients::label(db, key)?;
        let url = catalog::option(db, key)?;
        if outbound::available(&url).is_err() {
            resting.push(name);
            continue;
        }
        let body: Option<String> = db.prepare_cached("SELECT body FROM client_facts WHERE client=?")?.query_row([key], |r| r.get(0)).optional()?;
        let facts: Value = body.and_then(|b| serde_json::from_str(&b).ok()).unwrap_or_default();
        if let Some(error) = facts["error"].as_str() {
            if once.insert(("DownloadClientCheck", "")) {
                say(58, "DownloadClientCheck", "error", format!("Unable to communicate with {name}. {error}"), "downloadClientCheckUnableToCommunicate", "unable-to-communicate-with-download-client", "");
            }
            continue;
        }
        if facts["removes"] == true && once.insert(("DownloadClientRemovesCompletedDownloadsCheck", "")) {
            say(59, "DownloadClientRemovesCompletedDownloadsCheck", "warning", format!("{name} removes completed downloads by itself, possibly before they are imported"), "downloadClientRemovesCompletedDownloads", "download-client-removes-completed-downloads", "");
        }
        let shelves = roots::Shelves::load(db)?;
        let host = client::endpoint_host(&url)?;
        for (n, (group, app)) in [("movie", "radarr"), ("tv", "sonarr")].into_iter().enumerate() {
            let n = n as i64;
            if let Some(mode) = facts["sorting"][group].as_str()
                && once.insert(("DownloadClientSortingCheck", app))
            {
                say(60 + n, "DownloadClientSortingCheck", "warning", format!("{name} sorts ({mode}) the category that Slayarr uses. Turn that off to avoid problems with imports."), "downloadClientSorting", "download-folder-and-library-folder-not-different-folders", app);
            }
            let Some(folder) = facts["folders"][group].as_str().filter(|s| !s.is_empty()) else { continue };
            let own = files::scoped(folder).ok();
            if own.as_ref().is_some_and(|path| shelves.near(path)) {
                if once.insert(("DownloadClientRootFolderCheck", app)) {
                    say(62 + n, "DownloadClientRootFolderCheck", "warning", format!("{name} puts downloads in the library folder {folder}. Give downloads a folder of their own."), "downloadClientRootFolder", "downloads-in-root-folder", app);
                }
                continue;
            }
            // Slayarr always runs in a container.
            let here = files::mapped(db, &host, folder).is_ok_and(|path| files::downloads().join(path).is_dir());
            if !here && catalog::option(db, "auto")? == "1" && once.insert(("RemotePathMappingCheck", app)) {
                say(64 + n, "RemotePathMappingCheck", "error", format!("{name} puts downloads in {folder}, which does not exist inside the container. Review the path mappings and the volumes of the container."), "remotePathMappingDockerFolderMissing", "docker-bad-remote-path-mapping", app);
            }
        }
    }
    if !resting.is_empty() {
        let every = resting.len() == enabled.len();
        let message = if every { "All download clients are unavailable due to failures".to_owned() } else { format!("Download clients unavailable due to failures: {}", resting.join(", ")) };
        say(66, "DownloadClientStatusCheck", if every { "error" } else { "warning" }, message, if every { "downloadClientStatusAllClients" } else { "downloadClientStatusSingleClient" }, "download-clients-are-unavailable-due-to-failures", "");
    }

    if nudity::on(db)? && !nudity::installed() {
        say(75, "ImageCheck", "error", "Images can't be checked because the model is gone from the folder classifier. Downloads wait for you until it is back or the check is off.".into(), "imageModelMissing", "health", "");
    }

    // A proxy in front of Slayarr.
    let set = |name: &str| std::env::var(name).is_ok_and(|v| !v.trim().is_empty());
    if set("SLAYARR_TRUSTED_NETWORKS") && !set("SLAYARR_ALLOWED_HOSTS") {
        say(76, "ReverseProxyCheck", "warning", "Slayarr trusts a reverse proxy but accepts any host name. Set SLAYARR_ALLOWED_HOSTS to the names that you use in the browser.".into(), "reverseProxyHosts", "health", "");
    }
    if let Some(from) = DOUBTED.lock().ok().and_then(|d| *d) {
        say(77, "ReverseProxyCheck", "warning", format!("{from} says that it forwards HTTPS but is not trusted. If it is your reverse proxy, add its address to SLAYARR_TRUSTED_NETWORKS."), "reverseProxyUntrusted", "health", "");
    }

    // The library.
    for (n, app, source, reason, wiki) in [(0, "radarr", "MountCheck", "mountMovies", "movies-mount-ro"), (1, "sonarr", "MountCheck", "mountSeries", "series-mount-ro")] {
        let locked = read_only(db, n == 1)?;
        if !locked.is_empty() {
            say(68 + n, source, "error", format!("These library folders can only be read: {}", locked.join(", ")), reason, wiki, app);
        }
    }
    for (n, app, source, site, reasons, wiki, sql) in [
        (0, "radarr", "RemovedMovieCheck", "tmdbid", ["removedMovieSingle", "removedMovieMultiple"], "movie-was-removed-from-tmdb", "SELECT m.title,g.tmdb FROM gone_titles g JOIN details d ON d.external_id=g.tmdb AND d.provider='tmdb' JOIN media m ON m.id=d.media_id AND m.kind='movie' WHERE g.kind='movie' ORDER BY m.title"),
        (1, "sonarr", "RemovedSeriesCheck", "tmdbid", ["removedSeriesSingle", "removedSeriesMultiple"], "series-removed-from-thetvdb", "SELECT s.series,g.tmdb FROM gone_titles g JOIN shows s ON s.tmdb=g.tmdb WHERE g.kind='series' ORDER BY s.series"),
    ] {
        let lost = db.prepare_cached(sql)?.query_map([], |r| Ok(format!("{} ({site} {})", r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if !lost.is_empty() {
            let many = lost.len() > 1;
            say(70 + n, source, "error", format!("{} removed from TMDB: {}", if many { "Titles" } else { "Title" }, lost.join(", ")), reasons[many as usize], wiki, app);
        }
    }
    let mut lost = std::collections::BTreeMap::<String, Vec<String>>::new();
    for row in db.prepare_cached("SELECT c.root,coalesce(i.name,'Collection '||c.tmdb) FROM collection_choices c LEFT JOIN collection_info i ON i.tmdb=c.tmdb WHERE c.root<>'' ORDER BY 2")?.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (root, name) = row?;
        let registered = db.prepare_cached("SELECT 1 FROM managed_roots WHERE kind='movie' AND path=?")?.exists([root.trim_end_matches('/')])?;
        if !registered && root.trim_end_matches('/') != "media/Movies" || !files::scoped(&root).is_ok_and(|p| p.is_dir()) {
            lost.entry(root).or_default().push(name);
        }
    }
    if !lost.is_empty() {
        let all: Vec<_> = lost.iter().map(|(root, names)| format!("{root} ({})", names.join(", "))).collect();
        say(72, "MovieCollectionRootFolderCheck", "error", format!("Missing root folders for film collections: {}", all.join(" | ")), if all.len() > 1 { "rootFolderMultipleMissing" } else { "rootFolderMissing" }, "movie-collection-missing-root-folder", "radarr");
    }
    static OLD: LazyLock<regex::Regex> = LazyLock::new(|| {
        let sep = "[- ._]";
        let video = "Video|VideoCodec|VideoBitDepth|Audio|AudioCodec|AudioChannels|AudioLanguages|AudioLanguagesAll|SubtitleLanguages|SubtitleLanguagesAll|3D|Simple|Full|VideoDynamicRange|VideoDynamicRangeType";
        regex::Regex::new(&format!(r"(?i)\{{[- ._\[(]?(?:Original{sep}(?:Title|Filename)|Release{sep}Group|Edition{sep}Tags|Quality{sep}(?:Full|Title|Proper|Real)|MediaInfo{sep}(?:{video}))[- ._\])]?\}}")).unwrap()
    });
    let folder = folders::pattern(db, "movie_folder")?;
    let old: Vec<_> = OLD.find_iter(&folder).map(|m| m.as_str()).collect();
    if !old.is_empty() {
        say(73, "NamingConfigCheck", "error", format!("The film folder format uses tokens that describe a file: {}", old.join(", ")), "namingConfigDeprecatedToken", "health", "radarr");
    }
    if let Some(version) = updates::overdue(db)? {
        say(74, "UpdateCheck", "warning", format!("Version {version} of Slayarr is available"), "updateAvailable", "new-update-is-available", "");
    }
    Ok(out)
}
/// For the web page, which shows both libraries.
pub fn rows(db: &Connection) -> Result<Vec<Value>> {
    Ok(found(db)?
        .into_iter()
        .map(|f| json!({"id":f.id,"source":f.source,"type":f.level,"message":f.message,"reason":f.reason,"wiki":f.wiki,"only":f.only}))
        .collect())
}
