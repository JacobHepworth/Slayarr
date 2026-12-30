//! Scene numbering and other release names from TheXEM, which knows series by their TheTVDB ID.
//!
//! TMDB and TheTVDB can number the same series differently. A mapping is only applied to an episode
//! when both agree on its season, its number and its position counted through the whole series.
//! Mappings that fail this are kept without an episode, so their numbers are never taken for others.
use super::*;
use rusqlite::OptionalExtension;
use std::collections::{BTreeMap, HashSet};

pub trait Source {
    fn get(&self, path: &str, query: &str) -> Result<Value>;
}
pub struct Xem {
    base: String,
}
impl Xem {
    pub fn new() -> Self {
        // Tests point this at a fake on the same machine. No other address is accepted.
        let base = std::env::var("SLAYARR_XEM_URL")
            .ok()
            .filter(|url| url.starts_with("http://127.0.0."))
            .unwrap_or_else(|| "https://thexem.info/map/".into());
        Self { base }
    }
}
impl Source for Xem {
    fn get(&self, path: &str, query: &str) -> Result<Value> {
        let scheme = if self.base.starts_with("https:") { "=https" } else { "=http" };
        let url = format!("{}{path}?origin=tvdb{query}", self.base);
        let data = outbound::run_xem(|| {
            Ok(outbound::command(&url)
                .args(["--globoff", "--proto", scheme, "-sS"])
                .args(["--connect-timeout", "6", "--max-time", "30"])
                .args(["--max-filesize", "16777216", "--user-agent", "Slayarr/0.3"])
                .args(["--", &url])
                .output()?)
        })?;
        Ok(serde_json::from_slice(&data)?)
    }
}
/// The data in a reply. Having nothing on a series is an answer, not a failure.
fn data(mut reply: Value) -> Result<Value> {
    let message = reply["message"].as_str().unwrap_or_default();
    if reply["result"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("failure")) {
        ensure!(
            ["no single connection", "no show with the tvdb_id"]
                .iter()
                .any(|known| message.contains(known)),
            "TheXEM reported an error: {message}"
        );
        return Ok(Value::Null);
    }
    Ok(reply["data"].take())
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numbers {
    pub season: i64,
    pub episode: i64,
    pub absolute: i64,
}
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub scene: Numbers,
    pub tvdb: Numbers,
}
/// Numbers for one library episode, or known to belong to one that the library can't name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub mid: Option<i64>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub absolute: Option<i64>,
    /// Worked out from the episodes before it, until TheXEM confirms it.
    pub unverified: bool,
}
fn pairs(data: &Value) -> Vec<Pair> {
    let read = |v: &Value| {
        let field = |k: &str| v[k].as_i64().or_else(|| v[k].as_str()?.parse().ok());
        Some(Numbers {
            season: field("season")?,
            episode: field("episode")?,
            absolute: field("absolute").unwrap_or(0),
        })
    };
    data.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| Some(Pair { scene: read(&v["scene"])?, tvdb: read(&v["tvdb"])? }))
        .collect()
}
/// Works out the scene numbers of a series.
pub fn apply(all: &[resolve::Episode], maps: &[Pair]) -> Vec<Row> {
    let counted = resolve::absolute(all);
    let last = counted.values().copied().max().unwrap_or(0);
    let at = |n: &Numbers| all.iter().find(|e| (e.season, e.number) == (n.season, n.episode));
    let mut found: HashMap<i64, Row> = HashMap::new();
    let mut unmatched = vec![];
    let mut agreed = true;
    for Pair { scene, tvdb } in maps {
        let empty = (scene.season, scene.episode, scene.absolute) == (0, 0, 0);
        let own = at(tvdb);
        let same = own.is_some_and(|e| {
            tvdb.absolute > 0 && counted.get(&e.mid) == Some(&tvdb.absolute)
        });
        // An episode missing here is new, unless its position is already taken by another one.
        let new = own.is_none() && tvdb.absolute > last;
        if tvdb.season > 0 && !same && !new {
            agreed = false;
        }
        if empty {
            continue;
        }
        match own.filter(|_| same) {
            Some(e) => {
                found.insert(
                    e.mid,
                    Row {
                        mid: Some(e.mid),
                        season: Some(scene.season),
                        episode: Some(scene.episode),
                        absolute: Some(scene.absolute),
                        unverified: false,
                    },
                );
            }
            None => {
                let renumbered = (scene.season, scene.episode) != (tvdb.season, tvdb.episode);
                if renumbered || tvdb.absolute > 0 {
                    unmatched.push(Row {
                        season: Some(scene.season),
                        episode: Some(scene.episode),
                        // The same position in both says nothing new.
                        absolute: Some(scene.absolute).filter(|n| *n != tvdb.absolute),
                        ..Row::default()
                    });
                }
            }
        }
    }
    if agreed && found.values().any(|r| r.season != Some(0)) {
        extend(all, maps, &mut found);
    }
    let mut rows: Vec<Row> = all.iter().filter_map(|e| found.remove(&e.mid)).collect();
    rows.extend(unmatched);
    rows
}
/// Flags episodes TheXEM doesn't list yet although it renumbers the ones around them, and gives
/// them the numbers that follow from the last ones it does list.
fn extend(all: &[resolve::Episode], maps: &[Pair], found: &mut HashMap<i64, Row>) {
    let mapped: HashSet<i64> = all
        .iter()
        .filter(|e| e.season != 0 && found.contains_key(&e.mid))
        .map(|e| e.season)
        .collect();
    let scenes: HashSet<(i64, i64)> = maps.iter().map(|p| (p.scene.season, p.scene.episode)).collect();
    let mut first = BTreeMap::new();
    for p in maps {
        let low = first.entry(p.tvdb.season).or_insert(p.tvdb.episode);
        *low = p.tvdb.episode.min(*low);
    }
    let last_scene = maps.iter().map(|p| p.scene.season).max().unwrap_or(0);
    let last_tvdb = maps.iter().map(|p| p.tvdb.season).max().unwrap_or(0);
    for e in all {
        if e.season == 0 || found.contains_key(&e.mid) {
            continue;
        }
        let unsure = if mapped.contains(&e.season) {
            first[&e.season] <= e.number || scenes.contains(&(e.season, e.number))
        } else {
            last_scene != last_tvdb && e.season > last_tvdb
        };
        if !unsure {
            continue;
        }
        let mut row = Row {
            mid: Some(e.mid),
            unverified: true,
            ..Row::default()
        };
        let listed = maps.iter().filter(|p| p.tvdb.season == e.season);
        match listed.max_by_key(|p| p.tvdb.episode) {
            _ if e.season < last_tvdb => (),
            Some(p) if p.tvdb.episode >= e.number => (),
            Some(p) => {
                let end = maps
                    .iter()
                    .filter(|m| m.scene.season == p.scene.season)
                    .max_by_key(|m| m.scene.episode);
                // A scene season that ends with a special can't simply be continued.
                if end.is_some_and(|m| m.tvdb.season != 0) {
                    let offset = e.number - p.tvdb.episode;
                    row.season = Some(p.scene.season);
                    row.episode = Some(p.scene.episode + offset);
                    row.absolute = Some(p.scene.absolute + offset);
                }
            }
            None if last_tvdb != last_scene => {
                row.season = Some(last_scene + e.season - last_tvdb);
                row.episode = Some(e.number);
            }
            None => (),
        }
        found.insert(e.mid, row);
    }
}
fn store(db: &Connection, tmdb: i64, series: &str, fetched: i64, maps: &[Pair]) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM scene_numbers WHERE tmdb=?", [tmdb])?;
    for row in apply(&resolve::episodes(&tx, series)?, maps) {
        tx.prepare_cached("INSERT INTO scene_numbers(tmdb,media_id,season,episode,absolute,unverified) VALUES(?,?,?,?,?,?)")?
            .execute(params![tmdb, row.mid, row.season, row.episode, row.absolute, row.unverified])?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO scene_series(tmdb,checked,active) VALUES(?,?,?)",
        params![tmdb, fetched, !maps.is_empty()],
    )?;
    tx.commit()?;
    Ok(())
}
fn names(db: &Connection, data: &Value) -> Result<usize> {
    let mut rows = vec![];
    for (tvdb, list) in data.as_object().into_iter().flatten() {
        let Ok(tvdb) = tvdb.parse::<i64>() else { continue };
        for (title, season) in list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .flatten()
        {
            let season = season.as_i64().or_else(|| season.as_str()?.parse().ok());
            let Some(season) = season else { continue };
            // Upstream leaves out the later seasons of this one series (Fate/Zero).
            if title.trim().is_empty() || tvdb == 79151 && season > 1 {
                continue;
            }
            rows.push((tvdb, title, season));
        }
    }
    ensure!(!rows.is_empty(), "TheXEM returned no names. The old ones are kept.");
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM scene_names", [])?;
    for (tvdb, title, season) in &rows {
        tx.prepare_cached("INSERT INTO scene_names(tvdb,title,season,clean) VALUES(?,?,?,?)")?
            .execute(params![tvdb, title, season, episode::clean(title)])?;
    }
    tx.commit()?;
    Ok(rows.len())
}
fn known(db: &Connection, data: &Value) -> Result<()> {
    let ids: Vec<i64> = data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
        .filter(|id| *id > 0)
        .collect();
    ensure!(!ids.is_empty(), "TheXEM returned no series. The old list is kept.");
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM scene_known", [])?;
    for id in ids {
        tx.prepare_cached("INSERT OR IGNORE INTO scene_known(tvdb) VALUES(?)")?
            .execute([id])?;
    }
    tx.commit()?;
    Ok(())
}
/// Whether TheXEM is in use. It is until the person switches it off.
pub fn on(db: &Connection) -> Result<bool> {
    Ok(!db
        .prepare_cached("SELECT 1 FROM options WHERE name='xem' AND value='0'")?
        .exists([])?)
}
/// Brings names and numbers up to date, within the limits its owner asks for: each list and
/// each series at most once a day, only for anime that TheXEM lists, and nothing after a failure.
pub fn due(db: &Connection, source: &impl Source) -> Result<Option<String>> {
    if !on(db)? || outbound::xem_paused()? || outbound::xem_wait()? > 0 {
        return Ok(None);
    }
    let anime = "FROM shows s JOIN series_types k ON k.series=s.series AND k.type='anime' JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb JOIN tmdb_fetched f ON f.kind='series' AND f.tmdb=s.tmdb LEFT JOIN scene_series c ON c.tmdb=s.tmdb WHERE json_extract(t.body,'$.tvdb')>0";
    if !db.prepare(&format!("SELECT 1 {anime}"))?.exists([])? {
        return Ok(None);
    }
    let result = refresh(db, source, anime);
    if result.is_err() {
        outbound::xem_failed()?;
    }
    result
}
fn refresh(db: &Connection, source: &impl Source, anime: &str) -> Result<Option<String>> {
    let mut notes = vec![];
    if outbound::xem_daily("havemap")? {
        known(db, &data(source.get("havemap", "")?)?)?;
        notes.push("List of series updated".to_owned());
    }
    if outbound::xem_daily("allNames")? {
        let n = names(db, &data(source.get("allNames", "&seasonNumbers=1")?)?)?;
        notes.push(format!("{n} names"));
    }
    let waiting = db
        .prepare(&format!("SELECT s.tmdb,s.series,json_extract(t.body,'$.tvdb'),f.fetched {anime} AND c.checked IS NOT f.fetched AND EXISTS(SELECT 1 FROM scene_known) AND (c.active=1 OR EXISTS(SELECT 1 FROM scene_known WHERE tvdb=json_extract(t.body,'$.tvdb'))) ORDER BY f.fetched,s.tmdb"))?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut asked = 0;
    for (tmdb, series, tvdb, fetched) in waiting {
        if asked == 10 {
            break;
        }
        if !outbound::xem_daily(&format!("all {tvdb}"))? {
            continue;
        }
        let maps = data(source.get("all", &format!("&id={tvdb}"))?)?;
        store(db, tmdb, &series, fetched, &pairs(&maps))?;
        asked += 1;
    }
    if asked > 0 {
        notes.push(format!("{asked} series numbered"));
    }
    Ok((!notes.is_empty()).then(|| notes.join(". ")))
}
pub fn rows(db: &Connection, tmdb: i64) -> Result<Vec<Row>> {
    if !on(db)? {
        return Ok(vec![]);
    }
    Ok(db
        .prepare_cached("SELECT media_id,season,episode,absolute,unverified FROM scene_numbers WHERE tmdb=? ORDER BY id")?
        .query_map([tmdb], |r| {
            Ok(Row {
                mid: r.get(0)?,
                season: r.get(1)?,
                episode: r.get(2)?,
                absolute: r.get(3)?,
                unverified: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
/// Whether releases of this series are numbered differently.
pub fn used(db: &Connection, tmdb: Option<i64>) -> Result<bool> {
    Ok(on(db)?
        && db
            .prepare_cached("SELECT 1 FROM scene_series WHERE tmdb=? AND active=1")?
            .exists([tmdb])?)
}
/// A name releases use for a series. The season is -1 when it stands for the whole series.
#[derive(Clone, Debug, PartialEq)]
pub struct Name {
    pub tvdb: i64,
    pub title: String,
    pub season: i64,
}
impl Name {
    pub fn json(&self) -> Value {
        json!({"title":self.title,"sceneSeasonNumber":self.season})
    }
}
fn read_name(r: &rusqlite::Row) -> rusqlite::Result<Name> {
    Ok(Name {
        tvdb: r.get(0)?,
        title: r.get(1)?,
        season: r.get(2)?,
    })
}
/// The names of a series in the library.
pub fn names_of(db: &Connection, series: &str) -> Result<Vec<Name>> {
    if !on(db)? {
        return Ok(vec![]);
    }
    Ok(db
        .prepare_cached("SELECT n.tvdb,n.title,n.season FROM shows s JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb JOIN scene_names n ON n.tvdb=json_extract(t.body,'$.tvdb') WHERE s.series=? ORDER BY n.id")?
        .query_map([series], read_name)?
        .collect::<rusqlite::Result<_>>()?)
}
/// What TheXEM says a title in a release stands for. A name shared by two series stands for neither.
pub fn named(db: &Connection, title: &str) -> Result<Option<Result<Name>>> {
    if !on(db)? {
        return Ok(None);
    }
    let mut all = db
        .prepare_cached("SELECT tvdb,title,season FROM scene_names WHERE clean=? ORDER BY id")?
        .query_map([episode::clean(title)], read_name)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if all.len() > 1 {
        let near = all
            .iter()
            .map(|n| if n.title == title { 0 } else { 1 + distance(title, &n.title) })
            .min();
        let best = all
            .iter()
            .find(|n| Some(if n.title == title { 0 } else { 1 + distance(title, &n.title) }) == near)
            .map(|n| n.title.clone());
        all.retain(|n| Some(&n.title) == best.as_ref());
    }
    let Some(first) = all.first().cloned() else {
        return Ok(None);
    };
    Ok(Some(if all.iter().all(|n| n.tvdb == first.tvdb) {
        Ok(first)
    } else {
        Err(anyhow::anyhow!("Several series share the name {title}"))
    }))
}
/// How much must change to turn one title into the other. Dropping a letter is cheaper than adding
/// or replacing one.
fn distance(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).map(|n| n * 10).collect();
    for c in from.chars() {
        let mut corner = row[0];
        row[0] += 1;
        for (n, other) in to.iter().enumerate() {
            let replaced = corner + if c == *other { 0 } else { 10 };
            corner = row[n + 1];
            row[n + 1] = replaced.min(row[n] + 10).min(corner + 1);
        }
    }
    row[to.len()]
}
/// The numbers releases use for an episode, where they differ from the library's.
pub fn of(db: &Connection, mid: i64) -> Result<Row> {
    if !on(db)? {
        return Ok(Row::default());
    }
    Ok(db
        .prepare_cached("SELECT media_id,season,episode,absolute,unverified FROM scene_numbers WHERE media_id=?")?
        .query_row([mid], |r| {
            Ok(Row {
                mid: r.get(0)?,
                season: r.get(1)?,
                episode: r.get(2)?,
                absolute: r.get(3)?,
                unverified: r.get(4)?,
            })
        })
        .optional()?
        .unwrap_or_default())
}
