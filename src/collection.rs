use super::*;
use rusqlite::{OptionalExtension, TransactionBehavior};

fn series_name(db: &Connection, id: i64) -> Result<String> {
    Ok(db
        .query_row(
            "SELECT label FROM api_ids WHERE domain='series' AND id=?",
            [id],
            |r| r.get(0),
        )
        .context("Unknown series")?)
}
pub fn assign_series(db: &Connection, name: &str, profile: i64) -> Result<()> {
    quality::known(db, profile)?;
    ensure!(
        db.prepare_cached("SELECT 1 FROM series_names WHERE series=?")?
            .exists([name])?,
        "Unknown series"
    );
    db.execute("DELETE FROM series_quality WHERE series=?", [name])?;
    db.execute(
        "UPDATE season_policy SET target=NULL WHERE series=?",
        [name],
    )?;
    db.execute(
        "UPDATE shows SET target=? WHERE series=?",
        params![profile, name],
    )?;
    db.execute("UPDATE media SET target=? WHERE id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE)",params![profile,name])?;
    // A series without TMDB details has nowhere else to keep the profile for its next episodes.
    db.execute(
        "INSERT INTO series_quality SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM shows WHERE series=?1)",
        params![name, profile],
    )?;
    Ok(())
}
fn season(tx: &Connection, name: &str, number: i64, on: bool) -> Result<usize> {
    series::note_season(tx, name, number, on)?;
    Ok(tx.execute("UPDATE media SET monitored=? WHERE id IN (SELECT media_id FROM details WHERE series=? COLLATE NOCASE AND season=?)",params![on,name,number])?)
}
pub fn preset(tx: &Connection, name: &str, mode: &str) -> Result<usize> {
    ensure!(
        tx.prepare_cached("SELECT 1 FROM series_names WHERE series=?")?
            .exists([name])?,
        "Series not found"
    );
    let numbers: Vec<i64> = series::season_choices(tx, name)?.into_keys().collect();
    let first = numbers.iter().copied().find(|n| *n > 0).unwrap_or(0);
    let last = numbers.last().copied().unwrap_or(0);
    let aired = |days: &str| format!("d.season>0 AND (m.air='' OR m.air>=date('now'{days}))");
    let cond = match mode {
        "all" => "d.season>0".into(),
        "none" => "0".into(),
        "missing" => "d.season>0 AND m.quality<0".into(),
        "existing" => "d.season>0 AND m.quality>=0".into(),
        "future" => aired(""),
        "recent" => aired(",'-90 days'"),
        "pilot" => format!("d.season>0 AND d.season={first} AND d.episode=1"),
        "firstSeason" => format!("d.season>0 AND d.season={first}"),
        "lastSeason" | "latestSeason" => format!("d.season>0 AND d.season={last}"),
        // These leave the other seasons as they are.
        "monitorSpecials" => "d.season=0".into(),
        "unmonitorSpecials" => "0".into(),
        "skip" => return Ok(0),
        _ => bail!("Unsupported monitoring preset"),
    };
    let scope = if mode.ends_with("Specials") { "AND d.season=0" } else { "" };
    let count = tx.execute(&format!("UPDATE media AS m SET monitored=iif({cond},1,0) FROM details d WHERE m.id=d.media_id AND d.series=?1 COLLATE NOCASE {scope}"), [name])?;
    let ended: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM shows s JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb WHERE s.series=? AND json_extract(t.body,'$.status') IN ('Ended','Canceled'))", [name], |r| r.get(0))?;
    for number in numbers {
        let own: bool = tx
            .prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE AND d.season=? AND {})", series::OWN))?
            .query_row(params![name, number], |r| r.get(0))?;
        // The latest season stays monitored for the episodes it still gets.
        let growing = number > 0 && number == last && (mode == "all" || mode == "future" && !ended);
        series::note_season(tx, name, number, growing || own && !(mode == "pilot" && number == first))?;
    }
    Ok(count)
}
/// The choices older clients send: a season that is off takes its episodes along, and files may be left out.
fn legacy(tx: &Connection, name: &str, options: &Value) -> Result<()> {
    for (skip, cond) in [
        ("ignoreEpisodesWithFiles", "m.quality>=0"),
        ("ignoreEpisodesWithoutFiles", "m.quality<0 AND m.air<>'' AND m.air<date('now')"),
    ] {
        tx.execute(
            &format!("UPDATE media AS m SET monitored=? FROM details d WHERE m.id=d.media_id AND d.series=? COLLATE NOCASE AND {cond}"),
            params![options[skip] != true, name],
        )?;
    }
    let seasons = series::season_choices(tx, name)?;
    let last = seasons.keys().last().copied();
    for (number, on) in seasons {
        if !on {
            season(tx, name, number, false)?;
        } else if Some(number) != last {
            let any: bool = tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE AND d.season=? AND {})", series::OWN), params![name, number], |r| r.get(0))?;
            series::note_season(tx, name, number, any)?;
        }
    }
    Ok(())
}
/// Apply the options that come with a new series or a season pass.
pub fn choose(tx: &Connection, name: &str, options: &Value) -> Result<()> {
    if options.is_null() {
        return Ok(());
    }
    match options["monitor"].as_str() {
        None | Some("unknown") => legacy(tx, name, options)?,
        Some(mode) => {
            if mode == "none" {
                series::monitor(tx, name, false)?;
            }
            preset(tx, name, mode)?;
        }
    }
    Ok(())
}
pub(crate) fn season_update(tx: &Connection, name: &str, v: &Value) -> Result<()> {
    let num = v["seasonNumber"]
        .as_i64()
        .context("Season number required")?;
    ensure!(
        tx.prepare_cached("SELECT 1 FROM details WHERE series=? COLLATE NOCASE AND season=?")?
            .exists(params![name, num])?,
        "Unknown season"
    );
    season(
        tx,
        name,
        num,
        v["monitored"].as_bool().context("Provide monitored")?,
    )?;
    Ok(())
}
/// Take over the choices for all seasons. Only a season that changes takes its episodes along.
pub(crate) fn seasons_update(tx: &Connection, name: &str, seasons: &Value, episodes: bool) -> Result<()> {
    let now = series::season_choices(tx, name)?;
    for s in seasons.as_array().into_iter().flatten() {
        let (Some(number), Some(on)) = (s["seasonNumber"].as_i64(), s["monitored"].as_bool()) else { continue };
        if now.get(&number).is_some_and(|old| *old != on) {
            if episodes {
                season(tx, name, number, on)?;
            } else {
                series::note_season(tx, name, number, on)?;
            }
        }
    }
    Ok(())
}
pub fn seasonpass(db: &mut Connection, v: &Value) -> Result<()> {
    let entries = v["series"]
        .as_array()
        .filter(|e| !e.is_empty())
        .context("Select series")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let options = &v["monitoringOptions"];
    for entry in entries {
        let name = series_name(&tx, entry["id"].as_i64().context("Specify a series ID")?)?;
        if let Some(on) = entry["monitored"].as_bool() {
            series::monitor(&tx, &name, on)?;
        }
        seasons_update(&tx, &name, &entry["seasons"], options.is_null() || options["monitor"] == "skip")?;
        choose(&tx, &name, options)?;
    }
    tx.commit()?;
    Ok(())
}
pub fn update(
    db: &mut Connection,
    app: &str,
    version: &str,
    resource: &str,
    tail: &[&str],
    v: &Value,
    files: bool,
) -> Result<(Value, u16)> {
    let id = tail[0].parse::<i64>()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let url = format!("/{app}/api/{version}/{resource}/{id}");
    let mut code = if version == "v5" || app == "radarr" {
        202
    } else {
        200
    };
    let data = if tail.len() == 2 {
        let name = series_name(&tx, id)?;
        season_update(&tx, &name, v)?;
        code = 200;
        compat::read(&tx, &format!("{url}/season"))?
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|r| r["seasonNumber"] == v["seasonNumber"])
            })
            .cloned()
            .context("Season not found")?
    } else {
        ensure!(v.get("id").is_none_or(|n| n == id), "Mismatched ID");
        let original = compat::read(&tx, &url)?;
        // As upstream, an edit ignores what cannot be changed.
        ensure!(v.is_object(), "Expected JSON object");
        let profile = v
            .get("qualityProfileId")
            .map(|n| n.as_i64().context("Unknown quality profile"))
            .transpose()?;
        let monitored = v
            .get("monitored")
            .map(|n| n.as_bool().context("Invalid monitoring flag"))
            .transpose()?;
        let tag = v.get("tags").map(|ids| tags::chosen(&tx, ids)).transpose()?;
        if resource == "series" {
            let name = series_name(&tx, id)?;
            if let Some(on) = monitored {
                series::monitor(&tx, &name, on)?;
            }
            if let Some(on) = series::new_items(&v["monitorNewItems"])? {
                series::follow(&tx, &name, on)?;
            }
            if let Some(p) = profile {
                assign_series(&tx, &name, p)?
            }
            if let Some(kind) = v.get("seriesType").filter(|k| !k.is_null()) {
                resolve::set_kind(&tx, &name, kind.as_str().context("Unknown series type")?)?;
            }
            if let Some(on) = v.get("seasonFolder").filter(|k| !k.is_null()) {
                folders::set_seasons(&tx, &name, on.as_bool().context("Invalid season folder flag")?)?;
            }
            if let Some(language) = series::asked_language(v)?
                && let Some(tmdb) = series::speak(&tx, &name, language)?
            {
                commands::insert(&tx, "RefreshSeries", "normal", Some(json!([{"local":id,"tmdb":tmdb}])))?;
            }
            if let Some(path) = v["path"].as_str().filter(|_| v["path"] != original["path"]) {
                if let Some(step) = bulk::assign(&tx, true, id, &folders::chosen(&tx, path)?, files)? {
                    commands::insert(&tx, "MoveSeries", "normal", Some(json!([step])))?;
                }
            }
            code = 202;
            if let Some(tag) = tag {
                tx.execute("UPDATE media SET tags=? WHERE id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE)",params![tag,name])?;
            }
            seasons_update(&tx, &name, &v["seasons"], true)?;
        } else {
            if resource == "episode" {
                code = if version == "v5" { 200 } else { 202 };
            }
            if let Some(p) = profile {
                quality::assign(&tx, id, p)?;
            }
            if resource == "movie" {
                availability::set(&tx, id, &v["minimumAvailability"])?;
                if let Some(path) = v["path"].as_str().filter(|_| v["path"] != original["path"]) {
                    if let Some(step) = bulk::assign(&tx, false, id, &folders::chosen(&tx, path)?, files)? {
                        commands::insert(&tx, "MoveMovie", "normal", Some(json!([step])))?;
                    }
                }
            }
            if let Some(on) = monitored {
                tx.execute("UPDATE media SET monitored=? WHERE id=?", params![on, id])?;
            }
            tx.execute("UPDATE media SET tags=coalesce(?,tags) WHERE id=?", params![tag, id])?;
        }
        compat::read(&tx, &url)?
    };
    tx.commit()?;
    commands::wake();
    Ok((data, code))
}
/// Removing a title keeps its files unless the person asks for them to go too.
/// Then they are recycled, which returns the renames still to be made.
pub(crate) fn remove(tx: &Connection, kind: &str, id: i64, exclude: bool, files: bool) -> Result<Vec<recycle::Aside>> {
    let (name, tmdb) = if kind == "movie" {
        tx.query_row("SELECT title,external_id FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' WHERE m.kind='movie' AND m.id=?",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<i64>>(1)?))).context("Movie not found")?
    } else {
        let name = series_name(tx, id)?;
        let tmdb = tx
            .query_row("SELECT tmdb FROM shows WHERE series=?", [&name], |r| {
                r.get(0)
            })
            .optional()?;
        (name, tmdb)
    };
    tx.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS removing(id INTEGER PRIMARY KEY);DELETE FROM removing;",
    )?;
    if kind == "movie" {
        tx.execute("INSERT INTO removing VALUES(?)", [id])?;
    } else {
        tx.execute(
            "INSERT INTO removing SELECT media_id FROM details WHERE series=? COLLATE NOCASE",
            [&name],
        )?;
    }
    ensure!(!tx.prepare("SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id IN removing AND j.state IN ('Queued','Awaiting import')")?.exists([])?,"Resolve active jobs first");
    let mut aside = vec![];
    if files {
        let mut st = tx.prepare("SELECT path FROM media m WHERE id IN removing AND path IS NOT NULL AND NOT EXISTS(SELECT 1 FROM media o WHERE o.path=m.path AND o.id NOT IN removing) UNION SELECT path FROM extras WHERE media_id IN removing")?;
        for path in st.query_map([], |r| r.get::<_, String>(0))? {
            let path = path?;
            if std::path::Path::new(&path).is_file() {
                aside.push(recycle::plan(tx, if kind == "movie" { "movie" } else { "episode" }, &path)?);
            }
        }
        tx.execute("UPDATE media SET path=NULL,quality=-1 WHERE id IN removing", [])?;
    }
    tx.execute("INSERT OR REPLACE INTO ignored_files(key,title,path) SELECT key,title,path FROM media WHERE id IN removing AND path IS NOT NULL",[])?;
    tx.execute("INSERT OR REPLACE INTO ignored_identity(key,media_id,kind,air,target,monitored,tags,quality)
        SELECT key,id,kind,air,target,monitored,tags,quality FROM media WHERE id IN removing AND path IS NOT NULL",[])?;
    tx.execute(
        "UPDATE jobs SET media_id=NULL WHERE media_id IN removing",
        [],
    )?;
    for (table, key) in [
        ("extras", "media_id"),
        ("alternate_keys", "media_id"),
        ("external_names", "media_id"),
        ("deferred", "mid"),
        ("retries", "media_id"),
        ("details", "media_id"),
        ("media", "id"),
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE {key} IN removing"), [])?;
    }
    if kind == "series" {
        for table in [
            "series_quality",
            "season_policy",
            "pending_links",
            "shows",
            "series_names",
            "series_types",
            "series_languages",
            "series_folders",
            "series_choices",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE series=? COLLATE NOCASE"),
                [&name],
            )?;
        }
        tx.execute("DELETE FROM api_ids WHERE domain='series' AND id=?", [id])?;
    }
    if let Some(tmdb) = tmdb {
        if exclude {
            let tv = kind == "series";
            exclusions::add(tx, tv, tmdb, &name, 0, if tv { exclusions::tvdb(tx, tmdb)? } else { 0 })?;
        }
        tx.execute(
            "DELETE FROM refresh_queue WHERE kind=? AND tmdb=?",
            params![kind, tmdb],
        )?;
        tx.execute(
            "DELETE FROM metadata WHERE kind=? AND tmdb=?",
            params![kind, tmdb],
        )?;
    }
    tx.execute(
        "INSERT INTO events(note) VALUES(?)",
        [format!(
            "Removed {name} from library. Local files {}.",
            if files { "recycled" } else { "retained" }
        )],
    )?;
    Ok(aside)
}
pub fn remove_many(db: &mut Connection, kind: &str, ids: &[i64], exclude: bool, files: bool) -> Result<()> {
    ensure!(
        matches!(kind, "movie" | "series") && !ids.is_empty(),
        "Select movies or series"
    );
    let _guard = files
        .then(|| library::FILE_CHANGES.lock().map_err(|_| anyhow::anyhow!("Media operation interrupted")))
        .transpose()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut aside = vec![];
    for &id in ids {
        notices::deleted(&tx, kind == "series", id, files);
        aside.extend(remove(&tx, kind, id, exclude, files)?);
    }
    recycle::finish(tx, &aside)?;
    covers::sweep(db)
}
pub fn ui(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    match path {
        "ignored-files" => {
            return catalog::json_rows(
                db,
                "SELECT json_object('key',key,'title',title,'path',path,'stamp',stamp) FROM ignored_files ORDER BY title",
            );
        }
        "restore-file" => {
            let _guard = library::FILE_CHANGES
                .lock()
                .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let key = get("key");
            let raw: String = tx
                .query_row("SELECT path FROM ignored_files WHERE key=?", [key], |r| {
                    r.get(0)
                })
                .context("Unknown ignored file")?;
            let path = files::scoped(&raw)?;
            ensure!(
                path.starts_with("media") && path.is_file() && files::video(&path),
                "Original video unavailable"
            );
            // Older ignored rows have no identity. Never overwrite a reused ID.
            ensure!(
                !tx.prepare(
                    "SELECT 1 FROM ignored_identity i JOIN media m ON m.id=i.media_id WHERE i.key=?"
                )?
                .exists([key])?,
                "Original media ID already in use. No changes made."
            );
            let restored=tx.execute("INSERT INTO media(id,key,kind,title,air,target,monitored,tags,quality,path)
                SELECT i.media_id,i.key,i.kind,f.title,i.air,i.target,i.monitored,i.tags,i.quality,f.path
                FROM ignored_identity i JOIN ignored_files f USING(key) WHERE i.key=?", [key])?;
            if restored == 0 {
                ensure!(
                    tx.execute("DELETE FROM ignored_files WHERE key=?", [key])? == 1,
                    "Unknown ignored file"
                );
            }
            tx.commit()?;
            return Ok(json!({"message":"File unhidden. Scan Media to relink it."}));
        }
        "remove-title" => {
            let id = if get("kind") == "series" {
                db.query_row(
                    "SELECT id FROM api_ids WHERE domain='series' AND label=? COLLATE NOCASE",
                    [get("title")],
                    |r| r.get(0),
                )?
            } else {
                get("id").parse()?
            };
            remove_many(db, get("kind"), &[id], get("exclude") == "1", get("files") == "1")?;
        }
        _ => bail!("Unknown collection action"),
    }
    Ok(json!({"message":"Library updated"}))
}

/// The whole path of a collection's root folder. Without one, films go to the usual folder.
fn whole(db: &Connection, root: &str) -> Result<std::path::PathBuf> {
    Ok(std::env::current_dir()?.join(if root.is_empty() { roots::default(db, "movie")? } else { root.into() }))
}
pub fn movie_collections(db: &Connection, filter: Option<i64>) -> Result<Value> {
    let mut q = db.prepare_cached(
        "WITH names AS (SELECT json_extract(body,'$.collection.id') cid,json_extract(body,'$.collection.name') title FROM metadata WHERE kind='movie' AND json_extract(body,'$.collection.id') IS NOT NULL AND (?1 IS NULL OR json_extract(body,'$.collection.id')=?1) GROUP BY cid
          UNION ALL SELECT remote,name FROM import_lists WHERE source='collection' AND (?1 IS NULL OR remote=?1))
         SELECT n.cid,coalesce(i.name,min(n.title)),coalesce(l.enabled,0),coalesce(l.target,1080),coalesce((SELECT minimum FROM list_availability WHERE list=l.id),'released'),
          i.overview,i.poster,i.backdrop,coalesce(c.root,''),coalesce(c.search,0),coalesce(c.tags,'[]')
         FROM names n LEFT JOIN import_lists l ON l.source='collection' AND l.remote=n.cid LEFT JOIN collection_info i ON i.tmdb=n.cid LEFT JOIN collection_choices c ON c.tmdb=n.cid
         GROUP BY n.cid ORDER BY 2 COLLATE NOCASE,n.cid",
    )?;
    let films = titles::Films::load(db, None)?;
    let mut rows = q.query([filter])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let id = r.get::<_, i64>(0)?;
        let title = r.get::<_, String>(1)?;
        let text = |n: usize| -> rusqlite::Result<Value> { Ok(json!(r.get::<_, Option<String>>(n)?)) };
        let root = r.get::<_, String>(8)?;
        let (movies, missing) = films.collection(id)?;
        let mut row = json!({"id":id,"tmdbId":id,"title":title,"sortTitle":titles::sort_title(&title),"overview":text(5)?,"monitored":r.get::<_,bool>(2)?,"qualityProfileId":r.get::<_,i64>(3)?,"minimumAvailability":r.get::<_,String>(4)?,"searchOnAdd":r.get::<_,bool>(9)?,"rootFolderPath":whole(db, &root)?,"tags":tags::read(&r.get::<_,String>(10)?),"images":titles::images("radarr",None,&text(6)?,&text(7)?),"movies":movies,"missingMovies":missing});
        titles::prune(&mut row);
        out.push(row);
    }
    Ok(Value::Array(out))
}

