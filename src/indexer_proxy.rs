//! Explicit tag assignments restrict a local HTTP proxy to matching indexers.
use super::*;
use rusqlite::OptionalExtension;

fn resource(id: i64, name: &str, port: u16, tags: Value) -> Value {
    json!({"id":id,"name":name,"implementation":"Http","implementationName":"HTTP","configContract":"HttpSettings","tags":tags,"fields":[{"name":"host","label":"Host","type":"textbox","value":"127.0.0.1"},{"name":"port","label":"Port","type":"number","value":port}]})
}
pub fn schema() -> Value {
    json!([resource(0, "Local HTTP proxy", 8080, json!([]))])
}
pub fn list(db: &Connection) -> Result<Value> {
    let mut q = db.prepare_cached("SELECT id,name,port,tag FROM local_proxies ORDER BY name")?;
    let rows = q
        .query_map([], |r| {
            Ok(resource(
                r.get(0)?,
                &r.get::<_, String>(1)?,
                r.get(2)?,
                json!([r.get::<_, i64>(3)?]),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(rows))
}
pub fn port(db: &Connection, name: &str) -> Result<Option<u16>> {
    Ok(db
        .query_row(
            "SELECT port FROM provider_proxy WHERE source=?",
            [name],
            |r| r.get(0),
        )
        .optional()?)
}
pub fn tag(db: &Connection, v: &Value) -> Result<Option<i64>> {
    let tags = v
        .as_array()
        .filter(|t| t.len() <= 1)
        .context("Select at most one indexer tag")?;
    if tags.is_empty() {
        return Ok(None);
    }
    let id = tags[0].as_i64().context("Expected tag ID")?;
    ensure!(
        db.prepare_cached("SELECT 1 FROM api_ids WHERE domain='tag' AND id=?")?
            .exists([id])?,
        "Unknown tag"
    );
    Ok(Some(id))
}
fn config(db: &Connection, v: &Value) -> Result<(String, u16, i64)> {
    ensure!(v["implementation"] == "Http", "Select HTTP");
    let name = v["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
        .context("Invalid proxy name")?;
    let mut host = false;
    let mut port = None;
    for field in v["fields"].as_array().context("Supply proxy fields")? {
        match field["name"].as_str() {
            Some("host") if !host && field["value"] == "127.0.0.1" => host = true,
            Some("port") if port.is_none() => {
                port = Some(
                    field["value"]
                        .as_u64()
                        .and_then(|n| u16::try_from(n).ok())
                        .filter(|n| *n != 0 && Some(n) != PORT.get())
                        .context("Invalid local proxy port")?,
                )
            }
            _ => bail!("Use a loopback HTTP proxy with only host and port"),
        }
    }
    ensure!(host, "Missing loopback host");
    Ok((
        name.to_owned(),
        port.context("Missing port")?,
        tag(db, &v["tags"])?.context("A proxy requires one tag")?,
    ))
}
pub fn write(
    db: &mut Connection,
    method: &Method,
    tail: &[&str],
    v: &Value,
) -> Result<(Value, u16)> {
    if method == &Method::Post && matches!(tail, ["test"] | ["testall"]) {
        let items = if tail == ["test"] {
            json!([v])
        } else {
            list(db)?
        };
        for item in items.as_array().unwrap() {
            let (_, port, tag) = config(db, item)?;
            ensure!(
                db.prepare_cached("SELECT 1 FROM local_proxies WHERE port=? AND tag=?")?
                    .exists(params![port, tag])?,
                "Save the proxy before testing"
            );
            let name:String=db.query_row("SELECT t.source FROM provider_tags t JOIN providers p ON p.name=t.source WHERE p.enabled=1 AND t.tag=? ORDER BY t.source LIMIT 1",[tag],|r|r.get(0)).context("Choose an enabled indexer with this tag")?;
            indexer::caps(db, &name)
                .with_context(|| format!("Proxy capability check failed for {name}"))?;
        }
        return Ok((Value::Null, 200));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id = match (method, tail) {
        (Method::Delete, [key]) => {
            let id = key.parse::<i64>()?;
            ensure!(tx.execute("DELETE FROM local_proxies WHERE id=? AND NOT EXISTS(SELECT 1 FROM provider_tags t WHERE t.tag=local_proxies.tag)",[id])?==1,"Unknown proxy or still in use");
            tx.commit()?;
            return Ok((Value::Null, 200));
        }
        (Method::Post, []) => {
            let (name, port, tag) = config(&tx, v)?;
            tx.execute(
                "INSERT INTO local_proxies(name,port,tag) VALUES(?,?,?)",
                params![name, port, tag],
            )?;
            tx.last_insert_rowid()
        }
        (Method::Put, [key]) => {
            let id = key.parse::<i64>()?;
            ensure!(v.get("id").is_none_or(|n| n == id), "Mismatched proxy ID");
            let (name, port, tag) = config(&tx, v)?;
            ensure!(tx.execute("UPDATE local_proxies SET name=?,port=?,tag=?3 WHERE id=?4 AND (tag=?3 OR NOT EXISTS(SELECT 1 FROM provider_tags t WHERE t.tag=local_proxies.tag))",params![name,port,tag,id])?==1,"Unknown proxy or tag still assigned");
            id
        }
        _ => bail!("Unknown proxy operation"),
    };
    let row = compat::read(&tx, &format!("/prowlarr/api/v1/indexerproxy/{id}"))?;
    tx.commit()?;
    Ok((row, 200))
}
