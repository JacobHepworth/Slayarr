use super::*;
use rusqlite::OptionalExtension;
use std::io::Write;
const ALLOWED: &[&str] = &[
    "t",
    "q",
    "cat",
    "tmdbid",
    "imdbid",
    "year",
    "season",
    "ep",
    "limit",
    "offset",
    "tvdbid",
    "minage",
    "maxage",
    "minsize",
    "maxsize",
    "extended",
    "genre",
    "title",
    "artist",
    "album",
    "author",
    "publisher",
    "booktitle",
];
pub fn xml(port: Option<u16>, url: &str, fields: &Fields) -> Result<String> {
    let action = fields.get("t").map(String::as_str).unwrap_or("search");
    ensure!(
        matches!(
            action,
            "search" | "tvsearch" | "movie" | "caps" | "music" | "book"
        ),
        "Unknown indexer operation"
    );
    ensure!(
        url.starts_with("http://") || url.starts_with("https://"),
        "Bad indexer URL"
    );
    let mut args = form_urlencoded::Serializer::new(String::new());
    args.append_pair("t", action);
    if action != "caps" {
        args.append_pair("q", fields.get("q").map(String::as_str).unwrap_or(""));
        for &key in &ALLOWED[2..] {
            if let Some(v) = fields.get(key).filter(|v| !v.is_empty()) {
                args.append_pair(key, v);
            }
        }
    }
    // Keep endpoint query keys and search parameters off the command line.
    let sep = if url.contains('?') { '&' } else { '?' };
    let full = format!("{url}{sep}{}", args.finish());
    let (data, kind) = fetch(port, &Ask::get(full))?;
    Ok(decoded(&data, &kind))
}
/// Text in the character set that the answer names, or else in UTF-8, with a mark for what can't be read.
fn decoded(data: &[u8], kind: &str) -> String {
    let named = kind.to_ascii_lowercase().split([';', '=', ' ']).skip_while(|v| *v != "charset").nth(1).map(|v| v.replace('"', ""));
    let charset = named.and_then(|v| encoding_rs::Encoding::for_label(v.as_bytes())).unwrap_or(encoding_rs::UTF_8);
    charset.decode(data).0.into_owned()
}
/// Feeds hold names of characters that only HTML knows, and control characters that XML forbids.
pub fn cleaned(xml: &str) -> String {
    static NAMED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new("(?i)&[a-z]+;").unwrap());
    let text = NAMED.replace_all(xml, |c: &regex::Captures| {
        if matches!(&c[0], "&amp;" | "&lt;" | "&gt;" | "&quot;" | "&apos;") {
            return c[0].to_owned();
        }
        let text: String = scraper::Html::parse_fragment(&c[0]).root_element().text().collect();
        text.chars().next().map_or_else(String::new, |first| format!("&#{};", first as u32))
    });
    text.chars().filter(|c| !matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\u{fffe}' | '\u{ffff}')).collect()
}
pub fn request(port: Option<u16>, full: &str) -> Result<Vec<u8>> {
    send(port, &Ask::get(full.to_owned()))
}
/// One request to an indexer.
#[derive(Clone, Default)]
pub struct Ask {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    /// Name and password joined by a colon.
    pub login: Option<String>,
    /// Sent as JSON.
    pub body: Option<String>,
    /// The most bytes to accept, when that is more than usual.
    pub most: usize,
}
impl Ask {
    pub fn get(url: String) -> Self {
        Self { url, ..Self::default() }
    }
}
/// Everything about a request stays off the command line, because it can hold keys.
pub fn send(port: Option<u16>, ask: &Ask) -> Result<Vec<u8>> {
    Ok(fetch(port, ask)?.0)
}
/// The answer with its Content-Type.
fn fetch(port: Option<u16>, ask: &Ask) -> Result<(Vec<u8>, String)> {
    let most = ask.most.max(4194304);
    let full = ask.url.as_str();
    let mut config = String::new();
    let mut add = |key: &str, value: &str| {
        ensure!(!value.chars().any(char::is_control), "Invalid endpoint");
        config += &format!("{key} = \"{}\"\n", value.replace('\\', "\\\\").replace('"', "\\\""));
        Ok(())
    };
    add("url", full)?;
    for (name, value) in &ask.headers {
        add("header", &format!("{name}: {value}"))?;
    }
    if let Some(login) = &ask.login {
        add("user", login)?;
    }
    if let Some(body) = &ask.body {
        add("header", "Content-Type: application/json")?;
        add("header", "Accept: application/json")?;
        add("data-raw", body)?;
    }
    let mut curl = outbound::command(full);
    curl.arg("-q");
    if let Some(port) = port {
        ensure!(
            port != 0 && Some(port) != PORT.get().copied(),
            "Invalid proxy port"
        );
        curl.args([
            "--proxy",
            &format!("http://127.0.0.1:{port}"),
            "--noproxy",
            "",
        ]);
    }
    let (data, kind) = outbound::run_typed(full, || {
        let mut p = curl
            .args([
                "--globoff",
                "--proto",
                "=http,https",
                "-sS",
                "--max-time",
                if ask.most > 0 { "60" } else { "12" },
                "--max-filesize",
                &most.to_string(),
                "--config",
                "-",
            ])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        p.stdin.take().unwrap().write_all(config.as_bytes())?;
        Ok(p.wait_with_output()?)
    })?;
    ensure!(data.len() <= most, "Indexer response too large");
    Ok((data, kind))
}
const PAGE: usize = 100;
const PAGES: usize = 30;
/// Pause an indexer whose downloads fail, as when a search fails.
pub fn failed(db: &Connection, name: &str) -> Result<()> {
    db.execute("UPDATE indexer_policy SET fail_streak=min(7,fail_streak+1),retry_after=unixepoch()+min(3600,60*(1<<fail_streak)) WHERE source=?", [name])?;
    Ok(())
}
pub fn caps(db: &Connection, name: &str) -> Result<Value> {
    if let Some(tracker) = site::load(db, name)? {
        let body = site::caps(&tracker);
        db.execute("INSERT OR REPLACE INTO capabilities(source,body) VALUES(?,?)", params![name, body.to_string()])?;
        return Ok(body);
    }
    let url: String = db.query_row("SELECT url FROM providers WHERE name=?", [name], |r| {
        r.get(0)
    })?;
    let raw = xml(
        indexer_proxy::port(db, name)?,
        &url,
        &Fields::from([("t".into(), "caps".into())]),
    )?;
    let raw = cleaned(&raw);
    let doc = roxmltree::Document::parse(&raw)?;
    ensure!(
        doc.root_element().has_tag_name("caps"),
        "Indexer returned no capabilities"
    );
    let mut modes = serde_json::Map::new();
    let mut raw_names = false;
    let mut categories = vec![];
    for node in doc.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name().name();
        if node.attribute("available") == Some("yes") {
            let params: Vec<_> = node
                .attribute("supportedParams")
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|p| ALLOWED.contains(p))
                .collect();
            raw_names |= tag == "search" && node.attribute("searchEngine") == Some("raw");
            modes.insert(tag.to_string(), json!(params));
        }
        if matches!(tag, "category" | "subcat")
            && let Some(id) = node.attribute("id").and_then(|s| s.parse::<u32>().ok())
        {
            categories.push(json!({"id":id,"name":node.attribute("name").unwrap_or("Other")}));
        }
    }
    let limit = |name: &str| {
        doc.descendants().find(|n| n.has_tag_name("limits")).and_then(|n| n.attribute(name)?.trim().parse::<usize>().ok()).unwrap_or(PAGE)
    };
    // As upstream: the usual page of the site, or up to 100 when it allows more.
    let most = limit("max");
    let page = limit("default").max(most.min(PAGE)).min(most);
    let body = json!({"modes":modes,"categories":categories,"page":page,"raw":raw_names});
    db.execute(
        "INSERT OR REPLACE INTO capabilities(source,body) VALUES(?,?)",
        params![name, body.to_string()],
    )?;
    Ok(body)
}
pub fn policy(db: &Connection, name: &str, f: &Fields) -> Result<String> {
    ensure!(
        db.prepare("SELECT 1 FROM providers WHERE name=?")?
            .exists([name])?,
        "Unknown indexer"
    );
    let n = |k: &str| f.get(k).and_then(|v| v.parse::<u32>().ok());
    let priority = n("priority").unwrap_or(25);
    ensure!(
        (1..=50).contains(&priority),
        "Choose a priority from 1 to 50"
    );
    let cats = f.get("cats").map(String::as_str).unwrap_or("");
    ensure!(
        cats.is_empty() || cats.split(',').all(|c| c.parse::<u32>().is_ok()),
        "Use comma-separated category numbers"
    );
    let cats = cats
        .split(',')
        .filter_map(|v| v.parse::<u32>().ok())
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let tx = writing(db)?;
    trackers::set_categories(&tx, name, &cats)?;
    if f.contains_key("seed_ratio") || f.contains_key("seed_time") {
        let value = |k: &str| f.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
        let ratio = value("seed_ratio").map(str::parse).transpose().context("Enter a ratio such as 1.5")?;
        let minutes = value("seed_time").map(str::parse).transpose().context("Enter whole minutes")?;
        seed_goal(&tx, name, ratio, minutes)?;
    }
    if let Some(profile) = f.get("profile") {
        let id = profile.parse::<i64>()?;
        if id == 0 {
            tx.execute("DELETE FROM sync_assignment WHERE source=?", [name])?;
        } else {
            ensure!(tx.execute("INSERT OR REPLACE INTO sync_assignment SELECT ?,id FROM sync_profiles WHERE id=?",params![name,id])?==1,"Unknown sync profile");
        }
    }
    tx.execute("INSERT INTO indexer_policy(source,priority,rss,automatic,interactive,cats) VALUES(?,?,?,?,?,?) ON CONFLICT(source) DO UPDATE SET priority=excluded.priority,rss=excluded.rss,automatic=excluded.automatic,interactive=excluded.interactive,cats=excluded.cats",params![name,priority,n("rss")!=Some(0),n("automatic")!=Some(0),n("interactive")!=Some(0),cats])?;
    tx.commit()?;
    Ok(format!("Updated search settings for {name}"))
}
/// Empty values leave the decision to the torrent client.
pub fn seed_goal(db: &Connection, name: &str, ratio: Option<f64>, minutes: Option<i64>) -> Result<()> {
    ensure!(ratio.is_none_or(|n| n.is_finite() && n >= 0.), "Ratio cannot be negative");
    ensure!(minutes.is_none_or(|n| (0..=5_256_000).contains(&n)), "Invalid seeding time");
    db.execute("INSERT OR REPLACE INTO seed_goals(source,ratio,minutes) VALUES(?,?,?)", params![name, ratio, minutes])?;
    Ok(())
}
/// Seeding goals travel in the feed's fields. Taking them out leaves the endpoint settings.
fn without_goals(fields: &Value) -> Value {
    let mut left = fields.clone();
    if let Some(rows) = left.as_array_mut() {
        rows.retain(|f| !f["name"].as_str().is_some_and(|n| n.starts_with("seedCriteria.")));
    }
    left
}
fn save_goals(db: &Connection, id: i64, fields: &Value) -> Result<()> {
    let name = name_for(db, id)?;
    let mut goal: (Option<f64>, Option<i64>) = db
        .prepare_cached("SELECT ratio,minutes FROM seed_goals WHERE source=?")?
        .query_row([&name], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or_default();
    let mut given = false;
    for field in fields.as_array().into_iter().flatten() {
        let value = &field["value"];
        match field["name"].as_str().unwrap_or_default() {
            "seedCriteria.seedRatio" => {
                goal.0 = if value.is_null() || value == "" { None } else { Some(value.as_f64().context("Expected a ratio")?) };
            }
            "seedCriteria.seedTime" => {
                goal.1 = if value.is_null() || value == "" { None } else { Some(value.as_i64().context("Expected minutes")?) };
            }
            n if n.starts_with("seedCriteria.") => bail!("Unsupported seeding goal"),
            _ => continue,
        }
        given = true;
    }
    if given {
        seed_goal(db, &name, goal.0, goal.1)?;
    }
    Ok(())
}
/// An indexer that is about to be asked.
pub struct Source {
    pub name: String,
    pub url: String,
    pub id: i64,
    categories: String,
    capabilities: Option<String>,
    pub port: Option<u16>,
    settings: Option<trackers::Settings>,
    last: Option<trackers::Last>,
    /// One of Prowlarr's trackers, or why it can't be used.
    tracker: Option<Result<site::Source>>,
    pub budget: std::sync::Arc<limits::Budget>,
}
/// Whether searches use IMDb and TheTVDB IDs. They do until the person switches it off.
pub fn by_id(db: &Connection) -> Result<bool> {
    Ok(catalog::option(db, "id_search")? != "0")
}
/// Whether searches and feeds read more than the first page. They do until the person switches it off.
pub fn by_page(db: &Connection) -> Result<bool> {
    Ok(catalog::option(db, "more_pages")? != "0")
}
/// The IMDb and TheTVDB IDs of the wanted series.
fn series_ids(db: &Connection, f: &Fields) -> Result<(Option<String>, Option<String>)> {
    let Some(tmdb) = f.get("target_tmdb").filter(|_| f.get("target_kind").is_some_and(|k| k != "movie")) else {
        return Ok((None, None));
    };
    let found = db
        .prepare_cached("SELECT json_extract(body,'$.imdb'),json_extract(body,'$.tvdb') FROM metadata WHERE kind='series' AND tmdb=?")?
        .query_row([tmdb.parse::<i64>()?], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?)))
        .optional()?
        .unwrap_or_default();
    Ok((found.0.filter(|s| trackers::number(s).is_some()), found.1.filter(|n| *n > 0).map(|n| n.to_string())))
}
/// Whether a feed failed to tell what it can do within the last hour, so that every search doesn't try again.
fn silent(url: &str, failed: bool) -> bool {
    static SILENT: std::sync::LazyLock<std::sync::Mutex<HashMap<String, std::time::Instant>>> = std::sync::LazyLock::new(Default::default);
    let mut all = SILENT.lock().unwrap_or_else(|e| e.into_inner());
    if failed {
        all.insert(url.to_owned(), std::time::Instant::now());
    }
    all.get(url).is_some_and(|t| t.elapsed() < Duration::from_secs(3600))
}
/// The releases of one question, page by page, and why a page could not be read.
fn pages(ask: impl Fn(&Fields) -> Result<(Vec<Value>, bool)>, f: &Fields, size: Option<usize>, most: usize, last: Option<&trackers::Last>, recent: bool) -> (Vec<Value>, Option<anyhow::Error>) {
    let mut out = vec![];
    let mut f = f.clone();
    for page in 0..most {
        if let Some(size) = size {
            f.insert("offset".into(), (page * size).to_string());
            f.insert("limit".into(), size.to_string());
        }
        let (rows, full) = match ask(&f) {
            Ok(found) => found,
            // What came before the limit counts.
            Err(e) if e.is::<limits::Reached>() => break,
            Err(e) => return (out, Some(e)),
        };
        let before = out.len();
        let done = size.is_none() || !full || trackers::enough(recent, last, &rows, before + rows.len());
        // A site that ignores the offset gives the same page again.
        let known = out.iter().filter_map(|r: &Value| r["url"].as_str()).map(str::to_owned).collect::<std::collections::HashSet<_>>();
        out.extend(rows.into_iter().filter(|r| r["url"].as_str().is_none_or(|u| !known.contains(u))));
        if done || out.len() == before {
            break;
        }
    }
    (out, None)
}
/// A question typed on the search page, or sent by Prowlarr's API.
pub fn query(db: &Connection, f: &Fields, mode: &str) -> Result<Value> {
    ask(db, f, true, &[trackers::Criteria::typed(f.get("q").map_or("", String::as_str))], mode)
}
/// The indexers that were asked for as many single episodes in the last 24 hours as they may be, those that
/// reached their query limit, and those in `packs`, as ",1,2,".
pub fn spent(db: &Connection, packs: &[i64]) -> Result<String> {
    Ok(db
        .prepare_cached("SELECT coalesce(','||group_concat(source)||',','') FROM (SELECT value AS source FROM json_each(?) UNION SELECT l.source FROM episode_limits l WHERE l.most>0 AND (SELECT count(*) FROM episode_searches s WHERE s.source=l.source AND s.stamp>unixepoch()-86400)>=l.most UNION SELECT source FROM indexer_usage WHERE queries>0 AND asked>=queries)")?
        .query_row([json!(packs).to_string()], |r| r.get(0))?)
}
/// Whether an indexer for series can still be asked for a single episode.
pub fn any_left(db: &Connection, packs: &[i64]) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM target_sources t JOIN effective_sources p ON p.id=t.source WHERE t.target=1 AND t.enabled=1 AND t.automatic=1 AND p.automatic=1 AND p.retry_after<=unixepoch() AND instr(?,','||t.source||',')=0")?
        .exists([spent(db, packs)?])?)
}
/// Newznab and Torznab feeds answer `f`, unless `generic` is off. Trackers answer `about`.
/// Whether no indexer is in use for this kind of request.
pub fn none(db: &Connection, mode: &str) -> Result<bool> {
    Ok(!db
        .prepare_cached("SELECT 1 FROM effective_sources WHERE enabled=1 AND CASE ?1 WHEN 'rss' THEN rss WHEN 'automatic' THEN automatic ELSE interactive END=1")?
        .exists([mode])?)
}
pub fn ask(db: &Connection, f: &Fields, generic: bool, about: &[trackers::Criteria], mode: &str) -> Result<Value> {
    let target = match f.get("target_kind").map(String::as_str) {
        Some("movie") => 2,
        Some("episode") | Some("series") => 1,
        _ => 0,
    };
    let selected = f.get("indexerIds").map(String::as_str).unwrap_or("");
    let mut st=db.prepare("SELECT p.name,p.url,p.id,p.cats,c.body,xp.port,t.kind,t.tv,t.body FROM effective_sources p LEFT JOIN indexer_settings t ON t.source=p.name LEFT JOIN provider_proxy xp ON xp.source=p.name LEFT JOIN capabilities c ON c.source=p.name WHERE p.enabled=1 AND CASE ?1 WHEN 'rss' THEN p.rss WHEN 'automatic' THEN p.automatic ELSE p.interactive END=1 AND (?1='interactive' OR p.retry_after<=unixepoch()) AND (?2='' OR instr(','||?2||',',','||p.id||',')>0) AND ((?3=0 AND ?1='interactive') OR EXISTS(SELECT 1 FROM target_sources x WHERE x.source=p.id AND (?3=0 OR x.target=?3) AND CASE ?1 WHEN 'rss' THEN x.rss WHEN 'automatic' THEN x.automatic ELSE x.interactive END=1)) ORDER BY coalesce((SELECT x.priority FROM target_sources x WHERE x.source=p.id AND x.target=?3),p.priority),p.name")?;
    let mut sources = st
        .query_map(params![mode, selected, target], |r| {
            Ok(Source {
                name: r.get(0)?,
                url: r.get(1)?,
                id: r.get(2)?,
                categories: r.get(3)?,
                capabilities: r.get(4)?,
                port: r.get(5)?,
                settings: trackers::row(r, 6)?,
                last: None,
                tracker: None,
                budget: Default::default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(st);
    let recent = matches!(about.first().map(|c| &c.want), Some(trackers::Want::Recent));
    let standard = f.contains_key("target_standard");
    let anime = f.contains_key("target_anime");
    let spent = f.get("target_spent").map_or("", String::as_str);
    sources.retain_mut(|p| {
        if spent.contains(&format!(",{},", p.id)) {
            return false;
        }
        let Some(s) = &p.settings else { return generic && !standard };
        if target != 0 && s.tv != (target == 1) {
            return false;
        }
        if !s.kind.newznab() {
            return !about.is_empty() && (recent || s.kind.search);
        }
        if !generic || standard && !s.on("animeStandardFormatSearch") {
            return false;
        }
        match s.categories(anime, mode == "rss" || target == 0) {
            Some(list) => p.categories = list,
            None => return false,
        }
        true
    });
    // One that reached its limit is left out. That is no failure.
    let mut limited = vec![];
    let mut open = vec![];
    for mut p in sources {
        match limits::budget(db, p.id)? {
            Some(budget) => {
                p.budget = budget.into();
                open.push(p);
            }
            None => limited.push(p.name),
        }
    }
    let mut sources = open;
    if f.contains_key("target_counts") {
        db.execute("DELETE FROM episode_searches WHERE stamp<=unixepoch()-86400", [])?;
        for p in &sources {
            db.execute("INSERT INTO episode_searches(source,stamp) VALUES(?,unixepoch())", [p.id])?;
        }
    }
    let ids = by_id(db)?;
    let (series_imdb, tvdb) = if ids { series_ids(db, f)? } else { (None, None) };
    let identified = ids && (series_imdb.is_some() || tvdb.is_some() || f.get("target_imdb").is_some_and(|v| !v.is_empty()));
    let paging = by_page(db)?;
    for source in &mut sources {
        // One that can't be loaded is reported as failed, like one that doesn't answer.
        source.tracker = if source.settings.is_some() { None } else { site::load(db, &source.name).transpose() };
        if let Some(Ok(tracker)) = &mut source.tracker {
            tracker.budget = source.budget.clone();
        }
        if recent || mode == "rss" {
            source.last = trackers::last(db, &source.name)?;
            if let Some(s) = &mut source.settings {
                s.last = source.last.clone();
            }
        }
        // What a site can do is asked once a week. Without an answer, the usual is assumed.
        let plain = source.settings.is_none() && source.tracker.is_none();
        if (source.settings.as_ref().is_some_and(|s| s.kind.newznab()) || plain && identified && !silent(&source.url, false))
            && !db.prepare_cached("SELECT 1 FROM capabilities WHERE source=? AND stamp>datetime('now','-7 days')")?.exists([&source.name])?
        {
            match caps(db, &source.name) {
                Ok(found) => source.capabilities = Some(found.to_string()),
                Err(e) => {
                    logs::trouble(db, &format!("Asking the indexer {} what it can do failed, so the usual is assumed. {e:#}", source.name));
                    silent(&source.url, plain);
                }
            }
        }
        if let Some(Ok(tracker)) = &source.tracker {
            source.capabilities = Some(site::caps(tracker).to_string());
        }
    }
    let mut results = vec![];
    let mut errors = vec![];
    for group in sources.chunks(4) {
        let batch = std::thread::scope(|scope| {
            let handles = group
                .iter()
                .map(|source| {
                    let Source { name, url, id, categories, capabilities: cap, port, settings, last, tracker, budget } = source;
                    if let Some(s) = settings.as_ref().filter(|s| !s.kind.newznab()) {
                        let handle = scope.spawn(move || {
                            let start = std::time::Instant::now();
                            let (rows, failure) = trackers::run(source, s, about);
                            (start.elapsed().as_millis() as i64, rows, failure)
                        });
                        return (name, *id, settings, budget, false, handle);
                    }
                    let mut params = f.clone();
                    for own in ["target_standard", "target_anime", "target_spent", "target_counts"] {
                        params.remove(own);
                    }
                    if settings.as_ref().is_some_and(|s| s.on("removeYear"))
                        && f.get("target_kind").is_some_and(|k| k == "movie")
                        && let Some(q) = params.get_mut("q")
                        && let Some((title, year)) = q.rsplit_once(' ')
                        && year.len() == 4
                        && year.bytes().all(|b| b.is_ascii_digit())
                    {
                        *q = title.to_owned();
                    }
                    if !params.contains_key("cat") && !categories.is_empty() {
                        let mut chosen = categories.clone();
                        // Trackers list films and series together, so ask only for what is wanted.
                        if target != 0 && tracker.is_some() {
                            let main = if target == 2 { '2' } else { '5' };
                            let kept = categories.split(',').filter(|c| c.len() == 4 && c.starts_with(main)).collect::<Vec<_>>();
                            if !kept.is_empty() {
                                chosen = kept.join(",");
                            }
                        }
                        params.insert("cat".into(), chosen);
                    }
                    let c: Value = cap
                        .as_deref()
                        .and_then(|s| serde_json::from_str(s).ok())
                        .unwrap_or(Value::Null);
                    let size = match tracker {
                        Some(Ok(tracker)) => tracker.page_size(),
                        _ => c["page"].as_u64().map_or(PAGE, |n| n as usize),
                    };
                    let size = Some(size).filter(|n| *n > 0);
                    // The questions to ask, and those for when they bring nothing.
                    let (mut first, mut later) = (vec![], vec![]);
                    let mut take = |k: &str| params.remove(&format!("target_{k}"));
                    let (kind, tmdb, name_only) = (take("kind"), take("tmdb"), take("title"));
                    let (names, year, imdb) = (take("names"), take("year"), take("imdb").filter(|_| ids));
                    let place = [("season", take("season")), ("ep", take("ep"))];
                    if let (Some(names), Some(year)) = (names, year) {
                        let allows = |mode: &str, k: &str| c["modes"][mode].as_array().is_some_and(|list| list.iter().any(|v| v == k));
                        let ids: Vec<_> = [("tmdbid", tmdb), ("imdbid", imdb)]
                            .into_iter()
                            .filter_map(|(k, v)| Some((k, v.filter(|v| !v.is_empty() && allows("movie-search", k))?)))
                            .collect();
                        if !ids.is_empty() {
                            let mut f = params.clone();
                            f.insert("t".into(), "movie".into());
                            f.insert("q".into(), String::new());
                            f.extend(ids.into_iter().map(|(k, v)| (k.to_owned(), v)));
                            first.push(f);
                        }
                        // A site that says nothing about searching by name can do it.
                        if c["modes"].is_null() || c["modes"]["search"].as_array().is_some_and(|l| l.is_empty() || l.iter().any(|v| v == "q")) {
                            let mut seen = std::collections::HashSet::new();
                            for name in serde_json::from_str::<Vec<String>>(&names).unwrap_or_default() {
                                let mut q = if c["raw"] == true { name } else { trackers::clean(&name).replace('+', " ") };
                                if !settings.as_ref().is_some_and(|s| s.on("removeYear")) {
                                    q = format!("{q} {year}");
                                }
                                if seen.insert(q.to_lowercase()) {
                                    let mut f = params.clone();
                                    f.insert("q".into(), q);
                                    if first.is_empty() || !first[0].contains_key("tmdbid") && !first[0].contains_key("imdbid") { &mut first } else { &mut later }.push(f);
                                }
                            }
                        }
                    } else if tmdb.is_some() || place[0].1.is_some() {
                        let (op, action) = if kind.as_deref() == Some("movie") {
                            ("movie-search", "movie")
                        } else {
                            ("tv-search", "tvsearch")
                        };
                        let allows = |k: &str| {
                            c["modes"][op]
                                .as_array()
                                .is_some_and(|list| list.iter().any(|v| v == k))
                        };
                        let movie = action == "movie";
                        let known = [("tvdbid", tvdb.clone()), ("imdbid", series_imdb.clone()), ("tmdbid", tmdb)]
                            .into_iter()
                            .filter_map(|(k, v)| Some((k, v.filter(|_| allows(k))?)))
                            .collect::<Vec<_>>();
                        let name_only = name_only.filter(|_| !movie && allows("q"));
                        if (!known.is_empty() || name_only.is_some())
                            && place.iter().all(|(k, v)| v.is_none() || allows(k))
                            && (movie || place[0].1.is_some())
                        {
                            params.insert("t".into(), action.into());
                            for (key, value) in place {
                                if let Some(value) = value {
                                    params.insert(key.into(), value);
                                }
                            }
                            // An ID search that finds nothing is repeated by name.
                            if let Some(name) = name_only {
                                params.insert("q".into(), name);
                                if !known.is_empty() {
                                    later.push(params.clone());
                                }
                            }
                            if !known.is_empty() {
                                params.insert("q".into(), String::new());
                                params.extend(known.into_iter().map(|(k, v)| (k.to_owned(), v)));
                            }
                        }
                        first.push(params.clone());
                    } else {
                        first.push(params.clone());
                    }
                    (
                        name,
                        *id,
                        settings,
                        budget,
                        matches!(tracker, Some(Ok(_))),
                        scope.spawn(move || {
                            let start = std::time::Instant::now();
                            // Whoever asks for one page gets that page. A look at the latest without any words is one page, too.
                            let own = params.contains_key("limit") || params.contains_key("offset");
                            let words = |f: &Fields| ["q", "imdbid", "tmdbid", "tvdbid"].iter().any(|k| f.get(*k).is_some_and(|v| !v.is_empty()));
                            let fetch = |f: &Fields| {
                                if f.get("offset").is_some_and(|n| n != "0") && !own {
                                    trackers::wait_for(&trackers::host(url), 2);
                                }
                                match tracker {
                                    Some(Ok(tracker)) => tracker.search(f),
                                    Some(Err(e)) => bail!("{e}"),
                                    None => {
                                        budget.take()?;
                                        let rows = feed(&xml(*port, url, f)?, name)?;
                                        let full = size.is_some_and(|n| rows.len() >= n);
                                        Ok((rows, full))
                                    }
                                }
                            };
                            let ask = |f: &Fields| {
                                let most = if paging && (mode == "rss" || settings.is_some() || words(f)) { PAGES } else { 1 };
                                pages(fetch, f, size.filter(|_| !own), most, last.as_ref(), mode == "rss")
                            };
                            let (mut rows, mut failure) = (vec![], None);
                            for questions in [&first, &later] {
                                for f in questions {
                                    if failure.is_none() {
                                        let (found, why) = ask(f);
                                        failure = why;
                                        rows.extend(found);
                                    }
                                }
                                if !rows.is_empty() {
                                    break;
                                }
                            }
                            (start.elapsed().as_millis() as i64, rows, failure)
                        }),
                    )
                })
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .map(|(n, id, s, b, special, h)| (n, id, s, b, special, h.join().unwrap_or_else(|_| (0, vec![], Some(anyhow::anyhow!("Its answer could not be read"))))))
                .collect::<Vec<_>>()
        });
        let tx = db.unchecked_transaction()?;
        for (name, id, settings, budget, special, (ms, rows, failure)) in batch {
            limits::spend(&tx, id, budget)?;
            let ok = failure.is_none();
            let hits = rows.len();
            if special {
                site::keep_session(&tx, name)?;
            }
            site::remember_goals(&tx, &rows)?;
            if mode == "rss" {
                trackers::remember(&tx, name, &rows)?;
            }
            for mut item in rows {
                item["indexerId"] = json!(id);
                item["mode"] = json!(mode);
                if let Some(s) = settings {
                    let usual = s.languages(item["title"].as_str().unwrap_or_default());
                    if !usual.is_empty() {
                        item["multi"] = json!(usual);
                    }
                }
                results.push(item)
            }
            if !ok {
                errors.push(name);
            }
            if let Some(e) = failure {
                logs::trouble(&tx, &format!("Indexer {name} failed. {e:#}"));
            }
            tx.execute("INSERT INTO metrics VALUES(?,1,1-?,?,?,CURRENT_TIMESTAMP,?) ON CONFLICT(provider) DO UPDATE SET calls=calls+1,failed=failed+excluded.failed,results=results+excluded.results,elapsed=elapsed+excluded.elapsed,last_run=excluded.last_run,last_ok=excluded.last_ok",params![name,ok,hits,ms,ok])?;
            tx.execute(
                "INSERT OR IGNORE INTO indexer_policy(source) VALUES(?)",
                [name],
            )?;
            tx.execute("UPDATE indexer_policy SET fail_streak=iif(?1,0,min(7,fail_streak+1)),retry_after=iif(?1,0,unixepoch()+min(3600,60*(1<<fail_streak))) WHERE source=?2",params![ok,name])?;
            tx.execute(
                "INSERT INTO indexer_events(source,success,elapsed,hits,mode) VALUES(?,?,?,?,?)",
                params![name, ok, ms, hits, mode],
            )?;
        }
        logs::flush(&tx);
        tx.commit()?;
    }
    results.sort_by_key(|v| {
        std::cmp::Reverse(v["quality"].as_i64().map_or(-1, |q| grade::order(q)))
    });
    Ok(json!({"items":results,"errors":errors,"limited":limited,"sources":sources.len()}))
}
/// Torrent or Usenet as far as a feed entry says, or nothing when it does not.
pub fn protocol(url: &str, mime: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if url.starts_with("magnet:") || mime.contains("bittorrent") || path.ends_with(".torrent") {
        "torrent"
    } else if mime.contains("nzb") || path.ends_with(".nzb") {
        "usenet"
    } else {
        ""
    }
}
/// Torznab and Newznab describe a release's flags in different attributes.
pub fn flags(item: roxmltree::Node, protocol: &str) -> Vec<&'static str> {
    let named = |s: &str| {
        item.children()
            .filter(|n| n.tag_name().name() == "attr" && n.attribute("name").is_some_and(|n| n.eq_ignore_ascii_case(s)))
            .filter_map(|n| n.attribute("value"))
            .collect::<Vec<_>>()
    };
    let first = |s: &str| named(s).first().copied().unwrap_or_default().to_owned();
    let mut out = vec![];
    if protocol != "usenet" {
        let factor = |s: &str| first(s).trim().parse::<f64>().unwrap_or(1.);
        let down = factor("downloadvolumefactor");
        for (part, flag) in [(0., "freeleech"), (0.5, "halfleech"), (0.25, "freeleech75"), (0.75, "freeleech25")] {
            if down == part {
                out.push(flag);
            }
        }
        if factor("uploadvolumefactor") == 2. {
            out.push("doubleupload");
        }
        for flag in ["internal", "scene"] {
            if named("tag").iter().any(|t| t.eq_ignore_ascii_case(flag)) {
                out.push(flag);
            }
        }
    }
    if protocol != "torrent" {
        let scene = first("prematch") == "1" || first("haspretime") == "1" || named("tag").iter().any(|t| t.eq_ignore_ascii_case("scene"));
        if scene && !out.contains(&"scene") {
            out.push("scene");
        }
        if first("nuked") == "1" {
            out.push("nuked");
        }
        if !first("subs").trim().is_empty() {
            out.push("subtitles");
        }
    }
    out
}
pub fn test(db: &Connection, name: &str) -> Result<String> {
    if let Some(s) = trackers::settings(db, name)? {
        let n = trackers::check(&s, indexer_proxy::port(db, name)?)?;
        db.execute("UPDATE indexer_policy SET fail_streak=0,retry_after=0 WHERE source=?", [name])?;
        return Ok(format!("{n} results received"));
    }
    if let Some(tracker) = site::load(db, name)? {
        let cats = db
            .query_row("SELECT cats FROM effective_sources WHERE name=?", [name], |r| r.get::<_, String>(0))
            .optional()?
            .unwrap_or_default();
        let found = tracker.search(&Fields::from([("cat".into(), cats)]));
        site::keep_session(db, name)?;
        let n = found?.0.len();
        db.execute("UPDATE indexer_policy SET fail_streak=0,retry_after=0 WHERE source=?", [name])?;
        return Ok(format!("{n} results received"));
    }
    let url: String = db.query_row("SELECT url FROM providers WHERE name=?", [name], |r| {
        r.get(0)
    })?;
    let n = feed(
        &xml(indexer_proxy::port(db, name)?, &url, &Fields::new())?,
        name,
    )?
    .len();
    db.execute(
        "UPDATE indexer_policy SET fail_streak=0,retry_after=0 WHERE source=?",
        [name],
    )?;
    Ok(format!("{n} results received"))
}
pub fn proxy(db: &Connection, id: i64, query: &str) -> Result<String> {
    let url:String=db.query_row("SELECT url FROM providers p JOIN api_ids a ON a.domain='indexer' AND a.label=p.name WHERE a.id=? AND p.enabled=1",[id],|r|r.get(0))?;
    let name = name_for(db, id)?;
    ensure!(site::load(db, &name)?.is_none(), "Only plain feeds can be passed on. Search this indexer in Slayarr.");
    if form_urlencoded::parse(query.as_bytes()).all(|(k, v)| k != "t" || v != "caps") {
        limits::query(db, id)?;
    }
    let raw = xml(
        indexer_proxy::port(db, &name)?,
        &url,
        &form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect(),
    )?;
    let doc = roxmltree::Document::parse(&raw)?;
    ensure!(
        matches!(
            doc.root_element().tag_name().name(),
            "caps" | "rss" | "error"
        ),
        "Unexpected response"
    );
    Ok(raw)
}

// Both the UI and the Prowlarr mount edit the same provider rows. Call inside a transaction.
pub fn configure(db: &Connection, name: &str, endpoint: &str) -> Result<()> {
    ensure!(
        valid(endpoint)
            && endpoint.starts_with("http")
            && !endpoint.chars().any(char::is_control)
            && !name.trim().is_empty()
            && name.len() <= 200,
        "Enter a name and HTTP(S) API endpoint"
    );
    db.execute("DELETE FROM routes WHERE provider=?", [name])?;
    db.execute("DELETE FROM capabilities WHERE source=?", [name])?;
    db.execute("DELETE FROM indexer_setup WHERE source=?", [name])?;
    site::forget_session(db, name)?;
    db.execute(
        "UPDATE indexer_policy SET fail_streak=0,retry_after=0 WHERE source=?",
        [name],
    )?;
    db.execute(
        "UPDATE automation_jobs SET client='' WHERE source=? AND submitted=0",
        [name],
    )?;
    outbound::settings_saved(endpoint)?;
    db.execute("INSERT INTO providers VALUES(?,?,1) ON CONFLICT(name) DO UPDATE SET url=excluded.url,enabled=1",[name,endpoint])?;
    Ok(())
}
pub fn remove(db: &Connection, name: &str) -> Result<()> {
    ensure!(
        db.execute("DELETE FROM providers WHERE name=?", [name])? == 1,
        "Unknown indexer"
    );
    for sql in [
        "DELETE FROM routes WHERE provider=?",
        "DELETE FROM metrics WHERE provider=?",
        "DELETE FROM capabilities WHERE source=?",
        "DELETE FROM indexer_policy WHERE source=?",
    ] {
        db.execute(sql, [name])?;
    }
    Ok(())
}
pub fn schema(db: &Connection, pr: bool, tv: bool) -> Result<Value> {
    let mut row = json!({"name":"Generic feed","implementation":"Generic","implementationName":"Newznab / Torznab","configContract":"LocalFeed","priority":25,"fields":[{"name":"endpoint","label":"HTTP(S) API endpoint with query key","type":"password","value":""},{"name":"categories","label":"Category IDs","type":"tag","value":[]}]});
    if pr {
        row["enable"] = json!(false);
        row["appProfileId"] = json!(0);
    } else {
        row["enableRss"] = json!(true);
        row["enableAutomaticSearch"] = json!(true);
        row["enableInteractiveSearch"] = json!(true);
        for (key, value) in [("supportsRss", json!(true)), ("supportsSearch", json!(true)), ("protocol", json!("unknown")), ("downloadClientId", json!(0))] {
            row[key] = value;
        }
        if tv {
            row["seasonSearchMaximumSingleEpisodeAge"] = json!(0);
        }
    }
    let mut all = vec![row];
    all.extend(if pr { site::schemas(db)? } else { trackers::schema(tv) });
    Ok(Value::Array(all))
}
pub fn name_for(db: &Connection, id: i64) -> Result<String> {
    db.query_row("SELECT name FROM effective_sources WHERE id=?", [id], |r| {
        r.get(0)
    })
    .context("Unknown indexer")
}
fn edit(db: &Connection, id: Option<i64>, v: &Value) -> Result<i64> {
    ensure!(v.is_object(), "Expected an indexer");
    ensure!(
        v.get("id").is_none_or(|n| n == id.unwrap_or(0)),
        "Mismatched indexer ID"
    );
    let own = site::from_api(db, id, v)?;
    let (id, v) = own.as_ref().map_or((id, v), |(id, rest)| (Some(*id), rest));
    ensure!(
        v.get("implementation").is_none_or(|s| s == "Generic"),
        "Only generic feeds are supported"
    );

    let mut url = None;
    let mut categories = None;
    if let Some(fields) = v.get("fields") {
        for f in fields.as_array().context("Expected indexer fields")? {
            match f["name"].as_str() {
                Some("endpoint") => url = f["value"].as_str().filter(|v| !v.is_empty()),
                Some("categories") => {
                    let values = f["value"].as_array().context("Expected category IDs")?;
                    categories = Some(
                        values
                            .iter()
                            .map(|n| {
                                n.as_u64()
                                    .filter(|n| *n <= u32::MAX as u64)
                                    .map(|n| n.to_string())
                                    .context("Invalid category")
                            })
                            .collect::<Result<Vec<_>>>()?
                            .join(","),
                    );
                }
                _ => bail!("Unsupported feed field"),
            }
        }
    }
    let (id, name, enabled) = if let Some(id) = id {
        let name = name_for(db, id)?;
        ensure!(
            v.get("name").is_none_or(|s| s == &name),
            "Name cannot be changed"
        );
        let enabled = db.query_row("SELECT enabled FROM providers WHERE name=?", [&name], |r| {
            r.get::<_, bool>(0)
        })?;
        if let Some(url) = url {
            configure(db, &name, url)?
        }
        (id, name, enabled)
    } else {
        let name = v["name"].as_str().context("Give the source a name")?.trim();
        ensure!(
            !db.prepare_cached("SELECT 1 FROM providers WHERE name=? COLLATE NOCASE")?
                .exists([name])?,
            "Duplicate indexer"
        );
        configure(db, name, url.context("Endpoint required")?)?;
        (
            db.query_row(
                "SELECT id FROM effective_sources WHERE name=?",
                [name],
                |r| r.get::<_, i64>(0),
            )?,
            name.to_owned(),
            false,
        )
    };
    if let Some(tags) = v.get("tags") {
        let tag = indexer_proxy::tag(db, tags)?;
        db.execute("DELETE FROM provider_tags WHERE source=?", [&name])?;
        if let Some(tag) = tag {
            db.execute(
                "INSERT INTO provider_tags(source,tag) VALUES(?,?)",
                params![name, tag],
            )?;
        }
    }
    let enabled = v
        .get("enable")
        .map(|b| b.as_bool().context("Invalid enable setting"))
        .transpose()?
        .unwrap_or(enabled);
    db.execute(
        "UPDATE providers SET enabled=? WHERE name=?",
        params![enabled, name],
    )?;
    let priority = v
        .get("priority")
        .map(|n| {
            n.as_i64()
                .filter(|n| (1..=50).contains(n))
                .context("Priority must be between 1 and 50")
        })
        .transpose()?;
    db.execute("INSERT INTO indexer_policy(source,priority,cats) VALUES(?1,coalesce(?2,25),coalesce(?3,'')) ON CONFLICT(source) DO UPDATE SET priority=coalesce(?2,priority),cats=coalesce(?3,cats)",params![name,priority,categories])?;
    if let Some(profile) = v.get("appProfileId") {
        let profile = profile.as_i64().context("Expected profile ID")?;
        db.execute("DELETE FROM sync_assignment WHERE source=?", [&name])?;
        if profile != 0 {
            ensure!(
                db.execute(
                    "INSERT INTO sync_assignment SELECT ?,id FROM sync_profiles WHERE id=?",
                    params![name, profile]
                )? == 1,
                "Unknown sync profile"
            );
        }
    }
    Ok(id)
}
pub fn write(
    db: &mut Connection,
    method: &Method,
    tail: &[&str],
    v: &Value,
) -> Result<(Value, u16)> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut result = None;
    match (method, tail) {
        (Method::Post, []) => result = Some(edit(&tx, None, v)?),
        (Method::Delete | Method::Put, ["bulk"]) => {
            let ids = v["ids"]
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 500)
                .context("Select 1 to 500 indexers")?;
            ensure!(
                v.as_object()
                    .unwrap()
                    .keys()
                    .all(|k| matches!(k.as_str(), "ids" | "enable" | "priority" | "appProfileId")),
                "Bulk editing supports enable, priority and appProfileId"
            );
            for item in ids {
                let id = item.as_i64().context("Provide indexer IDs")?;
                if method == &Method::Delete {
                    remove(&tx, &name_for(&tx, id)?)?;
                } else {
                    result = Some(edit(&tx, Some(id), v)?);
                }
            }
        }
        (Method::Put, [id]) => result = Some(edit(&tx, Some(id.parse()?), v)?),
        (Method::Delete, [id]) => remove(&tx, &name_for(&tx, id.parse()?)?)?,
        _ => bail!("Unsupported indexer action"),
    }
    let response = if let Some(id) = result {
        compat::read(&tx, &format!("/prowlarr/api/v1/indexer/{id}"))?
    } else {
        Value::Null
    };
    tx.commit()?;
    Ok((response, 200))
}

/// Give an indexer another name, wherever the old one is used.
pub fn rename(db: &Connection, old: &str, new: &str) -> Result<()> {
    let new = new.trim();
    if old == new {
        return Ok(());
    }
    ensure!(!new.is_empty() && new.len() <= 200 && !new.chars().any(char::is_control), "Invalid indexer name");
    ensure!(
        old.eq_ignore_ascii_case(new) || !db.prepare_cached("SELECT 1 FROM providers WHERE name=? COLLATE NOCASE")?.exists([new])?,
        "Should be unique"
    );
    // A name that was used before may have left its number behind.
    db.execute("DELETE FROM api_ids WHERE domain='indexer' AND label=?", [new])?;
    db.execute("UPDATE api_ids SET label=?2 WHERE domain='indexer' AND label=?1", [old, new])?;
    site::sign_out(old);
    for (table, column) in [
        ("providers", "name"), ("metrics", "provider"), ("routes", "provider"), ("automation_jobs", "source"), ("capabilities", "source"),
        ("indexer_events", "source"), ("indexer_policy", "source"), ("indexer_recent", "source"), ("indexer_settings", "source"),
        ("indexer_setup", "source"), ("indexer_sessions", "source"),
        ("provider_tags", "source"), ("seed_goals", "source"), ("source_tags", "source"), ("sync_assignment", "source"),
        ("deferred", "source"), ("deferred_routes", "source"),
    ] {
        db.execute(&format!("UPDATE OR REPLACE {table} SET {column}=?2 WHERE {column}=?1"), [old, new])?;
    }
    db.execute("UPDATE release_cache SET body=json_set(body,'$.source',?2) WHERE json_valid(body) AND json_extract(body,'$.source')=?1", [old, new])?;
    Ok(())
}
/// Whether an indexer is used at all. Only then does it have to answer before it is saved.
fn used(row: &Value) -> bool {
    ["enableRss", "enableAutomaticSearch", "enableInteractiveSearch"].iter().any(|k| row[k] == true)
}
// A library can narrow an indexer policy. Global profile restrictions always take precedence.
pub fn library_write(
    db: &mut Connection,
    app: &str,
    version: &str,
    method: &Method,
    tail: &[&str],
    v: &Value,
    trial: providers::Trial,
) -> Result<(Value, u16)> {
    let tv = app == "sonarr";
    let target = if tv { 1 } else { 2 };
    let modern = !tv || version == "v5";
    let bulk = tail == ["bulk"];
    let create = method == &Method::Post && tail.is_empty();
    let mut out = providers::tried(db, |tx| {
        let mut checks = vec![];
        ensure!(
            tx.prepare_cached("SELECT 1 FROM targets WHERE id=? AND enabled=1 AND removed=0")?
                .exists([target])?,
            "Enable this application in Indexers first"
        );
        let ids = if create {
            let own = trackers::asked(v, tv)?;
            let mut input = v.clone();
            ensure!(input.is_object(), "Provide a feed");
            input["enable"] = json!(true);
            // These tags choose titles. The ones in Indexers choose a proxy.
            input.as_object_mut().unwrap().remove("tags");
            if let Some(fields) = v.get("fields") {
                input["fields"] = without_goals(fields);
            }
            let id = match own {
                Some(kind) => trackers::save(tx, None, kind, tv, v)?,
                None => edit(tx, None, &input)?,
            };
            tx.execute(
                "INSERT OR IGNORE INTO target_selection VALUES(?,?)",
                params![target, id],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO library_sources(target,source,hidden) VALUES(?,?,1)",
                params![3 - target, id],
            )?;
            vec![id]
        } else {
            ensure!(
                matches!(method, Method::Put | Method::Delete),
                "Unsupported action"
            );
            if bulk {
                v["ids"]
                    .as_array()
                    .filter(|a| !a.is_empty() && a.len() <= 500)
                    .context("Choose 1 to 500 indexers")?
                    .iter()
                    .map(|i| i.as_i64().context("Expected IDs"))
                    .collect::<Result<Vec<_>>>()?
            } else {
                ensure!(tail.len() == 1, "Expected an indexer ID");
                vec![tail[0].parse::<i64>()?]
            }
        };
        let mut out = vec![];
        for id in ids {
            let route = format!("/{app}/api/{version}/indexer/{id}");
            let old = compat::read(tx, &route)?;
            let secret = trackers::settings(tx, &name_for(tx, id)?)?.map(|s| s.stored()).unwrap_or_default();
            if method == &Method::Delete {
                tx.execute("INSERT INTO library_sources(target,source,hidden) VALUES(?,?,1) ON CONFLICT(target,source) DO UPDATE SET hidden=1",params![target,id])?;
                tx.execute(
                    "DELETE FROM target_selection WHERE target=? AND source=?",
                    params![target, id],
                )?;
                continue;
            }
            if let Some(name) = v.get("name").filter(|_| !create && !bulk) {
                rename(tx, &name_for(tx, id)?, name.as_str().context("Give the source a name")?)?;
            }
            let own = trackers::settings(tx, &name_for(tx, id)?)?;
            if let Some(s) = own.as_ref().filter(|_| !create && !bulk && v.get("fields").is_some()) {
                ensure!(v.get("implementation").is_none_or(|i| i == s.kind.id), "The type of an indexer cannot be changed");
                trackers::save(tx, Some(id), s.kind, tv, v)?;
            }
            if !create && own.is_none() {
                ensure!(
                    v.as_object()
                        .context("Expected settings")?
                        .iter()
                        .all(|(k, x)| matches!(
                            k.as_str(),
                            "enableRss"
                                | "enableAutomaticSearch"
                                | "enableInteractiveSearch"
                                | "priority"
                                | "tags"
                                | "name"
                                | "downloadClientId"
                                | "seasonSearchMaximumSingleEpisodeAge"
                                | "presets"
                                | "message"
                        ) || bulk && matches!(k.as_str(), "ids" | "applyTags")
                            || k == "fields" && without_goals(x) == without_goals(&old[k])
                            || old.get(k) == Some(x)),
                    "Edit shared endpoint details in Indexers"
                );
            }
            if let Some(fields) = v.get("fields").filter(|_| own.is_none()) {
                save_goals(tx, id, fields)?;
            }
            if let Some(list) = v.get("tags").filter(|t| !t.is_null()) {
                let name = name_for(tx, id)?;
                let mut list = tags::chosen(tx, list)?;
                if bulk {
                    list = tags::changed(&tags::read(&old["tags"].to_string()), v["applyTags"].as_str().unwrap_or("add"), &tags::read(&list))?;
                }
                tx.execute("INSERT OR REPLACE INTO source_tags(target,source,tags) VALUES(?,?,?)", params![target, name, list])?;
            }
            if let Some(client) = v.get("downloadClientId").filter(|c| !c.is_null()) {
                let client = client.as_i64().context("Expected a download client ID")?;
                let name = name_for(tx, id)?;
                let key = clients::configured(tx)?.into_iter().find(|c| c.0 == client);
                ensure!(client == 0 || key.is_some(), "Download Client does not exist");
                if old["downloadClientId"] != client || create {
                    match key {
                        Some((_, key)) => tx.execute("INSERT OR REPLACE INTO routes(provider,client) VALUES(?,?)", [&name, &key])?,
                        None => tx.execute("DELETE FROM routes WHERE provider=?", [&name])?,
                    };
                    tx.execute("UPDATE automation_jobs SET client='' WHERE source=? AND submitted=0", [&name])?;
                }
            }
            if let Some(days) = v.get("seasonSearchMaximumSingleEpisodeAge").filter(|d| tv && !d.is_null()) {
                let days = days.as_i64().filter(|n| *n >= 0).context("Season search age must be greater than or equal to 0")?;
                tx.execute("INSERT OR REPLACE INTO season_only(source,days) VALUES(?,?)", [id, days])?;
            }
            let flag = |name: &str| {
                v.get(name)
                    .map(|v| v.as_bool().context("Expected a mode flag"))
                    .transpose()
            };
            let priority = v
                .get("priority")
                .map(|n| {
                    n.as_i64()
                        .filter(|n| (1..=50).contains(n))
                        .context("Invalid priority")
                })
                .transpose()?;
            tx.execute("INSERT INTO library_sources(target,source,priority) VALUES(?,?,?) ON CONFLICT(target,source) DO UPDATE SET priority=coalesce(excluded.priority,priority),hidden=0", params![target, id, priority])?;
            for (mode, name) in [("rss", "enableRss"), ("automatic", "enableAutomaticSearch"), ("interactive", "enableInteractiveSearch")] {
                if let Some(on) = flag(name)? {
                    sources::switch(tx, target, id, mode, on)?;
                }
            }
            let row = compat::read(tx, &route)?;
            let own = trackers::settings(tx, &name_for(tx, id)?)?;
            if let Some(own) = own.filter(|_| !bulk && used(&row)) {
                if trial.warn {
                    own.doubts()?;
                }
                if trial.ask && (create || row != old || secret != own.stored()) {
                    checks.push(providers::Check::Indexer(Box::new(own), indexer_proxy::port(tx, &name_for(tx, id)?)?));
                }
            }
            out.push(row);
        }
        Ok((out, checks))
    })?;
    if method == &Method::Delete {
        return Ok((Value::Null, if version == "v5" { 204 } else { 200 }));
    }
    if bulk && modern {
        return Ok((Value::Array(out), 200));
    }
    Ok((
        out.pop().unwrap(),
        if modern {
            if create { 201 } else { 202 }
        } else {
            200
        },
    ))
}

fn origin(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let (host, _) = rest.split_once('/')?;
    if !matches!(scheme, "http" | "https")
        || host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
        || url.contains(['\\', '#'])
        || url.chars().any(char::is_control)
    {
        return None;
    }
    Some(&url[..scheme.len() + 3 + host.len()])
}
// Only URLs issued by a search of this enabled source can be delivered.
pub fn cache_downloads(db: &Connection, rows: &mut [Value]) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM release_cache WHERE expires<=unixepoch()", [])?;
    let origins = tx
        .prepare("SELECT id,url FROM effective_sources WHERE enabled=1")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    for row in rows {
        let Some(id) = row["indexerId"].as_i64() else {
            continue;
        };
        let Some(url) = row["downloadUrl"].as_str() else {
            continue;
        };
        let Some(base) = origins.get(&id).and_then(|s| origin(s)) else {
            continue;
        };
        if origin(url) != Some(base) {
            continue;
        }
        let token:String=tx.prepare_cached("INSERT INTO release_cache(domain,source_id,url,body,expires) VALUES('prowlarr',?1,?2,lower(hex(randomblob(16))),unixepoch()+900) ON CONFLICT(domain,source_id,url) DO UPDATE SET expires=excluded.expires RETURNING body")?.query_row(params![id,url],|r|r.get(0))?;
        row["guid"] = json!(format!("slayarr:{token}"));
        row["downloadUrl"] = json!(format!(
            "/prowlarr/api/v1/indexer/{id}/download?link={token}"
        ));
    }
    tx.commit()?;
    Ok(())
}
pub fn cached_download(db: &Connection, id: i64, token: &str) -> Result<(String, String)> {
    ensure!(
        token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid result handle"
    );
    let (url,source,base):(String,String,String)=db.query_row("SELECT c.url,s.name,s.url FROM release_cache c JOIN effective_sources s ON s.id=c.source_id WHERE s.enabled=1 AND c.domain='prowlarr' AND c.source_id=? AND c.body=? AND c.expires>unixepoch()",params![id,token],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).context("Search again to refresh this result")?;
    ensure!(
        origin(&base).is_some() && origin(&url) == origin(&base),
        "Invalid release origin"
    );
    Ok((url, source))
}
pub fn attachment(db: &Connection, url: &str) -> Result<(Vec<u8>, &'static str, &'static str)> {
    let (path, query) = url.split_once('?').context("Missing link")?;
    let parts = path.trim_matches('/').split('/').collect::<Vec<_>>();
    let id = match parts.as_slice() {
        ["prowlarr", id, "download"] | ["prowlarr", "api", "v1", "indexer", id, "download"] => {
            id.parse::<i64>()?
        }
        _ => bail!("Unknown download route"),
    };
    let token = form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == "link")
        .context("Missing link")?
        .1;
    let (url, name) = cached_download(db, id, &token)?;
    limits::grab(db, id)?;
    let port = indexer_proxy::port(db, &name)?;
    let bytes = match site::load(db, &name)?.map(|t| t.payload(&url)).transpose()? {
        Some(site::Payload::File(file)) => file,
        Some(site::Payload::Link(link)) => {
            ensure!(!link.starts_with("magnet:"), "This release is a magnet link");
            request(port, &link)?
        }
        None => request(port, &url)?,
    };
    if bytes.starts_with(b"d") && bytes.ends_with(b"e") && bytes.windows(7).any(|w| w == b"4:infod")
    {
        return Ok((
            bytes,
            "application/x-bittorrent",
            "attachment; filename=release.torrent",
        ));
    }
    let xml = roxmltree::Document::parse(std::str::from_utf8(&bytes)?)?;
    ensure!(
        xml.root_element().tag_name().name() == "nzb",
        "Expected a release descriptor"
    );
    Ok((
        bytes,
        "application/x-nzb",
        "attachment; filename=release.nzb",
    ))
}
