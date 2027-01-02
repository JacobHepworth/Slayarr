//! Indexers as the web page shows them: one entry for all three parts, with what films and series do with it.
use super::*;
use rusqlite::OptionalExtension;

/// The parts as (target, API name, page name).
const PARTS: [(i64, &str, &str); 2] = [(2, "radarr", "movie"), (1, "sonarr", "series")];
const MODES: [&str; 3] = ["rss", "automatic", "interactive"];

/// Switch one use of an indexer for one library. What was off for both stays off for the other.
pub fn switch(db: &Connection, target: i64, id: i64, mode: &str, on: bool) -> Result<()> {
    ensure!(MODES.contains(&mode), "Unknown mode");
    if on {
        let raised = db.execute(&format!("UPDATE indexer_policy SET {mode}=1 WHERE {mode}=0 AND source=(SELECT label FROM api_ids WHERE domain='indexer' AND id=?)"), [id])?;
        if raised == 1 {
            db.execute(&format!("INSERT INTO library_sources(target,source,{mode}) VALUES(?,?,0) ON CONFLICT(target,source) DO UPDATE SET {mode}=0"), [3 - target, id])?;
        }
    }
    db.execute(&format!("INSERT INTO library_sources(target,source,{mode}) VALUES(?,?,?) ON CONFLICT(target,source) DO UPDATE SET {mode}=excluded.{mode}"), params![target, id, on])?;
    Ok(())
}
/// What one library does with an indexer, whether or not the indexer is switched on.
fn part(db: &Connection, target: i64, id: i64, name: &str) -> Result<Value> {
    let mut row = db.query_row(
        "SELECT t.enabled=1 AND t.removed=0,
          coalesce(l.hidden,0)=0 AND (t.all_sources=1 OR EXISTS(SELECT 1 FROM target_selection s WHERE s.target=t.id AND s.source=p.id)),
          p.rss AND coalesce(l.rss,1),p.automatic AND coalesce(l.automatic,1),p.interactive AND coalesce(l.interactive,1),coalesce(l.priority,p.priority),
          coalesce((SELECT group_concat(a.label,', ') FROM source_tags g,json_each(g.tags) j JOIN api_ids a ON a.id=j.value AND a.domain='tag' WHERE g.target=t.id AND g.source=p.name),'')
         FROM targets t CROSS JOIN effective_sources p LEFT JOIN library_sources l ON l.source=p.id AND l.target=t.id WHERE t.id=? AND p.name=?",
        params![target, name],
        |r| Ok(json!({"offered":r.get::<_, bool>(0)?,"used":r.get::<_, bool>(1)?,"rss":r.get::<_, bool>(2)?,"automatic":r.get::<_, bool>(3)?,"interactive":r.get::<_, bool>(4)?,"priority":r.get::<_, i64>(5)?,"tags":r.get::<_, String>(6)?})),
    )?;
    if target == 1 {
        row["season"] = json!(db.query_row("SELECT coalesce((SELECT days FROM season_only WHERE source=?),0)", [id], |r| r.get::<_, i64>(0))?);
        row["searches"] = json!(db.query_row("SELECT coalesce((SELECT most FROM episode_limits WHERE source=?),0)", [id], |r| r.get::<_, i64>(0))?);
    }
    Ok(row)
}
fn rows(db: &Connection) -> Result<Value> {
    let mut rows = catalog::json_rows(
        db,
        "SELECT json_object('id',a.id,'title',p.name,'enabled',json(iif(p.enabled,'true','false')),'profile',coalesce((SELECT profile FROM sync_assignment WHERE source=p.name),0),'cats',coalesce(i.cats,''),'ratio',g.ratio,'minutes',g.minutes,'retry',iif(i.retry_after>unixepoch(),datetime(i.retry_after,'unixepoch'),null),'calls',coalesce(m.calls,0),'ok',m.last_ok,'client',coalesce((SELECT client FROM routes WHERE provider=p.name),''))
         FROM providers p JOIN api_ids a ON a.domain='indexer' AND a.label=p.name LEFT JOIN indexer_policy i ON i.source=p.name LEFT JOIN seed_goals g ON g.source=p.name LEFT JOIN metrics m ON m.provider=p.name ORDER BY p.name COLLATE NOCASE",
    )?;
    for row in rows.as_array_mut().into_iter().flatten() {
        let (id, name) = (row["id"].as_i64().unwrap_or(0), row["title"].as_str().unwrap_or_default().to_owned());
        row["limits"] = limits::shown(db, id)?;
        for (target, _, key) in PARTS {
            row[key] = part(db, target, id, &name)?;
        }
        if let Some(s) = trackers::settings(db, &name)? {
            let shown = s.describe();
            for key in ["implementation", "implementationName", "protocol", "supportsSearch", "fields"] {
                row[key] = shown[key].clone();
            }
            // Settings of this kind are for one library.
            row["own"] = json!(if s.tv { "series" } else { "movie" });
            row["both"] = json!(s.kind.offered(!s.tv));
        } else if let Some((kind, settings)) = site::setup(db, &name)? {
            row["kind"] = json!(kind);
            row["protocol"] = json!("torrent");
            // Its definition may be missing or unreadable.
            match site::known(db, &kind) {
                Ok(about) => {
                    row["implementationName"] = about["name"].clone();
                    row["notes"] = about["description"].clone();
                    row["fields"] = json!(site::shown(&about, &settings));
                }
                Err(e) => row["broken"] = json!(e.to_string()),
            }
        } else {
            row["implementationName"] = json!("Newznab / Torznab");
        }
    }
    Ok(rows)
}
fn boolean(v: &Value, key: &str) -> Result<bool> {
    v[key].as_bool().with_context(|| format!("Expected true or false for {key}"))
}
fn whole(v: &Value, key: &str, least: i64, most: i64, why: &'static str) -> Result<i64> {
    v[key].as_i64().filter(|n| (least..=most).contains(n)).context(why)
}
fn number_of(db: &Connection, name: &str) -> Result<i64> {
    Ok(db.query_row("SELECT id FROM effective_sources WHERE name=?", [name], |r| r.get(0))?)
}
/// The settings that belong to the type, which are all that a save has to try.
fn settings(db: &mut Connection, v: &Value, trial: providers::Trial) -> Result<i64> {
    let id = v["id"].as_i64();
    let name = v["name"].as_str().context("Give the source a name")?.trim();
    if v["implementation"].is_string() {
        let own = v["own"].as_str().context("Choose a type")?;
        let (_, app, key) = PARTS.into_iter().find(|p| p.2 == own).context("Choose a type")?;
        let mut body = json!({"name":name,"implementation":v["implementation"],"fields":v["fields"]});
        let (method, tail) = match id {
            Some(id) => {
                // An indexer that this library doesn't use can't be reached through its API.
                let used = part(db, if own == "series" { 1 } else { 2 }, id, &indexer::name_for(db, id)?)?;
                if used["used"] != true || used["offered"] != true || !boolean(v, "enabled")? {
                    let tx = writing(db)?;
                    indexer::rename(&tx, &indexer::name_for(&tx, id)?, name)?;
                    let kind = trackers::asked(v, own == "series")?.context("Unknown indexer type")?;
                    trackers::save(&tx, Some(id), kind, own == "series", &body)?;
                    tx.commit()?;
                    return Ok(id);
                }
                (Method::Put, vec![id.to_string()])
            }
            None => {
                for (mode, api) in MODES.into_iter().zip(["enableRss", "enableAutomaticSearch", "enableInteractiveSearch"]) {
                    body[api] = json!(boolean(v, "enabled")? && boolean(&v[key], "used")? && boolean(&v[key], mode)?);
                }
                (Method::Post, vec![])
            }
        };
        let tail: Vec<&str> = tail.iter().map(String::as_str).collect();
        return indexer::library_write(db, app, if own == "series" { "v5" } else { "v3" }, &method, &tail, &body, trial)?.0["id"].as_i64().context("Indexer was not saved");
    }
    let tx = writing(db)?;
    let old = id.map(|id| indexer::name_for(&tx, id)).transpose()?;
    match &old {
        Some(old) => indexer::rename(&tx, old, name)?,
        None => ensure!(!tx.prepare_cached("SELECT 1 FROM providers WHERE name=? COLLATE NOCASE")?.exists([name])?, "Should be unique"),
    }
    if let Some(kind) = v["kind"].as_str() {
        if !v["fields"].is_null() {
            let given = v["fields"].as_array().into_iter().flatten().filter_map(|f| Some((f["name"].as_str()?.to_owned(), f["value"].clone()))).collect::<serde_json::Map<_, _>>();
            site::save(&tx, name, kind, &Value::Object(given))?;
        }
    } else if let Some(url) = v["url"].as_str().map(str::trim).filter(|u| !u.is_empty()) {
        indexer::configure(&tx, name, url)?;
    } else {
        ensure!(old.is_some(), "Enter a name and HTTP(S) API endpoint");
    }
    let id = number_of(&tx, name)?;
    tx.commit()?;
    Ok(id)
}
fn save(db: &mut Connection, v: &Value, trial: providers::Trial) -> Result<Value> {
    // What a person can get wrong is checked before anything is written.
    let season = "Season search age must be greater than or equal to 0";
    for (_, _, key) in PARTS {
        if v[key].is_object() {
            whole(&v[key], "priority", 1, 50, "Priority must be between 1 and 50")?;
        }
    }
    if v["series"].is_object() {
        whole(&v["series"], "season", 0, 100_000, season)?;
        whole(&v["series"], "searches", 0, 100_000, "Single episode searches must be between 0 and 100000")?;
    }
    let cats = v["cats"].as_str().unwrap_or_default().split(',').map(str::trim).filter(|c| !c.is_empty()).map(|c| c.parse::<u32>().map(|n| n.to_string())).collect::<Result<Vec<_>, _>>().context("Use comma-separated category numbers")?.join(",");
    let goal = |key: &str| Some(&v[key]).filter(|n| !n.is_null() && *n != "");
    let ratio = goal("ratio").map(|n| n.as_f64().or_else(|| n.as_str()?.trim().parse().ok()).context("Enter a ratio such as 1.5")).transpose()?;
    let minutes = goal("minutes").map(|n| n.as_i64().or_else(|| n.as_str()?.trim().parse().ok()).context("Enter whole minutes")).transpose()?;
    let most = v["limits"].is_object().then(|| limits::read(&v["limits"])).transpose()?;
    let client = v["client"].as_str().unwrap_or_default();
    let id = settings(db, v, trial)?;
    let tx = writing(db)?;
    let name = indexer::name_for(&tx, id)?;
    tx.execute("UPDATE providers SET enabled=? WHERE name=?", params![boolean(v, "enabled")?, name])?;
    tx.execute("INSERT OR IGNORE INTO indexer_policy(source) VALUES(?)", [&name])?;
    if !v["implementation"].is_string() {
        // A new tracker keeps the categories it begins with, unless others are given.
        if v["id"].is_i64() || !cats.is_empty() {
            tx.execute("UPDATE indexer_policy SET cats=? WHERE source=?", [&cats, &name])?;
        }
        indexer::seed_goal(&tx, &name, ratio, minutes)?;
    }
    if let Some(most) = most {
        limits::save(&tx, id, most)?;
    }
    let profile = v["profile"].as_i64().unwrap_or(0);
    tx.execute("DELETE FROM sync_assignment WHERE source=?", [&name])?;
    ensure!(profile == 0 || tx.execute("INSERT INTO sync_assignment SELECT ?,id FROM sync_profiles WHERE id=?", params![name, profile])? == 1, "Unknown sync profile");
    let before = tx.query_row("SELECT client FROM routes WHERE provider=?", [&name], |r| r.get::<_, String>(0)).optional()?.unwrap_or_default();
    if before != client {
        ensure!(client.is_empty() || clients::known(&tx, client)? && !catalog::option(&tx, client)?.is_empty(), "Download Client does not exist");
        tx.execute("INSERT OR REPLACE INTO routes(provider,client) VALUES(?,?)", [&name, client])?;
        tx.execute("UPDATE automation_jobs SET client='' WHERE source=? AND submitted=0", [&name])?;
    }
    for (target, _, key) in PARTS {
        let given = &v[key];
        if !given.is_object() {
            continue;
        }
        let now = part(&tx, target, id, &name)?;
        let used = boolean(given, "used")?;
        if used != now["used"] {
            tx.execute("INSERT INTO library_sources(target,source,hidden) VALUES(?,?,?) ON CONFLICT(target,source) DO UPDATE SET hidden=excluded.hidden", params![target, id, !used])?;
            tx.execute(if used { "INSERT OR IGNORE INTO target_selection VALUES(?,?)" } else { "DELETE FROM target_selection WHERE target=? AND source=?" }, [target, id])?;
        }
        for mode in MODES {
            let on = boolean(given, mode)?;
            // A sync profile has its own switches, which come first.
            if on != now[mode] {
                switch(&tx, target, id, mode, on)?;
            }
        }
        if given["priority"] != now["priority"] {
            tx.execute("INSERT INTO library_sources(target,source,priority) VALUES(?,?,?) ON CONFLICT(target,source) DO UPDATE SET priority=excluded.priority", params![target, id, given["priority"].as_i64()])?;
        }
        if given["tags"] != now["tags"] {
            tx.execute("INSERT OR REPLACE INTO source_tags(target,source,tags) VALUES(?,?,?)", params![target, name, tags::typed(&tx, given["tags"].as_str().unwrap_or_default())?])?;
        }
        if target == 1 && given["season"] != now["season"] {
            tx.execute("INSERT OR REPLACE INTO season_only(source,days) VALUES(?,?)", params![id, given["season"].as_i64()])?;
        }
        if target == 1 && given["searches"] != now["searches"] {
            tx.execute("INSERT OR REPLACE INTO episode_limits(source,most) VALUES(?,?)", params![id, given["searches"].as_i64()])?;
        }
    }
    tx.commit()?;
    Ok(json!({"message":format!("Saved {name}")}))
}
pub fn page(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    if path == "indexer-rows" {
        return rows(db);
    }
    let v: Value = serde_json::from_str(f.get("body").map_or("", String::as_str))?;
    save(db, &v, providers::Trial::page(f, !v["id"].is_i64()))
}
