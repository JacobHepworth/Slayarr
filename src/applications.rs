//! The merged library uses in-process application targets. No second server or key is required.
use super::*;
fn implementation(id: i64) -> Result<&'static str> {
    Ok(match id {
        1 => "SlayarrSeries",
        2 => "SlayarrMovies",
        _ => bail!("Unknown application"),
    })
}
fn record(id: i64, label: &str, on: bool, all: bool, ids: Vec<i64>) -> Result<Value> {
    let kind = implementation(id)?;
    Ok(
        json!({"id":id,"name":label,"implementation":kind,"implementationName":if id==1{"Series"}else{"Movies"},"configContract":"LocalLibrary","syncLevel":if on{"fullSync"}else{"disabled"},"tags":[],"fields":[{"name":"allIndexers","label":"Include all indexers","type":"checkbox","value":all},{"name":"indexerIds","label":"Selected indexers","type":"select","value":ids}]}),
    )
}
pub fn rows(db: &Connection, removed: bool) -> Result<Value> {
    let mut st = db.prepare(
        "SELECT id,label,enabled,all_sources FROM targets WHERE removed=0 OR ? ORDER BY id",
    )?;
    let mut selected=db.prepare("SELECT s.source FROM target_selection s JOIN effective_sources p ON p.id=s.source WHERE s.target=? ORDER BY s.source")?;
    let mut rows = st.query([removed])?;
    let mut values = vec![];
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let ids = selected
            .query_map([id], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut v = record(id, &r.get::<_, String>(1)?, r.get(2)?, r.get(3)?, ids)?;
        if removed {
            v["removed"] = json!(db.query_row(
                "SELECT removed FROM targets WHERE id=?",
                [id],
                |r| r.get::<_, bool>(0)
            )?);
        }
        values.push(v);
    }
    Ok(Value::Array(values))
}
pub fn schema() -> Result<Value> {
    Ok(json!([
        record(1, "Series", true, true, vec![])?,
        record(2, "Movies", true, true, vec![])?
    ]))
}
fn update(db: &Connection, id: i64, v: &Value, create: bool) -> Result<Value> {
    let kind = implementation(id)?;
    ensure!(
        v.is_object() && v.get("implementation").is_none_or(|i| i == kind),
        "Use a local library application"
    );
    ensure!(
        v.get("id").is_none_or(|n| n == id || create && n == 0),
        "Mismatched application ID"
    );
    ensure!(
        v.get("tags")
            .is_none_or(|s| s.as_array().is_some_and(Vec::is_empty)),
        "Choose indexers by ID"
    );
    let (old, on, mut all, removed): (String, bool, bool, bool) = db.query_row(
        "SELECT label,enabled,all_sources,removed FROM targets WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    ensure!(
        removed == create,
        "Application already exists or has been removed"
    );
    let name = v
        .get("name")
        .map(|s| s.as_str().context("Expected application name"))
        .transpose()?
        .unwrap_or(&old)
        .trim();
    ensure!(!name.is_empty() && name.len() <= 100, "Invalid name");
    let on = match v.get("syncLevel") {
        Some(v) if v == "fullSync" => true,
        Some(v) if v == "disabled" => false,
        None => create || on,
        _ => bail!("Choose fullSync or disabled"),
    };
    let mut ids = None;
    if let Some(fields) = v.get("fields") {
        for field in fields.as_array().context("Expected fields")? {
            match field["name"].as_str() {
                Some("allIndexers") => {
                    all = field["value"].as_bool().context("Invalid allIndexers")?
                }
                Some("indexerIds") => {
                    ids = Some(field["value"].as_array().context("Expected indexer IDs")?)
                }
                _ => bail!("Unsupported application field"),
            }
        }
    }
    if v.get("fields").is_some() {
        db.execute("UPDATE library_sources SET hidden=0 WHERE target=?", [id])?;
    }
    if let Some(ids) = ids {
        db.execute("DELETE FROM target_selection WHERE target=?", [id])?;
        for value in ids {
            let n = value.as_i64().context("Expected numeric indexer ID")?;
            ensure!(db.prepare_cached("INSERT INTO target_selection(target,source) SELECT ?,id FROM effective_sources WHERE id=?")?.execute(params![id,n])?==1,"Unknown indexer");
        }
    }
    db.execute(
        "UPDATE targets SET label=?,enabled=?,all_sources=?,removed=0 WHERE id=?",
        params![name, on, all, id],
    )?;
    rows(db, false)?
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .cloned()
        .context("Unknown application")
}
fn remove(db: &Connection, id: i64) -> Result<()> {
    ensure!(
        db.execute(
            "UPDATE targets SET enabled=0,removed=1,all_sources=1 WHERE id=? AND removed=0",
            [id]
        )? == 1,
        "Unknown application"
    );
    db.execute("DELETE FROM target_selection WHERE target=?", [id])?;
    Ok(())
}
pub fn write(
    db: &mut Connection,
    method: &Method,
    tail: &[&str],
    v: &Value,
) -> Result<(Value, u16)> {
    let tx = db.transaction()?;
    let result = match (method, tail) {
        (Method::Put | Method::Delete, ["bulk"]) => {
            let ids = v["ids"]
                .as_array()
                .filter(|v| !v.is_empty())
                .context("Choose applications")?;
            for id in ids {
                let id = id.as_i64().context("Expected ID")?;
                if method == &Method::Delete {
                    remove(&tx, id)?
                } else {
                    ensure!(
                        v.get("syncLevel").is_some() && v.get("tags").is_none(),
                        "Select a sync level"
                    );
                    update(&tx, id, &json!({"syncLevel":v["syncLevel"]}), false)?;
                }
            }
            Value::Null
        }
        (Method::Put, [id]) => update(&tx, id.parse()?, v, false)?,
        (Method::Delete, [id]) => {
            remove(&tx, id.parse()?)?;
            Value::Null
        }
        (Method::Post, []) => {
            let id = match v["implementation"].as_str() {
                Some("SlayarrSeries") => 1,
                Some("SlayarrMovies") => 2,
                _ => bail!("Choose a merged library target"),
            };
            update(&tx, id, v, true)?
        }
        _ => bail!("Unsupported application action"),
    };
    tx.commit()?;
    Ok((result, 200))
}
pub fn ui(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    if path == "applications" {
        let providers = catalog::json_rows(
            db,
            "SELECT json_object('id',id,'name',name,'enabled',enabled) FROM effective_sources ORDER BY name",
        )?;
        return Ok(json!({"targets":rows(db,true)?,"providers":providers}));
    }
    let data: Value = serde_json::from_str(f.get("body").context("Missing target")?)?;
    let tx = db.transaction()?;
    let id = data["id"].as_i64().context("Missing ID")?;
    update(&tx, id, &data, data["removed"] == true)?;
    tx.commit()?;
    Ok(json!({"message":"Application settings saved"}))
}
