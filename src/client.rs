use super::*;
use rusqlite::OptionalExtension;
use std::io::Write;
fn sab_login(login: &clients::Login) -> Vec<(&'static str, &str)> {
    if login.key.is_empty() && !login.user.is_empty() {
        vec![("ma_username", &login.user), ("ma_password", &login.pass)]
    } else {
        vec![("apikey", &login.key)]
    }
}
/// SABnzbd takes form fields.
fn sab(url: &str, key: &str, fields: &[(&str, &str)]) -> Result<Value> {
    let mut body = form_urlencoded::Serializer::new(String::new());
    let login = clients::Login::read(key);
    body.extend_pairs(sab_login(&login)).append_pair("output", "json");
    for (name, value) in fields {
        body.append_pair(name, value);
    }
    post(url, &body.finish(), false)
}
/// The indexer can't supply this release, or the client won't take it. Trying again soon is pointless,
/// but another release may work. Upstream doesn't block such a release.
#[derive(Debug)]
pub struct Rejected(pub String);
impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Rejected {}
fn aria(url: &str, key: &str, method: &str, mut params: Vec<Value>) -> Result<Value> {
    if !key.is_empty() {
        params.insert(0, json!(format!("token:{key}")));
    }
    let body = json!({"jsonrpc":"2.0","id":"slayarr","method":method,"params":params});
    Ok(post(url, &body.to_string(), true)?["result"].take())
}
fn post(url: &str, body: &str, json: bool) -> Result<Value> {
    ensure!(
        url.starts_with("https://") || url.starts_with("http://"),
        "Configure an HTTP(S) client endpoint"
    );
    let mut cmd = outbound::command(url);
    cmd.args([
        "-q",
        "--globoff",
        "--proto",
        "=http,https",
        "-sS",
        "--max-time",
        "15",
        "--max-filesize",
        "4194304",
    ]);
    if json {
        cmd.args(["-H", "Content-Type: application/json"]);
    }
    let data = outbound::run(url, || {
        let mut child = cmd
            .args(["--data-binary", "@-", "--", url])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        child.stdin.take().unwrap().write_all(body.as_bytes())?;
        Ok(child.wait_with_output()?)
    })?;
    let v: Value = serde_json::from_slice(&data)?;
    ensure!(
        v["error"].is_null() && v["status"] != false,
        "Client rejected request"
    );
    Ok(v)
}
/// The clients that this file and `download.rs` speak to.
fn spoken(kind: &str) -> bool {
    matches!(kind, "sab" | "aria" | "qb" | "nzb")
}
/// What a connection test needs, so that nothing is locked while it runs.
pub struct Probe {
    /// Set for the clients that `adapters` speaks to.
    other: Option<(adapters::Client, String)>,
    kind: &'static str,
    url: String,
    key: String,
    wanted: Vec<String>,
    first: bool,
}
pub fn test(db: &Connection, client: &str) -> Result<String> {
    ensure!(clients::enabled(db, client)?, "Client disabled");
    probe(db, client, "")?.run()
}
/// `app` limits the check to the categories that one application uses.
pub fn probe(db: &Connection, client: &str, app: &str) -> Result<Probe> {
    let url = catalog::option(db, client)?;
    let key = catalog::option(db, &format!("{client}_key"))?;
    ensure!(!url.is_empty(), "Configure a download client first");
    let kind = clients::kind(client)?.key;
    let mut wanted = vec![];
    for name in ["movie_category", "tv_category", "movie_imported", "tv_imported"] {
        if app == "radarr" && name.starts_with("tv") || app == "sonarr" && name.starts_with("movie") {
            continue;
        }
        let value = clients::text(db, client, name)?;
        if !value.is_empty() && !wanted.contains(&value) {
            wanted.push(value);
        }
    }
    let first = kind == "qb"
        && ["movie_recent", "movie_older", "tv_recent", "tv_older"]
            .iter()
            .try_fold(false, |on, name| Ok::<_, anyhow::Error>(on || clients::number(db, client, name)? == 1))?;
    let other = if spoken(kind) { None } else { Some((clients::open(db, client)?, app.to_owned())) };
    Ok(Probe { other, kind, url, key, wanted, first })
}
impl Probe {
    /// Check the connection, and that the categories in use exist.
    pub fn run(&self) -> Result<String> {
        let Self { other, kind, url, key, wanted, first } = self;
        // The person may have put right what the client refused.
        outbound::settings_saved(url)?;
        outbound::available(url)?;
        if let Some((client, app)) = other {
            client.test(app)?;
            return Ok("Connection succeeded".into());
        }
        let known = match *kind {
            "aria" => {
                ensure!(
                    aria(url, key, "aria2.getVersion", vec![])?["version"].is_string(),
                    "Unexpected response"
                );
                return Ok("Connection succeeded".into());
            }
            "qb" => {
                return download::test_torrents(url, key, wanted, *first);
            }
            "sab" => {
                let v = sab(url, key, &[("mode", "get_config")])?;
                let rows = v["config"]["categories"].as_array().cloned();
                rows.context("Unexpected response")?
                    .iter()
                    .filter_map(|c| c["name"].as_str().map(str::to_owned))
                    .collect()
            }
            _ => download::nzb_categories(url, key)?,
        };
        for name in wanted {
            ensure!(
                known.contains(name),
                "The category {name} doesn't exist in the client. Create it there first."
            );
        }
        Ok("Connection succeeded".into())
    }
}
/// What a client says about itself: the folder for each library, and settings that get in the way.
pub fn facts(db: &Connection, client: &str) -> Result<Value> {
    let (url, key) = (catalog::option(db, client)?, catalog::option(db, &format!("{client}_key"))?);
    let groups = ["movie", "tv"].map(|group| Ok::<_, anyhow::Error>((group, clients::text(db, client, &format!("{group}_category"))?)));
    let groups = groups.into_iter().collect::<Result<Vec<_>>>()?;
    let mut out = json!({"folders":{},"sorting":{},"removes":false});
    match clients::kind(client)?.key {
        "aria" => {
            let folder = aria(&url, &key, "aria2.getGlobalOption", vec![])?["dir"].take();
            for (group, _) in groups {
                out["folders"][group] = folder.clone();
            }
        }
        "qb" => return download::torrent_facts(&url, &key, &groups),
        "nzb" => return download::nzb_facts(&url, &key, &groups),
        "sab" => {
            let v = sab(&url, &key, &[("mode", "get_config")])?;
            let misc = &v["config"]["misc"];
            let mut home = misc["complete_dir"].as_str().unwrap_or_default().to_owned();
            if !rooted(&home) {
                let v = sab(&url, &key, &[("mode", "fullstatus"), ("skip_dashboard", "1")])?;
                home = v["status"]["completedir"].as_str().unwrap_or_default().to_owned();
            }
            for (group, category) in groups {
                let rows = || v["config"]["categories"].as_array().into_iter().flatten();
                let Some(row) = rows().find(|c| c["name"] == category.as_str()).or_else(|| rows().find(|c| c["name"] == "*")) else { continue };
                out["folders"][group] = json!(under(&home, row["dir"].as_str().unwrap_or_default().trim_end_matches('*')));
                let sorted = |on: &str, list: &str| {
                    let list = misc[list].as_array().cloned().unwrap_or_default();
                    let own = if category.is_empty() { "Default" } else { &category };
                    (misc[on] == true || misc[on] == 1) && (list.is_empty() || list.iter().any(|c| c == own))
                };
                for (on, list, name) in [("enable_tv_sorting", "tv_categories", "TV"), ("enable_movie_sorting", "movie_categories", "Movie"), ("enable_date_sorting", "date_categories", "Date")] {
                    if sorted(on, list) {
                        out["sorting"][group] = json!(name);
                        break;
                    }
                }
            }
            let days = |s: &str| s.parse::<i64>().unwrap_or(0);
            let number = misc["history_retention_number"].as_i64().unwrap_or(0);
            let old = misc["history_retention"].as_str().unwrap_or_default();
            out["removes"] = json!(match misc["history_retention_option"].as_str().unwrap_or_default() {
                "all" => false,
                "number-archive" | "number-delete" | "all-archive" | "all-delete" => true,
                "days-archive" | "days-delete" => number < 14,
                // Versions before 4.3: a number of days, or of downloads.
                _ if old.is_empty() => false,
                _ => old.strip_suffix('d').map_or(old != "0", |n| days(n) < 14),
            });
        }
        _ => {
            let client = clients::open(db, client)?;
            // Upstream asks for the list of downloads, which shows whether the client answers.
            client.items(&[], &Default::default())?;
            for (group, _) in groups {
                out["folders"][group] = json!(client.place(group)?);
            }
        }
    }
    Ok(out)
}
fn rooted(path: &str) -> bool {
    path.starts_with(['/', '\\']) || path.get(1..3).is_some_and(|s| matches!(s, ":\\" | ":/"))
}
/// A folder of a client that may be given relative to another one.
pub fn under(home: &str, folder: &str) -> String {
    if folder.is_empty() {
        home.into()
    } else if rooted(folder) {
        folder.into()
    } else {
        let mark = if home.contains('\\') { '\\' } else { '/' };
        format!("{}{mark}{folder}", home.trim_end_matches(['/', '\\']))
    }
}
/// Hand a queued release to a client.
/// A release title as a file name. Usenet clients name the finished folder after it, and it is often
/// the only thing that identifies files with meaningless names.
pub fn file_name(title: &str) -> String {
    let clean: String = title
        .chars()
        .filter_map(|c| match c {
            '/' | '\\' => Some('+'),
            ':' | '*' => Some('-'),
            '?' => Some('!'),
            '<' | '>' | '|' | '"' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    clean.trim().trim_end_matches('.').to_owned()
}
pub fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}
/// A release could not be had. An unwanted one leaves the queue, and otherwise the indexer rests.
fn unavailable(db: &Connection, job: i64, e: anyhow::Error) -> Result<anyhow::Error> {
    // The indexer did answer, so it does not rest, as upstream.
    if e.is::<torrent::Faulty>() {
        return Ok(e);
    }
    let tx = writing(db)?;
    let source = tx
        .prepare_cached("SELECT source FROM automation_jobs WHERE job=?")?
        .query_row([job], |r| r.get::<_, String>(0))
        .optional()?;
    let dropped = e.downcast_ref::<torrent::Dropped>();
    if let Some(why) = dropped.filter(|d| d.block) {
        let interactive = tx.prepare_cached("SELECT 1 FROM release_flags WHERE job=? AND body LIKE 'interactive|%'")?.exists([job])?;
        fail(&tx, job, &why.reason, interactive)?;
    } else if dropped.is_some() {
        // The link stays known, so that the next feed doesn't bring the release back.
        tx.execute("UPDATE jobs SET state='Removed' WHERE id=? AND state='Queued'", [job])?;
        tx.execute("UPDATE automation_jobs SET client='' WHERE job=?", [job])?;
        tx.execute("INSERT OR IGNORE INTO failed_searches(media) SELECT g.media_id FROM job_media g JOIN release_flags f ON f.job=g.job WHERE g.job=? AND f.body NOT LIKE 'interactive|%'", [job])?;
    } else if let Some(source) = source {
        indexer::failed(&tx, &source)?;
    }
    tx.commit()?;
    Ok(e)
}
pub fn send(db: &Connection, client: &str, id: i64) -> Result<String> {
    ensure!(clients::enabled(db, client)?, "Client disabled");
    let kind = clients::kind(client)?;
    let url = catalog::option(db, client)?;
    let token = catalog::option(db, &format!("{client}_key"))?;
    ensure!(!url.is_empty(), "Configure a download client first");
    outbound::available(&url)?;
    let (link, title): (String, String) = db.query_row(
        "SELECT url,coalesce(title,'') FROM jobs WHERE id=? AND state='Queued'",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let name = file_name(&title);
    ensure!(
        kind.protocol != "usenet" || !link.starts_with("magnet:"),
        "This client requires an NZB URL"
    );
    let purpose = clients::purpose(db, id)?;
    let category = purpose.category(db, client)?;
    let goal = torrent::goal(db, id, &title)?;
    // A tracker's minimum is no reason to stop. Without a goal of the person's own, seeding goes on.
    let forever = goal == (None, None) && site::has_minimum(db, &link)?;
    let priority = purpose.priority(db, client)?;
    // Nothing is fetched for a release that a client already has.
    ensure!(
        !db.prepare_cached("SELECT 1 FROM transfers WHERE job=?")?.exists([id])?
            && db.prepare_cached("SELECT 1 FROM jobs WHERE id=? AND state='Queued'")?.exists([id])?,
        "Already submitted or awaiting confirmation"
    );
    let source: Option<String> = db.prepare_cached("SELECT source FROM automation_jobs WHERE job=?")?.query_row([id], |r| r.get(0)).optional()?;
    if let Some(indexer) = source.map(|s| limits::number(db, &s)).transpose()?.flatten() {
        limits::grab(db, indexer)?;
    }
    let fetched = if kind.protocol == "torrent" {
        torrent::prepare(db, id, &link)
    } else {
        torrent::nzb(db, id, &link).map(|payload| torrent::Fetched { payload, hash: String::new() })
    };
    logs::flush(db);
    let torrent::Fetched { payload, hash } = match fetched {
        Ok(found) => found,
        Err(e) => return Err(unavailable(db, id, e)?),
    };
    let tx = db.unchecked_transaction()?;
    ensure!(
        tx.execute(
            "INSERT OR IGNORE INTO transfers(job,client,status) SELECT id,?2,'Sending' FROM jobs WHERE id=?1 AND state='Queued'",
            params![id, client]
        )? == 1,
        "Already submitted or awaiting confirmation"
    );
    tx.execute("UPDATE automation_jobs SET submitted=1 WHERE job=?", [id])?;
    tx.commit()?;
    let reply = match kind.key {
        "sab" => {
            let level = priority.to_string();
            let mut fields = vec![("mode", "addfile"), ("output", "json"), ("priority", &level)];
            let login = clients::Login::read(&token);
            fields.extend(sab_login(&login));
            if !category.is_empty() {
                fields.push(("cat", &category));
            }
            if !name.is_empty() {
                fields.push(("nzbname", &name));
            }
            download::send_nzb(&url, &payload, &name, id, &fields).map(Some)
        }
        "aria" => {
            let folder = clients::text(db, client, "directory")?;
            let (method, mut params) = match payload {
                torrent::Payload::Magnet(link) => ("aria2.addUri", vec![json!([link])]),
                torrent::Payload::File(data) => ("aria2.addTorrent", vec![json!(base64(&data)), json!([])]),
                torrent::Payload::Nzb(_) => bail!("aria2 takes torrents only"),
            };
            let mut options = serde_json::Map::new();
            if !folder.is_empty() {
                options.insert("dir".into(), json!(folder));
            }
            if forever {
                // A ratio of zero means none. A time can't be switched off, so it is ten years.
                options.insert("seed-ratio".into(), json!("0.0"));
                options.insert("seed-time".into(), json!("5256000"));
            }
            if !options.is_empty() {
                params.push(Value::Object(options));
            }
            aria(&url, &token, method, params).map(|v| v.as_str().map(str::to_owned))
        }
        "qb" => {
            let settings = download::Torrent {
                category,
                top: priority == 1,
                state: clients::number(db, client, "state")?,
                sequential: clients::number(db, client, "sequential")? == 1,
                ends_first: clients::number(db, client, "ends_first")? == 1,
                layout: clients::number(db, client, "layout")?,
                ratio: goal.0,
                minutes: goal.1,
                forever,
            };
            download::add_torrent(&url, &token, &payload, &name, id, &settings).map(Some)
        }
        "nzb" => {
            let paused = clients::number(db, client, "paused")? == 1;
            download::add_nzb(&url, &token, &payload, &name, id, &category, priority, paused).map(Some)
        }
        _ => {
            let to = clients::open(db, client)?;
            let more = adapters::words(to.text(&format!("{}_extra", purpose.group)));
            let tags = if more.is_empty() { vec![] } else { notices::words(db, id, purpose.group == "tv", &more)? };
            let order = adapters::Order {
                payload: &payload,
                hash: &hash,
                name: if name.is_empty() { "release" } else { &name },
                group: purpose.group,
                recent: purpose.recent,
                ratio: goal.0,
                minutes: goal.1,
                tags,
            };
            to.add(&order).map(Some)
        }
    };
    logs::flush(db);
    match reply {
        Ok(Some(remote)) => {
            db.execute(
                "UPDATE transfers SET remote=?,status='Submitted' WHERE job=?",
                params![remote, id],
            )?;
            notices::grabbed(db, id);
            Ok(format!("Sent job {id} to {}. {title}", clients::label(db, client)?))
        }
        // Certainly not in the client, so the release can be sent again.
        Err(e) if e.is::<outbound::Refused>() || e.is::<outbound::Cooling>() || e.is::<Rejected>() => {
            let tx = db.unchecked_transaction()?;
            tx.execute("DELETE FROM transfers WHERE job=? AND remote IS NULL", [id])?;
            tx.execute("UPDATE automation_jobs SET submitted=0 WHERE job=?", [id])?;
            tx.commit()?;
            Err(e)
        }
        other => {
            db.execute(
                "UPDATE transfers SET status='Unconfirmed' WHERE job=?",
                [id],
            )?;
            let why = other.err().map(|e| format!(" {}", logs::redact(&format!("{e:#}")))).unwrap_or_default();
            bail!("Submission unconfirmed. Check the client before clearing the submission record.{why}")
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Queued,
    Paused,
    Downloading,
    /// Something needs attention in the client. Upstream never treats this as a failed release.
    Warning,
    Failed,
    Completed,
}
/// A download as its client reports it.
#[derive(Clone, Debug)]
pub struct Item {
    pub state: State,
    pub percent: i64,
    pub output: String,
    /// Its files, when they lie loose in a folder that other downloads use as well.
    pub files: Vec<String>,
    pub message: String,
    pub encrypted: bool,
    /// The client may drop it: always for Usenet, once the seeding goal is met for torrents.
    pub removable: bool,
    /// Its files may be moved once it may be dropped.
    pub loose: bool,
    /// Seconds left, when the client knows.
    pub eta: Option<i64>,
    /// What the client itself calls the download, when that differs from the tracked ID.
    pub handle: String,
    /// aria2 replaces a metadata download with this one.
    pub next: Option<String>,
    /// Whether the client is fetching the torrent now, instead of letting it wait. Never set for Usenet.
    pub trying: bool,
    /// How far a torrent is. Any change means progress.
    pub mark: String,
    /// Every file of the download, when the client lists them along with it.
    pub listed: Vec<String>,
}
impl Item {
    pub fn new(state: State) -> Self {
        Self {
            state,
            percent: if state == State::Completed { 100 } else { 0 },
            output: String::new(),
            files: vec![],
            message: String::new(),
            encrypted: false,
            removable: true,
            loose: true,
            eta: None,
            handle: String::new(),
            next: None,
            trying: false,
            mark: String::new(),
            listed: vec![],
        }
    }
}
fn sab_items(url: &str, key: &str, ids: &str) -> Result<HashMap<String, Item>> {
    let mut out = HashMap::new();
    // The queue comes first: a download that finishes in between then shows up in the history.
    for mode in ["queue", "history"] {
        let reply = sab(url, key, &[("mode", mode), ("nzo_ids", ids), ("limit", "1000")])?;
        let paused = reply[mode]["paused"] == true;
        for row in reply[mode]["slots"].as_array().into_iter().flatten() {
            let (Some(id), Some(status)) = (row["nzo_id"].as_str(), row["status"].as_str()) else {
                continue;
            };
            let message = row["fail_message"].as_str().unwrap_or_default();
            let mut item = Item::new(match status {
                "Deleted" => continue,
                "Completed" => State::Completed,
                "Failed" if message.eq_ignore_ascii_case("Unpacking failed, write error or disk is full?") => State::Warning,
                "Failed" => State::Failed,
                _ if mode == "history" => State::Downloading,
                _ if status == "Paused" || paused && row["priority"] != "Force" => State::Paused,
                "Queued" | "Grabbing" | "Propagating" => State::Queued,
                _ => State::Downloading,
            });
            if item.state != State::Completed {
                item.percent = row["percentage"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.) as i64;
            }
            item.message = message.into();
            // For a single file SABnzbd names the file, although the download is the folder around it.
            let storage = row["storage"].as_str().unwrap_or_default().replace('\\', "/");
            let folder = row["name"].as_str().filter(|n| !n.is_empty()).and_then(|name| {
                std::path::Path::new(&storage)
                    .ancestors()
                    .skip(1)
                    .find(|p| p.file_name().is_some_and(|f| f == name))
                    .map(|p| p.to_string_lossy().into_owned())
            });
            item.output = folder.unwrap_or(storage);
            item.encrypted = row["filename"].as_str().is_some_and(|n| n.starts_with("ENCRYPTED /"));
            item.handle = mode.into();
            if item.state != State::Paused {
                item.eta = row["timeleft"].as_str().and_then(|t| {
                    t.split(':').try_fold(0, |sum, part| Some(sum * 60 + part.parse::<i64>().ok()?))
                });
            }
            out.entry(id.to_owned()).or_insert(item);
        }
    }
    Ok(out)
}
/// Nothing when aria2 no longer knows the download.
fn aria_item(url: &str, key: &str, gid: &str) -> Result<Option<Item>> {
    let fields = json!(["status", "totalLength", "completedLength", "downloadSpeed", "followedBy", "files", "dir", "errorMessage"]);
    let v = match aria(url, key, "aria2.tellStatus", vec![json!(gid), fields]) {
        // It answers an unknown ID with this status.
        Err(e) if e.to_string().contains("(HTTP 400)") => return Ok(None),
        reply => reply?,
    };
    let size = |field: &str| v[field].as_str().and_then(|n| n.parse::<i64>().ok()).unwrap_or(0);
    let (total, have, speed) = (size("totalLength"), size("completedLength"), size("downloadSpeed"));
    let status = v["status"].as_str().context("Missing aria2 status")?;
    let mut item = Item::new(match status {
        "complete" => State::Completed,
        "active" if total > 0 && have == total => State::Completed,
        "active" => State::Downloading,
        "waiting" => State::Queued,
        "paused" => State::Paused,
        _ => State::Failed,
    });
    item.next = v["followedBy"][0].as_str().filter(|s| !s.is_empty() && *s != gid).map(str::to_owned);
    if item.state != State::Completed {
        item.percent = (100 * have as i128 / total.max(1) as i128).clamp(0, 100) as i64;
    }
    item.message = v["errorMessage"].as_str().unwrap_or_default().into();
    item.removable = status != "active" && status != "waiting" && status != "paused";
    item.eta = (speed > 0).then(|| (total - have) / speed);
    item.handle = status.into();
    item.trying = item.state == State::Downloading;
    item.mark = have.to_string();
    let files: Vec<&str> = v["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()).filter(|p| !p.is_empty()).collect();
    item.output = match files.as_slice() {
        [] => String::new(),
        [one] => (*one).into(),
        [first, rest @ ..] => {
            let shared = rest.iter().fold(first.split(['/', '\\']).collect::<Vec<_>>(), |shared, path| {
                shared.into_iter().zip(path.split(['/', '\\'])).take_while(|(a, b)| a == b).map(|(a, _)| a).collect()
            }).join("/");
            // Loose files directly in the download folder have no folder of their own.
            if v["dir"].as_str().is_some_and(|dir| dir.replace('\\', "/").trim_end_matches('/') == shared) {
                item.files = files.iter().map(|p| p.replace('\\', "/")).filter(|p| p.len() <= 4096 && !p.chars().any(char::is_control)).collect();
            }
            shared
        }
    };
    item.listed = files.into_iter().map(str::to_owned).collect();
    Ok(Some(item))
}
/// Look up tracked downloads. One that is missing from the result is no longer in the client.
fn items(db: &Connection, client: &str, ids: &[String]) -> Result<HashMap<String, Item>> {
    let url = catalog::option(db, client)?;
    let key = catalog::option(db, &format!("{client}_key"))?;
    match clients::kind(client)?.key {
        "sab" => sab_items(&url, &key, &ids.join(",")),
        "qb" => download::torrents(&url, &key),
        "nzb" => download::nzbs(&url, &key),
        kind if !spoken(kind) => {
            let mut goals = adapters::Goals::new();
            for id in ids {
                let job: Option<(i64, String)> = db
                    .prepare_cached("SELECT t.job,coalesce(j.title,'') FROM transfers t JOIN jobs j ON j.id=t.job WHERE t.client=? AND t.remote=? ORDER BY t.job DESC LIMIT 1")?
                    .query_row([client, id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()?;
                if let Some((job, title)) = job {
                    goals.insert(id.clone(), torrent::goal(db, job, &title)?);
                }
            }
            let mut found = clients::open(db, client)?.items(ids, &goals)?;
            let mut gone = vec![];
            for id in found.iter().filter(|(_, item)| item.handle == "waiting").map(|(id, _)| id) {
                // Upstream forgets such a release at once. Here it blocks another grab for half a day, or until it was seen.
                let over = db
                    .prepare_cached("SELECT 1 FROM transfers t WHERE t.client=?1 AND t.remote=?2 AND (t.status IN ('Downloading','Completed') OR (SELECT max(stamp) FROM job_history WHERE job=t.job AND state='Sent')<datetime('now','-12 hours'))")?
                    .exists([client, id])?;
                if over {
                    gone.push(id.clone());
                }
            }
            found.retain(|id, _| !gone.contains(id));
            Ok(found)
        }
        _ => {
            let mut out = HashMap::new();
            for id in ids {
                if let Some(item) = aria_item(&url, &key, id)? {
                    out.insert(id.clone(), item);
                }
            }
            Ok(out)
        }
    }
}
/// aria2 only moves downloads that wait, so an active one is paused for a moment.
fn aria_to_end(url: &str, key: &str, gid: &str) -> Result<watch::Hung> {
    let stat = aria(url, key, "aria2.getGlobalStat", vec![])?;
    if stat["numWaiting"] == "0" {
        return Ok(watch::Hung::Moved);
    }
    aria(url, key, "aria2.forcePause", vec![json!(gid)])?;
    let mut moved = Err(anyhow::anyhow!("aria2 did not pause it"));
    for _ in 0..20 {
        let reply = aria(url, key, "aria2.tellStatus", vec![json!(gid), json!(["status"])]);
        if reply.is_ok_and(|v| v["status"] == "paused") {
            moved = aria(url, key, "aria2.changePosition", vec![json!(gid), json!(0), json!("POS_END")]);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // It must not stay paused, whatever happened. The next check tries again.
    if aria(url, key, "aria2.unpause", vec![json!(gid)]).is_err() {
        return Ok(watch::Hung::Held);
    }
    moved.map(|_| watch::Hung::Moved)
}
/// Let other downloads go first.
fn to_end(db: &Connection, client: &str, remote: &str, item: &Item) -> Result<watch::Hung> {
    let url = catalog::option(db, client)?;
    let key = catalog::option(db, &format!("{client}_key"))?;
    match clients::kind(client)?.key {
        "qb" => download::to_end(&url, &key, &item.handle).map(|()| watch::Hung::Moved),
        "aria" => aria_to_end(&url, &key, remote),
        _ => bail!("Not a torrent client"),
    }
}
/// The name of a dangerous file in a torrent. An error means that a finished one could not be checked.
fn dangerous(db: &Connection, job: i64, client: &str, item: &Item) -> Result<Option<String>> {
    let kind = clients::kind(client)?;
    if kind.protocol != "torrent" || !watch::blocking(db)? {
        return Ok(None);
    }
    let blocked = watch::blocked(db)?;
    if kind.key != "qb" {
        return Ok(watch::dangerous(&item.listed, &blocked));
    }
    if watch::checked(db, job)? {
        return Ok(None);
    }
    let url = catalog::option(db, client)?;
    let key = catalog::option(db, &format!("{client}_key"))?;
    let files = download::torrent_files(&url, &key, &item.handle).and_then(|files| {
        ensure!(!files.is_empty(), "The client lists none");
        Ok(files)
    });
    match files {
        Ok(files) => {
            let found = watch::dangerous(&files, &blocked);
            if found.is_none() {
                watch::set_checked(db, job)?;
            }
            Ok(found)
        }
        Err(e) if item.percent >= 100 => Err(e),
        // A magnet link has no files yet, and an unfinished download can be checked next time.
        Err(_) => Ok(None),
    }
}
/// Take a torrent with a dangerous file out of the client, then block it and ask for another release.
/// The client goes first: while it refuses, the torrent stays in the queue and is not imported.
fn purge(db: &Connection, job: i64, client: &str, remote: &str, item: &Item, name: &str) -> Result<String> {
    let reason = format!("Dangerous file found: {name}");
    let gone = remove(db, client, remote, item);
    let tx = writing(db)?;
    let (status, text) = match gone {
        Ok(()) => {
            fail(&tx, job, &reason, false)?;
            note(&tx, &format!("Removed job {job} from {}", clients::label(&tx, client)?))?;
            tx.execute("UPDATE transfer_state SET removed=1 WHERE job=?", [job])?;
            ("Failed", reason)
        }
        Err(e) => {
            let text = format!("{reason}. The client did not remove the torrent. {e}");
            tx.execute(
                "INSERT INTO transfer_state(job,message) VALUES(?,?) ON CONFLICT(job) DO UPDATE SET message=excluded.message,eta=NULL",
                params![job, text],
            )?;
            tx.execute("UPDATE jobs SET state='Queued' WHERE id=? AND state='Awaiting import'", [job])?;
            ("Warning", text)
        }
    };
    tx.execute("UPDATE transfers SET status=? WHERE job=?", params![status, job])?;
    tx.commit()?;
    Ok(format!("Job {job} • {text}"))
}
/// Move a download without progress behind the others once, and recommend replacing it until it moves on.
fn heal(db: &Connection, job: i64, client: &str, remote: &str, item: &Item) -> Result<Option<String>> {
    let (mut hung, idle) = watch::observe(db, job, item)?;
    if hung == watch::Hung::No {
        return Ok(None);
    }
    if hung == watch::Hung::New {
        hung = match to_end(db, client, remote, item) {
            Ok(now) => now,
            Err(e) => {
                note(db, &format!("Could not move job {job} to the end of the queue of {}. {e}", clients::label(db, client)?))?;
                watch::Hung::Kept
            }
        };
        watch::set_hung(db, job, hung)?;
        note(db, &format!("Job {job} hangs. {}", watch::advice(hung, idle)))?;
    } else if hung == watch::Hung::Held {
        let url = catalog::option(db, client)?;
        let key = catalog::option(db, &format!("{client}_key"))?;
        if item.state != State::Paused || aria(&url, &key, "aria2.unpause", vec![json!(remote)]).is_ok() {
            hung = watch::Hung::Moved;
            watch::set_hung(db, job, hung)?;
        }
    }
    let advice = watch::advice(hung, idle);
    Ok(Some(if item.message.is_empty() { advice } else { format!("{}. {advice}", item.message.trim_end_matches('.')) }))
}
/// Drop a download from its client together with its data.
fn remove(db: &Connection, client: &str, id: &str, item: &Item) -> Result<()> {
    let url = catalog::option(db, client)?;
    let key = catalog::option(db, &format!("{client}_key"))?;
    let kind = clients::kind(client)?.key;
    match kind {
        "qb" => return download::remove_torrent(&url, &key, &item.handle),
        "sab" if item.handle == "queue" => {
            sab(&url, &key, &[("mode", "queue"), ("name", "delete"), ("del_files", "1"), ("value", id)])?;
            return Ok(());
        }
        "sab" => {
            // Failed downloads leave the history for good. Others go to SABnzbd's archive.
            let archive = if item.state == State::Failed { "0" } else { "1" };
            sab(&url, &key, &[("mode", "history"), ("name", "delete"), ("del_files", "1"), ("value", id), ("archive", archive)])?;
            if item.state != State::Completed {
                return Ok(());
            }
        }
        "nzb" => download::remove_nzb(&url, &key, id, item)?,
        kind if !spoken(kind) => {
            if !clients::open(db, client)?.remove(id, item)? {
                return Ok(());
            }
        }
        _ => {
            let method = if item.removable { "aria2.removeDownloadResult" } else { "aria2.forceRemove" };
            aria(&url, &key, method, vec![json!(id)])?;
        }
    }
    let host = endpoint_host(&url)?;
    if item.files.is_empty() {
        return delete_data(db, &host, &item.output);
    }
    item.files.iter().try_for_each(|file| delete_data(db, &host, file))
}
/// Whether a folder is not that of one download only: it was mounted into the container, a mapping leads to it, or other
/// downloads are in it.
fn shared(db: &Connection, path: &std::path::Path) -> Result<bool> {
    let old = files::downloads();
    let here = std::env::current_dir()?.join(path);
    if path == old || here.components().count() < 3 {
        return Ok(true);
    }
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    // Spaces in a mounted folder are written as \040.
    let mounted = mounts.lines().filter_map(|line| line.split(' ').nth(1)).any(|at| std::path::Path::new(&at.replace("\\040", " ")).starts_with(&here));
    let mapped = db
        .prepare_cached("SELECT local FROM path_mappings")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(mounted
        || mapped.iter().any(|root| std::path::Path::new(root).starts_with(path))
        || waiting(db)?.iter().any(|(host, location)| {
            files::mapped(db, host, location).is_ok_and(|name| {
                let other = old.join(name);
                other != path && other.starts_with(path)
            })
        }))
}
/// Clients that leave finished files behind have them deleted here, but never a shared folder.
fn delete_data(db: &Connection, host: &str, output: &str) -> Result<()> {
    if output.is_empty() {
        return Ok(());
    }
    let old = files::downloads();
    let path = match files::mapped(db, host, output) {
        Ok(relative) => old.join(relative),
        Err(_) => return Ok(()),
    };
    if path == old || import::safe(&path).is_err() {
        return Ok(());
    }
    // A client that reports its whole download folder must not empty it.
    if shared(db, &path)? {
        return note(db, &format!("Kept {}, because it is a shared download folder", path.display()));
    }
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Import interrupted"))?;
    let gone = if path.is_dir() {
        std::fs::remove_dir_all(&path)
    } else if path.is_file() {
        std::fs::remove_file(&path)
    } else {
        Ok(())
    };
    if let Err(e) = gone {
        note(db, &format!("Could not delete {} after import. {e}", path.display()))?;
    }
    Ok(())
}
fn note(db: &Connection, text: &str) -> Result<()> {
    db.execute("INSERT INTO events(note) VALUES(?)", [text])?;
    Ok(())
}
fn finished(db: &Connection, client: &str, name: &str) -> Result<bool> {
    Ok(clients::number(db, client, name)? == 1)
}
/// Record what the client says about one download, and act on it.
fn update(db: &Connection, job: i64, client: &str, remote: &str, item: &Item) -> Result<String> {
    if let Some(next) = &item.next {
        db.execute("UPDATE transfers SET remote=?,status='Fetching content',progress=0 WHERE job=? AND remote=?",params![next,job,remote])?;
        return Ok(format!("Job {job} now tracking the content transfer"));
    }
    if clients::kind(client)?.key == "qb" && !db.prepare_cached("SELECT 1 FROM job_hash WHERE job=?")?.exists([job])? {
        torrent::remember(db, job, Some(&item.handle))?;
    }
    let mut seen = item.clone();
    let mut hung = false;
    // A download without a title is never imported. What becomes of it is up to the person.
    let linked = db.prepare_cached("SELECT 1 FROM job_media WHERE job=?")?.exists([job])?;
    match if linked { dangerous(db, job, client, item) } else { Ok(None) } {
        Ok(Some(name)) => return purge(db, job, client, remote, item, &name),
        Ok(None) if linked && clients::kind(client)?.protocol == "torrent" && !matches!(item.state, State::Completed | State::Failed) => {
            if let Some(advice) = heal(db, job, client, remote, item)? {
                seen.message = advice;
                hung = true;
            }
        }
        Ok(None) => (),
        Err(e) => {
            seen.state = State::Warning;
            seen.message = format!("The files of this torrent could not be checked yet. {e}");
        }
    }
    let item = &seen;
    let failed = item.state == State::Failed || item.encrypted;
    let status = if hung {
        "Warning".to_owned()
    } else if failed { "Failed".to_owned() } else { format!("{:?}", item.state) };
    let percent = item.percent.clamp(0, 100);
    let host = endpoint_host(&catalog::option(db, client)?)?;
    let output = if item.output.len() <= 4096 && !item.output.chars().any(char::is_control) {
        item.output.trim().replace('\\', "/")
    } else {
        String::new()
    };
    let tx = db.unchecked_transaction()?;
    ensure!(
        tx.execute(
            "UPDATE transfers SET status=?,progress=? WHERE job=? AND remote=?",
            params![status, percent, job, remote]
        )? == 1,
        "Submission changed"
    );
    tx.execute(
        "INSERT INTO transfer_state(job,message,eta) VALUES(?,?,?) ON CONFLICT(job) DO UPDATE SET message=excluded.message,eta=excluded.eta",
        params![job, item.message, item.eta],
    )?;
    if item.state == State::Completed && !failed {
        tx.execute("INSERT INTO transfer_outputs(job,host,location) VALUES(?,?,?) ON CONFLICT(job) DO UPDATE SET host=excluded.host,location=excluded.location",params![job,host,output])?;
        tx.execute("DELETE FROM transfer_files WHERE job=?", [job])?;
        for file in &item.files {
            tx.execute("INSERT OR IGNORE INTO transfer_files VALUES(?,?)", params![job, file])?;
        }
        tx.execute(
            "UPDATE jobs SET state=CASE WHEN EXISTS(SELECT 1 FROM job_media g JOIN media m ON m.id=g.media_id WHERE g.job=jobs.id AND (m.unmet=1 OR EXISTS(SELECT 1 FROM job_quality WHERE job=jobs.id))) THEN 'Awaiting import' ELSE 'Completed' END WHERE id=? AND state='Queued'",
            [job],
        )?;
    }
    let mut block = false;
    if failed {
        let reason = match item.message.as_str() {
            _ if item.encrypted => "Encrypted download detected",
            "" => "Failed download detected",
            message => message,
        };
        block = fail(&tx, job, reason, false)?;
    }
    tx.commit()?;
    if block
        && linked
        && (item.removable || clients::kind(client)?.protocol == "usenet")
        && finished(db, client, "remove_failed")?
    {
        discard(db, job, client, remote, item)?;
    }
    Ok(format!("Job {job} • {status} {percent}%"))
}
/// Block a release and ask for another one. False when the job was already closed.
pub fn fail(db: &Connection, job: i64, reason: &str, skip: bool) -> Result<bool> {
    if db.execute(
        "UPDATE jobs SET state='Blocked' WHERE id=? AND state IN ('Queued','Awaiting import')",
        [job],
    )? != 1
    {
        return Ok(false);
    }
    db.execute(
        "INSERT INTO transfer_state(job,message) VALUES(?,?) ON CONFLICT(job) DO UPDATE SET message=excluded.message",
        params![job, reason],
    )?;
    note(db, &format!("Release blocked for job {job}. {reason}"))?;
    let automatic = db.prepare_cached("SELECT 1 FROM automation_jobs WHERE job=?")?.exists([job])?;
    if !skip
        && catalog::option(db, "retry_failed")? != "0"
        && (automatic || catalog::option(db, "retry_interactive")? != "0")
    {
        db.execute("INSERT OR IGNORE INTO failed_searches(media) SELECT media_id FROM job_media WHERE job=?", [job])?;
    }
    Ok(true)
}
/// Remove a download whose job is closed. A client that refuses is asked again only by the person.
fn discard(db: &Connection, job: i64, client: &str, remote: &str, item: &Item) -> Result<()> {
    match remove(db, client, remote, item) {
        Ok(()) => {
            db.execute("UPDATE transfer_state SET removed=1 WHERE job=?", [job])?;
            note(db, &format!("Removed job {job} from {}", clients::label(db, client)?))
        }
        Err(e) => note(db, &format!("Could not remove job {job} from {}. {e}", clients::label(db, client)?)),
    }
}
/// A download that disappeared from the client also leaves the queue, as upstream.
fn vanished(db: &Connection, job: i64) -> Result<bool> {
    // A client that fetches the link itself may need a while to show the download.
    let known = db
        .prepare_cached("SELECT 1 FROM transfers t WHERE t.job=?1 AND (t.status NOT IN ('Submitted','Fetching content') OR (SELECT max(stamp) FROM job_history WHERE job=?1 AND state='Sent')<datetime('now','-10 minutes'))")?
        .exists([job])?;
    if known {
        db.execute("INSERT INTO transfer_state(job,removed) VALUES(?,1) ON CONFLICT(job) DO UPDATE SET removed=1", [job])?;
        if db.execute("UPDATE jobs SET state='Removed',url=NULL WHERE id=? AND state IN ('Queued','Awaiting import')", [job])? == 1 {
            note(db, &format!("Job {job} left the queue because the client no longer has it"))?;
        }
    }
    Ok(known)
}
struct Tracked {
    job: i64,
    remote: String,
    open: bool,
}
/// Downloads to look up, by client: open jobs, and imported ones the client still holds.
fn tracked(db: &Connection, only: Option<i64>) -> Result<std::collections::BTreeMap<String, Vec<Tracked>>> {
    let mut all = std::collections::BTreeMap::<_, Vec<_>>::new();
    let mut st = db.prepare_cached("SELECT t.job,t.client,t.remote,j.state<>'Completed' FROM transfers t JOIN jobs j ON j.id=t.job LEFT JOIN transfer_state s ON s.job=t.job LEFT JOIN job_checks c ON c.job=t.job WHERE t.remote IS NOT NULL AND (?1 IS NULL OR t.job=?1) AND (j.state IN ('Queued','Awaiting import') OR j.state='Completed' AND s.imported=1 AND s.removed=0) ORDER BY coalesce(c.last_check,0),t.job")?;
    let rows = st.query_map([only], |r| {
        Ok((r.get::<_, String>(1)?, Tracked { job: r.get(0)?, remote: r.get(2)?, open: r.get(3)? }))
    })?;
    for row in rows {
        let (client, item) = row?;
        all.entry(client).or_default().push(item);
    }
    let mut unusable = vec![];
    for client in all.keys() {
        if !clients::known(db, client)? || !clients::enabled(db, client)? || catalog::option(db, client)?.is_empty() {
            unusable.push(client.clone());
        }
    }
    all.retain(|client, _| !unusable.contains(client));
    Ok(all)
}
pub fn progress(db: &Connection, id: i64) -> Result<String> {
    let all = tracked(db, Some(id))?;
    let (client, rows) = all.first_key_value().context("Client disabled or download not tracked")?;
    let found = items(db, client, &[rows[0].remote.clone()])?;
    match found.get(&rows[0].remote) {
        Some(item) => update(db, id, client, &rows[0].remote, item),
        None if vanished(db, id)? => Ok(format!("Job {id} is no longer in the client")),
        None => bail!("The client does not show job {id} yet"),
    }
}
pub fn sync(db: &Connection) -> Result<String> {
    let (mut checked, mut failures) = (0, 0);
    for (client, mut rows) in tracked(db, None)? {
        // aria2 is asked about each download, so it takes turns. Others list everything at once.
        if clients::kind(&client)?.key == "aria" {
            rows.truncate(25);
        }
        checked += rows.len();
        let ids: Vec<_> = rows.iter().map(|r| r.remote.clone()).collect();
        let result = items(db, &client, &ids).and_then(|found| {
            // A problem with one download must not hold back the others.
            let mut first = Ok(());
            for row in &rows {
                db.execute("INSERT OR REPLACE INTO job_checks VALUES(?,unixepoch())", [row.job])?;
                let done = match found.get(&row.remote) {
                    Some(item) if row.open => update(db, row.job, &client, &row.remote, item).map(drop),
                    Some(item) => close(db, row, &client, item),
                    None => vanished(db, row.job).map(drop),
                };
                first = first.and(done);
            }
            first
        });
        if let Err(e) = result {
            failures += 1;
            trouble(db, &client, &e)?;
        }
    }
    Ok(format!("Checked {checked} transfers, {failures} clients failed"))
}
/// Say that a client failed, once an hour.
fn trouble(db: &Connection, client: &str, e: &anyhow::Error) -> Result<()> {
    let text = format!("Client status for {} failed. {e}", clients::label(db, client)?);
    if !db.prepare_cached("SELECT 1 FROM events WHERE note=? AND stamp>datetime('now','-1 hour')")?.exists([&text])? {
        note(db, &text)?;
    }
    Ok(())
}
/// Relabel an imported download once, then remove it as soon as the client may let it go.
fn close(db: &Connection, row: &Tracked, client: &str, item: &Item) -> Result<()> {
    if db.execute("UPDATE transfer_state SET marked=1 WHERE job=? AND marked=0", [row.job])? == 1
        && let Err(e) = relabel(db, row.job, client, item)
    {
        note(db, &format!("Could not set the category of job {} after import. {e}", row.job))?;
    }
    if item.removable && item.state != State::Downloading && finished(db, client, "remove_completed")? {
        discard(db, row.job, client, &row.remote, item)?;
    }
    Ok(())
}
/// Move a torrent to the category for imported downloads, when there is one.
fn relabel(db: &Connection, job: i64, client: &str, item: &Item) -> Result<()> {
    let kind = clients::kind(client)?.key;
    let purpose = clients::purpose(db, job)?;
    if !spoken(kind) {
        let remote: String = db.query_row("SELECT remote FROM transfers WHERE job=?", [job], |r| r.get(0))?;
        return clients::open(db, client)?.imported(&remote, purpose.group);
    }
    if kind != "qb" {
        return Ok(());
    }
    let to = clients::text(db, client, &format!("{}_imported", purpose.group))?;
    if to.is_empty() || to == purpose.category(db, client)? {
        return Ok(());
    }
    let url = catalog::option(db, client)?;
    download::set_category(&url, &catalog::option(db, &format!("{client}_key"))?, &item.handle, &to)
}
pub fn imported_waiting(db: &Connection) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM transfer_state s JOIN jobs j ON j.id=s.job WHERE s.imported=1 AND s.removed=0 AND s.marked=0 AND j.state='Completed'")?.exists([])?)
}
/// Look after imported downloads right after an import, instead of waiting for the next check.
pub fn tidy(db: &Connection) -> Result<String> {
    let mut count = 0;
    for (client, rows) in tracked(db, None)? {
        let rows: Vec<_> = rows.into_iter().filter(|r| !r.open).collect();
        if rows.is_empty() {
            continue;
        }
        count += rows.len();
        let ids: Vec<_> = rows.iter().map(|r| r.remote.clone()).collect();
        let found = match items(db, &client, &ids) {
            Ok(found) => found,
            Err(e) => {
                // The other clients still get their turn.
                trouble(db, &client, &e)?;
                continue;
            }
        };
        for row in &rows {
            if let Some(item) = found.get(&row.remote)
                && let Err(e) = close(db, row, &client, item)
            {
                trouble(db, &client, &e)?;
            }
        }
    }
    Ok(format!("Checked {count} imported downloads"))
}
#[derive(Clone, Copy, PartialEq)]
pub enum Withdraw {
    Remove,
    Relabel,
}
/// Cancel a download in its client, or hand it over to the category for imported ones.
pub fn withdraw(db: &Connection, job: i64, how: Withdraw) -> Result<()> {
    let Some((client, remote)) = db
        .query_row("SELECT client,remote FROM transfers WHERE job=?", [job], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .optional()?
    else {
        return Ok(());
    };
    let remote = remote.context("The client never confirmed this download. Check it there, then remove the entry without removing it from the client.")?;
    let found = items(db, &client, std::slice::from_ref(&remote))?;
    let Some(item) = found.get(&remote) else {
        return Ok(());
    };
    match how {
        Withdraw::Relabel => relabel(db, job, &client, item),
        Withdraw::Remove => {
            remove(db, &client, &remote, item)?;
            db.execute("INSERT INTO transfer_state(job,removed) VALUES(?,1) ON CONFLICT(job) DO UPDATE SET removed=1", [job])?;
            Ok(())
        }
    }
}
/// Remove a download that was marked as failed by hand, when its client is set to and may let it go.
pub fn drop_failed(db: &Connection, job: i64) -> Result<()> {
    let row = db
        .query_row("SELECT client,remote FROM transfers WHERE job=? AND remote IS NOT NULL", [job], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?;
    let Some((client, remote)) = row else { return Ok(()) };
    if !clients::known(db, &client)? || !finished(db, &client, "remove_failed")? {
        return Ok(());
    }
    match items(db, &client, std::slice::from_ref(&remote)) {
        Ok(found) => match found.get(&remote) {
            Some(item) if item.removable => discard(db, job, &client, &remote, item),
            _ => Ok(()),
        },
        Err(e) => note(db, &format!("Could not remove job {job} from {}. {e}", clients::label(db, &client)?)),
    }
}
/// Fail finished downloads that hold no video but a file their indexer is told to refuse, and say
/// what is wrong with the others.
pub fn unsafe_downloads(db: &Connection) -> Result<()> {
    let jobs = db
        .prepare_cached("SELECT o.job,o.host,o.location,t.client,t.remote,coalesce(a.source,''),EXISTS(SELECT 1 FROM job_media g JOIN media m ON m.id=g.media_id WHERE g.job=o.job AND m.kind='episode') FROM transfer_outputs o JOIN jobs j ON j.id=o.job JOIN transfers t ON t.job=o.job LEFT JOIN automation_jobs a ON a.job=o.job WHERE j.state='Awaiting import' AND t.remote IS NOT NULL")?
        .query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?, r.get::<_, bool>(6)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let chosen = catalog::option(db, "rejected_extensions")?;
    for (job, host, location, client, remote, source, tv) in jobs {
        // A download without a folder of its own is known by its files.
        let own = db
            .prepare_cached("SELECT location FROM transfer_files WHERE job=?")?
            .query_map([job], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let places = if own.is_empty() { vec![location] } else { own.clone() };
        let mut names = vec![];
        let mut known = true;
        for place in &places {
            match files::mapped(db, &host, place) {
                Ok(relative) if !relative.is_empty() => known &= files::names(&files::downloads().join(relative), &mut names).is_ok(),
                _ => known = false,
            }
        }
        // Without a mapping nothing is known about the files here.
        // A video that is a whole download by itself may still be of a kind the person refuses.
        let mut found = match places.as_slice() {
            [place] if tv => refused_alone(db, &host, place, &chosen)?,
            _ => None,
        };
        if !known || found.is_none() && names.iter().any(|n| files::video(std::path::Path::new(n))) {
            continue;
        }
        found = found.or_else(|| suspicious(&names, tv, &chosen));
        if found.is_none() && tv {
            let reported = if clients::kind(&client)?.key == "qb" {
                let url = catalog::option(db, &client)?;
                let key = catalog::option(db, &format!("{client}_key"))?;
                // The client may not answer. The files on disk had nothing wrong with them.
                items(db, &client, std::slice::from_ref(&remote))
                    .and_then(|all| match all.get(&remote) {
                        Some(item) => download::torrent_files(&url, &key, &item.handle),
                        None => Ok(vec![]),
                    })
                    .unwrap_or_default()
            } else {
                own
            };
            found = suspicious(&reported, tv, &chosen);
        }
        let Some((kind, reason)) = found else { continue };
        if trackers::settings(db, &source)?.is_some_and(|s| s.list("failDownloads").contains(&kind)) {
            let tx = writing(db)?;
            let closed = fail(&tx, job, &reason, false)?;
            tx.commit()?;
            if closed {
                drop_failed(db, job)?;
            }
        } else {
            let title: String = db.query_row("SELECT title FROM jobs WHERE id=?", [job], |r| r.get(0))?;
            waits(db, job, tv, &json!([{"title":title,"messages":[reason]}]))?;
        }
    }
    Ok(())
}
/// Why Sonarr would not import a download that is one file, going by the extensions a person refuses.
fn refused_alone(db: &Connection, host: &str, location: &str, chosen: &str) -> Result<Option<(i64, String)>> {
    let Ok(relative) = files::mapped(db, host, location) else { return Ok(None) };
    let path = files::downloads().join(&relative);
    Ok(if !relative.is_empty() && path.is_file() { suspicious(&[relative], true, chosen).filter(|f| f.0 == files::REJECTED) } else { None })
}
/// The same for a file that these episodes wait for.
pub fn refused(db: &Connection, mids: &[i64], file: &std::path::Path) -> Result<Option<String>> {
    let chosen = catalog::option(db, "rejected_extensions")?;
    if chosen.is_empty() {
        return Ok(None);
    }
    for job in awaited(db, mids, file)? {
        let (host, location) = db.query_row("SELECT host,location FROM outputs WHERE job=?", [job], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        if let Some((_, reason)) = refused_alone(db, &host, &location, &chosen)? {
            return Ok(Some(reason));
        }
    }
    Ok(None)
}
/// The worst kind of file among these names, and what to say about it. Radarr knows no kind of one's own.
fn suspicious(names: &[String], tv: bool, chosen: &str) -> Option<(i64, String)> {
    [
        (files::DANGEROUS, "Caution: Found potentially dangerous file with extension"),
        (files::EXECUTABLE, "Caution: Found executable file with extension"),
        (files::REJECTED, "Caution: Found file with user defined rejected extension"),
    ]
    .into_iter()
    .filter(|(kind, _)| tv || *kind != files::REJECTED)
    .find_map(|(kind, text)| {
        let found = files::flagged(names.iter().map(String::as_str), kind, chosen);
        (!found.is_empty()).then(|| (kind, format!("{text}: {}", found.join(", "))))
    })
}
/// Finished downloads that wait for these titles and contain this file.
pub fn awaited(db: &Connection, mids: &[i64], file: &std::path::Path) -> Result<Vec<i64>> {
    let mut found = vec![];
    for mid in mids {
        let rows = db
            .prepare_cached("SELECT o.job,o.host,o.location FROM job_media g JOIN jobs j ON j.id=g.job JOIN outputs o ON o.job=j.id WHERE g.media_id=? AND j.state='Awaiting import'")?
            .query_map([mid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (job, host, location) in rows {
            if inside(db, &host, &location, file) && !found.contains(&job) {
                found.push(job);
            }
        }
    }
    Ok(found)
}
/// The film that a finished download with this file was taken for, if it was taken for one film only.
pub fn film_of(db: &Connection, file: &std::path::Path) -> Result<Option<i64>> {
    let rows = db
        .prepare_cached("SELECT min(g.media_id),o.host,o.location FROM outputs o JOIN jobs j ON j.id=o.job JOIN job_media g ON g.job=j.id JOIN media m ON m.id=g.media_id WHERE j.state='Awaiting import' GROUP BY o.job,o.host,o.location HAVING count(*)=1 AND min(m.kind)='movie'")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // In a folder with other downloads, a file without a telling name can be anything.
    let own = |host: &str, location: &str| match files::mapped(db, host, location) {
        Ok(name) => Ok(!shared(db, &files::downloads().join(name))?),
        Err(_) => Ok::<_, anyhow::Error>(true),
    };
    let mut found = vec![];
    for (mid, host, location) in rows {
        if inside(db, &host, &location, file) && own(&host, &location)? {
            found.push(mid);
        }
    }
    found.sort_unstable();
    found.dedup();
    Ok(Some(found).filter(|f| f.len() == 1).map(|f| f[0]))
}
/// Where the finished downloads that wait for their import are, with the host of their client.
pub fn waiting(db: &Connection) -> Result<Vec<(String, String)>> {
    Ok(db
        .prepare_cached("SELECT DISTINCT o.host,o.location FROM outputs o JOIN jobs j ON j.id=o.job WHERE j.state='Awaiting import' AND o.location<>''")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Whether a finished download still waits for its import.
pub fn import_waiting(db: &Connection) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM transfer_outputs o JOIN jobs j ON j.id=o.job WHERE j.state='Awaiting import'")?.exists([])?)
}
/// Whether a file belongs to what a client saved at this place.
pub fn inside(db: &Connection, host: &str, location: &str, file: &std::path::Path) -> bool {
    let old = files::downloads();
    match files::mapped(db, host, location) {
        Ok(relative) => file.starts_with(old.join(relative)),
        // Without a mapping only the name of the download can be compared.
        Err(_) => location.rsplit('/').next().filter(|n| !n.is_empty()).is_some_and(|name| {
            file.strip_prefix(old).is_ok_and(|p| p.components().any(|c| c.as_os_str() == name))
        }),
    }
}
/// What the import did with a downloaded video.
pub enum Outcome {
    Imported,
    /// It may not be imported, for these reasons.
    Rejected(Vec<String>),
    /// Its pictures are still being looked at.
    Checking,
    /// A person has to decide whether to import it.
    Held(String),
    /// It should have been imported, but something went wrong.
    Failed(String),
}
/// Say in the queue what keeps each finished download waiting. `videos` holds every video that was found.
pub fn explain(db: &Connection, videos: &std::collections::BTreeMap<String, Outcome>) -> Result<()> {
    let jobs = db
        .prepare_cached("SELECT o.job,o.host,o.location,j.title,EXISTS(SELECT 1 FROM job_media g JOIN media m ON m.id=g.media_id WHERE g.job=o.job AND m.kind='episode') FROM transfer_outputs o JOIN jobs j ON j.id=o.job WHERE j.state='Awaiting import'")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, bool>(4)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (job, host, location, title, tv) in jobs {
        let places = db
            .prepare_cached("SELECT location FROM outputs WHERE job=?")?
            .query_map([job], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let own: Vec<_> = videos.iter().filter(|(file, _)| places.iter().any(|p| inside(db, &host, p, &files::downloads().join(file)))).collect();
        let only = |text: String| json!([{"title":title,"messages":[text]}]);
        let (blocked, messages) = match own.as_slice() {
            // Nobody has to help until the result is there.
            all if all.iter().any(|(_, what)| matches!(what, Outcome::Checking)) => (false, only("Images are still being checked".into())),
            [] if location.is_empty() => (false, only("Download doesn't contain intermediate path, Skipping.".into())),
            [] => match files::mapped(db, &host, &location) {
                Ok(relative) => (false, only(format!("No files found are eligible for import in {}", std::env::current_dir()?.join(files::downloads()).join(relative).display()))),
                Err(_) => (false, only(format!("[{location}] is not a valid local path. You may need a Remote Path Mapping."))),
            },
            // Radarr tries a single rejected file again and again. Sonarr leaves it to a person.
            [(_, Outcome::Rejected(why))] => (tv, json!([{"title":title,"messages":why}])),
            [(_, Outcome::Held(why))] => (true, only(why.clone())),
            all => {
                let first = if tv {
                    "One or more episodes expected in this release were not imported or missing from the release"
                } else {
                    "One or more movies expected in this release were not imported or missing"
                };
                let mut out = vec![json!({"title":first,"messages":[]})];
                for (file, outcome) in all {
                    let why = match outcome {
                        Outcome::Imported | Outcome::Checking => continue,
                        Outcome::Rejected(why) => json!(why),
                        Outcome::Failed(why) | Outcome::Held(why) => json!([why]),
                    };
                    out.push(json!({"title":file.rsplit('/').next(),"messages":why}));
                }
                (true, json!(out))
            }
        };
        waits(db, job, blocked, &messages)?;
    }
    Ok(())
}
fn waits(db: &Connection, job: i64, blocked: bool, messages: &Value) -> Result<()> {
    db.execute(
        "INSERT INTO import_notes(job,blocked,messages) VALUES(?,?,?) ON CONFLICT(job) DO UPDATE SET blocked=excluded.blocked,messages=excluded.messages",
        params![job, blocked, messages.to_string()],
    )?;
    if blocked {
        notices::needs_help(db, job, messages);
    }
    Ok(())
}
/// The ID that Slayarr keeps for a download it sent. Scripts only know a torrent by its hash.
pub fn remote(db: &Connection, id: &str) -> Result<Option<String>> {
    Ok(db
        .prepare_cached("SELECT remote FROM transfers WHERE remote=?1 OR job IN(SELECT job FROM job_hash WHERE hash=upper(?1)) ORDER BY remote=?1 DESC,job DESC LIMIT 1")?
        .query_row([id], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}
/// Whether the client no longer needs the files of this download. Usenet clients never do, and torrents
/// are free once they may be removed.
pub fn movable(db: &Connection, remote: &str) -> Result<bool> {
    let Some(client) = db.query_row("SELECT client FROM transfers WHERE remote=? ORDER BY job DESC LIMIT 1", [remote], |r| r.get::<_, String>(0)).optional()? else {
        return Ok(false);
    };
    match clients::kind(&client)?.key {
        "sab" | "nzb" => return Ok(true),
        "aria" => return Ok(false),
        "qb" => (),
        _ => {
            if let Some(free) = clients::open(db, &client)?.gives_files() {
                return Ok(free);
            }
        }
    }
    let found = items(db, &client, &[remote.to_owned()])?;
    Ok(found.get(remote).is_some_and(|item| item.removable && item.loose && item.state != State::Downloading) && finished(db, &client, "remove_completed")?)
}
/// The folder of its own that a download has here.
pub fn folder(db: &Connection, remote: &str) -> Result<Option<std::path::PathBuf>> {
    let place: Option<(String, String)> = db
        .query_row("SELECT o.host,o.location FROM transfers t JOIN transfer_outputs o ON o.job=t.job WHERE t.remote=? AND NOT EXISTS(SELECT 1 FROM transfer_files f WHERE f.job=o.job) LIMIT 1", [remote], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((host, location)) = place else { return Ok(None) };
    let relative = files::mapped(db, &host, &location)?;
    Ok(Some(files::downloads().join(&relative)).filter(|path| !relative.is_empty() && path.is_dir()))
}
/// Remember that a file came from the download that is waiting for these titles, so that the client
/// can let go of it. A file from elsewhere must never cause a download to be deleted.
pub fn imported(db: &Connection, mids: &[i64], file: &std::path::Path) -> Result<()> {
    for job in awaited(db, mids, file)? {
        db.execute("INSERT INTO transfer_state(job,imported) VALUES(?,1) ON CONFLICT(job) DO UPDATE SET imported=1", [job])?;
    }
    Ok(())
}
pub fn endpoint_host(url: &str) -> Result<String> {
    let authority = url
        .split_once("://")
        .context("Missing client hostname")?
        .1
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let address = authority.rsplit('@').next().unwrap_or_default();
    let host = if address.starts_with('[') {
        &address[..=address.find(']').context("Invalid IPv6 hostname")?]
    } else {
        address.split(':').next().unwrap_or_default()
    };
    ensure!(!host.is_empty(), "Missing client hostname");
    Ok(host.to_ascii_lowercase())
}
#[test]
fn transfer_host_excludes_port_and_credentials() -> Result<()> {
    assert_eq!(
        endpoint_host("https://user@example.invalid:9090/client")?,
        "example.invalid"
    );
    assert_eq!(endpoint_host("http://[::1]:8989")?, "[::1]");
    Ok(())
}
