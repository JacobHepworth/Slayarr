//! The request page: people ask for titles, better files and repairs, and the administrator decides. What is approved
//! goes the same way as in the full interface, so there is one library and one set of rules.
use super::*;
use account::Access;
use rusqlite::OptionalExtension;
use std::{collections::BTreeSet, path::Path};

/// How many titles a page of the library holds.
const PAGE: usize = 60;
/// Requests that one person may have waiting.
const OPEN: i64 = 100;
const PROBLEMS: [&str; 4] = ["video", "audio", "subtitles", "other"];

struct Request {
    action: String,
    kind: String,
    tmdb: Option<i64>,
    item: Option<i64>,
    parts: Vec<i64>,
    season: Option<i64>,
    episode: Option<i64>,
    profile: Option<i64>,
    state: String,
}
const FIELDS: &str = "r.action,r.kind,r.tmdb,r.item,r.parts,r.season,r.episode,r.profile,r.state";
fn request(r: &rusqlite::Row) -> rusqlite::Result<Request> {
    Ok(Request {
        action: r.get(0)?,
        kind: r.get(1)?,
        tmdb: r.get(2)?,
        item: r.get(3)?,
        parts: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
        season: r.get(5)?,
        episode: r.get(6)?,
        profile: r.get(7)?,
        state: r.get(8)?,
    })
}
/// The part of a title that a request is about. Without seasons, a series counts without its specials.
#[derive(Default)]
struct Scope {
    seasons: Vec<i64>,
    episode: Option<i64>,
}
impl Request {
    fn scope(&self) -> Scope {
        Scope { seasons: self.season.map_or_else(|| self.parts.clone(), |n| vec![n]), episode: self.episode }
    }
}
/// An error with a status code for the request API. The request page shows only its text.
fn must(right: bool, code: u16, text: &str) -> Result<()> {
    if right { Ok(()) } else { Err(Status(code, text.into()).into()) }
}
fn series_kind(kind: &str) -> Result<bool> {
    match kind {
        "movie" => Ok(false),
        "series" => Ok(true),
        _ => bail!("Choose a movie or series"),
    }
}
/// The library's number of a title from TMDB.
pub fn owned(db: &Connection, kind: &str, tmdb: i64) -> Result<Option<i64>> {
    Ok(db
        .prepare_cached(if kind == "movie" {
            "SELECT m.id FROM details d JOIN media m ON m.id=d.media_id AND m.kind='movie' WHERE d.provider='tmdb' AND d.series IS NULL AND d.external_id=?"
        } else {
            "SELECT a.id FROM shows s JOIN series_names n ON n.series=s.series JOIN api_ids a ON a.domain='series' AND a.label=n.series COLLATE NOCASE WHERE s.tmdb=?"
        })?
        .query_row([tmdb], |r| r.get(0))
        .optional()?)
}
/// A title in the library: its stored name and its TMDB number.
fn stored(db: &Connection, kind: &str, item: i64) -> Result<(String, Option<i64>)> {
    db.prepare_cached(if kind == "movie" {
        "SELECT m.title,d.external_id FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' WHERE m.kind='movie' AND m.id=?"
    } else {
        "SELECT n.series,s.tmdb FROM api_ids a JOIN series_names n ON n.series=a.label LEFT JOIN shows s ON s.series=n.series WHERE a.domain='series' AND a.id=?"
    })?
    .query_row([item], |r| Ok((r.get(0)?, r.get(1)?)))
    .optional()?
    .ok_or_else(|| Status(404, "This title is not in the library".into()).into())
}
/// What a title in the library is about.
fn plot(db: &Connection, kind: &str, item: i64, tmdb: Option<i64>) -> Result<Option<String>> {
    let kept: Option<String> = db
        .prepare_cached("SELECT json_extract(body,'$.summary') FROM metadata WHERE kind=? AND tmdb=?")?
        .query_row(params![kind, tmdb], |r| r.get(0))
        .optional()?
        .flatten();
    if kept.is_some() || kind != "movie" {
        return Ok(kept);
    }
    Ok(db.prepare_cached("SELECT summary FROM details WHERE media_id=?")?.query_row([item], |r| r.get(0)).optional()?.flatten())
}
/// The films or episodes of a title that a scope names.
fn members(db: &Connection, kind: &str, item: i64, scope: &Scope) -> Result<Vec<i64>> {
    if kind == "movie" {
        return Ok(vec![item]);
    }
    let (name, _) = stored(db, kind, item)?;
    Ok(db
        .prepare_cached("SELECT media_id FROM details WHERE series=?1 COLLATE NOCASE AND iif(?2='[]',season>0,season IN(SELECT value FROM json_each(?2))) AND (?3 IS NULL OR episode=?3) ORDER BY season,episode")?
        .query_map(params![name, json!(scope.seasons).to_string(), scope.episode], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
#[derive(Default)]
struct Tally {
    due: i64,
    files: i64,
    wanted: i64,
    below: i64,
    coming: i64,
}
fn tally(db: &Connection, ids: &[i64]) -> Result<Tally> {
    Ok(db
        .prepare_cached("SELECT coalesce(sum(air<>'' AND air<=date('now')),0),coalesce(sum(quality>=0),0),coalesce(sum(monitored),0),coalesce(sum(quality>=0 AND unmet=1),0),coalesce(sum(EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND g.done=0 AND j.state IN('Queued','Awaiting import'))),0) FROM media m WHERE id IN(SELECT value FROM json_each(?))")?
        .query_row([json!(ids).to_string()], |r| Ok(Tally { due: r.get(0)?, files: r.get(1)?, wanted: r.get(2)?, below: r.get(3)?, coming: r.get(4)? }))?)
}
impl Tally {
    /// How far a title has come, in the words of the request page. Empty when nobody wants it.
    fn state(&self) -> &'static str {
        match self {
            t if t.files > 0 && t.files >= t.due => "available",
            t if t.coming > 0 => "downloading",
            t if t.files > 0 => "partial",
            t if t.wanted > 0 => "approved",
            _ => "",
        }
    }
}
/// What is on its way to these films or episodes: how much of it is there, in percent, whether it only replaces files,
/// what is happening to it, and the seconds and bytes, where they are known for all of it.
fn download(db: &Connection, ids: &[i64]) -> Result<Value> {
    struct Part {
        state: &'static str,
        percent: i64,
        eta: Option<i64>,
        bytes: Option<i64>,
    }
    let ids = json!(ids).to_string();
    let parts = db
        .prepare_cached("SELECT j.state='Awaiting import',coalesce(t.status,''),coalesce(t.progress,0),s.eta,a.bytes,coalesce(n.blocked,0) FROM jobs j LEFT JOIN transfers t ON t.job=j.id LEFT JOIN transfer_state s ON s.job=j.id LEFT JOIN automation_jobs a ON a.job=j.id LEFT JOIN import_notes n ON n.job=j.id
WHERE j.state IN('Queued','Awaiting import') AND j.id IN(SELECT job FROM job_media WHERE media_id IN(SELECT value FROM json_each(?)) AND done=0)")?
        .query_map([&ids], |r| {
            let (arrived, status): (bool, String) = (r.get(0)?, r.get(1)?);
            let state = match status.as_str() {
                _ if arrived => if r.get(5)? { "held" } else { "importing" },
                "Completed" => "importing",
                "Downloading" | "Fetching content" => "downloading",
                "Paused" => "paused",
                "Warning" | "Failed" | "Unconfirmed" => "held",
                _ => "queued",
            };
            Ok(Part {
                state,
                percent: if arrived { 100 } else { r.get::<_, i64>(2)?.clamp(0, 100) },
                // Clients say 0 when they don't know, and months when next to nothing arrives.
                eta: r.get::<_, Option<i64>>(3)?.filter(|n| (1..=30 * 86400).contains(n)),
                bytes: r.get::<_, Option<i64>>(4)?.filter(|n| *n > 0),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // The liveliest part speaks for all of them.
    let Some(state) = ["downloading", "queued", "importing", "paused", "held"].into_iter().find(|s| parts.iter().any(|p| p.state == *s)) else {
        return Ok(Value::Null);
    };
    let (count, upgrade): (i64, bool) = db
        .prepare_cached("SELECT count(*),coalesce(min(quality>=0),0) FROM media WHERE id IN(SELECT g.media_id FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id IN(SELECT value FROM json_each(?)) AND g.done=0 AND j.state IN('Queued','Awaiting import'))")?
        .query_row([&ids], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let size: Option<i64> = parts.iter().map(|p| p.bytes).sum();
    let percent = match size {
        Some(all) => parts.iter().map(|p| p.percent as f64 * p.bytes.unwrap_or(0) as f64).sum::<f64>() / all as f64,
        None => parts.iter().map(|p| p.percent as f64).sum::<f64>() / parts.len() as f64,
    };
    // All of it is there when the last part is. One part without a time leaves the whole without one.
    let eta: Option<Vec<i64>> = parts.iter().filter(|p| p.state != "importing").map(|p| if ["downloading", "queued"].contains(&p.state) { p.eta } else { None }).collect();
    let eta = eta.and_then(|all| all.into_iter().max());
    Ok(json!({"progress":percent as i64,"upgrade":upgrade,"state":state,"eta":eta,"size":size,"count":count}))
}
/// The next day on which one of these films or episodes that has no file yet comes out.
fn upcoming(db: &Connection, ids: &[i64]) -> Result<Option<String>> {
    Ok(db
        .prepare_cached("SELECT substr(min(air),1,10) FROM media WHERE id IN(SELECT value FROM json_each(?)) AND quality<0 AND air>date('now')")?
        .query_row([json!(ids).to_string()], |r| r.get(0))?)
}
/// Whether approved titles are looked for as soon as they come out. Otherwise an administrator starts their download.
fn by_itself(db: &Connection, kind: &str) -> Result<bool> {
    Ok(catalog::option(db, &format!("request_{kind}_release"))? != "0")
}
/// When a title comes out and from which day it can be downloaded, by the rules that also hold for the search.
/// `phase` is `upcoming`, `cinemas`, `released`, or `new` for a film of the last weeks of which only the first day is known.
fn timing(db: &Connection, film: bool, first: Option<&str>, home: Option<&str>, exact: bool, automatic: bool) -> Result<Value> {
    let (phase, day, from): (String, Option<String>, Option<String>) = db
        .prepare_cached("WITH d AS(SELECT date(nullif(?1,'')) AS first,date(nullif(?2,'')) AS home),
s AS(SELECT *,iif(?3,coalesce(home,date(first,'+90 days')),first) AS since FROM d)
SELECT CASE WHEN since<=date('now') THEN 'released' WHEN first<=date('now') THEN iif(?4,'cinemas','new') ELSE 'upcoming' END,
 min(coalesce(first,home),coalesce(home,first)),
 iif(?3,date(since,coalesce((SELECT CAST(value AS INTEGER) FROM options WHERE name='availability_delay'),0)||' days'),since) FROM s")?
        .query_row(params![first, home, film, exact], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(json!({"phase":phase,"day":day,"download":from,"estimated":film && home.is_none() && from.is_some(),"automatic":automatic}))
}
/// The same for a film or for episodes in the library. `asked` says that a request for them was approved.
fn release(db: &Connection, kind: &str, ids: &[i64], asked: bool) -> Result<Value> {
    let planned = |wanted: bool| -> Result<bool> { Ok(wanted || !asked && by_itself(db, kind)?) };
    if kind == "movie" {
        let (phase, day, from, estimated, wanted): (String, Option<String>, Option<String>, bool, bool) = db
            .prepare_cached("SELECT CASE r.status WHEN 'announced' THEN 'upcoming' WHEN 'inCinemas' THEN 'cinemas' ELSE r.status END,min(coalesce(r.cinema,h.day),coalesce(h.day,r.cinema)),
 iif(r.minimum IN('tba','announced'),date('now'),date(r.released,r.delay||' days')),r.minimum='released' AND h.day IS NULL AND r.cinema IS NOT NULL,m.monitored
FROM film_release r JOIN media m ON m.id=r.id JOIN (SELECT id,min(coalesce(digital,physical),coalesce(physical,digital)) AS day FROM film_release WHERE id=?1) h ON h.id=r.id WHERE r.id=?1")?
            .query_row([ids.first()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        return Ok(json!({"phase":phase,"day":day,"download":from,"estimated":estimated,"automatic":planned(wanted)?}));
    }
    // What is still to come decides who starts the download, or else what is missing.
    let (first, next, ahead, coming, wanted): (Option<String>, Option<String>, i64, bool, bool) = db
        .prepare_cached("SELECT min(nullif(substr(air,1,10),'')),min(iif(quality<0,nullif(substr(air,1,10),''),NULL)),coalesce(sum(quality<0 AND (air='' OR date(air)>date('now'))),0),
 coalesce(max(monitored=1 AND quality<0 AND (air='' OR date(air)>date('now'))),0),coalesce(max(monitored=1),0) FROM media WHERE id IN(SELECT value FROM json_each(?))")?
        .query_row([json!(ids).to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
    let mut out = timing(db, false, first.as_deref(), None, true, planned(if ahead > 0 { coming } else { wanted })?)?;
    if next.is_some() {
        out["download"] = json!(next);
    }
    Ok(out)
}
/// Whether an approved title, or one season of it, waits for its release and then for an administrator.
fn held(db: &Connection, kind: &str, item: i64, season: Option<i64>) -> Result<bool> {
    if kind == "movie" {
        return Ok(db
            .prepare_cached("SELECT 1 FROM film_release f JOIN media m ON m.id=f.id WHERE f.id=? AND f.available=0 AND m.monitored=0 AND EXISTS(SELECT 1 FROM requests WHERE action='add' AND kind='movie' AND state='approved' AND item=f.id)")?
            .exists([item])?);
    }
    Ok(db
        .prepare_cached("SELECT 1 FROM requests r JOIN json_each(r.parts) p JOIN api_ids a ON a.domain='series' AND a.id=r.item JOIN details d ON d.series=a.label COLLATE NOCASE AND d.season=p.value JOIN media m ON m.id=d.media_id
WHERE r.action='add' AND r.kind='series' AND r.state='approved' AND r.item=?1 AND (?2 IS NULL OR p.value=?2) AND m.quality<0 AND m.monitored=0 AND (m.air='' OR date(m.air)>date('now'))")?
        .exists(params![item, season])?)
}
/// Every title that something is on its way to. It asks nobody but the database, so it can be read often.
fn downloads(db: &Connection) -> Result<Value> {
    let rows = db
        .prepare_cached("WITH open AS MATERIALIZED(SELECT DISTINCT g.media_id AS id FROM jobs j JOIN job_media g ON g.job=j.id WHERE j.state IN('Queued','Awaiting import') AND g.done=0)
SELECT 'movie',m.id,d.external_id FROM open JOIN media m ON m.id=open.id AND m.kind='movie' LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb'
UNION SELECT 'series',a.id,s.tmdb FROM open JOIN details d ON d.media_id=open.id JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE LEFT JOIN shows s ON s.series=a.label")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(String, i64, Option<i64>)>>>()?;
    let mut items = vec![];
    for (kind, id, tmdb) in rows {
        let now = download(db, &members(db, &kind, id, &Scope::default())?)?;
        // Specials alone say nothing about the series, just as in its state.
        if !now.is_null() {
            items.push(json!({"kind":kind,"id":id,"tmdb":tmdb,"download":now}));
        }
    }
    Ok(json!({"items":items}))
}
fn standing(db: &Connection, kind: &str, item: i64) -> Result<&'static str> {
    let state = tally(db, &members(db, kind, item, &Scope::default())?)?.state();
    Ok(if state.is_empty() && held(db, kind, item, None)? { "approved" } else { state })
}
/// Seasons, or a film as season 0, that somebody already asked for and nobody decided about.
fn waiting(db: &Connection, kind: &str, tmdb: i64) -> Result<Option<BTreeSet<i64>>> {
    let rows = db
        .prepare_cached("SELECT parts FROM requests WHERE action='add' AND kind=? AND tmdb=? AND state IN('pending','working')")?
        .query_map(params![kind, tmdb], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(rows.iter().flat_map(|parts| serde_json::from_str::<Vec<i64>>(parts).unwrap_or_default()).collect()))
}
/// The state of a title that a search or a list found.
fn seen(db: &Connection, kind: &str, tmdb: i64) -> Result<(Option<i64>, &'static str)> {
    let item = owned(db, kind, tmdb)?;
    let state = item.map_or(Ok(""), |id| standing(db, kind, id))?;
    Ok((item, if state.is_empty() && waiting(db, kind, tmdb)?.is_some() { "requested" } else { state }))
}
/// The TMDB number of a title that is stored with this ID of IMDb or TheTVDB.
pub fn known(db: &Connection, kind: &str, site: &str, id: &str) -> Result<Option<i64>> {
    Ok(db
        .prepare_cached("SELECT tmdb FROM metadata WHERE kind=? AND CAST(json_extract(body,?) AS TEXT)=? LIMIT 1")?
        .query_row(params![kind, format!("$.{site}"), id], |r| r.get(0))
        .optional()?)
}
/// The poster that is stored for a title, of which Slayarr keeps a copy.
fn cover(db: &Connection, kind: &str, tmdb: Option<i64>) -> Result<Option<String>> {
    Ok(db.prepare_cached("SELECT poster FROM metadata WHERE kind=? AND tmdb=?")?.query_row(params![kind, tmdb], |r| r.get(0)).optional()?.flatten())
}
fn year(date: &str) -> &str {
    date.get(..4).unwrap_or_default()
}
/// Titles from TMDB as cards. A film keeps its year apart from its title. Lists only know the first day of a film; `days`
/// is there when all of them are known.
fn cards(db: &Connection, rows: &Value) -> Result<Vec<Value>> {
    let mut out = vec![];
    for row in rows.as_array().into_iter().flatten() {
        let (Some(kind), Some(tmdb)) = (row["kind"].as_str(), row["id"].as_i64()) else { continue };
        let (item, state) = seen(db, kind, tmdb)?;
        let (title, date) = (row["title"].as_str().unwrap_or_default(), row["air"].as_str().unwrap_or_default());
        let title = if kind == "movie" { folders::dated(title).0 } else { title };
        let release = match item {
            Some(id) => release(db, kind, &members(db, kind, id, &Scope::default())?, held(db, kind, id, None)?)?,
            None => {
                let days = row["days"].as_array();
                let (first, home) = days.map_or((Some(date), None), |d| (d[0].as_str(), d[1].as_str()));
                timing(db, kind == "movie", first, home, days.is_some(), by_itself(db, kind)?)?
            }
        };
        // The library's own poster is there without asking TMDB for the image again.
        let poster = item.map_or(Ok(None), |_| cover(db, kind, Some(tmdb)))?.map_or_else(|| row["poster"].clone(), Value::from);
        out.push(json!({"kind":kind,"tmdb":tmdb,"id":item,"title":title,"year":year(date),"summary":row["summary"],"poster":poster,"state":state,"release":release}));
    }
    Ok(out)
}
/// The library in the order of its titles. It never tells where files are.
fn library(db: &Connection, kind: &str, q: &str, page: usize) -> Result<Value> {
    let (items, more) = shelf(db, kind, q, page, None)?;
    Ok(json!({"items":items,"more":more}))
}
/// What a search finds in the library: the titles with a word that begins like this, or the one with this ID.
fn at_hand(db: &Connection, q: &str) -> Result<Vec<Value>> {
    if q.is_empty() {
        return Ok(vec![]);
    }
    let (mut out, mut id) = (vec![], false);
    for kind in ["movie", "series"] {
        // An address may belong to the other kind.
        let Ok(Some((site, n))) = tmdb::named(q, kind == "series") else { continue };
        id = true;
        let tmdb = if site == "tmdb" { n.parse().ok() } else { known(db, kind, &site, &n)? };
        if let Some(item) = tmdb.map_or(Ok(None), |n| owned(db, kind, n))? {
            out.extend(shelf(db, kind, "", 0, Some(item))?.0);
        }
    }
    if id { Ok(out) } else { Ok(shelf(db, "", &format!(" {q}"), 0, None)?.0) }
}
/// A page of the library, or one title of it, and whether there are more.
fn shelf(db: &Connection, kind: &str, q: &str, page: usize, item: Option<i64>) -> Result<(Vec<Value>, bool)> {
    ensure!(matches!(kind, "" | "movie" | "series"), "Choose movies or series");
    let mut rows = db
        .prepare_cached("SELECT * FROM (
SELECT 'movie' AS kind,m.id,m.title AS name,m.key AS sort,d.external_id AS tmdb,x.poster,'' AS day FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' LEFT JOIN metadata x ON x.kind='movie' AND x.tmdb=d.external_id WHERE m.kind='movie'
UNION ALL SELECT 'series',a.id,n.series,n.sortkey,s.tmdb,x.poster,coalesce(s.premiered,'') FROM series_names n JOIN api_ids a ON a.domain='series' AND a.label=n.series LEFT JOIN shows s ON s.series=n.series LEFT JOIN metadata x ON x.kind='series' AND x.tmdb=s.tmdb)
WHERE (?1='' OR kind=?1) AND instr(' '||lower(name),lower(?2))>0 AND (?5 IS NULL OR id=?5) ORDER BY sort LIMIT ?3 OFFSET ?4")?
        .query_map(params![kind, q, PAGE as i64 + 1, (page * PAGE) as i64, item], |r| {
            let (kind, name, day): (String, String, String) = (r.get(0)?, r.get(2)?, r.get(6)?);
            let (title, dated) = if kind == "movie" { folders::dated(&name) } else { (name.as_str(), year(&day)) };
            Ok(json!({"kind":kind,"id":r.get::<_, i64>(1)?,"title":title,"year":dated,"tmdb":r.get::<_, Option<i64>>(4)?,"poster":r.get::<_, Option<String>>(5)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    for row in &mut rows {
        let (kind, item) = (row["kind"].as_str().unwrap_or_default().to_owned(), row["id"].as_i64().unwrap_or(0));
        row["summary"] = json!(plot(db, &kind, item, row["tmdb"].as_i64())?);
        row["state"] = json!(standing(db, &kind, item)?);
        row["release"] = release(db, &kind, &members(db, &kind, item, &Scope::default())?, held(db, &kind, item, None)?)?;
    }
    Ok((rows, more))
}
/// Seasons that TMDB lists for a series, with the number of their episodes and their first day.
fn listed(source: &impl tmdb::Source, id: i64) -> Result<Vec<(i64, i64, Option<String>)>> {
    let body = source.get(&format!("tv/{id}"), None)?;
    // The first season begins with the series, also when TMDB gives it no day of its own.
    let day = |s: &Value| [&s["air_date"], if s["season_number"] == 1 { &body["first_air_date"] } else { &Value::Null }].into_iter().filter_map(Value::as_str).find(|d| !d.is_empty()).map(str::to_owned);
    Ok(body["seasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s["season_number"].as_i64()?, s["episode_count"].as_i64().unwrap_or(0), day(s))))
        .collect())
}
/// What TMDB says about one title.
fn found(source: &impl tmdb::Source, kind: &str, id: i64) -> Result<Value> {
    let (mut row, whole) = tmdb::single(source, kind, id)?.ok_or_else(|| Status(404, "This title was not found".into()))?;
    if kind == "movie" {
        let [cinema, digital, physical] = availability::dates(&whole);
        let home = digital.into_iter().chain(physical).min();
        // Without dated releases the primary date stands for the cinema, as in the library.
        let first = cinema.or(if home.is_none() { row["air"].as_str().filter(|d| !d.is_empty()) } else { None });
        row["days"] = json!([first, home]);
    }
    Ok(row)
}
/// Everything the page of one title shows, whether it is in the library or not.
fn title(db: &Connection, kind: &str, item: Option<i64>, tmdb: Option<i64>) -> Result<Value> {
    let tv = series_kind(kind)?;
    let item = match (item, tmdb) {
        (Some(id), _) => Some(id),
        (None, Some(id)) => owned(db, kind, id)?,
        _ => bail!("Choose a title"),
    };
    let Some(item) = item else {
        let id = tmdb.context("Choose a title")?;
        let source = tmdb::Tmdb::new(db)?;
        let mut card = cards(db, &json!([found(&source, kind, id)?]))?.remove(0);
        if tv {
            let asked = waiting(db, kind, id)?.unwrap_or_default();
            card["seasons"] = listed(&source, id)?
                .into_iter()
                .map(|(n, total, air)| json!({"season":n,"total":total,"air":air,"files":0,"state":if asked.contains(&n) { "requested" } else { "" },"episodes":[]}))
                .collect();
        }
        return Ok(card);
    };
    let (name, tmdb) = stored(db, kind, item)?;
    let about = tmdb.map_or(Ok(json!({})), |id| tmdb::cached(db, kind, id))?;
    let poster = cover(db, kind, tmdb)?;
    let all = members(db, kind, item, &Scope::default())?;
    let mut out = json!({"kind":kind,"id":item,"tmdb":tmdb,"title":name,"year":"","poster":poster,"summary":about["summary"],"genres":about["genres"],"runtime":about["runtime"],"state":standing(db, kind, item)?,"download":download(db, &all)?,"next":upcoming(db, &all)?,"release":release(db, kind, &all, held(db, kind, item, None)?)?});
    if !tv {
        let (title, year) = folders::dated(&name);
        let (quality, summary): (i64, Option<String>) = db
            .prepare_cached("SELECT m.quality,d.summary FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE m.id=?")?
            .query_row([item], |r| Ok((r.get(0)?, r.get(1)?)))?;
        out["title"] = json!(title);
        out["year"] = json!(year);
        out["quality"] = if quality < 0 { Value::Null } else { json!(quality::title(db, quality, false)?) };
        if out["summary"].is_null() {
            out["summary"] = json!(summary);
        }
        return Ok(out);
    }
    let premiered: Option<String> = db.prepare_cached("SELECT premiered FROM shows WHERE series=?")?.query_row([&name], |r| r.get(0)).optional()?.flatten();
    out["year"] = json!(year(premiered.as_deref().unwrap_or_default()));
    let asked = tmdb.map_or(Ok(None), |id| waiting(db, kind, id))?.unwrap_or_default();
    let mut seasons: Vec<Value> = vec![];
    let mut st = db.prepare_cached("SELECT d.season,d.episode,coalesce(d.subtitle,''),m.air,m.quality FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE AND d.season IS NOT NULL ORDER BY d.season,d.episode")?;
    let rows = st
        .query_map([&name], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (season, episode, title, air, quality) in rows {
        if seasons.last().is_none_or(|s| s["season"] != season) {
            let all = members(db, kind, item, &Scope { seasons: vec![season], episode: None })?;
            let now = tally(db, &all)?;
            let state = match now.state() {
                "" if held(db, kind, item, Some(season))? => "approved",
                "" if asked.contains(&season) => "requested",
                state => state,
            };
            let first: Option<String> = db.prepare_cached("SELECT min(nullif(substr(air,1,10),'')) FROM media WHERE id IN(SELECT value FROM json_each(?))")?.query_row([json!(all).to_string()], |r| r.get(0))?;
            seasons.push(json!({"season":season,"air":first,"files":now.files,"state":state,"download":download(db, &all)?,"open":missing(db, &name, season)? && !asked.contains(&season),"episodes":[]}));
        }
        let last = seasons.last_mut().context("Missing season")?;
        let quality = if quality < 0 { Value::Null } else { json!(quality::title(db, quality, true)?) };
        last["episodes"].as_array_mut().context("Missing episodes")?.push(json!({"episode":episode,"title":title,"air":air,"quality":quality}));
    }
    for season in &mut seasons {
        season["total"] = json!(season["episodes"].as_array().map_or(0, Vec::len));
    }
    out["seasons"] = json!(seasons);
    Ok(out)
}
/// Whether a season lacks episodes that nobody has asked Slayarr to look for. Approved ones that are not out yet were asked
/// for, also when an administrator starts their download.
fn missing(db: &Connection, name: &str, season: i64) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE AND d.season=? AND m.quality<0 AND m.monitored=0
 AND NOT((m.air='' OR date(m.air)>date('now')) AND EXISTS(SELECT 1 FROM requests r JOIN api_ids a ON a.domain='series' AND a.id=r.item AND a.label=d.series COLLATE NOCASE JOIN json_each(r.parts) p ON p.value=d.season WHERE r.action='add' AND r.kind='series' AND r.state='approved'))")?
        .exists(params![name, season])?)
}
/// How a request stands. What was approved follows the library.
fn progress(db: &Connection, r: &Request) -> Result<&'static str> {
    Ok(match r.state.as_str() {
        "pending" | "working" => "pending",
        "declined" => "declined",
        "resolved" => "resolved",
        _ => {
            let Some(item) = r.item else { return Ok("approved") };
            let now = tally(db, &members(db, &r.kind, item, &r.scope())?)?;
            if r.action == "upgrade" {
                match now {
                    t if t.coming > 0 => "downloading",
                    t if t.files > 0 && t.below == 0 => "available",
                    _ => "approved",
                }
            } else {
                match now.state() {
                    "" => "approved",
                    state => state,
                }
            }
        }
    })
}
/// Requests as the pages list them. Only the administrator learns who asked.
fn list(db: &Connection, person: Option<i64>) -> Result<Vec<Value>> {
    tmdb::expire(db)?;
    let mut st = db.prepare_cached(&format!(
        "SELECT {FIELDS},r.id,r.title,r.year,r.poster,r.problem,r.note,r.reply,r.created,p.name,x.summary,y.request,y.first,y.home FROM requests r LEFT JOIN people p ON p.id=r.person LEFT JOIN request_texts x ON x.request=r.id LEFT JOIN request_days y ON y.request=r.id WHERE ?1 IS NULL OR r.person=?1 ORDER BY ?1 IS NULL AND r.state NOT IN('pending','working'),r.id DESC LIMIT 500"
    ))?;
    let rows = st
        .query_map([person], |r| {
            let mut row = json!({"id":r.get::<_, i64>(9)?,"title":r.get::<_, String>(10)?,"year":r.get::<_, String>(11)?,"poster":r.get::<_, Option<String>>(12)?,
                "problem":r.get::<_, String>(13)?,"note":r.get::<_, String>(14)?,"reply":r.get::<_, String>(15)?,"created":r.get::<_, i64>(16)?,"summary":r.get::<_, Option<String>>(18)?});
            if person.is_none() {
                row["person"] = json!(r.get::<_, Option<String>>(17)?);
            }
            let days = r.get::<_, Option<i64>>(19)?.is_some().then_some((r.get::<_, Option<String>>(20)?, r.get::<_, Option<String>>(21)?));
            Ok((request(r)?, row, days))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(r, mut row, days)| {
            let (mut coming, mut next, mut files, mut total) = (Value::Null, None, None, None);
            if let Some(item) = r.item.filter(|_| r.state == "approved") {
                let all = members(db, &r.kind, item, &r.scope())?;
                (coming, next) = (download(db, &all)?, upcoming(db, &all)?);
                if r.kind == "series" {
                    (files, total) = (Some(tally(db, &all)?.files), Some(all.len()));
                }
            }
            // Only a new title or season is waited for. One that has left the library is known by its request alone.
            let mut out = Value::Null;
            if r.action == "add" && matches!(r.state.as_str(), "pending" | "working" | "approved") {
                let all = r.item.map_or(Ok(vec![]), |item| members(db, &r.kind, item, &r.scope()))?;
                if !all.is_empty() {
                    out = release(db, &r.kind, &all, r.state == "approved")?;
                } else if let Some((first, home)) = days {
                    out = timing(db, r.kind == "movie", first.as_deref(), home.as_deref(), true, by_itself(db, &r.kind)?)?;
                }
            }
            for (key, value) in [
                ("release", out),
                ("action", json!(r.action)),
                ("kind", json!(r.kind)),
                ("tmdb", json!(r.tmdb)),
                ("item", json!(r.item)),
                ("seasons", if r.action == "add" { json!(r.parts) } else { json!([]) }),
                ("season", json!(r.season)),
                ("episode", json!(r.episode)),
                ("profile", json!(r.profile)),
                ("state", json!(progress(db, &r)?)),
                ("download", coming),
                ("next", json!(next)),
                ("files", json!(files)),
                ("total", json!(total)),
            ] {
                row[key] = value;
            }
            Ok(row)
        })
        .collect()
}
/// What a person may ask for. 0 is no limit.
struct Limits {
    movies: i64,
    seasons: i64,
    days: i64,
    lookups: i64,
}
const LIMITS: [&str; 3] = ["movies", "seasons", "lookups"];
/// The days in which requests count, unless the settings name others.
const DAYS: i64 = 7;
fn limit(db: &Connection, what: &str) -> Result<Option<i64>> {
    Ok(catalog::option(db, &format!("request_limit_{what}"))?.parse().ok())
}
/// The limits of a person: their own, or else those in the settings. Administrators have none.
fn limits(db: &Connection, person: i64) -> Result<Option<Limits>> {
    let own = db
        .prepare_cached("SELECT l.movies,l.seasons,l.lookups FROM accounts a LEFT JOIN person_limits l ON l.person=a.id WHERE a.id=? AND a.admin=0")?
        .query_row([person], |r| Ok([r.get::<_, Option<i64>>(0)?, r.get(1)?, r.get(2)?]))
        .optional()?;
    let Some([movies, seasons, lookups]) = own else { return Ok(None) };
    let most = |own: Option<i64>, what: &str| -> Result<i64> { Ok(own.or(limit(db, what)?).unwrap_or(0)) };
    Ok(Some(Limits { movies: most(movies, "movies")?, seasons: most(seasons, "seasons")?, days: limit(db, "days")?.unwrap_or(DAYS), lookups: most(lookups, "lookups")? }))
}
/// Lookups at TMDB count for this person while the result lives.
pub fn lookups(db: &Connection, person: i64) -> Result<Option<outbound::Asking>> {
    Ok(limits(db, person)?.map(|l| outbound::asking(person, l.lookups)))
}
/// The movies or seasons that somebody asked for lately, oldest first: when, and how many. Declined ones don't count.
fn spent(db: &Connection, person: i64, kind: &str, days: i64) -> Result<Vec<(i64, i64)>> {
    Ok(db
        .prepare_cached("SELECT created,iif(kind='movie',1,json_array_length(parts)) FROM requests WHERE person=? AND kind=? AND (action='add' OR parts<>'[]') AND state<>'declined' AND created>unixepoch()-?*86400 ORDER BY created")?
        .query_map(params![person, kind, days], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Refuses `new` more movies or seasons to somebody who would then have more than they may.
fn allow(db: &Connection, person: i64, kind: &str, new: i64) -> Result<()> {
    let Some(l) = limits(db, person)? else { return Ok(()) };
    let (most, word) = if kind == "movie" { (l.movies, "movie") } else { (l.seasons, "season") };
    let past = spent(db, person, kind, l.days)?;
    let used: i64 = past.iter().map(|(_, n)| n).sum();
    if most == 0 || used + new <= most {
        return Ok(());
    }
    let counted = |n: i64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let rule = format!("You can ask for {} in {}", counted(most, word), counted(l.days, "day"));
    if new > most {
        return Err(outbound::Limited(format!("{rule}. Choose fewer."), None).into());
    }
    // As soon as enough of the oldest are out of the way.
    let (mut left, mut free) = (used, 0);
    for (at, n) in past {
        left -= n;
        free = at;
        if left + new <= most {
            break;
        }
    }
    let now: i64 = db.query_row("SELECT unixepoch()", [], |r| r.get(0))?;
    let wait = (free + l.days * 86400 - now).max(1);
    let rest = match most - used {
        n if n > 0 => format!("{n} left"),
        _ => "none left".into(),
    };
    Err(outbound::Limited(format!("{rule}, and you have {rest}. Please wait and try again in {}.", outbound::span(wait)), Some(wait)).into())
}
/// How much of their limits somebody has used, for the pages. Null where there is no limit.
fn usage(db: &Connection, person: i64) -> Result<Value> {
    let Some(l) = limits(db, person)? else { return Ok(Value::Null) };
    let of = |most: i64, kind: &str| -> Result<Value> {
        Ok(if most == 0 { Value::Null } else { json!({"limit":most,"used":spent(db, person, kind, l.days)?.iter().map(|(_, n)| n).sum::<i64>()}) })
    };
    Ok(json!({"days":l.days,"movies":of(l.movies, "movie")?,"seasons":of(l.seasons, "series")?}))
}
/// A number from a form. Empty means that none was chosen.
fn amount(f: &Fields, name: &str, least: i64, most: i64) -> Result<Option<i64>> {
    let text = f.get(name).map_or("", |s| s.trim());
    if text.is_empty() {
        return Ok(None);
    }
    let n = text.parse().ok().filter(|n| (least..=most).contains(n));
    Ok(Some(n.with_context(|| format!("Enter a whole number from {least} to {most}, or leave the field empty"))?))
}
const MOST: i64 = 10000;
/// Take in a request. What trusted people ask for is carried out at once.
fn ask(db: &mut Connection, person: i64, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", |s| s.trim());
    let number = |k: &str| -> Result<Option<i64>> {
        match get(k) {
            "" => Ok(None),
            s => Ok(Some(s.parse().with_context(|| format!("Invalid {k}"))?)),
        }
    };
    let (action, kind, note) = (get("action"), get("kind"), get("note"));
    let tv = series_kind(kind)?;
    ensure!(note.chars().count() <= 500, "Keep the note below 500 characters");
    let (mut parts, mut season, mut episode, mut problem, mut profile) = (vec![], None, None, "", None);
    let (tmdb, item, title, year, poster, summary);
    let mut days = None;
    let counting = lookups(db, person)?;
    match action {
        "add" => {
            let id = number("tmdb")?.filter(|n| *n > 0).context("Choose a title")?;
            let own = owned(db, kind, id)?;
            let wanted = get("seasons").split(',').filter(|s| !s.trim().is_empty()).map(|s| s.trim().parse::<i64>()).collect::<Result<BTreeSet<_>, _>>().ok();
            // TMDB is only asked about what the library does not have, which may be a new season.
            let mut stored = own.map(|n| self::title(db, kind, Some(n), None)).transpose()?;
            if tv {
                let has = |n: &i64| stored.as_ref().is_some_and(|s| s["seasons"].as_array().into_iter().flatten().any(|s| s["season"] == *n));
                if !wanted.as_ref().is_some_and(|w| w.iter().all(has)) {
                    stored = None;
                }
            }
            let (card, seasons) = if let Some(card) = stored {
                let seasons = card["seasons"].as_array().into_iter().flatten().filter_map(|s| Some((s["season"].as_i64()?, 0, s["air"].as_str().map(str::to_owned)))).collect();
                if !tv {
                    let of = "SELECT cinema,min(coalesce(digital,physical),coalesce(physical,digital)) FROM film_release WHERE id=?";
                    days = Some(db.prepare_cached(of)?.query_row([own], |r| Ok([r.get(0)?, r.get(1)?]))?);
                }
                (card, seasons)
            } else {
                let source = tmdb::Tmdb::new(db)?;
                let row = found(&source, kind, id)?;
                if !tv {
                    days = Some([0, 1].map(|n| row["days"][n].as_str().map(str::to_owned)));
                }
                (cards(db, &json!([row]))?.remove(0), if tv { listed(&source, id)? } else { vec![] })
            };
            if tv {
                let known: BTreeSet<i64> = seasons.iter().map(|(n, ..)| *n).collect();
                let wanted = wanted.filter(|w| !w.is_empty() && w.is_subset(&known)).context("Choose at least one season of this series")?;
                days = Some([seasons.into_iter().filter(|(n, ..)| wanted.contains(n)).filter_map(|(.., air)| air).min(), None]);
                parts = wanted.into_iter().collect();
            }
            let text = |k: &str| card[k].as_str().unwrap_or_default().to_owned();
            (tmdb, item, title, year) = (Some(id), own, text("title"), text("year"));
            (poster, summary) = (card["poster"].as_str().map(str::to_owned), text("summary"));
        }
        "fix" | "upgrade" => {
            // Another library may have a title that Slayarr does not follow yet. It is taken in when the request is approved.
            let (id, new) = (number("id")?, number("tmdb")?.filter(|n| *n > 0));
            let id = match new {
                Some(n) if id.is_none() => owned(db, kind, n)?,
                _ => Some(id.context("Choose a title")?),
            };
            let card = self::title(db, kind, id, new)?;
            if tv {
                (season, episode) = (number("season")?, number("episode")?);
                // Better quality may also be for a whole series.
                ensure!(season.is_some() || action == "upgrade" && episode.is_none(), "Choose a season");
            }
            if action == "fix" {
                problem = PROBLEMS.into_iter().find(|p| *p == get("problem")).context("Choose what the problem is")?;
            } else {
                profile = number("profile")?;
                profile.map_or(Ok(()), |p| quality::known(db, p))?;
            }
            if let Some(id) = id {
                let scope = Scope { seasons: season.into_iter().collect(), episode };
                must(tally(db, &members(db, kind, id, &scope)?)?.files > 0, 409, "There is no file for this yet")?;
            } else if tv {
                let known = card["seasons"].as_array().into_iter().flatten().filter_map(|s| s["season"].as_i64());
                parts = known.filter(|n| season.map_or(*n > 0, |s| s == *n)).collect();
                ensure!(!parts.is_empty(), "TMDB does not know this season");
            } else {
                parts = vec![0];
            }
            let text = |k: &str| card[k].as_str().unwrap_or_default().to_owned();
            (tmdb, item, title, year) = (card["tmdb"].as_i64(), id, text("title"), text("year"));
            (poster, summary) = (card["poster"].as_str().map(str::to_owned), text("summary"));
        }
        _ => bail!("Choose what to ask for"),
    }
    // Carrying the request out is Slayarr's own work.
    drop(counting);
    let tx = writing(db)?;
    if person > 0 {
        let open: i64 = tx.query_row("SELECT count(*) FROM requests WHERE person=? AND state='pending'", [person], |r| r.get(0))?;
        must(open < OPEN, 429, "Too many of your requests are waiting. Try again when some are decided.")?;
    }
    if action == "add" {
        let id = tmdb.context("Choose a title")?;
        let asked = waiting(&tx, kind, id)?;
        if tv {
            // Only seasons that would change something are left.
            let name = item.map(|n| stored(&tx, kind, n)).transpose()?.map(|(name, _)| name);
            let mut left = vec![];
            for n in parts {
                let new = match &name {
                    Some(name) => missing(&tx, name, n)? || members(&tx, kind, item.unwrap_or(0), &Scope { seasons: vec![n], episode: None })?.is_empty(),
                    None => true,
                };
                if new && !asked.as_ref().is_some_and(|a| a.contains(&n)) {
                    left.push(n);
                }
            }
            parts = left;
            must(!parts.is_empty(), 409, "These seasons were already asked for")?;
        } else {
            must(asked.is_none(), 409, "This movie was already asked for")?;
            let state = item.map_or(Ok(""), |n| standing(&tx, kind, n))?;
            must(state.is_empty(), 409, if state == "available" { "This movie is already in the library" } else { "This movie is already on its way" })?;
        }
    } else {
        let same = tx
            .prepare_cached("SELECT 1 FROM requests WHERE action=? AND kind=? AND (item=? OR item IS NULL AND tmdb=?) AND season IS ? AND episode IS ? AND state IN('pending','working')")?
            .exists(params![action, kind, item, tmdb, season, episode])?;
        must(!same, 409, "This was already asked for")?;
    }
    // Whatever brings a new title or season counts, so that a report is no way around the limits.
    if !parts.is_empty() || action == "add" {
        allow(&tx, person, kind, if tv { parts.len() as i64 } else { 1 })?;
    }
    tx.execute(
        "INSERT INTO requests(person,action,kind,tmdb,item,title,year,poster,parts,season,episode,problem,note,profile) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![person, action, kind, tmdb, item, title, year, poster, json!(parts).to_string(), season, episode, problem, note, profile],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute("INSERT INTO request_texts(request,summary) VALUES(?,?)", params![id, summary])?;
    if let Some([first, home]) = days {
        tx.execute("INSERT INTO request_days(request,first,home) VALUES(?,?,?)", params![id, first, home])?;
    }
    let trusted = person == 0 || tx.query_row("SELECT auto OR admin FROM accounts WHERE id=?", [person], |r| r.get(0))?;
    let (name, row) = (who_is(&tx, person)?, list(&tx, Some(person))?.into_iter().find(|r| r["id"] == id).context("The request is gone")?);
    // What people write in the note is between them and the administrator.
    log(&tx, &format!("Request {id}: {}", sentence(&name, &row)))?;
    tx.commit()?;
    // Better quality without a profile is a question to the administrator.
    let ready = action != "upgrade" || profile.is_some();
    if trusted
        && ready
        && let Err(e) = decide(db, id, if action == "fix" { "replace" } else { "approve" }, &Fields::new())
    {
        // It waits for the administrator instead.
        log(db, &format!("{} could not be approved by itself. {}", named(db, id)?, logs::redact(&e.to_string())))?;
    }
    let row = list(db, Some(person))?.into_iter().find(|r| r["id"] == id).context("The request is gone")?;
    // An administrator needs no word of what they asked for themselves.
    if person > 0 && !db.query_row("SELECT admin FROM accounts WHERE id=?", [person], |r| r.get::<_, bool>(0))? {
        tell(db, &name, &row, item, tmdb)?;
    }
    Ok(json!({"request":row}))
}
fn who_is(db: &Connection, person: i64) -> Result<String> {
    if person == 0 {
        return Ok("Administrator".into());
    }
    Ok(db.query_row("SELECT name FROM people WHERE id=?", [person], |r| r.get(0)).optional()?.unwrap_or_else(|| "Somebody".into()))
}
/// A request and its title, for the log.
fn named(db: &Connection, id: i64) -> Result<String> {
    let title: Option<String> = db.prepare_cached("SELECT title FROM requests WHERE id=?")?.query_row([id], |r| r.get(0)).optional()?;
    Ok(format!("Request {id} for {}", title.unwrap_or_else(|| "a title".into())))
}
/// Who asked for what.
fn sentence(name: &str, row: &Value) -> String {
    let text = |k: &str| row[k].as_str().unwrap_or_default();
    let season = |n: i64| if n == 0 { "Specials".to_owned() } else { format!("Season {n}") };
    let mut title = text("title").to_owned();
    if !text("year").is_empty() {
        title += &format!(" ({})", text("year"));
    }
    title.extend(row["seasons"].as_array().into_iter().flatten().filter_map(Value::as_i64).map(|n| format!(", {}", season(n))));
    if let Some(n) = row["season"].as_i64() {
        title += &format!(", {}", season(n));
    }
    if let Some(n) = row["episode"].as_i64() {
        title += &format!(", episode {n}");
    }
    let problem = match text("problem") {
        "video" => "the picture of ",
        "audio" => "the sound of ",
        "subtitles" => "the subtitles of ",
        _ => "",
    };
    match text("action") {
        "fix" => format!("{name} reported a problem with {problem}{title}"),
        "upgrade" => format!("{name} asked for better quality of {title}"),
        _ => format!("{name} asked for {title}"),
    }
}
/// Tells the bell and the connections about a new request, in one sentence.
fn tell(db: &Connection, name: &str, row: &Value, item: Option<i64>, tmdb: Option<i64>) -> Result<()> {
    let text = |k: &str| row[k].as_str().unwrap_or_default();
    let mut message = sentence(name, row);
    let note = text("note").split_whitespace().collect::<Vec<_>>().join(" ");
    if !note.is_empty() {
        message += &format!(". “{note}”");
    }
    let approved = !matches!(text("state"), "pending" | "declined");
    if approved {
        message += ". Approved at once.";
    }
    notices::requested(db, &message, item, &json!({"id":row["id"],"person":name,"action":row["action"],"kind":row["kind"],"title":row["title"],"year":row["year"],"tmdbId":tmdb,
        "seasons":row["seasons"],"season":row["season"],"episode":row["episode"],"problem":row["problem"],"note":note,"approved":approved}));
    Ok(())
}
fn log(db: &Connection, what: &str) -> Result<()> {
    db.execute("INSERT INTO events(note) VALUES(?)", [what])?;
    Ok(())
}
/// What the request page may ask. Anything not named here does not exist for it.
pub fn portal(db: &mut Connection, who: Access, route: &str, f: &Fields, cookies: &str) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", |s| s.trim());
    let number = |k: &str| get(k).parse::<i64>().ok();
    let person = match who {
        Access::Admin(id) | Access::Person(id) => id,
        Access::Nobody => bail!("Sign in first"),
    };
    let page = number("page").unwrap_or(1).clamp(1, 500);
    // A request does this itself, for the part that looks something up.
    let _counting = if matches!(route, "search" | "discover" | "title") { lookups(db, person)? } else { None };
    match route {
        "me" => {
            let (name, auto, own): (String, bool, bool) = if person == 0 {
                ("Administrator".into(), true, false)
            } else {
                db.query_row("SELECT name,auto OR admin,own FROM accounts WHERE id=?", [person], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            };
            let profiles: Vec<Value> = quality::all(db)?.iter().map(|p| p.brief()).collect();
            Ok(json!({"name":name,"admin":who.admin(),"auto":auto,"password":own,"profiles":profiles,"lookup":!catalog::option(db, "tmdb")?.is_empty()}))
        }
        "search" => {
            tmdb::expire(db)?;
            let q = get("q");
            // With pages, the library comes first, and TMDB is only asked for the next one or when the library has nothing.
            let own = if number("page").is_some() { at_hand(db, q)? } else { vec![] };
            if page == 1 && !own.is_empty() {
                // Only an ID at TMDB or a name can also stand for something else.
                let more = tmdb::named(q, false).is_ok_and(|n| n.is_none()) || q.to_lowercase().starts_with("tmdb");
                return Ok(json!({"items":own,"more":more}));
            }
            let source = tmdb::Tmdb::new(db)?;
            let films = cards(db, &tmdb::typed(&source, "movie", q)?)?;
            let shows = cards(db, &tmdb::typed(&source, "series", q)?)?;
            // The best matches of both come first.
            let (mut films, mut shows, mut items) = (films.into_iter(), shows.into_iter(), vec![]);
            loop {
                let pair = [films.next(), shows.next()];
                if pair.iter().all(Option::is_none) {
                    break;
                }
                items.extend(pair.into_iter().flatten());
            }
            items.retain(|i: &Value| !own.iter().any(|o| o["kind"] == i["kind"] && o["id"] == i["id"]));
            Ok(json!({"items":items,"more":false}))
        }
        "discover" => {
            ensure!(matches!(get("mode"), "trending" | "movie" | "tv"), "Choose a list");
            let found = tmdb::discover(db, &tmdb::Tmdb::new(db)?, get("mode"), 0, page)?;
            Ok(json!({"items":cards(db, &found["items"])?,"more":found["pages"].as_i64().unwrap_or(1) > page}))
        }
        "library" => {
            tmdb::expire(db)?;
            library(db, get("kind"), get("q"), page as usize - 1)
        }
        "title" => {
            tmdb::expire(db)?;
            title(db, get("kind"), number("id"), number("tmdb"))
        }
        "downloads" => downloads(db),
        "request" => ask(db, person, f),
        "mine" => Ok(json!({"items":list(db, Some(person))?,"limits":usage(db, person)?})),
        "withdraw" => {
            let about = named(db, number("id").unwrap_or(0))?;
            let gone = db.execute("DELETE FROM requests WHERE id=? AND person=? AND state='pending'", params![number("id"), person])?;
            must(gone == 1, 404, "Not found among your open requests")?;
            log(db, &format!("{about} was withdrawn by {}", who_is(db, person)?))?;
            Ok(json!({"message":"Request withdrawn"}))
        }
        "password" => {
            ensure!(person > 0, "Only an account has a password");
            // Passwords keep their spaces.
            let whole = |k: &str| f.get(k).map_or("", String::as_str);
            account::change_password(db, person, whole("current"), whole("password"))?;
            account::sign_out(db, person, Some(cookies))?;
            log(db, &format!("{} changed their password", who_is(db, person)?))?;
            Ok(json!({"message":"Password changed"}))
        }
        _ => bail!("Unknown request"),
    }
}

/// What the settings hold for `movie`, `series` or `anime`: a profile and a root folder. Without a profile, anime takes
/// that of the other series.
fn defaults(db: &Connection, kind: &str) -> Result<(i64, Option<i64>)> {
    let kept = |what: &str| -> Result<Option<i64>> { Ok(catalog::option(db, &format!("request_{kind}_{what}"))?.parse().ok()) };
    // A profile or folder that has gone since does not count.
    let mut profile = kept("profile")?.filter(|p| quality::known(db, *p).is_ok());
    if profile.is_none() && kind == "anime" {
        profile = Some(defaults(db, "series")?.0);
    }
    let roots = roots(db, kind)?;
    let root = kept("root")?.filter(|n| roots.iter().any(|(id, _)| id == n));
    Ok((profile.unwrap_or(quality::DEFAULT), root))
}
/// Where approved titles go, unless the administrator says otherwise. Without a folder in the settings, films, series
/// and anime each go to one that is named for them. Failing that, anime goes where other series do, and the rest to the
/// usual folder if it exists, or else to the first of the person's own that is not for anime.
pub fn place(db: &Connection, kind: &str) -> Result<(i64, Option<(i64, String)>)> {
    let (profile, root) = defaults(db, kind)?;
    let all = roots(db, kind)?;
    let own = match root {
        Some(id) => all.iter().find(|(n, _)| *n == id),
        None if kind == "anime" => match all.iter().find(|(_, path)| anime::named(path)) {
            Some(own) => Some(own),
            None => return Ok((profile, place(db, "series")?.1)),
        },
        None => {
            let mut other = all.iter().filter(|(id, path)| *id != 1 && !anime::named(path));
            let usual = all.iter().find(|(_, path)| path == roots::usual(kind) && Path::new(path).is_dir());
            match other.clone().find(|(_, path)| roots::named(path, kind)) {
                Some(own) => Some(own),
                None if usual.is_some() => usual,
                None => other.next().or(all.first()),
            }
        }
    };
    Ok((profile, own.cloned()))
}
fn roots(db: &Connection, kind: &str) -> Result<Vec<(i64, String)>> {
    let kind = if kind == "anime" { "series" } else { kind };
    roots::of(db, kind)
}
fn send(db: &mut Connection, method: Method, url: &str, body: &Value) -> Result<Value> {
    Ok(integration::write(db, &method, url, body.to_string().as_bytes())?.0)
}
/// Take in a title that only another library has, and look for what the report is about. A file that Slayarr finds in the
/// title's folder is treated like any other. One that it can't reach stays where it is.
fn adopt(db: &mut Connection, r: &Request, f: &Fields, tags: &[i64]) -> Result<i64> {
    let id = r.tmdb.context("This request names no title")?;
    let own = owned(db, &r.kind, id)?;
    if let Some(item) = own.filter(|_| r.action == "fix") {
        // The report was about a file from elsewhere, not about one that Slayarr has got since.
        ensure!(tally(db, &members(db, &r.kind, item, &r.scope())?)?.files == 0, "Slayarr has got a file for this since. Resolve this report, unless that file is broken too: then it needs a new report.");
    }
    let item = match own {
        Some(item) => item,
        None => add(db, r, f, tags)?,
    };
    let now = Request { action: r.action.clone(), kind: r.kind.clone(), parts: r.parts.clone(), state: r.state.clone(), item: Some(item), ..*r };
    let all = members(db, &r.kind, item, &now.scope())?;
    let first = *all.first().context("TMDB does not know this episode")?;
    if folders::home(db, first)?.0.is_some_and(|folder| folder.is_dir()) {
        library::scan(db)?;
    }
    if r.action == "upgrade" && tally(db, &all)?.files > 0 {
        upgrade(db, &now, f)?;
    } else {
        if r.kind == "series" {
            let (name, _) = stored(db, &r.kind, item)?;
            let tx = writing(db)?;
            series::monitor(&tx, &name, true)?;
            tx.commit()?;
        }
        replace(db, &now)?;
    }
    Ok(item)
}
/// Whether a film can be downloaded by now.
fn out(db: &Connection, item: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT available FROM film_release WHERE id=?")?.query_row([item], |r| r.get(0))?)
}
/// Monitors a film and looks for it.
fn want(db: &mut Connection, item: i64, tags: &[i64]) -> Result<()> {
    send(db, Method::Put, "/radarr/api/v3/movie/editor", &json!({"movieIds":[item],"monitored":true,"tags":tags,"applyTags":"add"}))?;
    commands::request(db, "radarr", &json!({"name":"MoviesSearch","movieIds":[item]}))?;
    Ok(())
}
/// Monitors the seasons that a request names and looks for them. With `hold`, episodes that are not out yet stay as they
/// are, and so does their season, because a monitored season passes that on to episodes that TMDB lists later.
fn want_seasons(db: &mut Connection, r: &Request, item: i64, tags: &[i64], hold: bool) -> Result<()> {
    let mut show = compat::read(db, &format!("/sonarr/api/v3/series/{item}"))?;
    let (mut whole, mut episodes) = (vec![], vec![]);
    for n in &r.parts {
        let all = members(db, &r.kind, item, &Scope { seasons: vec![*n], episode: None })?;
        let aired: Vec<i64> = if hold {
            db.prepare_cached("SELECT id FROM media WHERE id IN(SELECT value FROM json_each(?)) AND air<>'' AND date(air)<=date('now') ORDER BY id")?
                .query_map([json!(all).to_string()], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            all.clone()
        };
        if !hold || !all.is_empty() && aired.len() == all.len() {
            whole.push(*n);
        }
        episodes.extend(aired);
    }
    show["monitored"] = json!(true);
    if let Some(own) = show["tags"].as_array_mut() {
        own.extend(tags.iter().map(|t| json!(t)));
    }
    for season in show["seasons"].as_array_mut().into_iter().flatten() {
        if season["seasonNumber"].as_i64().is_some_and(|n| whole.contains(&n)) {
            season["monitored"] = json!(true);
        }
    }
    send(db, Method::Put, &format!("/sonarr/api/v3/series/{item}"), &show)?;
    if !episodes.is_empty() {
        send(db, Method::Put, "/sonarr/api/v3/episode/monitor", &json!({"episodeIds":episodes,"monitored":true}))?;
    }
    if !hold {
        for n in &r.parts {
            commands::request(db, "sonarr", &json!({"name":"SeasonSearch","seriesId":item,"seasonNumber":n}))?;
        }
    } else if !episodes.is_empty() {
        commands::request(db, "sonarr", &json!({"name":"EpisodeSearch","episodeIds":episodes}))?;
    }
    Ok(())
}
/// Carry out a request for a new title or more seasons, as Seerr does. Returns the title's number in the library.
fn add(db: &mut Connection, r: &Request, f: &Fields, tags: &[i64]) -> Result<i64> {
    let id = r.tmdb.context("This request names no title")?;
    let chosen = |k: &str| f.get(k).filter(|s| !s.trim().is_empty()).map(|s| s.trim().parse::<i64>()).transpose();
    let own = owned(db, &r.kind, id)?;
    // A new series is what the administrator says, or else what TMDB makes of it.
    let kind = match f.get("type").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        _ if r.kind == "movie" || own.is_some() => "",
        Some(kind) => kind,
        None => anime::look(db, &tmdb::Tmdb::new(db)?, id)?,
    };
    let (profile, root) = place(db, if kind == "anime" { kind } else { &r.kind })?;
    let profile = chosen("profile")?.or(r.profile).unwrap_or(profile);
    quality::known(db, profile)?;
    // For a report, only what it names is looked for, and that comes later.
    let new = r.action == "add";
    // What is not out yet waits for an administrator if the settings say so, until one asks for it with `now`.
    let hold = new && !f.contains_key("now") && !by_itself(db, &r.kind)?;
    if let Some(item) = own {
        if r.kind != "movie" {
            want_seasons(db, r, item, tags, hold)?;
        } else if hold && !out(db, item)? {
            send(db, Method::Put, "/radarr/api/v3/movie/editor", &json!({"movieIds":[item],"tags":tags,"applyTags":"add"}))?;
        } else {
            want(db, item, tags)?;
        }
        return Ok(item);
    }
    let (_, folder) = match chosen("root")? {
        Some(id) => roots(db, &r.kind)?.into_iter().find(|(n, _)| *n == id).context("Choose a root folder of this kind")?,
        None => root.context("Add a root folder first")?,
    };
    let added = if r.kind == "movie" {
        send(db, Method::Post, "/radarr/api/v3/movie", &json!({"tmdbId":id,"qualityProfileId":profile,"rootFolderPath":folder,"minimumAvailability":"released","monitored":!hold,"tags":tags,"addOptions":{"searchForMovie":new && !hold}}))?
    } else {
        ensure!(matches!(kind, "standard" | "anime" | "daily"), "Choose a series type");
        let seasons: Vec<Value> = listed(&tmdb::Tmdb::new(db)?, id)?.into_iter().map(|(n, ..)| json!({"seasonNumber":n,"monitored":new && !hold && r.parts.contains(&n)})).collect();
        send(db, Method::Post, "/sonarr/api/v3/series", &json!({"tmdbId":id,"qualityProfileId":profile,"rootFolderPath":folder,"seasons":seasons,"seasonFolder":true,"seriesType":kind,"monitored":true,"tags":tags,"monitorNewItems":"none","addOptions":{"searchForMissingEpisodes":new && !hold}}))?
    };
    let item = added["id"].as_i64().context("The title was not added")?;
    // Now that its days are known, what is out already is looked for as usual.
    if hold && r.kind == "series" {
        want_seasons(db, r, item, &[], true)?;
    } else if hold && out(db, item)? {
        want(db, item, &[])?;
    }
    Ok(item)
}
/// Put a file in the recycle bin, never take its release again, and look for another one.
fn replace(db: &mut Connection, r: &Request) -> Result<()> {
    let item = r.item.context("This request names no title")?;
    let all = members(db, &r.kind, item, &r.scope())?;
    let tv = r.kind == "series";
    // Episodes in one file go together, also when only one of them was named.
    let files = db
        .prepare_cached("SELECT json_group_array(id) FROM media WHERE path IN(SELECT path FROM media WHERE path IS NOT NULL AND id IN(SELECT value FROM json_each(?))) GROUP BY path ORDER BY min(id)")?
        .query_map([json!(all).to_string()], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut lost: BTreeSet<i64> = BTreeSet::new();
    for file in &files {
        let ids: Vec<i64> = serde_json::from_str(file)?;
        // What came last is what is there now.
        let job: Option<i64> = db
            .prepare_cached("SELECT max(j.id) FROM job_media g JOIN jobs j ON j.id=g.job WHERE j.state='Completed' AND g.media_id IN(SELECT value FROM json_each(?))")?
            .query_row([file], |r| r.get(0))?;
        let key = if tv { "episodeFileIds" } else { "movieFileIds" };
        recycle::remove(db, if tv { "episode" } else { "movie" }, "v3", "bulk", &json!({key:ids}))?;
        lost.extend(ids);
        if let Some(job) = job {
            let tx = writing(db)?;
            tx.execute("UPDATE jobs SET state='Blocked' WHERE id=? AND state='Completed'", [job])?;
            tx.execute(
                "INSERT INTO transfer_state(job,message) VALUES(?,?) ON CONFLICT(job) DO UPDATE SET message=excluded.message",
                params![job, "Replaced because of a reported problem"],
            )?;
            tx.commit()?;
        }
    }
    // After an attempt that broke off, the files are gone already.
    if lost.is_empty() {
        lost.extend(all);
    }
    let ids: Vec<i64> = lost.into_iter().collect();
    // Deleting a file may have ended its monitoring, and only monitored titles take what is found.
    db.execute("UPDATE media SET monitored=1 WHERE id IN(SELECT value FROM json_each(?))", [json!(ids).to_string()])?;
    if tv {
        commands::request(db, "sonarr", &json!({"name":"EpisodeSearch","episodeIds":ids}))?;
    } else {
        commands::request(db, "radarr", &json!({"name":"MoviesSearch","movieIds":ids}))?;
    }
    Ok(())
}
/// Give a title a profile that is not content with its file, and look for a better one.
fn upgrade(db: &mut Connection, r: &Request, f: &Fields) -> Result<()> {
    let item = r.item.context("This request names no title")?;
    let chosen = f.get("profile").filter(|s| !s.trim().is_empty()).map(|s| s.trim().parse::<i64>()).transpose()?;
    let profile = chosen.or(r.profile).context("Choose a quality profile")?;
    let tx = writing(db)?;
    // The profile counts for the whole series, but only what was asked for is looked for.
    let all = members(&tx, &r.kind, item, &r.scope())?;
    if r.kind == "movie" {
        quality::assign(&tx, item, profile)?;
    } else {
        let (name, _) = stored(&tx, &r.kind, item)?;
        collection::assign_series(&tx, &name, profile)?;
        if r.season.is_some() && !series::choices(&tx, &name)?.0 {
            // Nobody wanted the rest of this series, so one episode must not wake it.
            tx.execute("DELETE FROM resting WHERE media_id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE)", [&name])?;
        }
        series::monitor(&tx, &name, true)?;
    }
    ensure!(
        tally(&tx, &all)?.below > 0,
        "With this quality profile nothing would be upgraded. Choose another one, or let it upgrade beyond the current quality in Settings."
    );
    tx.execute("UPDATE media SET monitored=1 WHERE quality>=0 AND unmet=1 AND id IN(SELECT value FROM json_each(?))", [json!(all).to_string()])?;
    tx.commit()?;
    if r.kind == "movie" {
        commands::request(db, "radarr", &json!({"name":"MoviesSearch","movieIds":[item]}))?;
    } else if r.season.is_some() {
        commands::request(db, "sonarr", &json!({"name":"EpisodeSearch","episodeIds":all}))?;
    } else {
        commands::request(db, "sonarr", &json!({"name":"SeriesSearch","seriesId":item}))?;
    }
    Ok(())
}
/// The administrator's answer. A request that could not be carried out stays open.
fn decide(db: &mut Connection, id: i64, decision: &str, f: &Fields) -> Result<()> {
    let reply = f.get("reply").map_or("", |s| s.trim());
    ensure!(reply.chars().count() <= 500, "Keep the reply below 500 characters");
    let r = db
        .prepare_cached(&format!("SELECT {FIELDS} FROM requests r WHERE id=?"))?
        .query_row([id], request)
        .optional()?
        .context("This request is gone")?;
    let end = match (decision, r.action.as_str()) {
        ("decline", _) => "declined",
        ("resolve", "fix" | "upgrade") => "resolved",
        ("approve", "add" | "upgrade") | ("replace", "fix") => "approved",
        _ => bail!("Choose a decision that fits this request"),
    };
    // Two decisions at once, or one while the first is still being carried out, must not both count.
    ensure!(db.execute("UPDATE requests SET state='working' WHERE id=? AND state='pending'", [id])? == 1, "This request was already decided");
    let done = match decision {
        "approve" if r.action == "add" => tags_for(db, id).and_then(|tags| add(db, &r, f, &tags)).map(Some),
        "approve" | "replace" if r.item.is_none() => tags_for(db, id).and_then(|tags| adopt(db, &r, f, &tags)).map(Some),
        "approve" => upgrade(db, &r, f).map(|()| r.item),
        "replace" => replace(db, &r).map(|()| r.item),
        _ => Ok(r.item),
    };
    match done {
        Ok(item) => {
            db.execute("UPDATE requests SET state=?,reply=?,item=? WHERE id=?", params![end, reply, item, id])?;
            log(db, &format!("{} was {}", named(db, id)?, if decision == "replace" { "answered with a new file" } else { end }))
        }
        Err(e) => {
            db.execute("UPDATE requests SET state='pending' WHERE id=?", [id])?;
            Err(e)
        }
    }
}
/// Requests that were being carried out when Slayarr stopped are open again.
pub fn reopen(db: &Connection) -> Result<()> {
    db.execute("UPDATE requests SET state='pending' WHERE state='working'", [])?;
    settle(db)
}
/// The tags of whoever made a request. Somebody new from the media server may have none yet.
fn tags_for(db: &Connection, request: i64) -> Result<Vec<i64>> {
    settle(db)?;
    let tags: Option<String> = db.prepare_cached("SELECT d.tags FROM requests r JOIN person_details d ON d.person=r.person WHERE r.id=?")?.query_row([request], |r| r.get(0)).optional()?;
    Ok(tags.as_deref().map(tags::read).unwrap_or_default())
}
/// People without tags get one now. Administrators decide for themselves.
fn settle(db: &Connection) -> Result<()> {
    let people = db
        .prepare_cached("SELECT id,name FROM accounts WHERE admin=0 AND id NOT IN(SELECT person FROM person_details) ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
    for (id, name) in people {
        db.execute("INSERT INTO person_details(person,tags) VALUES(?,?)", params![id, tags::store([tags::personal(db, &name)?])])?;
    }
    Ok(())
}
/// Takes today's request keys, tags and links along into a backup that is about to be restored. Tags go by their labels,
/// because the same number may be another tag there.
pub fn carry(db: &Connection, backup: &Connection) -> Result<()> {
    for name in ["request_key", companion::KEY] {
        backup.execute("DELETE FROM options WHERE name=?", [name])?;
        let key = catalog::option(db, name)?;
        if !key.is_empty() {
            backup.execute("INSERT INTO options(name,value) VALUES(?,?)", [name, &key])?;
        }
    }
    let mut st = db.prepare(&format!("SELECT p.name,{},d.jellyfin FROM person_details d JOIN people p ON p.id=d.person", tags::labels("d.tags")))?;
    let today = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<(String, String, Option<String>)>>>()?;
    // First every link that somebody has today, so that none is there twice.
    for (name, _, link) in &today {
        backup.execute("UPDATE person_details SET jellyfin=NULL WHERE jellyfin=?1 OR person=(SELECT id FROM people WHERE name=?2)", params![link, name])?;
    }
    for (name, labels, link) in today {
        backup.execute(
            "INSERT INTO person_details(person,tags,jellyfin) SELECT id,?2,?3 FROM people WHERE name=?1 ON CONFLICT(person) DO UPDATE SET tags=excluded.tags,jellyfin=excluded.jellyfin",
            params![name, tags::typed(backup, &labels)?, link],
        )?;
    }
    // So do the limits of each person.
    let mut st = db.prepare("SELECT p.name,l.movies,l.seasons,l.lookups FROM people p LEFT JOIN person_limits l ON l.person=p.id")?;
    let today = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<Vec<(String, Option<i64>, Option<i64>, Option<i64>)>>>()?;
    for (name, movies, seasons, lookups) in today {
        backup.execute("INSERT OR REPLACE INTO person_limits(person,movies,seasons,lookups) SELECT id,?2,?3,?4 FROM people WHERE name=?1", params![name, movies, seasons, lookups])?;
    }
    settle(backup)
}
/// The account of a user of Jellyfin or a server like it: the one that is linked with the media server, or else the one
/// that a plugin or an administrator joined to them.
pub fn holder(db: &Connection, jellyfin: &str) -> Result<Option<i64>> {
    Ok(db
        .prepare_cached("SELECT person FROM (SELECT person,0 AS late FROM account_links WHERE lower(replace(subject,'-',''))=?1 UNION ALL SELECT person,1 FROM person_details WHERE jellyfin=?1) ORDER BY late LIMIT 1")?
        .query_row([jellyfin], |r| r.get(0))
        .optional()?)
}
/// The ID of a user at Jellyfin, which it writes with or without dashes.
pub fn guid(text: &str) -> Result<String> {
    let id = text.trim().replace('-', "").to_ascii_lowercase();
    ensure!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()), "A Jellyfin user ID has 32 characters, from 0 to 9 and a to f");
    Ok(id)
}
/// Makes an account without a password for a user of a media server, unless they have one. Says whether it is new.
pub fn join(db: &Connection, jellyfin: &str, name: &str) -> Result<bool> {
    let tx = writing(db)?;
    if holder(&tx, jellyfin)?.is_some() {
        return Ok(false);
    }
    let name = name.trim();
    // Whoever has the same name may be somebody else, so only the administrator joins the two.
    let taken = tx.prepare_cached("SELECT 1 FROM people WHERE name=?")?.exists([name])?;
    must(!taken, 409, &format!("There is already an account named {name}. If it is the same person, the administrator can enter the Jellyfin user ID {jellyfin} for it under Requests → Users."))?;
    let id = account::create(&tx, name, None, false, true)?;
    tx.execute("INSERT INTO person_details(person,tags,jellyfin) VALUES(?,?,?)", params![id, tags::store([tags::personal(&tx, name)?]), jellyfin])?;
    log(&tx, &format!("Added the user {name} from the media server"))?;
    tx.commit()?;
    Ok(true)
}
/// Gives an account the permissions with this name. Nothing changes without one.
fn permit(db: &Connection, id: i64, role: &str) -> Result<()> {
    match role {
        "admin" => account::set_role(db, id, Some(true)),
        // Without a server there is nothing to overrule, and a later link may still bring rights.
        "user" => {
            let linked: bool = db.query_row("SELECT here FROM accounts WHERE id=?", [id], |r| r.get(0))?;
            account::set_role(db, id, linked.then_some(false))
        }
        "server" => account::set_role(db, id, None),
        "" => Ok(()),
        _ => bail!("Choose what this person may do"),
    }
}
/// The accounts that a selection names.
fn several(f: &Fields) -> Result<BTreeSet<i64>> {
    let ids = f.get("ids").map_or("", String::as_str).split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::parse).collect::<Result<BTreeSet<i64>, _>>().context("Invalid ID")?;
    ensure!(!ids.is_empty(), "Select at least one user");
    Ok(ids)
}
/// Changes many accounts in one step, or none of them if one can't be changed. What is not named stays as it is.
fn edit_people(db: &Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", |s| s.trim());
    let choice = |k: &str| match get(k) {
        "" => Ok(None),
        "1" | "true" => Ok(Some(true)),
        "0" | "false" => Ok(Some(false)),
        _ => bail!("Choose yes or no"),
    };
    let (auto, enabled, all) = (choice("auto")?, choice("enabled")?, several(f)?);
    let tx = writing(db)?;
    settle(&tx)?;
    let named = f.get("tags").map(|typed| tags::typed(&tx, typed)).transpose()?.map(|t| tags::read(&t));
    for &id in &all {
        ensure!(
            tx.execute("UPDATE people SET auto=coalesce(?,auto),enabled=coalesce(?,enabled) WHERE id=?", params![auto, enabled, id])? == 1,
            "One of these users is gone. Refresh the page."
        );
        permit(&tx, id, get("role"))?;
        let Some(named) = &named else { continue };
        tx.execute("INSERT OR IGNORE INTO person_details(person) VALUES(?)", [id])?;
        let had = tags::read(&tx.query_row("SELECT tags FROM person_details WHERE person=?", [id], |r| r.get::<_, String>(0))?);
        let now = match get("how") {
            "add" => tags::store(had.into_iter().chain(named.iter().copied())),
            "remove" => tags::store(had.into_iter().filter(|t| !named.contains(t))),
            "replace" => tags::store(named.iter().copied()),
            _ => bail!("Choose what to do with the tags"),
        };
        tx.execute("UPDATE person_details SET tags=? WHERE person=?", params![now, id])?;
    }
    account::settle(&tx)?;
    // Whoever is no administrator any more gets a tag, as in the window of one user.
    settle(&tx)?;
    log(&tx, &format!("Updated {} users", all.len()))?;
    tx.commit()?;
    Ok(json!({"message":"Users updated"}))
}
/// The cookies of the browser that changes an account, which stays signed in.
pub const BROWSER: &str = "slayarr.browser";
fn save_person(db: &Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    let on = |k: &str| matches!(get(k), "1" | "true");
    let (name, password) = (get("name").trim(), get("password"));
    ensure!(account::guarded(db)?, "Create the administrator's account first");
    let link = f.get("jellyfin").map(|s| s.trim()).map(|s| if s.is_empty() { Ok(None) } else { guid(s).map(Some) }).transpose()?;
    let id = Some(get("id")).filter(|s| !s.is_empty()).map(str::parse::<i64>).transpose()?;
    let choices = household::choices(db, id, f)?;
    // Whoever comes from a media server needs no password.
    let linked = ["link_jellyfin", "link_plex"].iter().any(|k| !get(k).trim().is_empty());
    ensure!(!password.is_empty() || id.is_some() || linked || matches!(link, Some(Some(_))), "Enter a password");
    let seal = if password.is_empty() { None } else { Some(account::seal(password)?) };
    let tx = writing(db)?;
    let id = match id {
        Some(id) => {
            account::check_name(&tx, name, Some(id))?;
            let renamed = !tx.prepare("SELECT 1 FROM people WHERE id=? AND name=? COLLATE BINARY")?.exists(params![id, name])?;
            ensure!(tx.execute("UPDATE people SET name=?,auto=?,enabled=? WHERE id=?", params![name, on("auto"), on("enabled"), id])? == 1, "Unknown person");
            if seal.is_some() {
                account::set_password(&tx, id, seal.as_ref())?;
            }
            if seal.is_some() || renamed {
                account::sign_out(&tx, id, f.get(BROWSER).map(String::as_str))?;
            }
            id
        }
        None => account::create(&tx, name, seal.as_ref(), on("auto"), on("enabled"))?,
    };
    let first = household::relink(&tx, id, &choices, f.get(BROWSER).map(String::as_str))?;
    permit(&tx, id, get("role"))?;
    if first && seal.is_none() {
        household::hand_over(&tx, id)?;
    }
    account::settle(&tx)?;
    settle(&tx)?;
    tx.execute("INSERT OR IGNORE INTO person_details(person) VALUES(?)", [id])?;
    // Without a word about tags, a new person keeps the one made from their name.
    if let Some(typed) = f.get("tags").filter(|s| !get("id").is_empty() || !s.trim().is_empty()) {
        tx.execute("UPDATE person_details SET tags=? WHERE person=?", params![tags::typed(&tx, typed)?, id])?;
    }
    if LIMITS.iter().any(|k| f.contains_key(*k)) {
        let [movies, seasons, lookups] = [amount(f, "movies", 0, MOST)?, amount(f, "seasons", 0, MOST)?, amount(f, "lookups", 0, MOST)?];
        tx.execute("INSERT OR REPLACE INTO person_limits(person,movies,seasons,lookups) VALUES(?,?,?,?)", params![id, movies, seasons, lookups])?;
    }
    if let Some(link) = link {
        let other: Option<String> =
            tx.query_row("SELECT p.name FROM people p LEFT JOIN person_details d ON d.person=p.id LEFT JOIN account_links l ON l.person=p.id WHERE (d.jellyfin=?1 OR lower(replace(l.subject,'-',''))=?1) AND p.id<>?2 LIMIT 1", params![link, id], |r| r.get(0)).optional()?;
        ensure!(other.is_none(), "This Jellyfin user belongs to {}", other.unwrap_or_default());
        tx.execute("UPDATE person_details SET jellyfin=? WHERE person=?", params![link, id])?;
    }
    log(&tx, &format!("Saved the user {name}"))?;
    tx.commit()?;
    Ok(json!({"id":id,"message":"User saved"}))
}
/// The administrator's side, in the full interface.
pub fn manage(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", |s| s.trim());
    let id = || get("id").parse::<i64>().context("Invalid ID");
    match path {
        "requests" => {
            let items = if get("count").is_empty() { json!(list(db, None)?) } else { json!([]) };
            let pending: i64 = db.query_row("SELECT count(*) FROM requests WHERE state='pending'", [], |r| r.get(0))?;
            Ok(json!({"items":items,"pending":pending}))
        }
        "decide-request" => {
            decide(db, id()?, get("decision"), f)?;
            Ok(json!({"message":match get("decision") {
                "decline" => "Request declined",
                "resolve" => "Request resolved",
                "replace" => "The file is in the recycle bin. Slayarr looks for another one.",
                _ => "Request approved",
            }}))
        }
        // What was approved and then waited for an administrator.
        "download-request" => {
            let r = db.prepare_cached(&format!("SELECT {FIELDS} FROM requests r WHERE id=? AND action='add' AND state='approved'"))?.query_row([id()?], request).optional()?.context("This request is gone")?;
            ensure!(r.item.is_some(), "This title is no longer in the library");
            let ready = r.kind != "movie" || out(db, r.item.unwrap_or(0))?;
            add(db, &r, &Fields::from([("now".into(), "1".into())]), &[])?;
            log(db, &format!("{} is downloaded now", named(db, id()?)?))?;
            Ok(json!({"message":if ready { "Slayarr is looking for it" } else { "Slayarr downloads it as soon as it is out" }}))
        }
        "delete-request" => {
            let about = named(db, id()?)?;
            ensure!(db.execute("DELETE FROM requests WHERE id=? AND state<>'working'", [id()?])? == 1, "This request is gone");
            log(db, &format!("{about} was deleted"))?;
            Ok(json!({"message":"Request removed"}))
        }
        "people" => catalog::json_rows(
            db,
            &format!(
                "SELECT json_object('id',p.id,'name',name,'auto',json(iif(auto,'true','false')),'enabled',json(iif(enabled,'true','false')),'admin',json(iif(admin,'true','false')),'able',json(iif(able,'true','false')),
                 'password',json(iif(own,'true','false')),'linked',json(iif(here,'true','false')),'links',(SELECT json_group_array(json_object('kind',kind,'subject',subject)) FROM (SELECT s.kind,a.subject FROM account_links a JOIN media_server s ON s.server=a.server WHERE a.person=p.id ORDER BY s.kind)),'role',CASE role WHEN 1 THEN 'admin' WHEN 0 THEN 'user' ELSE iif(here,'server','user') END,'requests',(SELECT count(*) FROM requests WHERE person=p.id),'tags',{},'jellyfin',coalesce(d.jellyfin,''),'movies',l.movies,'seasons',l.seasons,'lookups',l.lookups) FROM accounts p LEFT JOIN person_details d ON d.person=p.id LEFT JOIN person_limits l ON l.person=p.id ORDER BY name",
                tags::labels("d.tags")
            ),
        ),
        "save-person" => save_person(db, f),
        "delete-person" => {
            let tx = writing(db)?;
            let name = who_is(&tx, id()?)?;
            ensure!(tx.execute("DELETE FROM people WHERE id=?", [id()?])? == 1, "Unknown person");
            log(&tx, &format!("Removed the user {name}"))?;
            account::settle(&tx)?;
            tx.commit()?;
            Ok(json!({"message":"User removed"}))
        }
        "edit-people" => edit_people(db, f),
        "delete-people" => {
            let all = several(f)?;
            let tx = writing(db)?;
            for id in &all {
                log(&tx, &format!("Removed the user {}", who_is(&tx, *id)?))?;
                tx.execute("DELETE FROM people WHERE id=?", [id])?;
            }
            account::settle(&tx)?;
            tx.commit()?;
            Ok(json!({"message":"Users removed"}))
        }
        "request-defaults" => {
            let mut out = json!({"key":request_api::active(db)?});
            for kind in ["movie", "series", "anime"] {
                let (profile, root) = defaults(db, kind)?;
                let folder = place(db, kind)?.1.map(|(id, _)| id);
                let roots: Vec<Value> = roots(db, kind)?.into_iter().map(|(id, path)| json!([id, path])).collect();
                out[kind] = json!({"profile":profile,"root":root,"folder":folder,"roots":roots});
                if kind != "anime" {
                    out[kind]["release"] = json!(by_itself(db, kind)?);
                }
            }
            out["limits"] = json!({"days":limit(db, "days")?.unwrap_or(DAYS)});
            for what in LIMITS {
                out["limits"][what] = json!(limit(db, what)?);
            }
            // For the window that approves a new series.
            if let Ok(tmdb) = get("tmdb").parse::<i64>() {
                out["type"] = json!(anime::look(db, &tmdb::Tmdb::new(db)?, tmdb)?);
            }
            Ok(out)
        }
        "request-key" => request_api::renew(db, get("action")),
        "save-request-defaults" => {
            let tx = writing(db)?;
            for kind in ["movie", "series", "anime"] {
                for what in ["profile", "root"] {
                    let name = format!("{kind}_{what}");
                    let Some(value) = f.get(&name).map(|s| s.trim()) else { continue };
                    if !value.is_empty() {
                        let n = value.parse::<i64>().context("Invalid number")?;
                        if what == "profile" {
                            quality::known(&tx, n)?;
                        } else {
                            ensure!(roots(&tx, kind)?.iter().any(|(id, _)| *id == n), "Unknown root folder");
                        }
                    }
                    tx.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", params![format!("request_{name}"), value])?;
                }
            }
            for name in ["movie_release", "series_release"] {
                if let Some(value) = f.get(name).map(|s| s.trim()) {
                    ensure!(matches!(value, "0" | "1"), "Choose what happens when a title comes out");
                    tx.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", params![format!("request_{name}"), value])?;
                }
            }
            // Requests are kept for 180 days, so no more can be counted.
            for (what, least, most) in [("movies", 0, MOST), ("seasons", 0, MOST), ("lookups", 0, MOST), ("days", 1, 180)] {
                let name = format!("limit_{what}");
                if f.contains_key(&name) {
                    let value = amount(f, &name, least, most)?.map(|n| n.to_string()).unwrap_or_default();
                    tx.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", params![format!("request_{name}"), value])?;
                }
            }
            log(&tx, "Saved the request settings")?;
            tx.commit()?;
            Ok(json!({"message":"Request settings saved"}))
        }
        _ => bail!("Unknown request"),
    }
}
