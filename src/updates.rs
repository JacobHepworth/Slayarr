//! Released versions of Slayarr, read from GitHub. Installing one stays outside the application,
//! as upstream leaves it to Docker.
use super::*;
use rusqlite::OptionalExtension;

const RELEASES: &str = "https://api.github.com/repos/JacobHepworth/Slayarr/releases?per_page=30";
/// As upstream repeats its check.
const AGAIN: i64 = 6 * 3600;

/// The numbers of a version such as v1.2.3. Names that are no version give nothing.
fn numbers(text: &str) -> Option<Vec<u64>> {
    let mut parts = text.trim().trim_start_matches(['v', 'V']).split('-').next()?.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<_>>>()?;
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}
/// What the notes of a release say is new or fixed. Upstream marks each line the same way.
fn changes(notes: &str) -> Value {
    let (mut new, mut fixed, mut fixes) = (vec![], vec![], false);
    for line in notes.lines().map(str::trim) {
        if let Some(heading) = line.strip_prefix('#') {
            fixes = heading.to_lowercase().contains("fix");
            continue;
        }
        let Some(text) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) else { continue };
        let marked = |mark: &str| text.get(..mark.len()).filter(|t| t.eq_ignore_ascii_case(mark)).map(|_| text[mark.len()..].trim());
        match (marked("New:"), marked("Fixed:")) {
            (Some(text), _) => new.push(text),
            (_, Some(text)) => fixed.push(text),
            _ if fixes => fixed.push(text.trim()),
            _ => new.push(text.trim()),
        }
    }
    json!({"new":new,"fixed":fixed})
}
fn state(db: &Connection, name: &str) -> Result<String> {
    Ok(db.prepare_cached("SELECT value FROM task_state WHERE name=?")?.query_row([name], |r| r.get(0)).optional()?.unwrap_or_default())
}
fn keep(db: &Connection, name: &str, value: &str) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO task_state(name,value) VALUES(?,?)", [name, value])?;
    Ok(())
}
fn fetch(db: &Connection) -> Result<Value> {
    let reply = http::Request::get(RELEASES).header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28").https_only().send()?;
    // Nothing is published, or not for everybody.
    if reply.status == 404 {
        // GitHub asks not to repeat this often, so the next look is a day away.
        db.execute("UPDATE task_state SET value=unixepoch()+? WHERE name='releases_looked'", [86400 - AGAIN])?;
        return Ok(json!([]));
    }
    ensure!(reply.good(), "GitHub answered with HTTP {}", reply.status);
    let all = reply.json()?;
    let all = all.as_array().context("GitHub sent an unexpected list of releases")?;
    let text = |r: &Value, key: &str| r[key].as_str().unwrap_or_default().to_owned();
    Ok(all
        .iter()
        .filter(|r| r["draft"] != true && numbers(&text(r, "tag_name")).is_some())
        .map(|r| {
            let page = text(r, "html_url");
            json!({"version":text(r, "tag_name").trim_start_matches(['v', 'V']),"early":r["prerelease"] == true,"released":text(r, "published_at"),
                "url":if page.starts_with("https://github.com/") { page } else { String::new() },"changes":changes(&text(r, "body"))})
        })
        .collect())
}
/// Look for releases now.
pub fn check(db: &Connection) -> Result<String> {
    keep(db, "releases_looked", &db.query_row("SELECT unixepoch()", [], |r| r.get::<_, i64>(0))?.to_string())?;
    match fetch(db) {
        Ok(found) => {
            keep(db, "releases", &found.to_string())?;
            keep(db, "releases_error", "")?;
            live::note(db, "health", 0, "sync")?;
            Ok(newest(db)?.map_or_else(|| "No newer version is available".into(), |v| format!("Version {v} is available")))
        }
        Err(e) => {
            keep(db, "releases_error", &logs::redact(&e.to_string()))?;
            Err(e)
        }
    }
}
/// The same as part of the schedule. A failure is shown beside the versions and tried again later.
pub fn due(db: &Connection) -> Result<bool> {
    let looked = state(db, "releases_looked")?.parse().unwrap_or(0);
    let wait: bool = db.query_row("SELECT ?>unixepoch()-?", [looked, AGAIN], |r| r.get(0))?;
    if !wait {
        if let Err(e) = check(db) {
            logs::trouble(db, &format!("Looking for a new version failed. {e}"));
        }
    }
    Ok(!wait)
}
/// Releases of the chosen channel, newest first. Only the main one leaves out early versions, once there is another.
fn releases(db: &Connection) -> Result<Vec<Value>> {
    let branch = catalog::option(db, "update_branch")?;
    let main = matches!(branch.as_str(), "" | "main" | "master");
    let mut all: Vec<Value> = serde_json::from_str(&state(db, "releases")?).unwrap_or_default();
    if main && all.iter().any(|r| r["early"] != true) {
        all.retain(|r| r["early"] != true);
    }
    all.sort_by_cached_key(|r| std::cmp::Reverse(numbers(r["version"].as_str().unwrap_or_default())));
    Ok(all)
}
const OWN: &str = env!("CARGO_PKG_VERSION");
fn newest(db: &Connection) -> Result<Option<String>> {
    Ok(releases(db)?.first().and_then(|r| r["version"].as_str()).filter(|v| numbers(v) > numbers(OWN)).map(str::to_owned))
}
/// A newer version, once the installed one is two weeks old. Upstream gives it as much time.
pub fn overdue(db: &Connection) -> Result<Option<String>> {
    let Some(newest) = newest(db)? else { return Ok(None) };
    let all = releases(db)?;
    let own = all.iter().find(|r| numbers(r["version"].as_str().unwrap_or_default()) == numbers(OWN)).and_then(|r| r["released"].as_str());
    let old: bool = db.query_row("SELECT coalesce(julianday(coalesce(?,(SELECT min(observed) FROM version_history WHERE version=?)))<julianday('now','-14 days'),0)", params![own, OWN], |r| r.get(0))?;
    Ok(old.then_some(newest))
}
/// Released versions and those that ran here, as the update API shows them.
pub fn list(db: &Connection) -> Result<Value> {
    let branch = catalog::option(db, "update_branch")?;
    let branch = if branch.is_empty() { "main" } else { &branch };
    let history = logs::versions(db)?;
    let history = history.as_array().cloned().unwrap_or_default();
    let same = |a: &Value, b: &Value| numbers(a["version"].as_str().unwrap_or_default()) == numbers(b["version"].as_str().unwrap_or_default());
    let all = releases(db)?;
    if all.is_empty() {
        return Ok(json!(history));
    }
    let mut out: Vec<Value> = all
        .iter()
        .map(|r| {
            // The first time it ran here.
            let ran = history.iter().rfind(|h| same(h, r)).map_or(Value::Null, |h| h["installedOn"].clone());
            json!({"version":r["version"],"branch":branch,"releaseDate":r["released"],"fileName":"","url":r["url"],"installed":false,"installedOn":ran,"installable":false,"latest":false,"changes":r["changes"],"hash":""})
        })
        .collect();
    // A version that was never released is listed only once, too.
    for h in &history {
        if !out.iter().any(|o| same(o, h)) {
            out.push(h.clone());
        }
    }
    out.sort_by_cached_key(|r| std::cmp::Reverse(numbers(r["version"].as_str().unwrap_or_default())));
    for (n, row) in out.iter_mut().enumerate() {
        let version = numbers(row["version"].as_str().unwrap_or_default());
        row["id"] = json!(n + 1);
        row["installed"] = json!(version == numbers(OWN));
        row["latest"] = json!(n == 0);
        row["installable"] = json!(n == 0 && version > numbers(OWN));
        if row["installedOn"].is_null() {
            row.as_object_mut().context("Invalid version")?.remove("installedOn");
        }
    }
    Ok(json!(out))
}
/// For the web page.
pub fn page(db: &Connection) -> Result<Value> {
    Ok(json!({"versions":list(db)?,"error":state(db, "releases_error")?}))
}

#[test]
fn versions_and_release_notes() {
    assert!(numbers("v0.10.0") > numbers("0.9.3"));
    assert_eq!(numbers("1.2"), numbers("v1.2.0"));
    assert_eq!(numbers("nightly"), None);
    assert_eq!(changes("Hello\n- New: One\n* Fixed: Two\n- Three\n## Fixes\n- Four"), json!({"new":["One","Three"],"fixed":["Two","Four"]}));
}
