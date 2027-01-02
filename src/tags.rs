//! Tags of titles, rules, clients and indexers. Each keeps a sorted JSON list of tag IDs.
use super::*;
use catalog::json_rows;
use rusqlite::{OptionalExtension, TransactionBehavior};

/// The IDs in a stored list.
pub fn read(text: &str) -> Vec<i64> {
    serde_json::from_str(text).unwrap_or_default()
}
/// Whether two lists share a tag.
pub fn meet(a: &[i64], b: &[i64]) -> bool {
    a.iter().any(|id| b.contains(id))
}
/// A rule without tags applies to every title.
pub fn applies(rule: &[i64], title: &[i64]) -> bool {
    rule.is_empty() || meet(rule, title)
}
pub fn store(ids: impl IntoIterator<Item = i64>) -> String {
    json!(ids.into_iter().collect::<std::collections::BTreeSet<_>>()).to_string()
}
/// A list of IDs from the API, ready to store. A missing list is empty.
pub fn chosen(db: &Connection, v: &Value) -> Result<String> {
    if v.is_null() {
        return Ok("[]".into());
    }
    let ids = v
        .as_array()
        .context("Expected a list of tag IDs")?
        .iter()
        .map(|id| id.as_i64().context("Expected a tag ID"))
        .collect::<Result<Vec<_>>>()?;
    for id in &ids {
        ensure!(
            db.prepare_cached("SELECT 1 FROM api_ids WHERE domain='tag' AND id=?")?
                .exists([id])?,
            "Unknown tag"
        );
    }
    Ok(store(ids))
}
/// Labels typed on the web page, separated by commas. New ones are created.
pub fn typed(db: &Connection, text: &str) -> Result<String> {
    let ids = text
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|label| add(db, label))
        .collect::<Result<Vec<_>>>()?;
    Ok(store(ids))
}
/// SQL for the labels in a column, separated by commas.
pub fn labels(column: &str) -> String {
    format!(
        "coalesce((SELECT group_concat(label,', ') FROM (SELECT t.label FROM json_each({column}) j JOIN api_ids t ON t.id=j.value ORDER BY t.label)),'')"
    )
}
/// A tag by its number or its label.
pub fn known(db: &Connection, text: &str) -> Result<i64> {
    let text = text.trim();
    let number = text.parse::<i64>().ok();
    db.query_row("SELECT id FROM api_ids WHERE domain='tag' AND iif(?1 IS NULL,label=?2 COLLATE NOCASE,id=?1)", params![number, text], |r| r.get(0))
        .map_err(|_| Status(404, format!("Tag {text} not found")).into())
}
/// SQL that is true when two columns or parameters share a tag.
pub fn shared(a: &str, b: &str) -> String {
    format!("EXISTS(SELECT 1 FROM json_each({a}) x JOIN json_each({b}) y ON y.value=x.value)")
}
pub fn of_title(db: &Connection, mid: i64) -> Result<Vec<i64>> {
    Ok(read(
        &db.prepare_cached("SELECT tags FROM media WHERE id=?")?
            .query_row([mid], |r| r.get::<_, String>(0))?,
    ))
}
pub fn changed(old: &[i64], change: &str, new: &[i64]) -> Result<String> {
    let old = old.iter().copied();
    Ok(match change {
        "add" => store(old.chain(new.iter().copied())),
        "remove" => store(old.filter(|id| !new.contains(id))),
        "replace" => store(new.iter().copied()),
        _ => bail!("Choose to add, remove or replace tags"),
    })
}
/// Adds, removes or replaces the tags of one title.
pub fn edit(db: &Connection, mid: i64, change: &str, tags: &str) -> Result<usize> {
    let list = changed(&of_title(db, mid)?, change, &read(tags))?;
    Ok(db.execute("UPDATE media SET tags=? WHERE id=?", params![list, mid])?)
}
/// The same for every episode of a series. The number of episodes that changed.
pub fn edit_series(db: &Connection, name: &str, change: &str, new: &[i64]) -> Result<usize> {
    let mids = db
        .prepare_cached("SELECT media_id FROM details WHERE series=? COLLATE NOCASE")?
        .query_map([name], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    let mut n = 0;
    for mid in mids {
        let old = of_title(db, mid)?;
        let list = changed(&old, change, new)?;
        if read(&list) != old {
            n += db.execute("UPDATE media SET tags=? WHERE id=?", params![list, mid])?;
        }
    }
    Ok(n)
}

/// A label made from the characters that are allowed, or nothing.
pub fn cleaned(label: &str) -> String {
    label
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}
/// Whether typed labels, separated by commas, can all be tags.
pub fn check(text: &str) -> Result<()> {
    text.split(',').filter(|s| !s.trim().is_empty()).try_for_each(|label| valid(label).map(|_| ()))
}
fn valid(label: &str) -> Result<String> {
    let label = label.trim().to_ascii_lowercase();
    ensure!(!label.is_empty(), "'Label' must not be empty.");
    ensure!(
        label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "Allowed characters a-z, 0-9 and -"
    );
    Ok(label)
}
fn find(db: &Connection, label: &str) -> Result<Option<i64>> {
    Ok(db
        .prepare_cached("SELECT id FROM api_ids WHERE domain='tag' AND label=?")?
        .query_row([label], |r| r.get(0))
        .optional()?)
}
/// The ID of a label, which is created unless it exists.
pub fn add(db: &Connection, label: &str) -> Result<i64> {
    let label = valid(label)?;
    if let Some(id) = find(db, &label)? {
        return Ok(id);
    }
    db.execute("INSERT INTO api_ids(domain,label) VALUES('tag',?)", [label])?;
    Ok(db.last_insert_rowid())
}
/// A tag for the titles that somebody asks for, made from their name. One that rules, clients or other people use already
/// would change what happens to those titles, so it gets a number.
pub fn personal(db: &Connection, name: &str) -> Result<i64> {
    let base = Some(cleaned(name)).filter(|s| !s.is_empty()).unwrap_or_else(|| "person".into());
    let uses = uses(db)?;
    let taken = |label: &str| {
        uses.as_array().into_iter().flatten().any(|t| {
            t["title"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(label)) && t["uses"].as_array().into_iter().flatten().any(|u| u["title"] != "Movies" && u["title"] != "Series")
        })
    };
    let label = std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}-{n}"))).find(|label| !taken(label)).context("No tag is free")?;
    add(db, &label)
}
pub fn rename(db: &Connection, id: i64, label: &str) -> Result<()> {
    let label = valid(label)?;
    if find(db, &label)?.is_some_and(|other| other != id) {
        return Err(Status(409, "Tag already exists".into()).into());
    }
    let done = db.execute("UPDATE api_ids SET label=? WHERE domain='tag' AND id=?", params![label, id])?;
    if done == 0 {
        return Err(Status(404, "Tag not found".into()).into());
    }
    Ok(())
}
pub fn delete(db: &mut Connection, id: i64) -> Result<()> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let label: Option<String> = tx
        .query_row("SELECT label FROM api_ids WHERE domain='tag' AND id=?", [id], |r| r.get(0))
        .optional()?;
    let Some(label) = label else {
        return Err(Status(404, "Tag not found".into()).into());
    };
    let mut used = tx
        .prepare("SELECT 1 FROM provider_tags WHERE tag=?1 UNION ALL SELECT 1 FROM local_proxies WHERE tag=?1 UNION ALL SELECT 1 FROM list_policy WHERE tag=?1")?
        .exists([id])?;
    for table in ["media", "formats", "filters", "language_assignment", "feed_filters", "person_details"] {
        used |= !holders(&tx, table, "tags", "1", id)?.is_empty();
    }
    used |= autotag::asks_for(&tx, id)?;
    for app in ["radarr", "sonarr"] {
        let row = details(&tx, app, id)?;
        used |= row.as_object().unwrap().values().any(|v| v.as_array().is_some_and(|a| !a.is_empty()));
    }
    if used {
        return Err(Status(409, format!("'{label}' cannot be deleted since it's still in use")).into());
    }
    tx.execute("DELETE FROM api_ids WHERE id=?", [id])?;
    tx.commit()?;
    Ok(())
}
/// Every tag with the names of what uses it, for the web page. `delete` refuses the same tags.
pub fn uses(db: &Connection) -> Result<Value> {
    const KINDS: [(&str, &str, &str, &str); 16] = [
        ("Movies", "movie", "movies", "SELECT j.value,m.title FROM media m,json_each(m.tags) j WHERE m.kind='movie'"),
        ("Series", "series", "series", "SELECT j.value,coalesce(d.series,m.title) FROM media m LEFT JOIN details d ON d.media_id=m.id,json_each(m.tags) j WHERE m.kind<>'movie'"),
        ("Delay Profiles", "delay profile", "delay profiles", "SELECT j.value,'Usenet: '||iif(r.usenet,r.usenet_delay||' min','off')||', Torrent: '||iif(r.torrent,r.torrent_delay||' min','off') FROM restrictions r,json_each(r.tags) j"),
        ("Release Profiles", "release profile", "release profiles", "SELECT j.value,coalesce(nullif(n.label,''),'Release profile '||r.id) FROM rules r LEFT JOIN rule_names n ON n.kind='releaseprofile' AND n.local_id=r.id,(SELECT 0 AS side UNION SELECT 1) s,json_each(iif(s.side,r.excluded_tags,r.tags)) j"),
        ("Language Profiles", "language profile", "language profiles", "SELECT j.value,p.name FROM language_assignment a JOIN language_profiles p ON p.id=a.profile,json_each(a.tags) j"),
        ("Custom Formats", "custom format", "custom formats", "SELECT j.value,f.name FROM formats f,json_each(f.tags) j"),
        ("Indexers", "indexer", "indexers", "SELECT j.value,s.source FROM source_tags s,json_each(s.tags) j UNION SELECT tag,source FROM provider_tags"),
        ("Indexer Proxies", "indexer proxy", "indexer proxies", "SELECT tag,name FROM local_proxies"),
        ("Indexer Flags", "rule for indexer flags", "rules for indexer flags", "SELECT j.value,trim('Required: '||f.required||' Excluded: '||f.excluded) FROM feed_filters f,json_each(f.tags) j"),
        ("Import Lists", "import list", "import lists", "SELECT j.value,l.name FROM lists l,json_each(l.tags) j"),
        ("Import List Options", "import list option", "import list options", "SELECT tag,'List Sync Tag' FROM list_policy WHERE tag IS NOT NULL"),
        ("Connections", "connection", "connections", "SELECT j.value,c.name FROM connections c,json_each(c.tags) j"),
        ("Auto Tagging", "auto tagging rule", "auto tagging rules", "SELECT j.value,coalesce(n.label,'Rule '||r.id) FROM tag_rules r LEFT JOIN rule_names n ON n.kind='autotagging' AND n.local_id=r.id,json_each(r.tags) j UNION SELECT json_extract(c.value,'$.values.value'),coalesce(n.label,'Rule '||r.id) FROM tag_rules r LEFT JOIN rule_names n ON n.kind='autotagging' AND n.local_id=r.id,json_each(r.body) c WHERE json_extract(c.value,'$.implementation')='TagSpecification'"),
        ("Saved Filters", "saved filter", "saved filters", "SELECT j.value,f.name FROM filters f,json_each(f.tags) j"),
        ("Request Users", "request user", "request users", "SELECT j.value,p.name FROM person_details d JOIN people p ON p.id=d.person,json_each(d.tags) j"),
        ("Download Clients", "download client", "download clients", ""),
    ];
    let mut found: HashMap<i64, Vec<Value>> = HashMap::new();
    for (title, one, many, sql) in KINDS {
        let mut pairs: std::collections::BTreeSet<(i64, String)> = Default::default();
        if sql.is_empty() {
            for client in clients::list(db, false, "")?.as_array().into_iter().flatten() {
                pairs.extend(client["tags"].as_array().into_iter().flatten().filter_map(|t| Some((t.as_i64()?, client["name"].as_str()?.to_owned()))));
            }
        } else {
            let mut st = db.prepare_cached(sql)?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                pairs.insert((r.get(0)?, r.get(1)?));
            }
        }
        let mut names: HashMap<i64, Vec<String>> = HashMap::new();
        for (tag, name) in pairs {
            names.entry(tag).or_default().push(name);
        }
        for (tag, names) in names {
            found.entry(tag).or_default().push(json!({"title":title,"one":one,"many":many,"names":names}));
        }
    }
    let mut rows = json_rows(db, "SELECT json_object('id',id,'title',label) FROM api_ids WHERE domain='tag' ORDER BY label COLLATE NOCASE")?;
    for row in rows.as_array_mut().into_iter().flatten() {
        row["uses"] = json!(found.remove(&row["id"].as_i64().unwrap_or(0)).unwrap_or_default());
    }
    Ok(rows)
}
/// Keys of the rows whose list contains a tag.
fn holders(db: &Connection, table: &str, column: &str, key: &str, id: i64) -> Result<Vec<i64>> {
    Ok(db
        .prepare_cached(&format!(
            "SELECT DISTINCT {key} FROM {table} WHERE EXISTS(SELECT 1 FROM json_each({table}.{column}) WHERE value=?) ORDER BY 1"
        ))?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Everything that uses a tag, by the field names of each application.
fn details(db: &Connection, app: &str, id: i64) -> Result<Value> {
    let tv = app == "sonarr";
    let mut row = json!({
        "delayProfileIds": holders(db, "restrictions", "tags", "id", id)?,
        "importListIds": db.prepare_cached("SELECT id FROM lists WHERE app=? AND EXISTS(SELECT 1 FROM json_each(lists.tags) WHERE value=?) ORDER BY 1")?
            .query_map(params![app, id], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?,
        "notificationIds": holders(db, "connections", "tags", "id", id)?,
        "indexerIds": db.prepare_cached("SELECT a.id FROM source_tags s JOIN api_ids a ON a.domain='indexer' AND a.label=s.source WHERE s.target=? AND EXISTS(SELECT 1 FROM json_each(s.tags) WHERE value=?) ORDER BY 1")?
            .query_map([if tv { 1 } else { 2 }, id], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?,
        "downloadClientIds": clients::tagged(db, id)?,
        "autoTagIds": db.prepare_cached("SELECT id FROM tag_rules WHERE kind IN ('',?) AND EXISTS(SELECT 1 FROM json_each(tag_rules.tags) WHERE value=?) ORDER BY 1")?
            .query_map(params![if tv { "episode" } else { "movie" }, id], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?,
    });
    let rules = holders(db, "rules", "tags", "id", id)?;
    if tv {
        row["restrictionIds"] = json!(rules);
        row["excludedReleaseProfileIds"] = json!(holders(db, "rules", "excluded_tags", "id", id)?);
        row["seriesIds"] = json!(db.prepare_cached("SELECT DISTINCT a.id FROM media m JOIN details d ON d.media_id=m.id JOIN api_ids a ON a.domain='series' AND a.label=d.series WHERE m.kind='episode' AND EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value=?) ORDER BY 1")?
            .query_map([id], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?);
    } else {
        row["releaseProfileIds"] = json!(rules);
        row["movieIds"] = json!(db.prepare_cached("SELECT id FROM media m WHERE kind='movie' AND EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value=?) ORDER BY 1")?
            .query_map([id], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    Ok(row)
}
pub fn rows(db: &Connection, app: &str, detail: bool) -> Result<Value> {
    let mut rows = json_rows(
        db,
        "SELECT json_object('id',id,'label',label) FROM api_ids WHERE domain='tag' ORDER BY label",
    )?;
    if detail && app != "prowlarr" {
        for row in rows.as_array_mut().into_iter().flatten() {
            let more = details(db, app, row["id"].as_i64().unwrap_or(0))?;
            for (key, value) in more.as_object().unwrap() {
                row[key] = value.clone();
            }
        }
    } else if detail {
        for row in rows.as_array_mut().into_iter().flatten() {
            row["indexerIds"] = json!([]);
        }
    }
    Ok(rows)
}
