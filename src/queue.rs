//! Queue and blocklist actions. History IDs and job IDs occupy separate namespaces.
use super::*;
use client::Withdraw;

/// What removing an entry from the queue also does. With none of these it is only ignored.
#[derive(Default, Clone, Copy)]
struct Removal {
    withdraw: Option<Withdraw>,
    block: bool,
    skip_search: bool,
}
/// Version 3 lists a download once for each of its episodes. Each row has a number of its own from here on.
const ROWS: i64 = 1 << 30;
fn row_number(job: i64, mid: i64) -> i64 {
    (ROWS + (job.abs() * 1_000_003 + mid) % ROWS) * job.signum()
}
/// Asks for the downloads that belong to no title as well. Only the web page does.
pub const NAMELESS: &str = "slayarr.nameless";
/// The download, or the delayed release, that a row stands for.
pub fn job_of(db: &Connection, row: i64) -> Result<i64> {
    if row.abs() < ROWS {
        return Ok(row);
    }
    let mut st = db.prepare_cached("SELECT id,media_id FROM combined_queue")?;
    let mut all = st.query([])?;
    while let Some(r) = all.next()? {
        let job = r.get(0)?;
        if row_number(job, r.get(1)?) == row {
            return Ok(job);
        }
    }
    bail!("Unknown queue entry")
}
/// Upstream's sort keys. Any other means the time left.
const SORTS: [&str; 20] = [
    "added", "downloadClient", "episode", "episode.airDateUtc", "episode.title", "episodes.airDateUtc", "episodes.title", "estimatedCompletionTime",
    "indexer", "language", "languages", "progress", "protocol", "quality", "size", "status", "title", "series.sortTitle", "movies.sortTitle", "year",
];
/// What waits for its delay, its download or its import.
pub fn read(db: &Connection, app: &str, version: &str, resource: &str, f: &Fields) -> Result<Value> {
    let tv = app == "sonarr";
    let v5 = version == "v5";
    let kind = if tv { "episode" } else { "movie" };
    let group = if tv { "tv" } else { "movie" };
    let left = if v5 { ("sizeLeft", "timeLeft") } else { ("sizeleft", "timeleft") };
    let (from, also) = if f.contains_key(NAMELESS) {
        ("(SELECT * FROM combined_queue UNION ALL SELECT id,title,state,NULL,NULL,NULL FROM jobs WHERE state IN('Queued','Awaiting import') AND NOT EXISTS(SELECT 1 FROM job_media WHERE job=jobs.id)) j LEFT JOIN", " OR m.id IS NULL")
    } else {
        ("combined_queue j JOIN", "")
    };
    let sql = format!(
        "SELECT json_object('id',j.id,'title',j.title,'mid',m.id,'seriesId',a.id,'seasonNumber',d.season,'episode',d.episode,'hasFile',m.quality>=0,'profile',m.target,'name',coalesce(d.subtitle,m.title),'key',m.key,'air',m.air,
  'status',CASE WHEN j.state='Delayed' THEN 'delay' WHEN j.state='Awaiting import' THEN 'completed' WHEN t.status='Unconfirmed' THEN 'warning' WHEN t.status IN ('Warning','Paused','Failed','Completed') THEN lower(t.status) WHEN t.status IN ('Queued','Submitted') THEN 'queued' WHEN t.remote IS NOT NULL THEN 'downloading' ELSE 'queued' END,
  'estimatedCompletionTime',strftime('%Y-%m-%dT%H:%M:%SZ',coalesce(j.ready,unixepoch()+s.eta),'unixepoch'),'eta',s.eta,
  '{}',CASE WHEN s.eta>=86400 THEN (s.eta/86400)||'.'||time(s.eta%86400,'unixepoch') ELSE time(s.eta,'unixepoch') END,
  'protocol',coalesce(nullif(p.protocol,''),'unknown'),'indexer',u.source,'outputPath',nullif(o.location,''),'errorMessage',nullif(s.message,''),'statusMessages',json(coalesce(n.messages,'[]')),
  'trackedDownloadStatus',CASE WHEN t.status='Unconfirmed' OR s.message<>'' OR n.job IS NOT NULL THEN 'warning' WHEN t.job IS NOT NULL THEN 'ok' END,
  'trackedDownloadState',CASE WHEN n.blocked THEN 'importBlocked' WHEN j.state='Awaiting import' THEN 'importPending' WHEN t.job IS NOT NULL THEN 'downloading' END,
  'added',(SELECT strftime('%Y-%m-%dT%H:%M:%SZ',min(stamp)) FROM job_history WHERE job=j.id AND state='Sent'),
  'downloadClientHasPostImportCategory',json(iif(EXISTS(SELECT 1 FROM options WHERE name=t.client||'_{group}_imported' AND value<>''),'true','false')),
  'size',coalesce(j.delayed_bytes,u.bytes,0),'{}',coalesce(j.delayed_bytes,u.bytes,0)*(100-coalesce(t.progress,0))/100,
  'downloadClient',coalesce((SELECT nullif(value,'') FROM options WHERE name=t.client||'_name'),t.client),'downloadId',t.remote)
 FROM {from} media m ON m.id=j.media_id LEFT JOIN details d ON d.media_id=m.id LEFT JOIN api_ids a ON a.domain='series' AND a.label=d.series LEFT JOIN transfers t ON t.job=j.id LEFT JOIN automation_jobs u ON u.job=j.id LEFT JOIN transfer_state s ON s.job=j.id LEFT JOIN import_notes n ON n.job=j.id LEFT JOIN transfer_outputs o ON o.job=j.id LEFT JOIN job_protocol p ON p.job=j.id
 WHERE m.kind='{kind}'{also} ORDER BY j.id,d.season,d.episode,m.id", left.1, left.0);
    let Value::Array(all) = catalog::json_rows(db, &sql)? else { bail!("Invalid queue") };
    // Rows of one download follow each other.
    let mut rows: Vec<Vec<Value>> = vec![];
    for row in all {
        match rows.last_mut().filter(|r| r[0]["id"] == row["id"] && (v5 || resource == "queue/status")) {
            Some(same) => same.push(row),
            None => rows.push(vec![row]),
        }
    }
    if rows.iter().any(|r| r[0]["status"] == "delay") {
        let hidden = automation::outshone(db, tv)?;
        rows.retain(|r| !r[0]["id"].as_i64().is_some_and(|id| hidden.contains(&id)));
    }
    if resource == "queue/status" {
        let warnings = rows.iter().any(|r| r[0]["trackedDownloadStatus"] == "warning");
        return Ok(json!({"id":0,"totalCount":rows.len(),"count":rows.len(),"unknownCount":0,"errors":false,"warnings":warnings,"unknownErrors":false,"unknownWarnings":false}));
    }

    let among = |keys: &[&str]| -> Result<Vec<i64>> {
        let mut out = vec![];
        for key in keys {
            out.extend(history::numbers(f, key)?);
        }
        Ok(out)
    };
    let (series, titles, languages, qualities) =
        (among(&["seriesId", "seriesIds"])?, among(&["movieId", "movieIds", "episodeIds"])?, among(&["languages"])?, among(&["quality"])?);
    let statuses: Vec<_> = history::texts(f, "status").into_iter().map(str::to_ascii_lowercase).collect();
    for name in &statuses {
        ensure!(
            matches!(name.as_str(), "delay" | "queued" | "downloading" | "completed" | "warning" | "failed" | "paused" | "unknown" | "downloadclientunavailable" | "fallback"),
            "Unknown queue status"
        );
    }
    let mut protocols = vec![];
    for text in history::texts(f, "protocol") {
        protocols.push(match text.to_ascii_lowercase().as_str() {
            "0" | "unknown" => "unknown",
            "1" | "usenet" => "usenet",
            "2" | "torrent" => "torrent",
            _ => bail!("Unknown protocol"),
        });
    }
    let judge = history::Judge::load(db, tv)?;
    let mut seen = std::collections::HashSet::new();
    let mut found = vec![];
    for mut group in rows {
        let id = |r: &Value, key: &str| r[key].as_i64().unwrap_or(0);
        if !series.is_empty() && !series.contains(&id(&group[0], "seriesId"))
            || !titles.is_empty() && !group.iter().any(|r| titles.contains(&id(r, "mid")))
            || !protocols.is_empty() && !protocols.iter().any(|p| group[0]["protocol"] == *p)
            || !statuses.is_empty() && !statuses.iter().any(|s| group[0]["status"] == s.as_str())
        {
            continue;
        }
        let mut row = group[0].take();
        let (job, mid) = (id(&row, "id"), id(&row, "mid"));
        let title = row["title"].as_str().unwrap_or_default().to_owned();
        let score = if mid == 0 {
            judge.nameless(db, &mut row, job, &title)?;
            0
        } else {
            judge.release(db, &mut row, job, mid, &title)?.0
        };
        row["customFormatScore"] = json!(score);
        let spoken = |l: &i64| languages::from_app(*l, tv).is_some_and(|l| row["languages"].as_array().into_iter().flatten().any(|s| s["id"] == l));
        if !languages.is_empty() && !languages.iter().any(spoken) || !qualities.is_empty() && !qualities.contains(&row["quality"]["quality"]["id"].as_i64().unwrap_or(0)) {
            continue;
        }

        row["rank"] = json!(history::rank(db, id(&row, "profile"), row["quality"]["quality"]["id"].as_i64().and_then(|q| grade::accept(q, tv)).unwrap_or(0))?);
        if mid == 0 {
            row["key"] = row["title"].clone();
        } else if !tv {
            row["movieId"] = json!(mid);
        } else if v5 {
            let mut seasons = std::collections::BTreeMap::<i64, (i64, i64)>::new();
            let facts = |r: &Value| (id(r, "seasonNumber"), id(r, "hasFile"));
            for (season, file) in std::iter::once(facts(&row)).chain(group[1..].iter().map(facts)) {
                let entry = seasons.entry(season).or_default();
                entry.0 += 1;
                entry.1 += file;
            }
            row["episodesWithFilesCount"] = json!(seasons.values().map(|s| s.1).sum::<i64>());
            row["seasons"] = seasons.iter().map(|(n, (all, files))| json!({"seasonNumber":n,"episodeCount":all,"episodesWithFilesCount":files})).collect();
            row["episodeIds"] = std::iter::once(mid).chain(group[1..].iter().map(|r| id(r, "mid"))).collect();
            row["isFullSeason"] = json!(episode::read(&title).is_some_and(|i| i.full));
        } else {
            row["episodeId"] = json!(mid);
            row["episodeHasFile"] = json!(id(&row, "hasFile") == 1);
            if !seen.insert(job) {
                row["id"] = json!(row_number(job, mid));
            }
        }
        found.push(row);
    }

    let asked = f.get("sortKey").map(String::as_str).unwrap_or_default();
    let key = SORTS.into_iter().find(|k| k.eq_ignore_ascii_case(asked) && if tv { !matches!(*k, "movies.sortTitle" | "year") } else { !k.contains("episode") && !k.contains("series") });
    let key = key.unwrap_or(if v5 { "timeLeft" } else { "timeleft" });
    let up = !f.get("sortDirection").is_some_and(|v| v.eq_ignore_ascii_case("descending"));
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or_default().to_lowercase();
    let number = |r: &Value, k: &str| r[k].as_f64().unwrap_or(0.0);
    let done = |r: &Value| if number(r, "size") == 0.0 { 0.0 } else { 100.0 - number(r, left.0) / number(r, "size") * 100.0 };
    if resource == "queue" {
        for r in &mut found {
            r["order"] = match key {
                // What has no time goes last.
                "added" | "estimatedCompletionTime" => json!([r[key].is_null(), text(r, key)]),
                "downloadClient" | "indexer" | "protocol" | "status" | "title" => json!(text(r, key)),
                "series.sortTitle" | "movies.sortTitle" => json!(text(r, "key")),
                "episode" => json!([number(r, "seasonNumber"), number(r, "episode")]),
                "episode.airDateUtc" | "episodes.airDateUtc" => json!(text(r, "air")),
                "year" => json!(r["air"].as_str().unwrap_or_default().get(..4)),
                "episode.title" | "episodes.title" => json!(text(r, "name")),
                "language" | "languages" => json!(r["languages"].to_string()),
                "progress" => json!(done(r)),
                "quality" => json!(number(r, "rank")),
                "size" => json!(number(r, "size")),
                _ => json!([r["eta"].is_null(), number(r, "eta")]),
            };
        }
        found.sort_by(|a, b| {
            let order = history::compare(&a["order"], &b["order"]);
            (if up { order } else { order.reverse() }).then(done(b).total_cmp(&done(a)))
        });
    }
    let total = found.len();
    let size = f.get("pageSize").and_then(|s| s.parse::<usize>().ok()).unwrap_or(10).clamp(1, 1000);
    let mut page = f.get("page").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).max(1);
    if resource == "queue" {
        // Upstream goes back to the last full page when nothing is left on this one.
        if (page - 1).saturating_mul(size) >= total && page > 1 {
            page = (total / size).max(1);
        }
        found = found.into_iter().skip((page - 1) * size).take(size).collect();
    }
    let also = history::texts(f, "includeSubresources");
    let wants = |flag: &str, sub: &str| f.get(flag).is_some_and(|v| v.eq_ignore_ascii_case("true")) || also.iter().any(|s| s.eq_ignore_ascii_case(sub));
    let (movie, series, episodes) = (!tv && wants("includeMovie", "movie"), tv && wants("includeSeries", "series"), tv && wants("includeEpisode", "episodes"));
    let base = format!("/{app}/api/{version}");
    for row in &mut found {
        for own in ["mid", "episode", "hasFile", "profile", "name", "key", "air", "eta", "rank"] {
            row.as_object_mut().context("Invalid queue entry")?.remove(own);
        }
        if !f.contains_key(history::ORDER) {
            row.as_object_mut().context("Invalid queue entry")?.remove("order");
        }
        if v5 || !tv {
            row.as_object_mut().context("Invalid queue entry")?.remove("seasonNumber");
        }
        if movie && row["movieId"].is_i64() {
            row["movie"] = compat::read(db, &format!("{base}/movie/{}", row["movieId"]))?;
        }
        if series && row["seriesId"].is_i64() {
            row["series"] = compat::read(db, &format!("{base}/series/{}", row["seriesId"]))?;
        }
        if episodes {
            let ids = if v5 { row["episodeIds"].to_string() } else { row["episodeId"].to_string() };
            let mut list = compat::read(db, &format!("{base}/episode?episodeIds={}", ids.trim_matches(['[', ']'])))?;
            if v5 {
                row["episodes"] = list;
            } else {
                row["episode"] = list[0].take();
            }
        }
        titles::prune(row);
    }
    Ok(if resource == "queue" {
        json!({"page":page,"pageSize":size,"sortKey":key,"sortDirection":if up{"ascending"}else{"descending"},"totalRecords":total,"records":found})
    } else {
        json!(found)
    })
}
fn check(db: &Connection, job: i64, kind: Option<&str>, unblock: bool) -> Result<()> {
    let (state, media_kind): (String, Option<String>) = db
        .query_row(
            "SELECT j.state,m.kind FROM jobs j LEFT JOIN media m ON m.id=j.media_id WHERE j.id=?",
            [job],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("Unknown job")?;
    ensure!(
        kind.is_none() || kind == media_kind.as_deref(),
        "Wrong library"
    );
    ensure!(
        if unblock {
            state == "Blocked"
        } else {
            matches!(state.as_str(), "Queued" | "Awaiting import")
        },
        "Job state already changed"
    );
    Ok(())
}
fn note(db: &Connection, job: i64, what: &str) -> Result<()> {
    db.execute(
        "INSERT INTO events(note) VALUES(?)",
        [format!("Job {job} • {what}")],
    )?;
    Ok(())
}
/// Keep the history row while allowing a future search to rediscover the URL.
fn release(db: &Connection, job: i64) -> Result<()> {
    db.execute("UPDATE jobs SET state='Removed',url=NULL WHERE id=?", [job])?;
    db.execute("UPDATE automation_jobs SET client='' WHERE job=?", [job])?;
    Ok(())
}
/// Empty the blocklist of one library.
pub fn clear(db: &mut Connection, tv: bool) -> Result<usize> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let jobs = tx
        .prepare("SELECT j.id FROM jobs j JOIN media m ON m.id=j.media_id WHERE j.state='Blocked' AND m.kind=?")?
        .query_map([if tv { "episode" } else { "movie" }], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    for job in &jobs {
        release(&tx, *job)?;
    }
    tx.commit()?;
    Ok(jobs.len())
}
/// The client goes first: when it refuses, the entry stays in the queue.
fn remove(db: &Connection, job: i64, how: Removal) -> Result<()> {
    if let Some(withdraw) = how.withdraw {
        client::withdraw(db, job, withdraw)?;
    }
    let tx = writing(db)?;
    if how.block {
        ensure!(
            client::fail(&tx, job, "Manually marked as failed", how.skip_search)?,
            "Job state already changed"
        );
    } else {
        release(&tx, job)?;
        if how.withdraw.is_none() {
            tx.execute("INSERT INTO job_history(job,state) SELECT job,'Ignored' FROM transfers WHERE job=? AND remote IS NOT NULL", [job])?;
            tx.execute("INSERT INTO transfer_state(job,ignored) VALUES(?,1) ON CONFLICT(job) DO UPDATE SET ignored=1", [job])?;
        }
        note(&tx, job, "removed from the queue")?;
    }
    tx.commit()?;
    if how.block && how.withdraw != Some(Withdraw::Remove) {
        client::drop_failed(db, job)?;
    }
    Ok(())
}
/// Removes downloads that belong to no title. With `block`, the release is not grabbed again.
pub fn remove_nameless(db: &Connection, ids: &[i64], method: &str, block: bool) -> Result<()> {
    let how = Removal {
        withdraw: match method {
            "removeFromClient" => Some(Withdraw::Remove),
            "changeCategory" => Some(Withdraw::Relabel),
            _ => None,
        },
        block,
        skip_search: true,
    };
    for id in ids {
        ensure!(!db.prepare_cached("SELECT 1 FROM job_media WHERE job=?")?.exists([id])?, "Wrong library");
        check(db, *id, None, false)?;
    }
    ids.iter().try_for_each(|id| remove(db, *id, how))
}
/// A delayed release takes every other delayed release of the same titles with it, as upstream.
fn remove_delayed(db: &Connection, id: i64, kind: &str, block: bool) -> Result<()> {
    let tx = writing(db)?;
    let (mid, body): (i64, String) = tx
        .query_row(
            "SELECT d.mid,d.body FROM deferred_handles h JOIN deferred d ON d.url=h.url JOIN media m ON m.id=d.mid WHERE h.id=-?1 AND m.kind=?2",
            params![id, kind],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .context("Unknown delayed release")?;
    if block {
        let item: Value = serde_json::from_str(&body)?;
        tx.execute(
            "INSERT INTO jobs(title,url,media_id,state) VALUES(?,?,?,'Blocked')",
            params![item["title"].as_str(), item["url"].as_str(), mid],
        )?;
        let job = tx.last_insert_rowid();
        for other in item["mids"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
            tx.execute("INSERT OR IGNORE INTO job_media(job,media_id) VALUES(?,?)", [job, other])?;
        }
        tx.execute(
            "INSERT INTO automation_jobs(job,source,client,bytes) VALUES(?,?,'',?)",
            params![
                job,
                item["source"].as_str().unwrap_or_default(),
                item["bytes"].as_i64().unwrap_or(0)
            ],
        )?;
        torrent::remember(&tx, job, item["hash"].as_str())?;
        tx.execute(
            "INSERT OR REPLACE INTO job_dates(job,published) VALUES(?,?)",
            params![job, item["date"].as_str().unwrap_or_default()],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO job_protocol(job,protocol) VALUES(?,?)",
            params![job, releases::protocol(&item)],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO transfer_state(job,message) VALUES(?,'Pending release manually blocklisted')",
            [job],
        )?;
    }
    tx.execute(
        "DELETE FROM deferred WHERE mid=?1 AND coalesce(json_extract(body,'$.mids'),json_array(mid))=coalesce(json_extract(?2,'$.mids'),json_array(?1))",
        params![mid, body],
    )?;
    tx.commit()?;
    Ok(())
}
/// The same release under another link is blocked as well: a torrent with the same title from the
/// same indexer, or a Usenet post with the same title and publishing date.
pub fn blocklisted(db: &Connection, mids: &[i64], item: &Value) -> Result<bool> {
    let title = item["title"].as_str().unwrap_or_default();
    let source = item["source"].as_str().unwrap_or_default();
    let protocol = releases::protocol(item);
    // When the indexer gives the hash, nothing else counts.
    if let Some(hash) = item["hash"].as_str().filter(|h| !h.is_empty() && protocol != "usenet") {
        return Ok(db
            .prepare_cached("SELECT 1 FROM job_hash h JOIN jobs j ON j.id=h.job AND j.state='Blocked' WHERE h.hash=?2 AND EXISTS(SELECT 1 FROM job_media g WHERE g.job=j.id AND g.media_id IN(SELECT value FROM json_each(?1)))")?
            .exists(params![json!(mids).to_string(), hash.to_ascii_uppercase()])?);
    }
    let date = preferences::published(db, item["date"].as_str().unwrap_or_default())?;
    let bytes = item["bytes"].as_i64().unwrap_or(0);
    let rows = db
        .prepare_cached("SELECT a.source,a.bytes,coalesce(d.published,'') FROM jobs j JOIN automation_jobs a ON a.job=j.id JOIN job_protocol p ON p.job=j.id LEFT JOIN job_dates d ON d.job=j.id WHERE EXISTS(SELECT 1 FROM job_media g WHERE g.job=j.id AND g.media_id IN(SELECT value FROM json_each(?1))) AND j.state='Blocked' AND p.protocol=?2 AND instr(lower(j.title),lower(?3))>0")?
        .query_map(params![json!(mids).to_string(), protocol, title], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (blocked_source, blocked_bytes, blocked_date) in rows {
        let same = if protocol == "torrent" {
            blocked_source == source
        } else {
            let blocked_date = preferences::published(db, &blocked_date)?;
            let near = match (blocked_date, date) {
                (Some(a), Some(b)) => (a - b).abs() <= 120,
                (a, b) => a == b,
            };
            blocked_date == date
                || blocked_source != source && near && (blocked_bytes - bytes).abs() <= 2 * 1048576
        };
        if same {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn ui(db: &mut Connection, id: i64, operation: &str) -> Result<Value> {
    let how = match operation {
        "unblock" => {
            check(db, id, None, true)?;
            let tx = writing(db)?;
            release(&tx, id)?;
            note(&tx, id, "removed from the blocklist")?;
            tx.commit()?;
            return Ok(json!({"message":"Release removed from blocklist"}));
        }
        "remove" => Removal::default(),
        "cancel" => Removal {
            withdraw: Some(Withdraw::Remove),
            ..Default::default()
        },
        "replace" => Removal {
            withdraw: Some(Withdraw::Remove),
            block: true,
            ..Default::default()
        },
        _ => bail!("Unsupported queue action"),
    };
    check(db, id, None, false)?;
    remove(db, id, how)?;
    Ok(json!({"message":match operation {
        "remove" => "Removed from the queue. The download client was not changed.",
        "cancel" => "Download cancelled",
        _ => "Release blocked. The next check looks for another one.",
    }}))
}
pub fn write(
    db: &mut Connection,
    app: &str,
    version: &str,
    url: &str,
    body: &Value,
) -> Result<(Value, u16)> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let fields: Fields = form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or_default();
    let flag = |k: &str, default: bool| match get(k).to_ascii_lowercase().as_str() {
        "" => Ok(default),
        "true" => Ok(true),
        "false" => Ok(false),
        _ => bail!("{k} must be true or false"),
    };
    let parts = path.trim_matches('/').split('/').collect::<Vec<_>>();
    let mut how = Removal::default();
    let (operation, entry) = match parts.as_slice() {
        [_, _, _, "history", "failed", id] => ("failed", *id),
        [_, _, _, "blocklist", id] => ("unblock", *id),
        [_, _, _, "queue", id] => {
            let (remove, relabel) = if version == "v5" {
                let (block, skip) = match get("blocklistMethod") {
                    "" | "doNotBlocklist" => (false, false),
                    "blocklistAndSearch" => (true, false),
                    "blocklistOnly" => (true, true),
                    _ => bail!("Unknown blocklist method"),
                };
                (how.block, how.skip_search) = (block, skip);
                match get("removalMethod") {
                    "" | "removeFromClient" => (true, false),
                    "changeCategory" => (false, true),
                    "ignore" => (false, false),
                    _ => bail!("Unknown removal method"),
                }
            } else {
                how.block = flag("blocklist", false)?;
                how.skip_search = flag("skipRedownload", false)?;
                (flag("removeFromClient", true)?, flag("changeCategory", false)?)
            };
            how.withdraw = if remove {
                Some(Withdraw::Remove)
            } else if relabel {
                Some(Withdraw::Relabel)
            } else {
                None
            };
            ("queue", *id)
        }
        _ => bail!("Unknown queue action"),
    };
    let ids = if entry == "bulk" && operation != "failed" {
        body["ids"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 1000)
            .context("Select 1 to 1000 records")?
            .iter()
            .map(|n| n.as_i64().context("Expected numeric ID"))
            .collect::<Result<Vec<_>>>()?
    } else {
        vec![entry.parse::<i64>()?]
    };
    let ids = if operation == "queue" { ids.into_iter().map(|id| job_of(db, id)).collect::<Result<Vec<_>>>()? } else { ids };
    let kind = if app == "sonarr" { "episode" } else { "movie" };
    // Check everything first, so that a bad ID changes nothing.
    let mut jobs = vec![];
    for id in ids {
        if operation == "queue" && id < 0 {
            ensure!(
                db.prepare_cached("SELECT 1 FROM deferred_handles h JOIN deferred d ON d.url=h.url JOIN media m ON m.id=d.mid WHERE h.id=-?1 AND m.kind=?2")?
                    .exists(params![id, kind])?,
                "Unknown delayed release"
            );
            if !jobs.contains(&id) {
                jobs.push(id);
            }
            continue;
        }
        let job = if operation == "queue" {
            id
        } else {
            db.prepare_cached("SELECT job FROM job_history WHERE id=? AND job IS NOT NULL")?.query_row([id],|r|r.get::<_,i64>(0)).context("No download belongs to this history entry")?
        };
        check(db, job, Some(kind), operation == "unblock")?;
        // A season pack is listed once for each episode.
        if !jobs.contains(&job) {
            jobs.push(job);
        }
    }
    match operation {
        "queue" => {
            for job in jobs {
                if job < 0 {
                    // An earlier entry may already have taken this one with it.
                    if db
                        .prepare_cached("SELECT 1 FROM deferred_handles h JOIN deferred d ON d.url=h.url WHERE h.id=-?")?
                        .exists([job])?
                    {
                        remove_delayed(db, job, kind, how.block)?;
                    }
                } else {
                    remove(db, job, how)?;
                }
            }
        }
        _ => {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            for job in jobs {
                if operation == "failed" {
                    ensure!(
                        client::fail(&tx, job, "Manually marked as failed", false)?,
                        "Job state already changed"
                    );
                } else {
                    release(&tx, job)?;
                    note(&tx, job, "removed from the blocklist")?;
                }
            }
            tx.commit()?;
        }
    }
    Ok((Value::Null, if version == "v5" { 204 } else { 200 }))
}
