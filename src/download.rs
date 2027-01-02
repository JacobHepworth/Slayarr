//! Additional download adapters. Client credentials and release URLs are passed to curl over stdin.
use super::*;
use std::io::Write;
fn quote(s: &str) -> Result<String> {
    ensure!(
        !s.chars().any(char::is_control),
        "Unexpected control character"
    );
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
fn fetch(url: &str, cfg: String) -> Result<String> {
    ensure!(
        url.starts_with("http://") || url.starts_with("https://"),
        "Configure the client URL first"
    );
    let data = outbound::run(url, || {
        let mut proc = outbound::command(url)
            .args([
                "-q",
                "--proto",
                "=http,https",
                "--globoff",
                "--connect-timeout",
                "5",
                "--max-time",
                "20",
                "--max-filesize",
                "16777216",
                "-sS",
                "--config",
                "-",
                "--",
                url,
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        proc.stdin.take().unwrap().write_all(cfg.as_bytes())?;
        Ok(proc.wait_with_output()?)
    })?;
    Ok(String::from_utf8(data)?)
}
fn qb(url: &str, token: &str, route: &str, fields: &[(&str, &str)]) -> Result<String> {
    qb_with(url, token, route, fields, None)
}
/// A file on its way to curl, which reads its settings from the only other input.
struct Passing(std::path::PathBuf);
impl Passing {
    fn new(data: &[u8], id: i64) -> Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let path = std::path::PathBuf::from(format!("{}.sending.tmp", stamp(id)?));
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        let out = Self(path);
        file.write_all(data)?;
        Ok(out)
    }
}
impl Passing {
    fn form(&self, field: &str, name: &str, kind: &str) -> Result<String> {
        let path = self.0.to_str().context("Invalid file name")?;
        // curl reads quotes and backslashes in this name its own way.
        let name = name.replace(['"', '\\'], "_");
        Ok(format!("form = {}\n", quote(&format!("{field}=@{path};filename=\"{name}\";type={kind}"))?))
    }
}
fn form(fields: &[(&str, &str)]) -> Result<String> {
    fields.iter().map(|(key, value)| Ok(format!("form-string = {}\n", quote(&format!("{key}={value}"))?))).collect()
}
/// Upload an NZB file to SABnzbd, which answers with its own ID for the download.
pub fn send_nzb(url: &str, what: &torrent::Payload, name: &str, id: i64, fields: &[(&str, &str)]) -> Result<String> {
    let torrent::Payload::Nzb(data) = what else { bail!("Expected an NZB file") };
    let file = Passing::new(data, id)?;
    let name = if name.is_empty() { "release" } else { name };
    let cfg = file.form("name", &format!("{name}.nzb"), "application/x-nzb")? + &form(fields)? + "max-time = 100\n";
    let reply = fetch(url, cfg).map_err(turned_down)?;
    let v: Value = serde_json::from_str(&reply).unwrap_or_default();
    if let Some(id) = v["nzo_ids"][0].as_str().filter(|id| !id.is_empty() && v["status"] != false) {
        return Ok(id.to_owned());
    }
    // Older versions answer an error in plain text.
    let why = v["error"].as_str().or_else(|| reply.trim().strip_prefix("error: ")).unwrap_or("It may be a duplicate.");
    let why: String = why.chars().filter(|c| !c.is_control()).take(200).collect();
    Err(client::Rejected(format!("The client refused the NZB. {why}")).into())
}
impl Drop for Passing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
/// Sign in to qBittorrent. A session is only used for a minute, so one that ended by itself is not missed.
fn session(url: &str, login: &clients::Login) -> Result<String> {
    use std::{collections::HashMap, sync::{LazyLock, Mutex}, time::{Duration, Instant}};
    static OPEN: LazyLock<Mutex<HashMap<[String; 3], (Instant, String)>>> = LazyLock::new(Default::default);
    let who = [url.to_owned(), login.user.clone(), login.pass.clone()];
    let locked = || OPEN.lock().map_err(|_| anyhow::anyhow!("Sessions unavailable"));
    if let Some((since, cookie)) = locked()?.get(&who)
        && since.elapsed() < Duration::from_secs(60)
    {
        return Ok(cookie.clone());
    }
    let cfg = form(&[("username", &login.user), ("password", &login.pass)])? + "write-out = \"\\n%header{set-cookie}\"\n";
    let reply = fetch(&format!("{}/api/v2/auth/login", url.trim_end_matches('/')), cfg).context("Failed to authenticate with qBittorrent")?;
    let cookie = reply.rsplit('\n').next().unwrap_or_default().split(';').next().unwrap_or_default().trim();
    ensure!(cookie.contains('='), "Failed to authenticate with qBittorrent");
    let mut open = locked()?;
    open.retain(|_, (since, _)| since.elapsed() < Duration::from_secs(60));
    open.insert(who, (Instant::now(), cookie.to_owned()));
    Ok(cookie.to_owned())
}
fn qb_with(url: &str, token: &str, route: &str, fields: &[(&str, &str)], file: Option<(&str, &Passing)>) -> Result<String> {
    let login = clients::Login::read(token);
    let mut cfg = if !login.key.is_empty() {
        format!("header = {}\n", quote(&format!("Authorization: Bearer {token}"))?)
    } else if !login.user.is_empty() && !login.pass.is_empty() {
        format!("header = {}\n", quote(&format!("Cookie: {}", session(url, &login)?))?)
    } else {
        // qBittorrent may let this address in without signing in.
        String::new()
    };
    if let Some((name, file)) = file {
        cfg += &file.form("torrents", &format!("{name}.torrent"), "application/x-bittorrent")?;
    }
    cfg += &form(fields)?;
    fetch(
        &format!("{}/api/v2/{route}", url.trim_end_matches('/')),
        cfg,
    )
}
fn nzb(url: &str, token: &str, method: &str, params: Value) -> Result<Value> {
    nzb_with(url, token, method, params, None)
}
/// `large` is the job whose file is in the parameters. Such a request is too long for curl's settings.
fn nzb_with(url: &str, token: &str, method: &str, params: Value, large: Option<i64>) -> Result<Value> {
    ensure!(token.contains(':'), "Use username:password for NZBGet");
    let body = json!({"method":method,"params":params,"id":1}).to_string();
    let file = large.map(|id| Passing::new(body.as_bytes(), id)).transpose()?;
    let data = match &file {
        Some(file) => format!("data-binary = {}\nmax-time = 100", quote(&format!("@{}", file.0.display()))?),
        None => format!("data-raw = {}", quote(&body)?),
    };
    let cfg = format!("user = {}\nheader = \"Content-Type: application/json\"\n{data}\n", quote(token)?);
    let mut v: Value = serde_json::from_str(&fetch(url, cfg)?)?;
    if !v["error"].is_null() {
        let why: String = v["error"]["message"].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect();
        return Err(client::Rejected(format!("NZBGet returned an error. {why}").trim().to_owned()).into());
    }
    ensure!(!v["result"].is_null(), "NZBGet returned no result");
    Ok(v["result"].take())
}
pub fn test_torrents(url: &str, key: &str, categories: &[String], first: bool) -> Result<String> {
    ensure!(
        qb(url, key, "app/version", &[])?.trim().starts_with('v'),
        "Unexpected WebUI response"
    );
    let existing = || -> Result<Value> {
        Ok(serde_json::from_str(&qb(url, key, "torrents/categories", &[])?)?)
    };
    let mut known = if categories.is_empty() { json!({}) } else { existing()? };
    for name in categories {
        if known.get(name).is_none() {
            qb(url, key, "torrents/createCategory", &[("category", name)])?;
            known = existing()?;
            ensure!(known.get(name).is_some(), "qBittorrent could not create the category {name}");
        }
    }
    let prefs: Value = serde_json::from_str(&qb(url, key, "app/preferences", &[])?)?;
    let short = prefs["max_seeding_time_enabled"] == true
        && prefs["max_seeding_time"].as_i64().is_some_and(|n| n < 60 * 24 * 14);
    ensure!(
        !(prefs["max_ratio_enabled"] == true || short) || !matches!(prefs["max_ratio_act"].as_i64(), Some(1 | 3)),
        "qBittorrent is configured to remove torrents when they reach their share ratio limit, so they can't be imported"
    );
    ensure!(
        !first || prefs["queueing_enabled"] == true,
        "Queueing is not enabled in qBittorrent. Enable it or select Last as the priority."
    );
    Ok("Connection succeeded".into())
}
pub fn nzb_categories(url: &str, key: &str) -> Result<Vec<String>> {
    ensure!(
        nzb(url, key, "version", json!([]))?.is_string(),
        "Unexpected NZBGet response"
    );
    let config = nzb(url, key, "config", json!([]))?;
    Ok(config
        .as_array()
        .context("Unexpected NZBGet response")?
        .iter()
        .filter(|v| {
            v["Name"].as_str().is_some_and(|n| n.starts_with("Category") && n.ends_with(".Name"))
        })
        .filter_map(|v| v["Value"].as_str().map(str::to_owned))
        .collect())
}
/// Where qBittorrent puts torrents, and whether it removes them by itself. See `client::facts`.
pub fn torrent_facts(url: &str, key: &str, groups: &[(&str, String)]) -> Result<Value> {
    let prefs: Value = serde_json::from_str(&qb(url, key, "app/preferences", &[])?)?;
    let known: Value = serde_json::from_str(&qb(url, key, "torrents/categories", &[])?)?;
    let short = prefs["max_seeding_time_enabled"] == true && prefs["max_seeding_time"].as_i64().is_some_and(|n| n < 60 * 24 * 14);
    let mut out = json!({"folders":{},"sorting":{},"removes":(prefs["max_ratio_enabled"] == true || short) && matches!(prefs["max_ratio_act"].as_i64(), Some(1 | 3))});
    for (group, category) in groups {
        let own = known[category]["savePath"].as_str().unwrap_or_default();
        out["folders"][*group] = json!(client::under(prefs["save_path"].as_str().unwrap_or_default(), own));
    }
    Ok(out)
}
/// Where NZBGet puts the downloads of each category.
pub fn nzb_facts(url: &str, key: &str, groups: &[(&str, String)]) -> Result<Value> {
    let rows = nzb(url, key, "config", json!([]))?;
    let config: HashMap<&str, &str> = rows.as_array().context("Unexpected NZBGet response")?.iter().filter_map(|v| Some((v["Name"].as_str()?, v["Value"].as_str()?))).collect();
    let value = |name: &str| config.get(name).copied().unwrap_or_default();
    let mut out = json!({"folders":{},"sorting":{},"removes":false});
    for (group, category) in groups {
        let Some(n) = (1..100).find(|n| value(&format!("Category{n}.Name")) == category && !category.is_empty()) else { continue };
        let own = value(&format!("Category{n}.DestDir"));
        out["folders"][*group] = json!(if own.is_empty() {
            let home = value("DestDir").replace("${MainDir}", value("MainDir"));
            if value("AppendCategoryDir") == "no" { home } else { client::under(&home, category) }
        } else {
            own.replace("${DestDir}", value("DestDir")).replace("${MainDir}", value("MainDir"))
        });
    }
    Ok(out)
}
fn stamp(id: i64) -> Result<String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(format!("slayarr-{id}-{}", now.as_millis()))
}
pub struct Torrent {
    pub category: String,
    pub top: bool,
    pub state: i64,
    pub sequential: bool,
    pub ends_first: bool,
    pub layout: i64,
    pub ratio: Option<f64>,
    pub minutes: Option<i64>,
    /// Never stop seeding, whatever the client is set to.
    pub forever: bool,
}
/// Torrents carry a unique tag, so they can be found again without knowing their hash.
pub fn add_torrent(url: &str, key: &str, what: &torrent::Payload, name: &str, id: i64, to: &Torrent) -> Result<String> {
    let tag = stamp(id)?;
    let mut fields = vec![("tags", tag.as_str())];
    let file = match what {
        torrent::Payload::Magnet(link) => {
            fields.push(("urls", link));
            None
        }
        torrent::Payload::File(data) => Some(Passing::new(data, id)?),
        torrent::Payload::Nzb(_) => bail!("qBittorrent takes torrents only"),
    };
    if !to.category.is_empty() {
        fields.push(("category", &to.category));
    }
    match to.state {
        0 => fields.push(("stopped", "false")),
        2 => fields.push(("stopped", "true")),
        _ => (),
    }
    if to.sequential {
        fields.push(("sequentialDownload", "true"));
    }
    if to.ends_first {
        fields.push(("firstLastPiecePrio", "true"));
    }
    match to.layout {
        1 => fields.push(("contentLayout", "Original")),
        2 => fields.push(("contentLayout", "Subfolder")),
        _ => (),
    }
    let (ratio, minutes) = (to.ratio.map(|n| n.to_string()), to.minutes.map(|n| n.to_string()));
    if let Some(ratio) = &ratio {
        fields.push(("ratioLimit", ratio));
    }
    if let Some(minutes) = &minutes {
        fields.push(("seedingTimeLimit", minutes));
    }
    if to.forever {
        fields.extend([("ratioLimit", "-1"), ("seedingTimeLimit", "-1"), ("inactiveSeedingTimeLimit", "-1")]);
    }
    let reply = qb_with(url, key, "torrents/add", &fields, file.as_ref().map(|f| (name, f)))?;
    drop(file);
    ensure!(
        reply.trim() == "Ok."
            // A link counts as pending, because qBittorrent still has to fetch it.
            || serde_json::from_str::<Value>(&reply).is_ok_and(|v| ["success_count", "pending_count"]
                .iter()
                .any(|n| v[n].as_i64().is_some_and(|n| n > 0))),
        "Submission unconfirmed"
    );
    // The torrent is accepted at this point. The rest is best effort, as upstream.
    if (to.top || to.state == 1)
        && let Some(hash) = wait_for(url, key, &tag)
    {
        if to.top {
            logs::attempt("Setting the priority in qBittorrent", qb(url, key, "torrents/topPrio", &[("hashes", &hash)]));
        }
        if to.state == 1 {
            logs::attempt("Forcing the start in qBittorrent", qb(url, key, "torrents/setForceStart", &[("hashes", &hash), ("value", "true")]));
        }
    }
    Ok(tag)
}
fn wait_for(url: &str, key: &str, tag: &str) -> Option<String> {
    for _ in 0..10 {
        let list = qb(url, key, &format!("torrents/info?tag={tag}"), &[]).ok()?;
        let list: Value = serde_json::from_str(&list).ok()?;
        if let Some(hash) = list[0]["hash"].as_str() {
            return Some(hash.to_owned());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}
/// The client answered that it won't take this request, for instance because the file is too large.
fn turned_down(e: anyhow::Error) -> anyhow::Error {
    if e.to_string().contains("(HTTP 4") { client::Rejected(format!("The client refused the NZB. {e}")).into() } else { e }
}
pub fn add_nzb(
    url: &str,
    key: &str,
    what: &torrent::Payload,
    name: &str,
    id: i64,
    category: &str,
    priority: i64,
    paused: bool,
) -> Result<String> {
    let torrent::Payload::Nzb(data) = what else { bail!("Expected an NZB file") };
    let tag = stamp(id)?;
    let name = if name.is_empty() { &tag } else { name };
    let n = nzb_with(
        url,
        key,
        "append",
        json!([format!("{name}.nzb"), client::base64(data), category, priority, false, paused, &tag, 0, "SCORE", false, []]),
        Some(id),
    )
    .map_err(turned_down)?;
    match n.as_i64() {
        Some(n) if n > 0 => Ok(n.to_string()),
        Some(_) => Err(client::Rejected("The client refused the NZB. It may be a duplicate.".into()).into()),
        None => bail!("Unexpected NZBGet response"),
    }
}
/// Every torrent Slayarr added, by its tag.
pub fn torrents(url: &str, key: &str) -> Result<HashMap<String, client::Item>> {
    let prefs: Value = serde_json::from_str(&qb(url, key, "app/preferences", &[])?)?;
    let list: Value = serde_json::from_str(&qb(url, key, "torrents/info", &[])?)?;
    let mut out = HashMap::new();
    for row in list.as_array().context("Unexpected torrent list")? {
        let tags = row["tags"].as_str().unwrap_or_default();
        let Some(tag) = tags.split(',').map(str::trim).find(|t| t.starts_with("slayarr-")) else {
            continue;
        };
        out.insert(tag.to_owned(), torrent(row, &prefs)?);
    }
    Ok(out)
}
fn torrent(row: &Value, prefs: &Value) -> Result<client::Item> {
    use client::State::*;
    let raw = row["state"].as_str().context("Missing torrent status")?;
    let (state, message) = match raw {
        "error" => (Warning, "qBittorrent is reporting an error"),
        "missingFiles" => (Warning, "qBittorrent is reporting missing files"),
        "stalledDL" => (Warning, "The download is stalled with no connections"),
        "stoppedDL" | "pausedDL" => (Paused, ""),
        "queuedDL" | "checkingDL" | "checkingUP" | "checkingResumeData" => (Queued, ""),
        "pausedUP" | "stoppedUP" | "uploading" | "stalledUP" | "queuedUP" | "forcedUP" => (Completed, ""),
        "metaDL" | "forcedMetaDL" if prefs["dht"] == false => {
            (Warning, "qBittorrent cannot resolve a magnet link with DHT disabled")
        }
        "metaDL" | "forcedMetaDL" => (Queued, "qBittorrent is downloading metadata"),
        _ => (Downloading, ""),
    };
    let mut item = client::Item::new(state);
    item.message = message.into();
    item.trying = matches!(raw, "downloading" | "forcedDL" | "stalledDL" | "metaDL" | "forcedMetaDL");
    item.mark = match row["completed"].as_i64() {
        Some(bytes) => bytes.to_string(),
        None => row["progress"].to_string(),
    };
    item.percent = (row["progress"].as_f64().unwrap_or(0.).clamp(0., 1.) * 100.).floor() as i64;
    item.handle = row["hash"].as_str().unwrap_or_default().into();
    item.removable = matches!(raw, "pausedUP" | "stoppedUP") && seeded(row, prefs);
    // 8640000 stands for unknown.
    item.eta = row["eta"].as_i64().filter(|n| (0..=365 * 24 * 3600).contains(n) && *n != 8640000);
    if state == Completed {
        item.eta = None;
        let path = |name: &str| row[name].as_str().unwrap_or_default();
        let (root, content, save) = (path("root_path"), path("content_path"), path("save_path"));
        if !root.is_empty() && root != save {
            item.output = root.into();
        } else if content.is_empty() || content != save {
            item.output = content.into();
        } else {
            item.state = Warning;
            item.message = "The torrent has no folder of its own in the download folder, so it can't be imported. Set the content layout to Subfolder.".into();
        }
    }
    Ok(item)
}
/// Whether a torrent met its own share limits, or qBittorrent's where it has none.
fn seeded(row: &Value, prefs: &Value) -> bool {
    let limit = |own: &str, enabled: &str, global: &str| match row[own].as_f64() {
        Some(n) if n >= 0. => Some(n),
        Some(-2.) if prefs[enabled] == true => prefs[global].as_f64(),
        _ => None,
    };
    let ratio = limit("ratio_limit", "max_ratio_enabled", "max_ratio");
    let time = limit("seeding_time_limit", "max_seeding_time_enabled", "max_seeding_time");
    let idle = limit("inactive_seeding_time_limit", "max_inactive_seeding_time_enabled", "max_inactive_seeding_time");
    let seconds = |minutes: Option<f64>, done: Option<f64>| {
        minutes.is_some_and(|m| done.is_some_and(|d| d >= m * 60.))
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64());
    ratio.is_some_and(|n| n - row["ratio"].as_f64().unwrap_or(0.) <= 0.001)
        || seconds(time, row["seeding_time"].as_f64())
        || seconds(idle, row["last_activity"].as_f64().map(|n| now - n))
}
/// The names of all files in a torrent. Empty while qBittorrent only has a magnet link.
pub fn torrent_files(url: &str, key: &str, hash: &str) -> Result<Vec<String>> {
    ensure!(
        !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_alphanumeric()),
        "qBittorrent did not report the torrent's hash"
    );
    let list: Value = serde_json::from_str(&qb(url, key, &format!("torrents/files?hash={hash}"), &[])?)?;
    list.as_array()
        .context("Unexpected file list")?
        .iter()
        .map(|row| row["name"].as_str().map(str::to_owned).context("Unexpected file list"))
        .collect()
}
pub fn to_end(url: &str, key: &str, hash: &str) -> Result<()> {
    ensure!(!hash.is_empty(), "qBittorrent did not report the torrent's hash");
    qb(url, key, "torrents/bottomPrio", &[("hashes", hash)])?;
    Ok(())
}
pub fn remove_torrent(url: &str, key: &str, hash: &str) -> Result<()> {
    ensure!(!hash.is_empty(), "qBittorrent did not report the torrent's hash");
    qb(url, key, "torrents/delete", &[("hashes", hash), ("deleteFiles", "true")])?;
    Ok(())
}
pub fn set_category(url: &str, key: &str, hash: &str, category: &str) -> Result<()> {
    ensure!(!hash.is_empty(), "qBittorrent did not report the torrent's hash");
    qb(url, key, "torrents/setCategory", &[("hashes", hash), ("category", category)])?;
    Ok(())
}
/// Everything in NZBGet's queue and history, by its ID.
pub fn nzbs(url: &str, key: &str) -> Result<HashMap<String, client::Item>> {
    let status = nzb(url, key, "status", json!([]))?;
    let rate = status["DownloadRate"].as_i64().unwrap_or(0);
    let mut out = HashMap::new();
    let mut ahead = 0.;
    for (method, params) in [("listgroups", json!([0])), ("history", json!([false]))] {
        let rows = nzb(url, key, method, params)?;
        for row in rows.as_array().context("Unexpected NZBGet data")? {
            let Some(id) = row["NZBID"].as_i64() else { continue };
            let item = if method == "history" {
                let Some(item) = nzb_history(row) else { continue };
                item
            } else {
                nzb_queue(row, status["DownloadPaused"] == true, rate, &mut ahead)
            };
            out.entry(id.to_string()).or_insert(item);
        }
    }
    Ok(out)
}
fn nzb_queue(row: &Value, paused: bool, rate: i64, ahead: &mut f64) -> client::Item {
    use client::State::*;
    let size = |name: &str| row[name].as_f64().unwrap_or(0.);
    let (total, left, held) = (size("FileSizeMB"), size("RemainingSizeMB"), size("PausedSizeMB"));
    let mut item = client::Item::new(if paused || left > 0. && left == held {
        Paused
    } else if row["ActiveDownloads"] == 0 && left > 0. {
        Queued
    } else {
        Downloading
    });
    if total > 0. {
        item.percent = (100. * (1. - left / total)).clamp(0., 99.) as i64;
    }
    if item.state != Paused && rate > 0 {
        *ahead += (left - held).max(0.);
        item.eta = Some((*ahead * 1048576. / rate as f64) as i64);
    }
    item.handle = "queue".into();
    item
}
fn nzb_history(row: &Value) -> Option<client::Item> {
    use client::State::*;
    let part = |name: &str| row[name].as_str().filter(|s| !s.is_empty()).unwrap_or("NONE");
    let bad = |name: &str| !matches!(part(name), "SUCCESS" | "NONE");
    let mut state = Completed;
    if part("DeleteStatus") == "MANUAL" {
        // Deleted by hand. It only counts as failed when it was marked as bad.
        if part("MarkStatus") != "BAD" {
            return None;
        }
        state = Failed;
    } else {
        if bad("ParStatus") {
            state = Failed;
        }
        if part("UnpackStatus") == "SPACE" {
            state = Warning;
        } else if bad("UnpackStatus") {
            state = Failed;
        }
        if bad("MoveStatus") {
            state = Warning;
        }
        if bad("ScriptStatus") {
            state = Failed;
        }
        if bad("DeleteStatus") {
            state = if matches!(part("DeleteStatus"), "HEALTH" | "DUPE" | "SCAN" | "COPY" | "BAD") { Failed } else { Warning };
        }
    }
    let mut item = client::Item::new(state);
    if state != Completed {
        item.message = ["Par", "Unpack", "Move", "Script", "Delete", "Mark"]
            .map(|name| format!("{name} status: {}", part(&format!("{name}Status"))))
            .join(", ");
    }
    item.output = row["FinalDir"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| row["DestDir"].as_str())
        .unwrap_or_default()
        .into();
    item.handle = "history".into();
    Some(item)
}
pub fn remove_nzb(url: &str, key: &str, id: &str, item: &client::Item) -> Result<()> {
    let command = if item.handle == "queue" { "GroupFinalDelete" } else { "HistoryDelete" };
    let done = nzb(url, key, "editqueue", json!([command, 0, "", id.parse::<i64>()?]))?;
    ensure!(done == true, "NZBGet did not remove the download");
    Ok(())
}
