//! How many queries and grabs an indexer allows in a day or an hour, as Prowlarr has them. Both are
//! counted for every indexer, so that a new limit knows what came before it.
use super::*;
use rusqlite::OptionalExtension;
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

/// An indexer may not be asked for now. That is no failure of it.
#[derive(Debug)]
pub struct Reached(String);
impl std::fmt::Display for Reached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Reached {}

/// The queries one search may still make. Its threads have no database, so they count here.
pub struct Budget {
    left: AtomicI64,
    asked: AtomicI64,
}
impl Default for Budget {
    fn default() -> Self {
        Self { left: AtomicI64::new(i64::MAX), asked: AtomicI64::new(0) }
    }
}
impl Budget {
    /// Call before each query.
    pub fn take(&self) -> Result<()> {
        if self.left.try_update(Relaxed, Relaxed, |n| (n > 0).then(|| n - 1)).is_err() {
            return Err(Reached("The query limit is reached".into()).into());
        }
        self.asked.fetch_add(1, Relaxed);
        Ok(())
    }
}
struct Usage {
    name: String,
    queries: i64,
    grabs: i64,
    span: i64,
    asked: i64,
    grabbed: i64,
}
impl Usage {
    fn read(db: &Connection, id: i64) -> Result<Self> {
        Ok(db.prepare_cached("SELECT name,queries,grabs,span,asked,grabbed FROM indexer_usage WHERE source=?")?.query_row([id], |r| {
            Ok(Self { name: r.get(0)?, queries: r.get(1)?, grabs: r.get(2)?, span: r.get(3)?, asked: r.get(4)?, grabbed: r.get(5)? })
        })?)
    }
    fn per(&self) -> &'static str {
        if self.span == 3600 { "hour" } else { "day" }
    }
    fn queries(&self) -> Result<()> {
        if self.queries > 0 && self.asked >= self.queries {
            return Err(Reached(format!("{} has reached its query limit of {} per {}", self.name, self.queries, self.per())).into());
        }
        Ok(())
    }
    fn grabs(&self) -> Result<()> {
        if self.grabs > 0 && self.grabbed >= self.grabs {
            return Err(Reached(format!("{} has reached its grab limit of {} per {}", self.name, self.grabs, self.per())).into());
        }
        Ok(())
    }
}
fn count(db: &Connection, id: i64, grab: bool, times: i64) -> Result<()> {
    if times > 0 {
        db.prepare_cached("DELETE FROM indexer_uses WHERE stamp<=unixepoch()-86400")?.execute([])?;
        db.prepare_cached("INSERT INTO indexer_uses(source,grab,stamp,times) VALUES(?,?,unixepoch(),?)")?.execute(params![id, grab, times])?;
    }
    Ok(())
}
/// What a search may ask of an indexer. Nothing when its limit is reached.
pub fn budget(db: &Connection, id: i64) -> Result<Option<Budget>> {
    let now = Usage::read(db, id)?;
    if now.queries().is_err() {
        return Ok(None);
    }
    let left = if now.queries > 0 { now.queries - now.asked } else { i64::MAX };
    Ok(Some(Budget { left: AtomicI64::new(left), asked: AtomicI64::new(0) }))
}
/// Notes what a search has asked.
pub fn spend(db: &Connection, id: i64, budget: &Budget) -> Result<()> {
    count(db, id, false, budget.asked.swap(0, Relaxed))
}
/// Counts one query of another program, or refuses it.
pub fn query(db: &Connection, id: i64) -> Result<()> {
    Usage::read(db, id)?.queries()?;
    count(db, id, false, 1)
}
/// Counts one grab, or refuses it.
pub fn grab(db: &Connection, id: i64) -> Result<()> {
    Usage::read(db, id)?.grabs()?;
    count(db, id, true, 1)
}
/// The number of an indexer. A release that another program pushed may have come from none.
pub fn number(db: &Connection, name: &str) -> Result<Option<i64>> {
    Ok(db.prepare_cached("SELECT source FROM indexer_usage WHERE name=?")?.query_row([name], |r| r.get(0)).optional()?)
}
/// Why nothing can be grabbed from an indexer now.
pub fn waits(db: &Connection, name: &str) -> Result<Option<String>> {
    let Some(id) = number(db, name)? else { return Ok(None) };
    Ok(Usage::read(db, id)?.grabs().err().map(|e| e.to_string()))
}
pub fn shown(db: &Connection, id: i64) -> Result<Value> {
    let now = Usage::read(db, id)?;
    let most = |n: i64| (n > 0).then_some(n);
    Ok(json!({"queries":most(now.queries),"grabs":most(now.grabs),"per":now.per(),"asked":now.asked,"grabbed":now.grabbed}))
}
/// Checks what a person entered: queries, grabs and seconds. Nothing means no limit.
pub fn read(v: &Value) -> Result<(i64, i64, i64)> {
    let most = |key: &str, label: &str| match &v[key] {
        Value::Null => Ok(0),
        n => n.as_i64().filter(|n| (1..=1_000_000).contains(n)).with_context(|| format!("{label} must be a whole number from 1, or empty for no limit")),
    };
    let span = match v["per"].as_str() {
        Some("day") => 86400,
        Some("hour") => 3600,
        _ => bail!("Limits are per day or hour"),
    };
    Ok((most("queries", "Query Limit")?, most("grabs", "Grab Limit")?, span))
}
pub fn save(db: &Connection, id: i64, (queries, grabs, span): (i64, i64, i64)) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO indexer_limits(source,queries,grabs,span) VALUES(?,?,?,?)", params![id, queries, grabs, span])?;
    Ok(())
}
