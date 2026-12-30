//! Titles that are on no list are only dealt with once every enabled list was read to the end.
//! As upstream, that covers the whole library and not only titles that a list added.
use super::*;
use rusqlite::OptionalExtension;

pub fn read(db: &Connection, tv: bool) -> Result<Value> {
    let row = db
        .query_row(
            "SELECT mode,tag FROM list_policy WHERE kind=?",
            [if tv { "series" } else { "movie" }],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?)),
        )
        .optional()?
        .unwrap_or(("disabled".into(), None));
    let mut v = json!({"id":1,"listSyncLevel":row.0});
    if tv {
        v["listSyncTag"] = json!(row.1.unwrap_or_default());
    }
    Ok(v)
}
pub fn save(db: &Connection, tv: bool, v: &Value) -> Result<Value> {
    let mut cfg = read(db, tv)?;
    for (key, value) in v.as_object().context("Expected sync settings")? {
        ensure!(
            cfg.get(key).is_some() && (key != "id" || value == 1),
            "Invalid list setting"
        );
        cfg[key] = value.clone();
    }
    let mode = cfg["listSyncLevel"]
        .as_str()
        .context("Provide a sync level")?;
    ensure!(
        matches!(mode, "disabled" | "logOnly" | "keepAndUnmonitor")
            || tv && mode == "keepAndTag"
            || !tv && matches!(mode, "removeAndKeep" | "removeAndDelete"),
        "Unsupported list sync level"
    );
    let tag = cfg["listSyncTag"].as_i64().filter(|n| *n > 0);
    if let Some(id) = tag {
        ensure!(
            db.prepare_cached("SELECT 1 FROM api_ids WHERE domain='tag' AND id=?")?
                .exists([id])?,
            "Choose an existing tag"
        );
    }
    ensure!(mode != "keepAndTag" || tag.is_some(), "Choose a tag");
    db.execute(
        "INSERT OR REPLACE INTO list_policy(kind,mode,tag) VALUES(?,?,?)",
        params![if tv { "series" } else { "movie" }, mode, tag],
    )?;
    read(db, tv)
}
fn log(db: &Connection, title: &str, done: &str) -> Result<()> {
    let note = format!("{title} is in your library, but on none of your lists • {done}");
    // The same finding every day is only news once.
    db.execute(
        "INSERT INTO events(note) SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM events WHERE note=?1)",
        [note],
    )?;
    Ok(())
}
/// Handles every film that is on no list.
pub fn clean_films(db: &mut Connection) -> Result<()> {
    let level = read(db, false)?["listSyncLevel"].as_str().unwrap_or("disabled").to_owned();
    if level == "disabled" {
        return Ok(());
    }
    let films = db
        .prepare("SELECT m.id,m.title,m.monitored,EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND j.state IN ('Queued','Awaiting import')) FROM media m JOIN details d ON d.media_id=m.id AND d.provider='tmdb' AND d.series IS NULL WHERE m.kind='movie' AND NOT EXISTS(SELECT 1 FROM list_titles t JOIN lists l ON l.id=t.list WHERE l.app='radarr' AND t.tmdb=d.external_id) ORDER BY m.id")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?, r.get::<_, bool>(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, title, monitored, busy) in films {
        match level.as_str() {
            "keepAndUnmonitor" if monitored => {
                db.execute("UPDATE media SET monitored=0 WHERE id=?", [id])?;
                log(db, &title, "no longer monitored")?;
            }
            "keepAndUnmonitor" => (),
            "removeAndKeep" | "removeAndDelete" if busy => log(db, &title, "kept until its download is finished")?,
            "removeAndKeep" | "removeAndDelete" => {
                let files = level == "removeAndDelete";
                match collection::remove_many(db, "movie", &[id], false, files) {
                    Ok(()) => log(db, &title, if files { "removed with its files" } else { "removed, files kept" })?,
                    Err(e) => log(db, &title, &format!("not removed: {e}"))?,
                }
            }
            _ => log(db, &title, "you might want to unmonitor or remove it")?,
        }
    }
    Ok(())
}
/// Handles every series that is on no list. False when the person wants nothing to happen.
pub fn clean_series(db: &mut Connection) -> Result<bool> {
    let policy = read(db, true)?;
    let level = policy["listSyncLevel"].as_str().unwrap_or("disabled");
    if level == "disabled" {
        return Ok(false);
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let names = tx
        .prepare("SELECT series FROM shows s WHERE NOT EXISTS(SELECT 1 FROM list_titles t JOIN lists l ON l.id=t.list WHERE l.app='sonarr' AND t.tmdb=s.tmdb) ORDER BY series")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let tag = match level {
        "keepAndTag" => tags::read(&tags::chosen(&tx, &json!([policy["listSyncTag"]]))?),
        _ => vec![],
    };
    for name in names {
        let done = match level {
            "keepAndUnmonitor" => {
                if !series::choices(&tx, &name)?.0 {
                    continue;
                }
                series::monitor(&tx, &name, false)?;
                "no longer monitored"
            }
            "keepAndTag" => {
                tags::edit_series(&tx, &name, "add", &tag)?;
                "tagged"
            }
            _ => "you might want to unmonitor or remove it",
        };
        log(&tx, &name, done)?;
    }
    tx.commit()?;
    Ok(true)
}
pub fn ui(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    if path == "save-list-policy" {
        let body: Value = serde_json::from_str(f.get("body").context("Missing list settings")?)?;
        let tx = writing(db)?;
        save(&tx, false, &body["movie"])?;
        save(&tx, true, &body["series"])?;
        tx.commit()?;
        return Ok(json!({"message":"Saved list policy"}));
    }
    Ok(
        json!({"series":read(db,true)?,"movie":read(db,false)?,"tags":catalog::json_rows(db,"SELECT json_object('id',id,'label',label) FROM api_ids WHERE domain='tag' ORDER BY label")?}),
    )
}
