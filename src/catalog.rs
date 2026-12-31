use super::*;
pub fn option(db: &Connection, k: &str) -> Result<String> {
    Ok(db
        .prepare_cached("SELECT coalesce((SELECT value FROM options WHERE name=?),'')")?
        .query_row([k], |r| r.get(0))?)
}
pub fn json_rows(db: &Connection, sql: &str) -> Result<Value> {
    let mut st = db.prepare_cached(sql)?;
    let mut rows = vec![];
    for s in st.query_map([], |r| r.get::<_, String>(0))? {
        rows.push(serde_json::from_str::<Value>(&s?)?)
    }
    Ok(Value::Array(rows))
}
/// Save a title. `twin` is the TMDB ID of a film whose title and year are already in use.
pub fn save(
    db: &Connection,
    title: &str,
    k: &str,
    target: i64,
    air: &str,
    twin: Option<i64>,
) -> Result<i64> {
    let key = match twin {
        Some(id) => library::twin_key(title, id),
        None => library::key(title, k),
    };
    ensure!(!title.is_empty(), "Empty name");
    Ok(db.prepare_cached("INSERT INTO media(title,key,kind,target,air) VALUES(?,?,?,?,?) ON CONFLICT(key) DO UPDATE SET air=CASE WHEN excluded.air='' THEN media.air ELSE excluded.air END RETURNING id")?.query_row(params![title,key,k,target,air],|r|r.get(0))?)
}
pub fn episodes(db: &mut Connection, series: &str, target: i64, rows: &[Value]) -> Result<usize> {
    quality::known(db, target)?;
    ensure!(
        !series.trim().is_empty(),
        "Invalid series or resolution"
    );
    let tx = writing(db)?;
    let mut count = 0;
    for v in rows {
        let (Some(s), Some(e)) = (v["season"].as_u64(), v["number"].as_u64()) else {
            continue;
        };
        ensure!(s <= 999 && e <= 9999, "Invalid episode");
        let title = format!("{} S{s:02}E{e:02}", series.trim());
        let mid = save(
            &tx,
            &title,
            "episode",
            target,
            v["airdate"].as_str().unwrap_or(""),
            None,
        )?;
        tx.prepare_cached("INSERT INTO details VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(media_id) DO UPDATE SET provider=coalesce(excluded.provider,provider),external_id=coalesce(excluded.external_id,external_id),series=excluded.series,season=excluded.season,episode=excluded.episode,subtitle=coalesce(excluded.subtitle,subtitle),summary=coalesce(excluded.summary,summary)")?.execute(params![mid,None::<String>,None::<i64>,series,s,e,v["name"].as_str(),v["summary"].as_str()])?;
        count += 1;
    }
    ensure!(count > 0, "No numbered episodes");
    tx.commit()?;
    Ok(count)
}
pub fn group(db: &Connection, series: &str, season: &str, action: &str) -> Result<usize> {
    let profile = action.parse::<i64>().ok();
    if let Some(id) = profile {
        quality::known(db, id)?;
    }
    if season.is_empty() && profile.is_none() && !matches!(action, "monitor" | "ignore") {
        let tx = writing(db)?;
        let count = collection::preset(&tx, series, action)?;
        tx.commit()?;
        return Ok(count);
    }
    // The whole series has a choice of its own, which leaves its seasons and episodes alone.
    if season.is_empty() && profile.is_none() {
        ensure!(db.prepare_cached("SELECT 1 FROM series_names WHERE series=?")?.exists([series])?, "Series not found");
        series::monitor(db, series, action == "monitor")?;
        return Ok(db.query_row("SELECT count(*) FROM details WHERE series=? COLLATE NOCASE", [series], |r| r.get(0))?);
    }
    let update = match action {
        "monitor" => "monitored=1",
        "ignore" => "monitored=0",
        _ if profile.is_some() => "target=?3",
        _ => bail!("Unknown operation"),
    };
    let tx = writing(db)?;
    let (field, value) = if update.contains("?3") {
        ("target", action.parse::<i64>()?)
    } else {
        ("monitored", i64::from(action == "monitor"))
    };
    if field == "target" {
        if season.is_empty() {
            tx.execute("DELETE FROM series_quality WHERE series=?", [series])?;
        }
    }
    let count = if season.is_empty() {
        tx.execute(
            &format!("UPDATE shows SET {field}=? WHERE series=?"),
            params![value, series],
        )?;
        tx.execute(
            &format!("UPDATE season_policy SET {field}=NULL WHERE series=?"),
            [series],
        )?;
        tx.execute(&format!("UPDATE media SET {field}=? WHERE id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE)"),params![value,series])?
    } else {
        let num = season.parse::<u32>()?;
        tx.execute(&format!("INSERT INTO season_policy(series,season,{field}) VALUES(?,?,?) ON CONFLICT(series,season) DO UPDATE SET {field}=excluded.{field}"),params![series,num,value])?;
        tx.execute(&format!("UPDATE media SET {field}=? WHERE id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE AND season=?)"),params![value,series,num])?
    };
    tx.commit()?;
    Ok(count)
}
pub fn info(db: &Connection, id: i64) -> Result<Value> {
    Ok(db.query_row("SELECT provider,external_id,subtitle,d.summary,s.tmdb,(SELECT minimum FROM film_release WHERE id=m.id) FROM media m LEFT JOIN details d ON d.media_id=m.id LEFT JOIN shows s ON s.series=d.series WHERE m.id=?",[id],|r|Ok(json!({"show":r.get::<_,Option<i64>>(4)?,"minimum":r.get::<_,Option<String>>(5)?,"provider":r.get::<_,Option<String>>(0)?,"external":r.get::<_,Option<i64>>(1)?,"subtitle":r.get::<_,Option<String>>(2)?,"summary":r.get::<_,Option<String>>(3)?}))).context("No metadata saved for this title")?)
}
pub fn index_episodes(db: &Connection) -> Result<()> {
    // Read bounded batches, closing each cursor before the details trigger removes rows.
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(.+)\s+s([0-9]{1,3})e([0-9]{1,4})$").unwrap()
    });
    let mut st=db.prepare_cached("SELECT q.mid,m.title FROM episode_index_queue q CROSS JOIN media m ON m.id=q.mid ORDER BY q.mid LIMIT 512")?;
    let mut insert=db.prepare_cached("INSERT OR IGNORE INTO details(media_id,series,season,episode) SELECT id,?,?,? FROM media WHERE id=? AND kind='episode' AND title=?")?;
    let mut done=db.prepare_cached("DELETE FROM episode_index_queue WHERE mid=? AND EXISTS(SELECT 1 FROM media WHERE id=?1 AND title=?2)")?;
    loop {
        let batch = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if batch.is_empty() {
            break;
        }
        for (mid, t) in batch {
            if let Some(c) = RE.captures(&t)
                && insert.execute(params![
                    &c[1],
                    c[2].parse::<i64>()?,
                    c[3].parse::<i64>()?,
                    mid,
                    t
                ])? == 1
            {
                continue;
            }
            done.execute(params![mid, t])?;
        }
    }
    Ok(())
}
