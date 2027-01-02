mod account;
mod anime;
mod api_trackers;
mod adapters;
mod applications;
mod attributes;
mod audio;
mod automation;
mod autotag;
mod availability;
mod cardigann;
mod catalog;
mod bell;
mod bulk;
mod client;
mod clients;
mod collection;
mod commands;
mod companion;
mod compat;
mod connections;
mod control;
mod controls_client;
mod covers;
mod dates;
mod dom;
mod download;
mod episode;
mod exclusions;
mod extras;
mod features;
mod fields;
mod file_editor;
mod files;
mod films;
mod folders;
mod formats;
mod grade;
mod http;
mod identity;
mod health;
mod history;
mod household;
mod import;
mod indexer;
mod indexer_proxy;
mod integration;
mod languages;
mod library;
mod limits;
mod list_apps;
mod list_feeds;
mod list_kinds;
mod list_services;
mod live;
mod local;
mod list_sync;
mod list_tmdb;
mod lists;
mod logs;
mod maintenance;
mod messages;
mod headway;
mod migrate;
mod originals;
mod naming;
mod shelf;
mod notices;
mod nudity;
mod oauth;
mod outbound;
mod overview;
mod panel;
mod plex;
mod policy;
mod preferences;
mod probe;
mod profiles;
mod providers;
mod quality;
mod queue;
mod recycle;
mod releases;
mod request_api;
mod requests;
mod resolve;
mod resources;
mod restrictions;
mod roots;
mod scene;
mod screens;
mod script;
mod servers;
mod services;
mod series;
mod server;
mod sidecar;
mod site;
mod sources;
mod template;
mod subjects;
mod system;
mod tags;
mod titles;
mod tmdb;
mod trakt;
mod tokens;
mod starting;
mod torrent;
mod trackers;
mod updates;
mod upgrade;
mod watch;
mod wireguard;
mod words;
mod zip;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU8, Ordering};
use std::{collections::HashMap, io::Read, process::Command, time::Duration};
use tiny_http::{Header, Method, Response};
/// An error that the API answers with a status other than 400.
#[derive(Debug)]
pub struct Status(pub u16, pub String);
impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for Status {}
const ACTIVE: u8 = 0;
const STOP: u8 = 1;
const RELOAD: u8 = 2;
static LIFECYCLE: AtomicU8 = AtomicU8::new(ACTIVE);
fn running() -> bool {
    LIFECYCLE.load(Ordering::Acquire) == ACTIVE
}
fn request_stop(action: u8) -> Result<()> {
    ensure!(matches!(action, STOP | RELOAD), "Invalid service action");
    ensure!(
        LIFECYCLE
            .compare_exchange(ACTIVE, action, Ordering::AcqRel, Ordering::Acquire)
            .is_ok(),
        "Service is draining"
    );
    commands::wake();
    Ok(())
}
/// Docker stops a container with SIGTERM, which Linux ignores for its first process unless that handles it.
extern "C" fn stop_signal(_: libc::c_int) {
    // Only an atomic store is safe here. The main loop sees it and drains the workers.
    LIFECYCLE.store(STOP, Ordering::Release);
}
static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
type Fields = HashMap<String, String>;
fn open() -> Result<Connection> {
    open_at("slayarr.db")
}
fn open_at(path: &str) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(8))?;
    db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA synchronous=NORMAL;")?;
    Ok(db)
}
/// A transaction that reads before it writes. It has to claim the database first: when another task writes in
/// between, SQLite refuses the write at once instead of waiting.
pub fn writing(db: &Connection) -> Result<rusqlite::Transaction<'_>> {
    Ok(rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?)
}
/// The most bytes of a request to the API or of a form. Upstream has no limit.
pub const LARGEST: u64 = 64 << 20;
fn feed(xml: &str, source: &str) -> Result<Vec<Value>> {
    let xml = indexer::cleaned(xml);
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            nodes_limit: 150000,
            ..Default::default()
        },
    )?;
    ensure!(
        !doc.descendants().any(|n| n.has_tag_name("error")),
        "Indexer rejected request"
    );
    ensure!(
        doc.root_element().has_tag_name("rss"),
        "Unexpected indexer response"
    );
    let mut rows = vec![];
    for node in doc
        .descendants()
        .filter(|n| n.has_tag_name("item"))
        .take(1000)
    {
        let field = |s: &str| {
            node.children()
                .find(|n| n.has_tag_name(s))
                .and_then(|n| n.text())
                .unwrap_or("")
                .trim()
        };
        let attr = |s: &str| {
            node.children()
                .find(|n| n.tag_name().name() == "attr" && n.attribute("name").is_some_and(|n| n.eq_ignore_ascii_case(s)))
                .and_then(|n| n.attribute("value"))
                .unwrap_or("")
        };
        let title = field("title");
        let date = Some(attr("usenetdate")).filter(|d| !d.is_empty()).unwrap_or(field("pubDate"));
        let enc = node.children().find(|n| n.has_tag_name("enclosure"));
        let url = enc
            .and_then(|n| n.attribute("url"))
            .unwrap_or(field("link"));
        if title.is_empty() || !valid(url) {
            continue;
        }
        let size = [attr("size"), enc.and_then(|n| n.attribute("length")).unwrap_or(field("size"))]
            .iter()
            .find_map(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let protocol = indexer::protocol(url, enc.and_then(|n| n.attribute("type")).unwrap_or_default());
        let flags = indexer::flags(node, protocol);
        let mut spoken: Vec<_> = node
            .children()
            .filter(|n| n.tag_name().name() == "attr" && n.attribute("name").is_some_and(|n| n.eq_ignore_ascii_case("language")))
            .filter_map(|n| n.attribute("value"))
            .collect();
        // Some indexers have an element instead.
        if spoken.is_empty() {
            spoken = node.children().filter(|n| n.has_tag_name("language")).filter_map(|n| n.text()).collect();
        }
        let stated = languages::stated(spoken);
        rows.push(json!({"flags":flags.join(","),"source":source,"title":title,"quality":library::parse(title).2,"protocol":protocol,"peers":attr("peers").parse::<u64>().ok().or_else(||Some(attr("leechers").parse::<u64>().ok()?+attr("seeders").parse::<u64>().ok()?)),"url":url,"tmdb":attr("tmdbid").parse::<i64>().ok(),"imdb":attr("imdb").parse::<i64>().ok(),"tvdb":attr("tvdbid").parse::<i64>().ok(),"seeders":attr("seeders").parse::<u64>().ok(),"category":field("category"),"date":date,"stamp":preferences::feed_time(date),"bytes":size}));
        if let Some(row) = rows.last_mut() {
            row["min_ratio"] = json!(site::ratio(attr("minimumratio")));
            row["min_minutes"] = json!(site::minutes(attr("minimumseedtime")));
            if !stated.is_empty() {
                row["stated"] = json!(stated);
            }
        }
    }
    Ok(rows)
}
fn valid(s: &str) -> bool {
    ["https://", "http://", "magnet:?"]
        .iter()
        .any(|p| s.starts_with(p))
        && !s.chars().any(char::is_whitespace)
}
/// Whether a request is for the API of Sonarr or that of Radarr. The two number languages differently.
fn app_of(url: &str) -> Option<bool> {
    ["/radarr/api/", "/sonarr/api/"].iter().position(|p| url.starts_with(p)).map(|n| n == 1)
}
/// The originals read their API addresses without regard to capitals, and Seerr asks for "qualityProfile".
/// Names of files and actions stay as they are. So does everything after the question mark.
fn lowered(url: &str) -> Option<String> {
    let (path, query) = url.split_at(url.find('?').unwrap_or(url.len()));
    let small = path.to_ascii_lowercase();
    let named = ["/file/", "/action/", "/mediacover/"].iter().filter_map(|p| Some(small.find(p)? + p.len())).min().unwrap_or(path.len());
    (app_of(&small).is_some() && small[..named] != path[..named]).then(|| format!("{}{}{query}", &small[..named], &path[named..]))
}
fn contains(data: &[u8], text: &[u8]) -> bool {
    data.windows(text.len()).any(|w| w == text)
}
fn api(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
    let id = || get("id").parse::<i64>();
    let title = get("title");
    let url = get("url");
    let log = match path {
        "poll" => {
            let start = std::time::SystemTime::now();
            let note = automation::poll(db, false)?;
            system::ran(db, "RssSync", start)?;
            note
        }
        "schedule" => {
            db.execute("UPDATE settings SET enabled=1-enabled,last_run=0", [])?;
            "Updated task schedule".to_string()
        }
        "settings" => {
            return Ok(
                json!({"enabled":db.query_row("SELECT enabled FROM settings",[],|r|r.get::<_,bool>(0))?}),
            );
        }
        "backup" => format!("Created {}", maintenance::snapshot(db, "backup")?),
        "import-progress" => return Ok(headway::show()),
        "import-server" => return migrate::server(db, f),
        "backups" => return maintenance::backups(db),
        "retired-backups" => return maintenance::catalogue(db, true),
        "retire-backup" => maintenance::retire(db, id()?, false)?,
        "recover-backup" => maintenance::retire(db, id()?, true)?,
        "verify-backup" => maintenance::verify(get("name"))?,
        "erase-backup" => maintenance::erase(db, id()?)?,
        "restore-backup" => {
            maintenance::schedule_restore(db, id()?, None, true)?;
            "Restarting with the backup".into()
        }
        "restart" => {
            request_stop(RELOAD)?;
            "Restarting".into()
        }
        "restore-result" => return Ok(json!({"message":maintenance::outcome()?})),
        "list" => return library::list(db, get("view"), get("q"), get("after")),
        "save" => {
            let kind = get("kind");
            let target = get("target").parse::<i64>()?;
            ensure!(
                !title.is_empty()
                    && matches!(kind, "movie" | "episode"),
                "Check title, kind and quality"
            );
            let tx = writing(db)?;
            quality::known(&tx, target)?;
            let key = library::key(title, kind);
            let tagged = tags::typed(&tx, get("tag"))?;
            if get("id").is_empty() {
                let inserted = tx.execute("INSERT INTO media(title,key,kind,target,air,tags) VALUES(?,?,?,?,?,?) ON CONFLICT(key) DO NOTHING",params![title,key,kind,target,get("air"),tagged])?;
                ensure!(inserted == 1 || tx.prepare("SELECT 1 FROM media WHERE key=? AND title=? AND target=? AND air=?")?.exists(params![key,title,target,get("air")])?, "Title already exists. Edit the existing item or use a distinct title.");
            } else {
                ensure!(
                    tx.execute(
                        "UPDATE media SET target=?,air=?,tags=? WHERE id=? AND (key=? OR title=? AND kind='movie')",
                        params![target, get("air"), tagged, id()?, key, title]
                    )? == 1,
                    "Title or type changed. Refresh and edit the original item."
                );
            }
            let mid = match get("id") {
                "" => tx.query_row("SELECT id FROM media WHERE key=?", [key], |r| r.get(0))?,
                _ => id()?,
            };
            library::index_alias(&tx, mid, title, kind)?;
            if !get("minimum").is_empty() {
                availability::set(&tx, mid, &json!(get("minimum")))?;
            }
            if kind == "episode" {
                catalog::index_episodes(&tx)?;
            }
            tx.commit()?;
            format!("Saved {title}")
        }
        "toggle" => {
            ensure!(
                db.execute(&format!("UPDATE media AS m SET monitored=1-{} WHERE id=?", series::OWN), [id()?])? == 1,
                "Unknown item"
            );
            format!("Monitoring changed for #{}", id()?)
        }
        "scan" => {
            let changes = match library::scan(db) {
                Ok(changes) => changes,
                Err(e) => {
                    db.execute("INSERT INTO events(note) VALUES(?)", [format!("Scan failed. {e}")])?;
                    return Err(e);
                }
            };
            let mut result = json!({"changes":changes});
            let offline = library::offline(db, std::path::Path::new("media"))?;
            if !offline.is_empty() {
                result["message"] = json!(library::warning(&offline));
            }
            return Ok(result);
        }
        "indexer-types" | "indexer-form" | "save-indexer" => return trackers::page(db, path, f),
        "indexer-rows" | "indexer-save" => return sources::page(db, path, f),
        "provider" => {
            let tx = writing(db)?;
            tx.execute("DELETE FROM indexer_settings WHERE source=?", [title])?;
            indexer::configure(&tx, title, url)?;
            tx.commit()?;
            format!("Configured {title}")
        }
        "disable" => {
            db.execute(
                "UPDATE providers SET enabled=1-enabled WHERE name=?",
                [title],
            )?;
            format!("Changed provider status for {title}")
        }
        "remove" => {
            let tx = writing(db)?;
            indexer::remove(&tx, title)?;
            tx.commit()?;
            format!("Removed provider {title}")
        }
        "search" => {
            let mut fields = f.clone();
            fields.insert("q".into(), title.into());
            fields.remove("title");
            return releases::find(db, &fields);
        }
        "grab" => return releases::grab_found(db, id()?, get("force") == "1"),
        "queue" => {
            ensure!(valid(url) && !title.is_empty(), "Invalid release");
            ensure!(
                db.execute(
                    "INSERT OR IGNORE INTO jobs(title,url) VALUES(?,?)",
                    [title, url]
                )? == 1,
                "Already queued or blocked"
            );
            format!("Queued {title}")
        }
        "remove-job" => return queue::ui(db, id()?, get("operation")),
        "state" => {
            let state = get("state");
            ensure!(
                matches!(state, "Completed" | "Blocked" | "Queued"),
                "Unknown status"
            );
            let tx = writing(db)?;
            ensure!(
                tx.execute(
                    "UPDATE jobs SET state=? WHERE id=? AND state<>'Removed'",
                    params![state, id()?]
                )? == 1,
                "Job not found"
            );
            tx.execute("UPDATE automation_jobs SET client='' WHERE job=?", [id()?])?;
            if state == "Queued" {
                tx.execute("DELETE FROM transfers WHERE job=? AND status IN ('Failed','removed','error','complete','Completed')",[id()?])?;
            }
            tx.commit()?;
            format!("Job {} marked {state}", id()?)
        }
        "queue-page" => {
            let state = get("state");
            let before = get("before").parse::<i64>().unwrap_or(i64::MAX);
            let cond = if state.is_empty() {
                ""
            } else {
                " AND state=?2"
            };
            let mut st=db.prepare_cached(&format!("SELECT json_object('id',id,'title',title,'state',state,'url',url,'client',client,'transfer',status,'remote',remote,'progress',progress,'message',coalesce((SELECT nullif(message,'') FROM transfer_state WHERE job=jobs.id),(SELECT text FROM import_reasons WHERE job=jobs.id)),'hung',(SELECT 1 FROM download_watch WHERE job=jobs.id AND hung>0 AND jobs.state='Queued')) FROM jobs LEFT JOIN transfers ON job=id WHERE id<?1 AND state<>'Removed'{cond} ORDER BY id DESC LIMIT 51"))?;
            let mut rows = if state.is_empty() {
                st.query([before])?
            } else {
                st.query(params![before, state])?
            };
            let mut data = vec![];
            while let Some(row) = rows.next()? {
                data.push(row.get::<_, String>(0)?);
            }
            return Ok(serde_json::from_str(&format!("[{}]", data.join(",")))?);
        }
        "providers" | "jobs" | "history" | "calendar" => {
            let sql = match path {
                "providers" => {
                    "SELECT json_object('id',(SELECT id FROM api_ids WHERE domain='indexer' AND label=name),'title',name,'enabled',enabled) FROM providers ORDER BY name"
                }
                "jobs" => {
                    "SELECT json_object('id',id,'title',title,'state',state,'url',url,'client',client,'transfer',status,'remote',remote,'progress',progress,'message',coalesce((SELECT nullif(message,'') FROM transfer_state WHERE job=jobs.id),(SELECT text FROM import_reasons WHERE job=jobs.id)),'hung',(SELECT 1 FROM download_watch WHERE job=jobs.id AND hung>0 AND jobs.state='Queued')) FROM jobs LEFT JOIN transfers ON job=id WHERE state<>'Removed' ORDER BY id DESC LIMIT 500"
                }
                "calendar" => {
                    "SELECT json_object('title',title||label,'date',day,'kind',kind) FROM release_days WHERE day>=date('now') ORDER BY day,key LIMIT 500"
                }
                _ => {
                    "SELECT json_object('date',stamp,'title',note) FROM events ORDER BY id DESC LIMIT 250"
                }
            };
            let mut st = db.prepare_cached(sql)?;
            let rows = st
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(serde_json::from_str(&format!("[{}]", rows.join(",")))?);
        }
        _ => return features::run(db, path, f),
    };
    db.execute("INSERT INTO events(note) VALUES(?)", [&log])?;
    Ok(json!({"message":log}))
}
#[cfg(test)]
fn handle(req: server::Request, db: &mut Connection) -> Result<()> {
    handle_at(req, db, "127.0.0.1:7879")
}
fn ui_path(url: &str) -> &str {
    let path = url
        .split('?')
        .next()
        .unwrap_or_default()
        .trim_start_matches('/');
    for prefix in ["radarr/", "sonarr/", "prowlarr/"] {
        if let Some(tail) = path.strip_prefix(prefix) {
            return tail;
        }
    }
    path
}
fn ui_page(path: &str) -> bool {
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        return true;
    }
    let first = path.split('/').next().unwrap_or_default();
    matches!(
        first,
        "radarr"
            | "sonarr"
            | "prowlarr"
            | "dashboard"
            | "library"
            | "movie"
            | "movies"
            | "series"
            | "serieseditor"
            | "seasonpass"
            | "statistics"
            | "calendar"
            | "activity"
            | "wanted"
            | "indexers"
            | "search"
            | "settings"
            | "system"
            | "collections"
            | "discover"
            | "history"
            | "queue"
            | "add"
            | "importlists"
            | "requests"
    ) && path.split('/').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}