pub fn update_collections(db: &mut Connection, tail: &[&str], v: &Value) -> Result<(Value, u16)> {
    let ids = match tail {
        [key] => {
            let id = key.parse::<i64>()?;
            ensure!(
                ["id", "tmdbId"]
                    .iter()
                    .all(|k| v.get(*k).is_none_or(|n| n == id)),
                "Collection ID mismatch"
            );
            vec![id]
        }
        [] => v["collectionIds"]
            .as_array()
            .filter(|a| !a.is_empty())
            .context("Select collections")?
            .iter()
            .map(|x| x.as_i64().context("Invalid collection ID"))
            .collect::<Result<Vec<_>>>()?,
        _ => bail!("Invalid collection route"),
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut all = movie_collections(&tx, if ids.len() == 1 { Some(ids[0]) } else { None })?;
    let mut map = all
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .map(|v| (v["id"].as_i64().unwrap(), v))
        .collect::<HashMap<_, _>>();
    let mut updated = vec![];
    for id in ids {
        let row = map.remove(&id).context("Unknown or repeated collection")?;
        for key in ["monitored", "qualityProfileId", "minimumAvailability", "searchOnAdd", "rootFolderPath", "tags"] {
            if let Some(value) = v.get(key).filter(|v| !v.is_null() && **v != "") {
                row[key] = value.clone()
            }
        }
        let enabled = row["monitored"]
            .as_bool()
            .context("Invalid monitoring flag")?;
        let target = row["qualityProfileId"]
            .as_i64()
            .context("Invalid quality profile")?;
        quality::known(&tx, target)?;
        tx.prepare_cached("INSERT INTO import_lists(name,source,remote,target,enabled) VALUES(?,'collection',?,?,?) ON CONFLICT(source,remote) DO UPDATE SET target=excluded.target,enabled=excluded.enabled,page=1,due=0")?.execute(params![row["title"].as_str(),id,target,enabled])?;
        roots::selected(&tx, "movie", row)?;
        row["rootFolderPath"] = json!(whole(&tx, row["rootFolderPath"].as_str().unwrap_or_default())?);
        let search = row["searchOnAdd"].as_bool().context("Invalid search choice")?;
        let chosen = tags::chosen(&tx, &row["tags"])?;
        tx.prepare_cached("INSERT OR REPLACE INTO collection_choices(tmdb,root,search,tags) VALUES(?,?,?,?)")?
            .execute(params![id, row["rootFolderPath"].as_str().unwrap_or_default(), search, chosen])?;
        let list = tx.query_row("SELECT id FROM import_lists WHERE source='collection' AND remote=?", [id], |r| r.get(0))?;
        availability::of_list(&tx, list, &row["minimumAvailability"])?;
        if let Some(flag) = v.get("monitorMovies") {
            let monitored = flag.as_bool().context("Invalid movie monitoring flag")?;
            tx.prepare_cached("UPDATE media SET monitored=? WHERE kind='movie' AND id IN (SELECT d.media_id FROM details d JOIN metadata t ON t.kind='movie' AND t.tmdb=d.external_id WHERE d.provider='tmdb' AND d.series IS NULL AND json_extract(t.body,'$.collection.id')=?)")?.execute(params![monitored,id])?;
        }
        updated.push(row.take());
    }
    // What changed for several at once applies to their missing films without waiting for the daily look.
    if tail.is_empty() {
        commands::insert(&tx, "RefreshCollections", "normal", Some(json!({"ids":v["collectionIds"],"known":true})))?;
    }
    tx.commit()?;
    commands::wake();
    Ok(if tail.is_empty() {
        (Value::Array(updated), 200)
    } else {
        (updated.remove(0), 202)
    })
}

/// Monitors the collection a new film belongs to, with the settings the film was added with.
pub fn follow(db: &Connection, tmdb: i64, film: &Value) -> Result<()> {
    let found: Option<(i64, String)> = db
        .query_row("SELECT json_extract(body,'$.collection.id'),json_extract(body,'$.collection.name') FROM metadata WHERE kind='movie' AND tmdb=? AND json_extract(body,'$.collection.id') IS NOT NULL", [tmdb], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((id, name)) = found else { return Ok(()) };
    db.execute("INSERT INTO import_lists(name,source,remote,target,enabled) VALUES(?,'collection',?,?,1) ON CONFLICT(source,remote) DO UPDATE SET enabled=1", params![name, id, film["qualityProfileId"].as_i64()])?;
    let list = db.query_row("SELECT id FROM import_lists WHERE source='collection' AND remote=?", [id], |r| r.get(0))?;
    db.execute("INSERT OR IGNORE INTO collection_choices(tmdb,root,search,tags) VALUES(?,?,?,?)", params![id, film["rootFolderPath"].as_str().unwrap_or_default(), film["addOptions"]["search"] == true || film["addOptions"]["searchForMovie"] == true, tags::chosen(db, &film["tags"])?])?;
    availability::of_list(db, list, &film["minimumAvailability"])
}
/// A film to discover, which several lists may name.
fn preview<'a>(films: &titles::Films, all: &'a mut std::collections::BTreeMap<i64, Value>, id: i64, title: &str, air: &str, listed: &Value) -> Result<&'a mut Value> {
    if let std::collections::btree_map::Entry::Vacant(place) = all.entry(id) {
        let year = air.get(..4).unwrap_or_default();
        let title = title.strip_suffix(&format!(" {year}")).unwrap_or(title);
        let mut row = films.listed(id, format!("{title} {year}").trim(), air, listed)?;
        let mut item = json!({"id":id,"tmdbId":id,"isTrending":false,"isPopular":false,"isRecommendation":false,"lists":[]});
        for key in [
            "title", "sortTitle", "originalLanguage", "status", "overview", "inCinemas", "physicalRelease", "digitalRelease", "images", "website", "year", "youTubeTrailerId", "studio",
            "runtime", "imdbId", "wikidataId", "folder", "certification", "popularity", "genres", "ratings", "collection", "isExcluded", "isExisting",
        ] {
            item[key] = row[key].take();
        }
        if let Some(poster) = item["images"].as_array().into_iter().flatten().find(|i| i["coverType"] == "poster").and_then(|i| i["remoteUrl"].as_str()?.rsplit('/').next()) {
            item["remotePoster"] = json!(format!("https://image.tmdb.org/t/p/w500/{poster}"));
        }
        titles::prune(&mut item);
        place.insert(item);
    }
    all.get_mut(&id).context("Missing movie")
}
/// The films that import lists name and, when asked for, those that TMDB recommends, that are trending or popular.
pub fn list_movies(db: &Connection, f: &Fields) -> Result<Value> {
    tmdb::expire(db)?;
    let films = titles::Films::load(db, None)?;
    let mut movies = std::collections::BTreeMap::new();
    let wanted = |name: &str| -> Result<bool> { Ok(f.get(name).map(|v| v.to_ascii_lowercase().parse::<bool>()).transpose()?.unwrap_or(false)) };
    let kept = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Result<Vec<(i64, i64, String, String, Value)>> {
        let mut q = db.prepare_cached(sql)?;
        let mut rows = q.query(args)?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            let text = |n: usize| r.get::<_, Option<String>>(n);
            let mut body: Value = serde_json::from_str(text(6)?.as_deref().unwrap_or("{}"))?;
            (body["summary"], body["poster"]) = (json!(text(4)?), json!(text(5)?));
            out.push((r.get(0)?, r.get(1)?, text(2)?.unwrap_or_default(), text(3)?.unwrap_or_default(), body));
        }
        Ok(out)
    };
    let active = json!(lists::active(db, "radarr")?).to_string();
    for (id, list, title, air, body) in kept("SELECT m.tmdb,m.list,c.title,c.air,c.summary,c.poster,f.body FROM list_titles m JOIN list_preview c ON c.tmdb=m.tmdb LEFT JOIN list_facts f ON f.tmdb=m.tmdb WHERE m.list IN(SELECT value FROM json_each(?)) ORDER BY m.tmdb,m.list", &[&active])? {
        if let Some(lists) = preview(&films, &mut movies, id, &title, &air, &body)?["lists"].as_array_mut() {
            lists.push(json!(list));
        }
    }
    if wanted("includeRecommendations")? {
        // Those that most films of the library lead to.
        for (id, _, title, air, body) in kept("WITH own AS(SELECT external_id tmdb FROM details WHERE provider='tmdb' AND series IS NULL AND external_id IS NOT NULL),
            best AS(SELECT tmdb,count(*) n FROM recommended WHERE film IN own AND tmdb NOT IN own AND tmdb NOT IN(SELECT tmdb FROM exclusions WHERE kind='movie') GROUP BY tmdb ORDER BY n DESC,tmdb LIMIT 100)
            SELECT b.tmdb,b.n,c.title,c.air,c.summary,c.poster,f.body FROM best b JOIN list_preview c ON c.tmdb=b.tmdb LEFT JOIN list_facts f ON f.tmdb=b.tmdb", &[])? {
            preview(&films, &mut movies, id, &title, &air, &body)?["isRecommendation"] = json!(true);
        }
    }
    for (param, mode, flag) in [("includeTrending", "trending", "isTrending"), ("includePopular", "movie", "isPopular")] {
        if !wanted(param)? {
            continue;
        }
        let data = tmdb::discover(db, &tmdb::Tmdb::new(db)?, mode, 0, 1)?;
        for row in data["items"].as_array().context("Missing titles")? {
            let text = |k: &str| row[k].as_str().unwrap_or_default();
            preview(&films, &mut movies, row["id"].as_i64().context("Missing movie ID")?, text("title"), text("air"), &row["about"])?[flag] = json!(true);
        }
    }
    Ok(Value::Array(movies.into_values().collect()))
}
