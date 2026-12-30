//! Mutations for profile, rule and list adapters. All rows in a bulk edit share one transaction.
use super::*;
pub fn handles(app: &str, resource: &str) -> bool {
    resource == "customfilter"
        || (app == "radarr" && resource == "exclusions")
        || (app == "sonarr" && resource == "importlistexclusion")
        || (app != "prowlarr"
            && matches!(
                resource,
                "autotagging" | "customformat" | "delayprofile" | "releaseprofile"
            ))
}
fn text(v: &Value, key: &str) -> Result<String> {
    Ok(v[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("Missing {key}"))?
        .to_owned())
}
/// Each tag belongs to at most one delay profile.
pub fn free_tags(db: &Connection, id: Option<i64>, tags: &str) -> Result<()> {
    ensure!(
        !db.prepare_cached(&format!(
            "SELECT 1 FROM restrictions WHERE id<>?1 AND ({} OR ?2='[]' AND tags='[]')",
            tags::shared("restrictions.tags", "?2")
        ))?
        .exists(params![id.unwrap_or(0), tags])?,
        "One or more tags is used in another profile"
    );
    Ok(())
}
fn insert_or_update(
    tx: &Connection,
    id: Option<i64>,
    insert: &str,
    update: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Result<i64> {
    if let Some(id) = id {
        let mut v = values.to_vec();
        v.push(&id);
        ensure!(tx.execute(update, &v[..])? == 1, "Record not found");
        Ok(id)
    } else {
        tx.execute(insert, values)?;
        Ok(tx.last_insert_rowid())
    }
}
fn save(tx: &Connection, app: &str, version: &str, kind: &str, id: Option<i64>, v: &Value) -> Result<i64> {
    if let Some(id) = id {
        ensure!(v.get("id").is_none_or(|n| n == id), "ID mismatch");
    }
    match kind {
        "customfilter" => {
            let word = |k: &str| v[k].as_str();
            let terms = if v["filters"].is_null() { json!([]) } else { v["filters"].clone() };
            ensure!(terms.as_array().is_some_and(|all| all.iter().all(Value::is_object)), "Expected filter terms");
            insert_or_update(
                tx,
                id,
                "INSERT INTO custom_filters(type,label,body,app) VALUES(?,?,?,?)",
                "UPDATE custom_filters SET type=?1,label=?2,body=?3 WHERE app=?4 AND id=?5",
                &[&word("type"), &word("label"), &terms.to_string(), &app],
            )
        }
        "exclusions" | "importlistexclusion" => exclusions::save(tx, app == "sonarr", id, v),
        "customformat" => {
            let name = text(v, "name")?;
            ensure!(
                !tx.prepare_cached("SELECT 1 FROM formats WHERE name=? AND rowid<>?")?
                    .exists(params![name, id.unwrap_or(0)])?,
                "Must be unique."
            );
            // New formats score nothing until a profile gives them a score, as in the originals.
            let saved = insert_or_update(
                tx,
                id,
                "INSERT INTO formats(name,expression,mode,tags,score) VALUES(?,'','prefer','[]',0)",
                "UPDATE formats SET name=?,expression='',mode='prefer' WHERE rowid=?",
                &[&name],
            )?;
            formats::save(tx, &name, &v["specifications"], app == "sonarr")?;
            if let Some(flag) = v.get("includeCustomFormatWhenRenaming") {
                naming_flag(tx, saved, flag)?;
            }
            Ok(saved)
        }
        "delayprofile" => {
            let tag = tags::chosen(tx, &v["tags"])?;
            free_tags(tx, id, &tag)?;
            if id == Some(1) {
                ensure!(tag == "[]", "'Tags' must be empty");
            } else {
                ensure!(tag != "[]", "'Tags' must not be empty");
            }
            let number = |key: &str| v[key].as_i64().unwrap_or(0);
            let flag = |key: &str| v[key] == true;
            let (usenet, torrent) = (number("usenetDelay"), number("torrentDelay"));
            for (name, n) in [("Usenet Delay", usenet), ("Torrent Delay", torrent)] {
                ensure!((0..=i32::MAX as i64).contains(&n), "'{name}' must be greater than or equal to '0'");
            }
            ensure!(flag("enableUsenet") || flag("enableTorrent"), "Either Usenet or Torrent should be enabled");
            let preferred = v["preferredProtocol"].as_str().unwrap_or("unknown");
            ensure!(matches!(preferred, "usenet" | "torrent" | "unknown"), "Unknown protocol");
            let saved = insert_or_update(
                tx,
                id,
                "INSERT INTO restrictions(tags,usenet,torrent,preferred,usenet_delay,torrent_delay,skip_best,skip_score,enough_score,position) VALUES(?,?,?,?,?,?,?,?,?,(SELECT count(*) FROM restrictions))",
                "UPDATE restrictions SET tags=?,usenet=?,torrent=?,preferred=?,usenet_delay=?,torrent_delay=?,skip_best=?,skip_score=?,enough_score=? WHERE id=?",
                &[&tag, &flag("enableUsenet"), &flag("enableTorrent"), &preferred, &usenet, &torrent, &flag("bypassIfHighestQuality"), &flag("bypassIfAboveCustomFormatScore"), &number("minimumCustomFormatScore")],
            )?;
            if let Some(order) = v["order"].as_i64().filter(|_| id.is_some_and(|n| n != 1)) {
                tx.execute("UPDATE restrictions SET position=? WHERE id=?", [order, saved])?;
            }
            Ok(saved)
        }
        "autotagging" => autotag::save(tx, id, if app == "sonarr" { "episode" } else { "movie" }, v),
        "releaseprofile" => restrictions::save(tx, app, version, id, v),
        _ => bail!("Unsupported resource"),
    }
}
/// Counts the delay profiles again. The default stays last.
pub fn number_delays(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE restrictions SET position=n.place FROM (SELECT id,row_number() OVER (ORDER BY position,id) AS place FROM restrictions WHERE id<>1) n WHERE n.id=restrictions.id",
        [],
    )?;
    Ok(())
}
fn delete(tx: &Connection, app: &str, kind: &str, id: i64) -> Result<()> {
    if kind == "delayprofile" && id == 1 {
        return Err(Status(405, "Cannot delete global delay profile".into()).into());
    }
    if kind == "customfilter" {
        ensure!(tx.execute("DELETE FROM custom_filters WHERE id=? AND app=?", params![id, app])? == 1, "Record not found");
        return Ok(());
    }
    let sql = match kind {
        "exclusions" => "DELETE FROM exclusions WHERE kind='movie' AND rowid=?",
        "importlistexclusion" => "DELETE FROM exclusions WHERE kind='series' AND rowid=?",
        "customformat" => "DELETE FROM formats WHERE rowid=?",
        "delayprofile" => "DELETE FROM restrictions WHERE id=?",
        "autotagging" if app == "sonarr" => {
            "DELETE FROM tag_rules WHERE id=? AND kind IN ('','episode')"
        }
        "autotagging" => "DELETE FROM tag_rules WHERE id=? AND kind IN ('','movie')",
        "releaseprofile" => "DELETE FROM rules WHERE id=?",
        _ => bail!("Unsupported resource"),
    };
    ensure!(tx.execute(sql, [id])? == 1, "Record not found");
    if kind == "delayprofile" {
        number_delays(tx)?;
    }
    Ok(())
}
pub fn write(
    db: &mut Connection,
    method: &Method,
    app: &str,
    version: &str,
    kind: &str,
    tail: &[&str],
    body: &Value,
) -> Result<(Value, u16)> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let modern = app == "radarr" || version == "v5";
    let deleted = if version == "v5" { 204 } else { 200 };
    let read = |id: i64| compat::read(&tx, &format!("/{app}/api/{version}/{kind}/{id}"));
    let result = match (method, tail) {
        (Method::Put, ["bulk"]) if kind == "customformat" => {
            let ids = body["ids"]
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 1000)
                .context("Select 1 to 1000 formats")?;
            let mut seen = std::collections::HashSet::new();
            for key in ids {
                let id = key.as_i64().context("Expected format ID")?;
                ensure!(seen.insert(id), "Repeated format ID");
                naming_flag(&tx, id, &body["includeCustomFormatWhenRenaming"])?;
            }
            let mut result = compat::read(&tx, &format!("/{app}/api/{version}/customformat"))?;
            result
                .as_array_mut()
                .unwrap()
                .retain(|v| v["id"].as_i64().is_some_and(|id| seen.contains(&id)));
            (
                if modern {
                    result
                } else {
                    read(ids[0].as_i64().unwrap())?
                },
                200,
            )
        }
        (Method::Delete, ["bulk"])
            if matches!(
                kind,
                "exclusions" | "importlistexclusion" | "customformat"
            ) =>
        {
            let ids = body["ids"].as_array().context("Missing IDs")?;
            ensure!(!ids.is_empty(), "Empty selection");
            for v in ids {
                delete(&tx, app, kind, v.as_i64().context("Invalid ID")?)?;
            }
            (Value::Null, deleted)
        }
        (Method::Delete, [id]) => {
            delete(&tx, app, kind, id.parse()?)?;
            (Value::Null, deleted)
        }
        (Method::Post, ["bulk"]) if kind == "exclusions" => {
            (Value::Array(exclusions::save_all(&tx, body.as_array().context("Provide a list of exclusions")?)?), 200)
        }
        (Method::Post, []) => {
            let id = save(&tx, app, version, kind, None, body)?;
            (read(id)?, 201)
        }
        (Method::Put, [id]) => {
            let id = save(&tx, app, version, kind, Some(id.parse()?), body)?;
            (read(id)?, 202)
        }
        _ => bail!("Unsupported resource operation"),
    };
    tx.commit()?;
    Ok(result)
}

