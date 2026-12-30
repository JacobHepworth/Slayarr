//! File metadata belongs to the physical path. One numbered release can cover several episodes.
use super::*;
use rusqlite::OptionalExtension;
pub fn read(db: &Connection, kind: &str, id: i64) -> Result<Value> {
    let resource = if kind == "movie" {
        "radarr/api/v3/moviefile"
    } else {
        "sonarr/api/v5/episodefile"
    };
    // Any episode of a shared file stands for it.
    let first: Option<i64> = db.query_row("SELECT min(o.id) FROM media m JOIN media o ON o.path=m.path WHERE m.id=?", [id], |r| r.get(0))?;
    compat::read(db, &format!("/{resource}/{}", first.unwrap_or(id)))
}
fn save(db: &Connection, kind: &str, id: i64, v: &Value) -> Result<String> {
    let current = read(db, kind, id)?;
    let shown = current["path"].as_str().context("File is no longer available")?;
    let path: String = db.query_row("SELECT path FROM media WHERE id=?", [id], |r| r.get(0))?;
    let path = path.as_str();
    ensure!(
        v.get("id").is_none_or(|n| n == id) && v.get("path").is_none_or(|p| p == shown),
        "File changed. Reload its details"
    );
    let mut attrs: Value = db
        .prepare_cached("SELECT body FROM file_attributes WHERE path=?")?
        .query_row([path], |r| r.get::<_, String>(0))
        .optional()?
        .map(|s| serde_json::from_str(&s))
        .transpose()?
        .unwrap_or(json!({}));
    for (key, val) in v.as_object().context("Expected a file record")? {
        if current.get(key) == Some(val) {
            continue;
        }
        match key.as_str() {
            "movieFileIds" | "episodeFileIds" | "size" | "dateAdded" | "relativePath" | "originalFilePath" | "mediaInfo" | "customFormats" | "customFormatScore" | "qualityCutoffNotMet" => {}
            "edition" | "releaseGroup" | "sceneName" => {
                ensure!(
                    key != "edition" || kind == "movie",
                    "Edition only applies to movies"
                );
                let value = val.as_str().context("Expected text")?.trim();
                ensure!(
                    value.len() <= 250 && !value.chars().any(char::is_control),
                    "Invalid file description"
                );
                attrs[key] = json!(value);
            }
            "releaseType" if kind == "movie" || val.is_null() => {}
            "releaseType" => {
                ensure!(
                    ["unknown", "singleEpisode", "multiEpisode", "seasonPack", "multiSeasonPack"].iter().any(|t| val == t),
                    "Unknown release type"
                );
                attrs[key] = val.clone();
            }
            "indexerFlags" => {
                let flags = val.as_u64().context("Invalid flags")?;
                attrs[key] = json!(profiles::flags_from_app(flags, kind != "movie"));
            }
            "languages" => {
                let mut out = vec![];

                for lang in val.as_array().context("Expected languages")? {
                    let n = lang["id"]
                        .as_i64()
                        .filter(|n| languages::known(*n))
                        .context("Unknown language")?;
                    let l = languages::lang(n);
                    if !out.contains(&l) {
                        out.push(l);
                    }
                }
                attrs[key] = json!(out);
            }
            "quality" => {
                let tv = kind == "episode";
                let quality = val["quality"]["id"]
                    .as_i64()
                    .and_then(|n| grade::accept(n, tv))
                    .context("Unknown quality")?;
                let revision = &val["revision"];
                if !revision.is_null() {
                    let version = revision["version"].as_i64().unwrap_or(1);
                    let real = revision["real"].as_i64().unwrap_or(0);
                    ensure!(
                        (0..=100).contains(&version) && (0..=100).contains(&real),
                        "Invalid revision"
                    );
                    attrs["revision"] = json!({"version":version,"real":real,"isRepack":revision["isRepack"]==true});
                }
                db.execute(
                    "UPDATE media SET quality=? WHERE path=?",
                    params![quality, path],
                )?;
                db.execute("INSERT INTO file_attributes(path,quality) VALUES(?,?) ON CONFLICT(path) DO UPDATE SET quality=excluded.quality",params![path,quality])?;
            }
            _ => bail!("Unsupported file property {key}"),
        }
    }
    db.execute("INSERT INTO file_attributes(path,body) VALUES(?,?) ON CONFLICT(path) DO UPDATE SET body=excluded.body",params![path,attrs.to_string()])?;
    Ok(path.to_owned())
}
pub fn write(
    db: &mut Connection,
    kind: &str,
    version: &str,
    op: &str,
    v: &Value,
) -> Result<(Value, u16)> {
    let changes = match op {
        "editor" => v[if kind == "movie" {
            "movieFileIds"
        } else {
            "episodeFileIds"
        }]
        .as_array()
        .context("Select files")?
        .iter()
        .map(|n| Ok((n.as_i64().context("Expected an ID")?, v)))
        .collect::<Result<Vec<_>>>()?,
        "bulk" => v
            .as_array()
            .context("Expected file records")?
            .iter()
            .map(|row| Ok((row["id"].as_i64().context("Provide a file ID")?, row)))
            .collect::<Result<Vec<_>>>()?,
        n => vec![(n.parse::<i64>()?, v)],
    };
    ensure!(
        (1..=1000).contains(&changes.len()),
        "Select up to 1000 files"
    );
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut paths = std::collections::HashSet::new();
    for (id, row) in &changes {
        let path = save(&tx, kind, *id, row)?;
        ensure!(
            paths.insert(path) || op == "editor",
            "Submit a shared file only once"
        );
    }
    let mut rows = vec![];
    for (id, _) in changes {
        rows.push(read(&tx, kind, id)?);
    }
    tx.commit()?;
    if matches!(op, "bulk" | "editor") {
        Ok((Value::Array(rows), 200))
    } else {
        Ok((
            rows.pop().unwrap(),
            if version == "v5" || kind == "movie" {
                202
            } else {
                200
            },
        ))
    }
}
