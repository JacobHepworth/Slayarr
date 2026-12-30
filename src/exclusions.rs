//! Titles that lists never add. Radarr knows them by TMDB ID and Sonarr by TheTVDB ID.
use super::*;
use rusqlite::OptionalExtension;

fn kind(tv: bool) -> &'static str {
    if tv { "series" } else { "movie" }
}
/// Remember a title. One that is already excluded stays as it is.
pub fn add(db: &Connection, tv: bool, tmdb: i64, title: &str, year: i64, tvdb: i64) -> Result<()> {
    if db.execute("INSERT OR IGNORE INTO exclusions(kind,tmdb,title) VALUES(?,?,?)", params![kind(tv), tmdb, title])? == 1 {
        describe(db, tv, tmdb, year, tvdb)?;
    }
    Ok(())
}
fn describe(db: &Connection, tv: bool, tmdb: i64, year: i64, tvdb: i64) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO exclusion_info(kind,tmdb,year,tvdb) VALUES(?,?,?,?)", params![kind(tv), tmdb, year, tvdb])?;
    Ok(())
}
/// Whether a title is excluded. A series may still be known by its TheTVDB ID alone.
pub fn holds(db: &Connection, tv: bool, tmdb: Option<i64>, tvdb: Option<i64>) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM exclusions WHERE kind=? AND tmdb IN (?,?)")?
        .exists(params![kind(tv), tmdb, tvdb.filter(|id| *id > 0).map(|id| -id)])?)
}
/// TheTVDB ID of a series, as far as its details were fetched.
pub fn tvdb(db: &Connection, tmdb: i64) -> Result<i64> {
    Ok(db
        .prepare_cached("SELECT json_extract(body,'$.tvdb') FROM metadata WHERE kind='series' AND tmdb=?")?
        .query_row([tmdb], |r| r.get::<_, Option<i64>>(0))
        .optional()?
        .flatten()
        .unwrap_or(0))
}
pub fn list(db: &Connection, tv: bool) -> Result<Vec<Value>> {
    let mut st = db.prepare_cached("SELECT e.rowid,e.tmdb,e.title,coalesce(i.year,0),coalesce(i.tvdb,0) FROM exclusions e LEFT JOIN exclusion_info i USING(kind,tmdb) WHERE kind=? ORDER BY e.rowid")?;
    let rows = st
        .query_map([kind(tv)], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, tmdb, title, year, site)| {
            if tv {
                return Ok(json!({"id":id,"tvdbId":if site == 0 { tvdb(db, tmdb)? } else { site },"title":title}));
            }
            // Films carry their year in the library. One that has a year of its own is not from there.
            let (name, year) = match folders::dated(&title) {
                (name, dated) if year == 0 => (name, dated.parse().unwrap_or(0)),
                _ => (title.as_str(), year),
            };
            Ok(json!({"id":id,"tmdbId":tmdb,"movieTitle":name,"movieYear":year}))
        })
        .collect()
}
pub fn paged(db: &Connection, tv: bool, f: &Fields) -> Result<Value> {
    let number = |k: &str, other: usize| f.get(k).and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(other);
    let (page, size) = (number("page", 1), number("pageSize", 10).min(1000));
    let keys: &[&str] = if tv { &["title", "tvdbId"] } else { &["movieTitle", "movieYear", "tmdbId"] };
    let asked = f.get("sortKey").map(String::as_str).unwrap_or_default();
    let known = keys.iter().find(|k| k.eq_ignore_ascii_case(asked));
    let key = known.copied().unwrap_or("id");
    let up = f.get("sortDirection").is_some_and(|v| v.eq_ignore_ascii_case("ascending"));
    let mut rows = list(db, tv)?;
    let total = rows.len();
    rows.sort_by_cached_key(|r| (r[key].as_i64(), r[key].as_str().map(str::to_lowercase)));
    if !up {
        rows.reverse();
    }
    let records: Vec<_> = rows.into_iter().skip((page - 1).saturating_mul(size)).take(size).collect();
    Ok(json!({"page":page,"pageSize":size,"sortKey":key,"sortDirection":if up{"ascending"}else{"descending"},"totalRecords":total,"records":records}))
}
/// Create or change an exclusion and return its ID.
pub fn save(db: &Connection, tv: bool, id: Option<i64>, v: &Value) -> Result<i64> {
    let (site, name) = if tv { ("tvdbId", "title") } else { ("tmdbId", "movieTitle") };
    let remote = v[site].as_i64().filter(|n| *n > 0).with_context(|| format!("'{}' must not be empty.", if tv { "Tvdb Id" } else { "Tmdb Id" }))?;
    let title = v[name].as_str().map(str::trim).filter(|s| !s.is_empty()).with_context(|| format!("'{}' must not be empty.", if tv { "Title" } else { "Movie Title" }))?;
    let year = v["movieYear"].as_i64().unwrap_or(0);
    ensure!(year >= 0, "'Movie Year' must be greater than or equal to '0'.");
    let all = list(db, tv)?;
    ensure!(!all.iter().any(|r| r[site] == remote && Some(r["id"].as_i64().unwrap_or(0)) != id), "This exclusion has already been added.");
    let before = match id {
        Some(id) => {
            let row = all.iter().find(|r| r["id"] == id).context("Record not found")?;
            let tmdb: i64 = db.query_row("SELECT tmdb FROM exclusions WHERE rowid=?", [id], |r| r.get(0))?;
            Some((tmdb, row[site] == remote))
        }
        None => None,
    };
    let tmdb = match before {
        _ if !tv => remote,
        Some((tmdb, true)) => tmdb,
        // Lists know TMDB IDs only. `settle` looks this one up before the next list is read.
        _ => db
            .prepare_cached("SELECT tmdb FROM metadata WHERE kind='series' AND json_extract(body,'$.tvdb')=?")?
            .query_row([remote], |r| r.get(0))
            .optional()?
            .unwrap_or(-remote),
    };
    let id = match (id, before) {
        (Some(id), Some((old, _))) => {
            db.execute("DELETE FROM exclusion_info WHERE kind=? AND tmdb=?", params![kind(tv), old])?;
            db.execute("UPDATE exclusions SET title=?,tmdb=? WHERE rowid=?", params![title, tmdb, id])?;
            id
        }
        _ => {
            db.execute("INSERT INTO exclusions(kind,tmdb,title) VALUES(?,?,?)", params![kind(tv), tmdb, title])?;
            db.last_insert_rowid()
        }
    };
    describe(db, tv, tmdb, year, if tv { remote } else { 0 })?;
    Ok(id)
}
/// Several at once. Films that are excluded already are passed over.
pub fn save_all(db: &Connection, all: &[Value]) -> Result<Vec<Value>> {
    let mut out = vec![];
    for v in all {
        let known = list(db, false)?.into_iter().find(|r| r["tmdbId"] == v["tmdbId"]);
        out.push(match known {
            Some(row) => row,
            None => {
                let id = save(db, false, None, v)?;
                list(db, false)?.into_iter().find(|r| r["id"] == id).context("Record not found")?
            }
        });
    }
    Ok(out)
}
/// Find the TMDB IDs of series that were excluded by their TheTVDB ID.
pub fn settle(db: &Connection, source: &impl tmdb::Source) -> Result<()> {
    let open = db
        .prepare("SELECT tmdb FROM exclusions WHERE kind='series' AND tmdb<0")?
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for old in open {
        let Some(tmdb) = tmdb::elsewhere(source, "tvdb", &(-old).to_string(), true)? else { continue };
        db.execute("DELETE FROM exclusion_info WHERE kind='series' AND tmdb=?", [old])?;
        db.execute("UPDATE OR REPLACE exclusions SET tmdb=? WHERE kind='series' AND tmdb=?", [tmdb, old])?;
        describe(db, true, tmdb, 0, -old)?;
    }
    Ok(())
}