pub fn naming_flag(db: &Connection, id: i64, value: &Value) -> Result<()> {
    let name: String = db
        .query_row("SELECT name FROM formats WHERE rowid=?", [id], |r| r.get(0))
        .context("Unknown format")?;
    if value.as_bool().context("Invalid naming flag")? {
        db.execute(
            "INSERT OR IGNORE INTO naming_formats(name) VALUES(?)",
            [name],
        )?;
    } else {
        db.execute("DELETE FROM naming_formats WHERE name=?", [name])?;
    }
    Ok(())
}

pub fn reorder(
    db: &mut Connection,
    app: &str,
    version: &str,
    id: i64,
    after: i64,
) -> Result<(Value, u16)> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut order=tx.prepare("SELECT id FROM restrictions WHERE id<>1 ORDER BY position,id")?.query_map([],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let pos = order
        .iter()
        .position(|x| *x == id)
        .context("Choose a tagged profile")?;
    let item = order.remove(pos);
    let dest = if after == 0 {
        0
    } else {
        order
            .iter()
            .position(|x| *x == after)
            .context("Invalid predecessor")?
            + 1
    };
    order.insert(dest, item);
    for (pos, id) in order.iter().enumerate() {
        tx.prepare_cached("UPDATE restrictions SET position=? WHERE id=?")?.execute(params![pos + 1, id])?;
    }
    let rows = compat::read(&tx, &format!("/{app}/api/{version}/delayprofile"))?;
    tx.commit()?;
    Ok((rows, 200))
}