fn interface(db: &Connection) -> Result<String> {
    Ok(styled(db, include_str!("index.html"))?
        .replace("/*BASE*/", url_base())
        .replace("/*STYLE*/", include_str!("style.css"))
        .replace(
            "/*HOME*/",
            concat!(
                include_str!("home.js"),
                "\n",
                include_str!("discover.js"),
                "\n",
                include_str!("manage.js"),
                "\n",
                include_str!("imports.js"),
                "\n",
                include_str!("suggest.js"),
                "\n",
                include_str!("title.js"),
                "\n",
                include_str!("browse.js"),
                "\n",
                include_str!("list.js"),
                "\n",
                include_str!("activity.js"),
                "\n",
                include_str!("calendar.js"),
                "\n",
                include_str!("interactive.js"),
                "\n",
                include_str!("add.js"),
                include_str!("films.js"),
                "\n",
                include_str!("files.js"),
                "\n",
                include_str!("select.js"),
                "\n",
                include_str!("chooser.js"),
                "\n",
                include_str!("episodes.js"),
                "\n",
                include_str!("forms.js"),
                "\n",
                include_str!("settings.js"),
                "\n",
                include_str!("profiles.js"),
                "\n",
                include_str!("formats.js"),
                "\n",
                include_str!("sources.js"),
                include_str!("setup.js"),
                include_str!("importlists.js"),
                include_str!("connect.js"),
                include_str!("tagging.js"),
                include_str!("general.js"),
                include_str!("system.js"),
                "\n",
                include_str!("statistics.js"),
                "\n",
                include_str!("header.js"),
                include_str!("requests.js"),
                include_str!("bell.js"),
                "\n",
                include_str!("accounts.js"),
                "\n",
                include_str!("loading.js"),
                "\n",
                include_str!("refresh.js"),
                "\n",
                include_str!("words.js")
            ),
        )
        .replace("/*APP*/", include_str!("app.js")))
}
/// The page for asking, which is all that people without the administrator's rights get.
fn portal(db: &Connection) -> Result<String> {
    Ok(styled(db, include_str!("portal.html"))?
        .replace("/*BASE*/", url_base())
        .replace("/*STYLE*/", concat!(include_str!("style.css"), "\n", include_str!("portal.css")))
        .replace("/*APP*/", include_str!("portal.js")))
}
fn host_allowed(actual: Option<&str>, bound: &str, port: u16) -> bool {
    let Some(actual) = actual.filter(|a| plain_host(a)) else {
        return false;
    };
    if actual == bound {
        return true;
    }
    if let Ok(allowed) = std::env::var("SLAYARR_ALLOWED_HOSTS") {
        let items: Vec<&str> = allowed
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !items.is_empty() {
            return items.iter().any(|h| actual.eq_ignore_ascii_case(h));
        }
    }
    let is_wildcard = bound.starts_with("0.0.0.0:") || bound.starts_with("[::]:");
    if is_wildcard {
        return actual
            .rsplit_once(':')
            .is_some_and(|(name, p)| !name.is_empty() && p.parse::<u16>().ok() == Some(port));
    }
    false
}
// The listener can be 0.0.0.0 in Docker. Compare the browser origin with
// the request authority, subject to the separate Host check below.
fn origin_matches(origin: Option<&str>, scheme: &str, authority: Option<&str>) -> bool {
    origin.is_none_or(|value| {
        value.strip_prefix(scheme).is_some_and(|name| {
            authority.is_some_and(|host| !host.is_empty() && host.eq_ignore_ascii_case(name))
        })
    })
}
/// Whether the browser used HTTPS, as reported by a proxy on this machine or in SLAYARR_TRUSTED_NETWORKS.
fn forwarded_https(from: std::net::IpAddr, proto: Option<&str>, networks: &str) -> bool {
    proto.is_some_and(|p| p.eq_ignore_ascii_case("https")) && server::trusted(from, networks)
}
/// Who last claimed to forward HTTPS without being trusted, for the health checks.
static DOUBTED: std::sync::Mutex<Option<std::net::IpAddr>> = std::sync::Mutex::new(None);
/// Whether a setting of the container is on.
fn switched(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}
/// Whether this can be a host, with or without a port. It comes back in addresses that other services are given.
fn plain_host(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b))
}
/// Says once in the log why a name is refused, because nothing else can.
fn unknown_host(db: &Connection, name: Option<&str>) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if let Some(name) = name.filter(|n| plain_host(n)) {
        SAID.call_once(|| {
            let text = format!("Refused a request for {name}. If you use this name in the browser, add it to SLAYARR_ALLOWED_HOSTS.");
            logs::trouble(db, &text);
        });
    }
}
fn forbidden() -> (String, &'static str, u16) {
    (
        json!({"error":"Forbidden. Check the Slayarr host and browser origin."}).to_string(),
        "application/json",
        403,
    )
}
/// The answer to somebody who may only make requests, wherever they have no business.
fn closed() -> (String, &'static str, u16) {
    (json!({"error":"Only the administrator can do this","portal":true}).to_string(), "application/json", 403)
}
static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// The path in front of every address, for a reverse proxy: empty, or such as "/slayarr". A change waits for a restart.
fn url_base() -> &'static str {
    BASE.get().map_or("", String::as_str)
}
/// An address without the path in front, or nothing if it is not there.
fn within<'a>(url: &'a str, base: &str) -> Option<&'a str> {
    if base.is_empty() || url == control::PATH {
        return Some(url);
    }
    let start = url.get(..base.len()).filter(|s| s.eq_ignore_ascii_case(base))?;
    match &url[start.len()..] {
        "" => Some("/"),
        rest if rest.starts_with(['/', '?']) => Some(rest),
        _ => None,
    }
}
/// A page in the theme the person chose, with its logo.
fn styled(db: &Connection, page: &str) -> Result<String> {
    let style = preferences::text(db, "style")?;
    let blind = if preferences::flag(db, "color_blind")? { " colorblind" } else { "" };
    let contrast = if preferences::flag(db, "high_contrast")? { " highcontrast" } else { "" };
    Ok(based(&page.replace("<body class=\"hero\">", &format!("<body class=\"{style}{blind}{contrast}\">")).replace("/hero.svg", &format!("/{style}.svg"))))
}
/// A page whose links include the path in front.
fn based(page: &str) -> String {
    let base = url_base();
    page.replace("href=\"/", &format!("href=\"{base}/")).replace("src=\"/", &format!("src=\"{base}/"))
}
fn handle_at(mut req: server::Request, db: &mut Connection, host: &str) -> Result<()> {
    let base = url_base();
    let whole = req.url().to_owned();
    let Some(url) = within(&whole, base) else {
        let target = Header::from_bytes("Location", format!("{base}{whole}")).map_err(|()| anyhow::anyhow!("Invalid address"))?;
        return Ok(req.respond(Response::empty(307).with_header(target))?);
    };
    let plain = lowered(url);
    let url = plain.as_deref().unwrap_or(url);
    let header = |k: &str| {
        req.headers()
            .iter()
            .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(k))
            .map(|h| h.value.as_str())
    };
    let web = ui_path(url);
    let cookies = header("cookie").unwrap_or_default();
    let networks = std::env::var("SLAYARR_TRUSTED_NETWORKS").unwrap_or_default();
    let https = forwarded_https(req.peer(), header("x-forwarded-proto"), &networks);
    if !https && header("x-forwarded-proto").is_some_and(|p| p.eq_ignore_ascii_case("https")) && let Ok(mut doubted) = DOUBTED.lock() {
        *doubted = Some(req.peer());
    }
    let scheme = if https { "https://" } else { "http://" };
    let (access, mut session) = account::authorized(db, cookies, https)?;
    // Everything below that asks for this is closed to people who may only make requests.
    let allowed = access.admin();
    let person = matches!(access, account::Access::Person(_));
    let port = PORT.get().copied().unwrap_or(7879);
    let authority = header("host");
    // Who asks, as far as the log and the count of wrong guesses are concerned.
    let visitor = || {
        let forwarded = req.headers().iter().filter(|h| h.field.equiv("X-Forwarded-For")).map(|h| h.value.as_str()).collect::<Vec<_>>().join(",");
        server::visitor(req.peer(), &forwarded, &networks)
    };
    let same_origin = origin_matches(header("origin"), scheme, authority);
    if live::wants(url) && host_allowed(authority, host, port) {
        return live::serve(req, url, db, same_origin);
    }
    if url == live::PAGE && req.method() == &Method::Get && host_allowed(authority, host, port) {
        return live::page(req, db, allowed && same_origin);
    }
    if request_api::takes(url) && host_allowed(authority, host, port) {
        let response = request_api::http(&mut req, db, url, base);
        return Ok(req.respond(response)?);
    }
    // The library list comes ready as text, which may have been kept.
    let mut ready: Option<overview::Answer> = None;
    let (body, mime, status) = if !host_allowed(authority, host, port) {
        unknown_host(db, authority);
        forbidden()
    } else if url == control::PATH {
        control::http(&mut req, db)?
    } else if req.method() == &Method::Get
        && web == "login/sso"
        && !url.starts_with("/prowlarr/")
    {
        let query = url.split_once('?').map_or("", |x| x.1);
        let query = form_urlencoded::parse(query.as_bytes()).into_owned().collect();
        match identity::begin(&format!("{scheme}{}{base}", authority.unwrap_or(host)), account::remembered(&query), https) {
            Ok((url, cookie)) => {
                let response = Response::from_string("")
                    .with_status_code(302)
                    .with_header(Header::from_bytes("Location", url).unwrap())
                    .with_header(Header::from_bytes("Set-Cookie", cookie).unwrap())
                    .with_header(Header::from_bytes("Referrer-Policy", "no-referrer").unwrap())
                    .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
                req.respond(response)?;
                return Ok(());
            }
            Err(e) => {
                logs::trouble(db, &format!("OpenID sign-in failed • {e}"));
                ("Single sign-on is not configured or available.".into(), "text/plain", 503)
            }
        }
    } else if req.method() == &Method::Get && matches!(web, "login/plex" | "signin-plex") && !url.starts_with("/prowlarr/") {
        let query = form_urlencoded::parse(url.split_once('?').map_or("", |x| x.1).as_bytes()).into_owned().collect();
        let went = if web == "login/plex" {
            household::go(db, &format!("{scheme}{}{base}", authority.unwrap_or(host)), &query, access, https).map(|(url, cookie)| (url, Some(cookie)))
        } else {
            household::come_back(db, cookies, https).map(|(path, cookie)| (format!("{base}{path}"), cookie))
        };
        let (target, cookie) = match went {
            Ok(there) => there,
            Err(e) => {
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("Sign-in with Plex failed • {}", logs::redact(&e.to_string()))])?;
                (format!("{base}{}?plex=failed", if allowed { "/settings/mediaserver" } else { "/login" }), None)
            }
        };
        let mut response = Response::from_string("")
            .with_status_code(302)
            .with_header(Header::from_bytes("Location", target).map_err(|()| anyhow::anyhow!("Invalid address"))?)
            .with_header(Header::from_bytes("Referrer-Policy", "no-referrer").unwrap())
            .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
        if let Some(cookie) = cookie {
            response.add_header(Header::from_bytes("Set-Cookie", cookie).unwrap());
        }
        return Ok(req.respond(response)?);
    } else if req.method() == &Method::Get && web == "signin-oidc" {
        let query = url.split_once('?').map_or("", |x| x.1);
        let (target, cookie) = match identity::finish(db, query, cookies, https) {
            Ok(cookie) => (format!("{base}/"), cookie),
            Err(e) => {
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("OpenID sign-in failed • {}", logs::redact(&e.to_string()))])?;
                (format!("{base}/login?ssoFailed=true"), identity::no_state(https))
            }
        };
        req.respond(
            Response::from_string("")
                .with_status_code(302)
                .with_header(Header::from_bytes("Location", target).unwrap())
                .with_header(Header::from_bytes("Set-Cookie", cookie).unwrap())
                .with_header(Header::from_bytes("Referrer-Policy", "no-referrer").unwrap())
                .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap()),
        )?;
        return Ok(());
    } else if req.method() == &Method::Post
        && web == "logout/backchannel"
        && (url.starts_with("/sonarr/") || url.starts_with("/logout/"))
    {
        let mut bytes = vec![];
        req.as_reader().take(32769).read_to_end(&mut bytes)?;
        let done = if bytes.len() <= 32768 { identity::logout(db, &bytes) } else { Err(anyhow::anyhow!("Too large")) };
        if let Err(e) = &done {
            logs::trouble(db, &format!("Signing out for the OpenID provider failed. {e}"));
        }
        if done.is_ok() {
            (String::new(), "text/plain", 200)
        } else {
            (
                json!({"title":"Invalid logout request","status":400}).to_string(),
                "application/problem+json",
                400,
            )
        }
    } else if req.method() == &Method::Get && web == "signout-callback-oidc" {
        req.respond(
            Response::from_string("")
                .with_status_code(302)
                .with_header(Header::from_bytes("Location", format!("{base}/loggedout")).unwrap()),
        )?;
        return Ok(());
    } else if req.method() == &Method::Get && web == "oauth.html" {
        // Where another service returns to after a sign-in there. It only hands on what is in its address.
        (include_str!("oauth.html").to_owned(), "text/html; charset=utf-8", 200)
    } else if req.method() == &Method::Get && matches!(web, "logout" | "loggedout") {
        if web == "logout" && !url.starts_with("/prowlarr/") {
            // Also sign out at the provider, which then sends the browser back.
            let target = account::end(db, cookies, &visitor())?
                .and_then(|hint| identity::end_session(&hint, &format!("{scheme}{}{base}", authority.unwrap_or(host))))
                .unwrap_or_else(|| format!("{base}/loggedout"));
            let response = Response::from_string("")
                .with_status_code(302)
                .with_header(Header::from_bytes("Set-Cookie", account::signed_out(https)).unwrap())
                .with_header(Header::from_bytes("Location", target).unwrap())
                .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
            req.respond(response)?;
            return Ok(());
        }
        (
            styled(db, include_str!("loggedout.html"))?,
            "text/html; charset=utf-8",
            200,
        )
    } else if req.method() == &Method::Post && account::route(web) {
        if header("x-slayarr") != Some("1") || !same_origin {
            forbidden()
        } else {
            let route = web.to_owned();
            let cookies = cookies.to_owned();
            let content_type = header("content-type").unwrap_or_default().to_owned();
            let who = visitor();
            let mut bytes = vec![];
            req.as_reader().take(8193).read_to_end(&mut bytes)?;
            let result = account::form(&content_type, &bytes).and_then(|fields| {
                account::process(db, &route, &fields, access, &cookies, https, &who)
            });
            match result {
                Ok((v, cookie)) => {
                    session = cookie;
                    (v.to_string(), "application/json", 200)
                }
                Err(e) => (
                    json!({"error":e.to_string()}).to_string(),
                    "application/json",
                    400,
                ),
            }
        }
    } else if req.method() == &Method::Get
        && (allowed || person)
        && let Some(leaf) = url.strip_prefix("/thumbnail/")
    {
        // Another website can't send the header, so it learns nothing and the browser may keep the image.
        if header("x-slayarr") != Some("1") || !same_origin {
            forbidden()
        } else if let Some((bytes, mime)) = covers::saved(db, leaf).unwrap_or_default() {
            let mut response = Response::from_data(bytes);
            for (name, value) in [("Content-Type", mime), ("Cache-Control", "private, max-age=86400"), ("X-Content-Type-Options", "nosniff")] {
                response.add_header(Header::from_bytes(name, value).unwrap());
            }
            return Ok(req.respond(response)?);
        } else {
            // The page asks for it in turn.
            return Ok(req.respond(Response::empty(204).with_header(Header::from_bytes("Cache-Control", "no-store").unwrap()))?);
        }
    } else if url == "/initialize.json" && req.method() == &Method::Get {
        if !same_origin {
            forbidden()
        } else if person {
            closed()
        } else if !allowed {
            (account::welcome(db)?.to_string(), "application/json", 401)
        } else {
            let init = json!({"appName":"Slayarr","instanceName":preferences::text(db,"instance_name")?,"signedIn":account::guarded(db)?,"version":env!("CARGO_PKG_VERSION"),"urlBase":base,"isProduction":false,"preferences":preferences::overview(db)?,"apiVersions":{"sonarr":["v3","v5"],"radarr":["v3"],"prowlarr":["v1"]}});
            (init.to_string(), "application/json", 200)
        }
    } else if req.method() == &Method::Get
        && matches!(
            web,
            "favicon.ico" | "sword.ico" | "apple-touch-icon.png" | "sword.png"
        )
    {
        // Browsers ask for these by name, so each name gives the icon of the chosen theme.
        let villain = preferences::text(db, "style")? == "villain";
        let (data, mime): (&[u8], &str) = match (web, villain) {
            ("apple-touch-icon.png", false) => (include_bytes!("hero-touch-icon.png"), "image/png"),
            ("apple-touch-icon.png", true) => (include_bytes!("villain-touch-icon.png"), "image/png"),
            ("sword.png", false) => (include_bytes!("hero.png"), "image/png"),
            ("sword.png", true) => (include_bytes!("villain.png"), "image/png"),
            (_, false) => (include_bytes!("hero.ico"), "image/x-icon"),
            (_, true) => (include_bytes!("villain.ico"), "image/x-icon"),
        };
        req.respond(
            Response::from_data(data)
                .with_header(Header::from_bytes("Content-Type", mime).unwrap())
                .with_header(Header::from_bytes("Cache-Control", "no-cache").unwrap())
                .with_header(Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap()),
        )?;
        return Ok(());
    } else if req.method() == &Method::Get && matches!(web, "tmdb.svg" | "content/tmdb.svg") {
        (include_str!("tmdb.svg").into(), "image/svg+xml", 200)
    } else if req.method() == &Method::Get
        && matches!(web, "villain.svg" | "sword.svg" | "content/sword.svg" | "content/logo.svg")
    {
        (include_str!("villain.svg").into(), "image/svg+xml", 200)
    } else if req.method() == &Method::Get && web == "hero.svg" {
        (include_str!("hero.svg").into(), "image/svg+xml", 200)
    } else if req.method() == &Method::Get && web == "content/style.css" {
        (
            include_str!("style.css").into(),
            "text/css; charset=utf-8",
            200,
        )
    } else if req.method() == &Method::Get && (web == "login" || ui_page(web)) {
        let own = person || web == "requests" || web.starts_with("requests/");
        (if own { portal(db)? } else { interface(db)? }, "text/html; charset=utf-8", 200)
    } else if matches!(req.method(), Method::Get | Method::Head) && url == "/ping" {
        (json!({"status":"OK"}).to_string(), "application/json", 200)
    } else if matches!(
        req.method(),
        Method::Head | Method::Get | Method::Put | Method::Post | Method::Delete
    ) && ["/sonarr/", "/radarr/", "/prowlarr/"]
        .iter()
        .any(|p| url.starts_with(p))
    {
        let key = catalog::option(db, "api_key")?;
        // As upstream, the first place that names a key decides.
        let query = url.split_once('?').map_or("", |q| q.1);
        let given = form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| !url.starts_with("/prowlarr/") && name.eq_ignore_ascii_case("apikey"))
            .map(|(_, value)| value.into_owned())
            .or_else(|| header("x-api-key").map(str::to_owned))
            .or_else(|| header("authorization").filter(|_| !url.starts_with("/prowlarr/")).map(|v| v.replace("Bearer ", "")))
            .unwrap_or_default();
        if key.is_empty() || !account::equal(given.as_bytes(), key.as_bytes()) || !same_origin {
            logs::trouble(db, &format!("Refused an API request from {} without a valid API key", visitor()));
            (
                json!({"error":"A configured API key is required"}).to_string(),
                "application/json",
                401,
            )
        } else if req.method() == &Method::Head {
            if matches!(
                url,
                "/sonarr/ping" | "/radarr/ping" | "/prowlarr/ping"
            ) {
                (String::new(), "application/json", 200)
            } else {
                (String::new(), "text/plain", 404)
            }
        } else if req.method() == &Method::Get
            && web.ends_with("/download")
            && url.starts_with("/prowlarr/")
        {
            match indexer::attachment(db, url) {
                Ok((bytes, mime, attachment)) => {
                    let mut response = Response::from_data(bytes);
                    for (name, value) in [
                        ("Content-Type", mime),
                        ("Content-Disposition", attachment),
                        ("Cache-Control", "no-store"),
                        ("X-Content-Type-Options", "nosniff"),
                    ] {
                        response.add_header(Header::from_bytes(name, value).unwrap());
                    }
                    req.respond(response)?;
                    return Ok(());
                }
                Err(_) => ("Release unavailable".into(), "text/plain", 404),
            }
        } else if req.method() == &Method::Get && (web.contains("/mediacover/") || url.get(..19).is_some_and(|p| p.eq_ignore_ascii_case("/radarr/MediaCover/") || p.eq_ignore_ascii_case("/sonarr/MediaCover/"))) {
            match covers::fetch(db, url) {
                Ok((bytes, mime)) => {
                    let mut response = Response::from_data(bytes);
                    for (name, value) in [
                        ("Content-Type", mime),
                        ("X-Content-Type-Options", "nosniff"),
                        ("Cache-Control", "private, max-age=300"),
                        ("Vary", "X-Api-Key"),
                    ] {
                        response.add_header(Header::from_bytes(name, value).unwrap());
                    }
                    req.respond(response)?;
                    return Ok(());
                }
                Err(_) => ("Artwork unavailable".into(), "text/plain", 404),
            }
        } else if req.method() != &Method::Get {
            if catalog::option(db, "api_write")? != "1" {
                (
                    json!({"error":"Write access is disabled"}).to_string(),
                    "application/json",
                    403,
                )
            } else {
                let upload = req.method() == &Method::Post && maintenance::upload_route(url);
                let content = if upload {
                    header("content-type").unwrap_or_default().to_owned()
                } else {
                    String::new()
                };
                let limit = if upload {
                    maintenance::MAX_UPLOAD + 16384
                } else {
                    LARGEST
                };
                let agent = header("user-agent").map(str::to_owned);
                let mut data = vec![];
                req.as_reader().take(limit + 1).read_to_end(&mut data)?;
                let result = if data.len() as u64 > limit {
                    Err(anyhow::anyhow!("Too large"))
                } else if upload {
                    maintenance::payload(&data, &content)
                        .and_then(|bytes| {
                            // A backup of the originals is taken in at once.
                            if migrate::is(bytes) {
                                migrate::run(db, bytes, &Fields::new())?;
                                return Ok(false);
                            }
                            maintenance::upload(db, bytes).map(|_| true)
                        })
                        .map(|restart| (json!({"restartRequired":restart}), 200))
                } else {
                    let numbered = app_of(url).filter(|_| contains(&data, b"anguage"));
                    let translated = numbered.map(|tv| -> Result<Vec<u8>> {
                        let mut body = serde_json::from_slice(&data)?;
                        languages::inward(&mut body, tv)?;
                        Ok(body.to_string().into_bytes())
                    });
                    let command = req.method() == &Method::Post && ui_path(url).ends_with("/command");
                    let translated = if command { Some(commands::signed(&data, agent.as_deref())) } else { translated };
                    match translated.transpose() {
                        Ok(changed) => integration::write(db, req.method(), url, changed.as_ref().unwrap_or(&data)),
                        Err(e) => Err(e),
                    }
                    .map(|(v, status)| match app_of(url) {
                        Some(tv) => (languages::outward(v, tv), status),
                        None => (v, status),
                    })
                };
                if let Err(e) = &result {
                    logs::request(db, &format!("{} {}", req.method(), url.split('?').next().unwrap_or_default()), e, false);
                }
                match result {
                    Ok((v, status)) => (
                        if v.is_null() && !ui_path(url).contains("/action/") {
                            String::new()
                        } else {
                            v.to_string()
                        },
                        "application/json",
                        status,
                    ),
                    // The web page manages indexers through these routes and reads its own errors.
                    Err(e) if url.starts_with("/prowlarr/") => (
                        json!({"error":e.to_string()}).to_string(),
                        "application/json",
                        e.downcast_ref::<Status>().map_or(400, |s| s.0),
                    ),
                    Err(e) => {
                        let (code, body) = system::problem(&e, false);
                        (body.to_string(), "application/json", code)
                    }
                }
            }
        } else if req
            .url()
            .split('?')
            .next()
            .unwrap_or("")
            .contains("/log/file/")
            && !req
                .url()
                .split('?')
                .next()
                .unwrap_or_default()
                .trim_end_matches('/')
                .ends_with("/log/file/update")
        {
            match logs::download(db, url) {
                Ok(text) => (text, "text/plain; charset=utf-8", 200),
                Err(e) => (
                    json!({"error":e.to_string()}).to_string(),
                    "application/json",
                    404,
                ),
            }
        } else if url.split('?').next().unwrap_or("").ends_with(".ics") {
            match integration::calendar(db, url) {
                Ok(v) => (v, "text/calendar; charset=utf-8", 200),
                Err(e) => (
                    json!({"error":e.to_string()}).to_string(),
                    "application/json",
                    400,
                ),
            }
        } else if let Some(id) = req
            .url()
            .split('?')
            .next()
            .and_then(|p| p.strip_prefix("/prowlarr/"))
            .and_then(|s| {
                s.strip_suffix("/api")
                    .or_else(|| s.strip_prefix("api/v1/indexer/")?.strip_suffix("/newznab"))
            })
            .and_then(|s| s.parse::<i64>().ok())
        {
            match indexer::proxy(db, id, url.split_once('?').map(|p| p.1).unwrap_or("")) {
                Ok(raw) => (raw, "application/xml; charset=utf-8", 200),
                Err(e) => (
                    json!({"error":e.to_string()}).to_string(),
                    "application/json",
                    400,
                ),
            }
        } else {
            let found = compat::read(db, url);
            if let Err(e) = &found {
                logs::request(db, &format!("GET {}", url.split('?').next().unwrap_or_default()), e, true);
            }
            match found {
                Ok(Value::String(text))
                    if req
                        .url()
                        .split('?')
                        .next()
                        .unwrap_or_default()
                        .trim_end_matches('/')
                        .ends_with("/system/routes") =>
                {
                    (text, "text/plain; charset=utf-8", 200)
                }
                Ok(value) => {
                    let value = match app_of(url) {
                        Some(tv) => languages::outward(value, tv),
                        None => value,
                    };
                    (value.to_string(), "application/json", 200)
                }
                Err(e) if url.starts_with("/prowlarr/") => (json!({"error":e.to_string()}).to_string(), "application/json", 404),
                Err(e) => {
                    let (code, body) = system::problem(&e, true);
                    (body.to_string(), "application/json", code)
                }
            }
        }
    } else if url.starts_with("/backup-file/") && header("sec-fetch-site").is_some_and(|s| !matches!(s, "same-origin" | "none")) {
        // A link on another website.
        forbidden()
    } else if req.method() == &Method::Get && allowed && let Some(name) = url.strip_prefix("/backup-file/") {
        let Ok(file) = maintenance::file(name) else {
            return Ok(req.respond(Response::from_string("Unknown backup").with_status_code(404))?);
        };
        let mut response = Response::from_file(file);
        for (key, value) in [
            ("Content-Type", "application/vnd.sqlite3".to_owned()),
            ("Content-Disposition", format!("attachment; filename=\"{name}\"")),
            ("Cache-Control", "no-store".into()),
            ("X-Content-Type-Options", "nosniff".into()),
        ] {
            response.add_header(Header::from_bytes(key, value).unwrap());
        }
        return Ok(req.respond(response)?);
    } else if req.method() == &Method::Post
        && access != account::Access::Nobody
        && let Some(route) = url.strip_prefix("/portal/")
    {
        if header("x-slayarr") != Some("1") || !same_origin {
            forbidden()
        } else {
            let (route, cookies) = (route.to_owned(), cookies.to_owned());
            let mut data = vec![];
            req.as_reader().take(16385).read_to_end(&mut data)?;
            let result = if data.len() > 16384 {
                Err(anyhow::anyhow!("Too large"))
            } else {
                let fields = form_urlencoded::parse(&data).into_owned().collect();
                requests::portal(db, access, &route, &fields, &cookies)
            };
            if let Err(e) = &result {
                logs::request(db, &format!("the request page's {route}"), e, false);
            }
            match result {
                Ok(v) => (v.to_string(), "application/json", 200),
                Err(e) => {
                    let text = outbound::patience(&e).map_or_else(|| e.to_string(), |(text, _)| text);
                    (json!({"error":text}).to_string(), "application/json", 400)
                }
            }
        }
    } else if req.method() == &Method::Post && person && !url.starts_with("/thumbnail/") {
        closed()
    } else if !allowed && !person && (req.method() == &Method::Post || url.starts_with("/backup-file/")) {
        (account::welcome(db)?.to_string(), "application/json", 401)
    } else if req.method() == &Method::Post && header("x-slayarr") == Some("1") && same_origin {
        let picture = match (url.strip_prefix("/thumbnail/"), url.strip_prefix("/backdrop/")) {
            (Some(leaf), _) => Some(covers::thumbnail(db, leaf)),
            (_, Some(title)) => Some(covers::backdrop(db, title)),
            _ => None,
        };
        if let Some(image) = picture {
            let image = image.ok();
            if let Some((bytes, mime)) = image {
                req.respond(
                    Response::from_data(bytes)
                        .with_header(Header::from_bytes("Content-Type", mime).unwrap())
                        .with_header(
                            Header::from_bytes("Cache-Control", "private, no-store").unwrap(),
                        )
                        .with_header(
                            Header::from_bytes("X-Content-Type-Options", "nosniff").unwrap(),
                        ),
                )?;
            } else {
                let seconds = outbound::remaining().unwrap_or(60);
                req.respond(
                    Response::from_string("Poster unavailable")
                        .with_status_code(if seconds > 0 { 429 } else { 404 })
                        .with_header(
                            Header::from_bytes("Retry-After", seconds.to_string()).unwrap(),
                        ),
                )?;
            }
            return Ok(());
        }
        let mut data = vec![];
        let browser = (url == "/save-person" || url == "/link-accounts").then(|| cookies.to_owned());
        let incoming = url.strip_prefix("/import-backup").map(|q| q.trim_start_matches('?').to_owned());
        let restoring = url == "/restore-file";
        let limit = if incoming.is_some() || restoring {
            maintenance::MAX_UPLOAD
        } else {
            LARGEST
        };
        req.as_reader().take(limit + 1).read_to_end(&mut data)?;
        let mut fields: Fields = form_urlencoded::parse(incoming.as_ref().map_or(&data, |q| q.as_bytes())).into_owned().collect();
        if let Some(browser) = browser {
            fields.insert(requests::BROWSER.into(), browser);
        }
        let result = if data.len() as u64 > limit {
            Err(anyhow::anyhow!("Too large"))
        } else if restoring {
            maintenance::restore_file(db, &data).map(|()| json!({"message":"Restarting with the backup"}))
        } else if incoming.is_some() {
            migrate::run(db, &data, &fields)
        } else if url == "/library-index" {
            let get = |k: &str| fields.get(k).map_or("", |s: &String| s.trim());
            overview::library(db, get("kind"), get("overview") == "1").map(|text| {
                ready = Some(text);
                Value::Null
            })
        } else {
            api(db, url.trim_start_matches('/'), &fields)
        };
        if let Err(e) = &result {
            // The page reaches both APIs through one address, which says nothing.
            let get = |k: &str| fields.get(k).map_or("", String::as_str);
            let (what, reading) = match url {
                "/call" => (format!("{} {}", get("method"), get("path")), get("method") == "GET"),
                _ => (url.split('?').next().unwrap_or_default().trim_start_matches('/').to_owned(), false),
            };
            logs::request(db, &what, e, reading);
        }
        match result {
            Ok(v) => (ready.as_ref().map_or_else(|| v.to_string(), |(text, _)| text.to_string()), "application/json", 200),
            Err(e) => (
                json!({"error":e.to_string()}).to_string(),
                "application/json",
                400,
            ),
        }
    } else {
        forbidden()
    };
    let policy = mime.starts_with("text/html").then(|| server::policy(&body));
    // Short answers gain nothing.
    let packed = match ready {
        _ if body.len() < 1400 || !takes_gzip(&req) => None,
        Some((_, packed)) => Some(packed.to_vec()),
        None => Some(compressed(body.as_bytes())?),
    };
    let zipped = packed.is_some();
    let mut resp = Response::from_data(packed.unwrap_or_else(|| body.into_bytes())).with_status_code(status);
    if zipped {
        for (k, v) in [("Content-Encoding", "gzip"), ("Vary", "Accept-Encoding")] {
            resp.add_header(Header::from_bytes(k, v).map_err(|()| anyhow::anyhow!("Invalid header"))?);
        }
    }
    for (k, v) in [("Content-Type", mime), ("Cache-Control", "no-store")] {
        resp.add_header(Header::from_bytes(k, v).unwrap())
    }
    if let Some(policy) = policy {
        resp.add_header(policy)
    }
    if let Some(cookie) = session {
        resp.add_header(Header::from_bytes("Set-Cookie", cookie).unwrap())
    }
    req.respond(resp)?;
    Ok(())
}
/// Compressed lightly: a harder compression takes longer than it saves on a home network.
pub fn compressed(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut out = flate2::write::GzEncoder::new(vec![], flate2::Compression::new(4));
    out.write_all(data)?;
    Ok(out.finish()?)
}
/// Whether the one asking can read gzip.
fn takes_gzip(req: &server::Request) -> bool {
    req.headers().iter().filter(|h| h.field.equiv("Accept-Encoding")).flat_map(|h| h.value.as_str().split(',')).any(|offer| {
        let mut parts = offer.split(';').map(str::trim);
        parts.next().is_some_and(|name| name.eq_ignore_ascii_case("gzip")) && parts.all(|p| p.replace(' ', "").strip_prefix("q=").is_none_or(|q| q.parse::<f32>().is_ok_and(|q| q > 0.0)))
    })
}
fn main() -> Result<()> {
    system::started();
    let cli: Vec<String> = std::env::args().skip(1).collect();
    if cli
        .first()
        .is_some_and(|s| !matches!(s.as_str(), "bench" | "restore" | "--bind" | "--port"))
    {
        return controls_client::start(&cli);
    }
    if std::env::args().nth(1).as_deref() == Some("bench") {
        std::fs::create_dir_all("work")?;
        return library::bench();
    }
    let mut bind = std::env::var("SLAYARR_BIND")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "127.0.0.1".into());
    let mut port = std::env::var("SLAYARR_PORT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.parse::<u16>())
        .transpose()?
        .unwrap_or(7879);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--port" => {
                port = args
                    .get(idx + 1)
                    .context("Provide a port")?
                    .parse::<u16>()?;
                idx += 2;
            }
            "--bind" => {
                bind = args.get(idx + 1).context("Provide a bind address")?.clone();
                idx += 2;
            }
            _ => idx += 1,
        }
    }
    identity::validate_configuration()?;
    account::listening(&bind);
    let server = std::sync::Arc::new(server::Server::open(&bind, port).context("Cannot bind web interface")?);
    let _ = PORT.set(server.address().port());
    std::fs::create_dir_all("media")?;
    let restoring = std::env::args().nth(1).as_deref() == Some("restore");
    let mut greeter = (!restoring).then(|| starting::Greeter::start(&server));
    let mut init = open()?;
    if std::env::args().nth(1).as_deref() == Some("restore") {
        let name = std::env::args()
            .nth(2)
            .context("Specify a Slayarr backup filename")?;
        println!("{}", maintenance::restore(&mut init, &name)?);
        return Ok(());
    }
    let old: i64 = init.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        old <= upgrade::VERSION,
        "Database belongs to a newer version of Slayarr"
    );
    if (1..upgrade::VERSION).contains(&old) {
        let file = format!(
            "pre-schema6-{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis()
        );
        init.execute("VACUUM INTO ?", [&file])?;
        println!("Saved database backup {file}");
    }
    init.execute_batch("PRAGMA journal_mode=WAL")?;
    {
        let tx = init.transaction()?;
        let new = upgrade::unused(&tx)?;
        upgrade::install(&tx)?;
        subjects::upgraded(&tx)?;
        if new {
            upgrade::begin(&tx)?;
        }
        logs::record_version(&tx, old, env!("CARGO_PKG_VERSION"))?;
        tmdb::expire(&tx)?;
        tx.commit()?;
    }
    if (1..upgrade::VERSION).contains(&old) {
        maintenance::prune(&init, "pre-")?;
    }
    init.execute(
        "UPDATE transfers SET status='Unconfirmed' WHERE status='Sending'",
        [],
    )?;
    requests::reopen(&init)?;
    {
        let tx = writing(&init)?;
        roots::settle(&tx)?;
        account::convert(&tx)?;
        tx.commit()?;
    }
    account::announce(&init)?;
    catalog::index_episodes(&init)?;
    outbound::configure(&init)?;
    let _ = BASE.set(preferences::url_base(&init)?);
    if let Err(e) = covers::sweep(&init) {
        logs::trouble(&init, &format!("Artwork cleanup failed. {e}"));
    }
    let console = catalog::option(&init, "console_level")?;
    logs::add(&init, &format!("Started Slayarr {}", env!("CARGO_PKG_VERSION")))?;
    drop(init);
    let handler = stop_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    unsafe {
        libc::signal(libc::SIGTERM, handler);
        libc::signal(libc::SIGINT, handler);
    }
    loop {
        let command_worker = commands::start()?;
        let scheduler = automation::start()?;
        let messenger = connections::start()?;
        let teller = live::start()?;
        let keeper = subjects::start()?;
        let viewer = nudity::start()?;
        let mut workers = vec![];
        let kept = greeter.take().map(starting::Greeter::finish).unwrap_or_default();
        let kept = std::sync::Arc::new(std::sync::Mutex::new(kept));
        if matches!(console.as_str(), "" | "info" | "debug" | "trace") {
            println!("Slayarr http://{}", server.address());
        }
        for _ in 0..6 {
            let kept = kept.clone();
            let s = server.clone();
            let host = s.address().to_string();
            let mut db = open()?;
            workers.push(std::thread::spawn(move || {
                while running() {
                    let waiting = kept.lock().ok().and_then(|mut k| k.pop());
                    let Some(r) = waiting.or_else(|| s.recv_timeout(Duration::from_millis(250))) else { continue };
                    if !running() {
                        let _ = r.respond(Response::empty(503));
                        break;
                    }
                    let start = std::time::Instant::now();
                    let outcome = handle_at(r, &mut db, &host);
                    let level = catalog::option(&db, "console_level").unwrap_or_default();
                    if matches!(level.as_str(), "trace" | "debug") {
                        eprintln!("Request finished in {} ms", start.elapsed().as_millis());
                    }
                    if let Err(e) = outcome {
                        if !e.is::<std::io::Error>() {
                            logs::trouble(&db, &format!("A request failed. {e:#}"));
                        } else if !matches!(level.as_str(), "off" | "fatal") {
                            // A visitor who went away is nothing for the log.
                            eprintln!("{}", logs::redact(&e.to_string()))
                        }
                    }
                }
            }));
        }
        while running() {
            if scheduler.is_finished()
                || messenger.is_finished()
                || teller.is_finished()
                || keeper.is_finished()
                || viewer.is_finished()
                || command_worker.is_finished()
                || workers.iter().any(|w| w.is_finished())
            {
                let _ = request_stop(STOP);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        scheduler.thread().unpark();
        messenger.thread().unpark();
        commands::wake();
        workers.push(command_worker);
        workers.push(scheduler);
        workers.push(messenger);
        workers.push(teller);
        workers.push(keeper);
        viewer.thread().unpark();
        workers.push(viewer);
        let mut failed = false;
        for worker in workers {
            if worker.join().is_err() {
                failed = true;
            }
        }
        ensure!(!failed, "Worker failed during service shutdown");
        if LIFECYCLE.load(Ordering::Acquire) == STOP {
            server.settle();
            logs::add(&open()?, "Slayarr stopped")?;
            return Ok(());
        }
        greeter = Some(starting::Greeter::start(&server));
        let mut db = open()?;
        identity::clear()?;
        account::clear()?;
        household::clear()?;
        maintenance::apply_pending(&mut db)?;
        account::announce(&db)?;
        db.execute(
            "UPDATE transfers SET status='Unconfirmed' WHERE status='Sending'",
            [],
        )?;
        db.execute(
            "INSERT INTO events(note) VALUES('Service workers restarted')",
            [],
        )?;
        drop(db);
        // A stop signal that arrived during the restart still counts.
        overview::forget();
        let _ = LIFECYCLE.compare_exchange(RELOAD, ACTIVE, Ordering::AcqRel, Ordering::Acquire);
    }
}
#[cfg(test)]
mod tests;

fn http_command() -> Command {
    process("curl")
}
/// A helper program, without the service's own secrets.
fn process(program: &str) -> Command {
    let mut cmd = Command::new(program);
    for key in [
        "SLAYARR_CONTROL_KEY",
        "SLAYARR_ACCESS_TOKEN",
        "SLAYARR_USERNAME",
        "SLAYARR_OIDC_ISSUER",
        "SLAYARR_OIDC_AUTHORIZATION_URL",
        "SLAYARR_OIDC_TOKEN_URL",
        "SLAYARR_OIDC_CLIENT_ID",
        "SLAYARR_OIDC_CLIENT_SECRET",
        "SLAYARR_OIDC_SUBJECT",
        "SLAYARR_OIDC_AUTHORITY",
        "SLAYARR_OIDC_USER",
        "SLAYARR_OIDC_SCOPES",
        "SLAYARR_OIDC_PROVIDER_NAME",
    ] {
        cmd.env_remove(key);
    }
    cmd
}

#[test]
fn http_process_does_not_inherit_sign_in_credentials() {
    let cmd = http_command();
    for key in ["SLAYARR_ACCESS_TOKEN", "SLAYARR_OIDC_CLIENT_SECRET"] {
        assert!(
            cmd.get_envs()
                .any(|(name, value)| name == key && value.is_none())
        );
    }
}
#[test]
fn addresses_behind_a_path() {
    for (url, base, inside) in [
        ("/ping", "", Some("/ping")),
        ("/tv/ping?x=1", "/tv", Some("/ping?x=1")),
        ("/TV", "/tv", Some("/")),
        ("/tv?x=1", "/tv", Some("?x=1")),
        ("/tvs/ping", "/tv", None),
        ("/ping", "/tv", None),
        ("/é", "/tv", None),
    ] {
        assert_eq!(within(url, base), inside, "{url}");
    }
}
