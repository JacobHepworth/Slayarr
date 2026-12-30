use super::*;
use rusqlite::OptionalExtension;

pub fn protocol(item: &Value) -> &'static str {
    match item["protocol"].as_str() {
        Some("torrent") => "torrent",
        Some("usenet") => "usenet",
        _ if item["seeders"].is_number()
            || item["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("magnet:")) =>
        {
            "torrent"
        }
        _ => "usenet",
    }
}
/// Sonarr's word for each reason.
fn code(reason: &str) -> &'static str {
    const CODES: [(&str, &str); 48] = [
        ("season pack required", "notSeasonPack"),
        ("Unable to parse", "unableToParse"),
        ("Unknown Series", "unknownSeries"),
        ("Multiple movies", "multipleSeries"),
        ("Unable to identify correct episode", "unknownEpisode"),
        ("matches an alias for series", "matchesAnotherSeries"),
        ("Waiting for better quality", "minimumAgeDelay"),
        ("is not enabled for this", "protocolDisabled"),
        ("Series is not monitored", "seriesNotMonitored"),
        ("not monitored", "episodeNotMonitored"),
        ("was sent recently", "historyHigherPreference"),
        ("tags do not match", "noMatchingTag"),
        ("Proper downloading is disabled", "propersDisabled"),
        ("Proper for old file", "properForOldFile"),
        ("wasn't requested", "wrongEpisode"),
        ("Different series", "wrongSeries"),
        ("Different season", "wrongSeason"),
        ("Full season pack", "fullSeason"),
        ("Running time is unknown", "unknownRuntime"),
        ("Smaller than the minimum", "belowMinimumSize"),
        ("Larger than the maximum", "aboveMaximumSize"),
        ("Existing release group is unknown", "unknownReleaseGroup"),
        ("Release group is unknown", "unknownReleaseGroup"),
        ("does not match existing release group", "releaseGroupDoesNotMatch"),
        ("The indexer is not used", "indexerDisabled"),
        ("blocklisted", "blocklisted"),
        ("is below the profile minimum", "customFormatMinimumScore"),
        ("Not enough free space", "minimumFreeSpace"),
        ("haven't aired yet", "fullSeasonNotAired"),
        ("exceeds maximum size", "maximumSizeExceeded"),
        ("too recent", "minimumAge"),
        ("older than retention", "maximumAge"),
        ("Multi-season", "multiSeason"),
        ("is not wanted in profile", "qualityNotWanted"),
        ("quality profile does not allow upgrades", "qualityUpgradesDisabled"),
        ("Already queued", "queueHigherPreference"),
        ("required terms", "mustContainMissing"),
        ("ignored terms", "mustNotContainPresent"),
        ("Repack downloading is disabled", "repackDisabled"),
        ("Unable to determine release group", "repackUnknownReleaseGroup"),
        ("repack for a different", "repackReleaseGroupDoesNotMatch"),
        ("contains more episodes", "existingFileHasMoreEpisodes"),
        ("Split episode", "splitEpisode"),
        ("Not enough seeders", "minimumSeeders"),
        ("equal or higher custom format score", "diskCustomFormatScore"),
        ("cutoff", "diskCutoffMet"),
        ("better quality", "diskHigherPreference"),
        ("better revision", "diskHigherRevision"),
    ];
    if reason.starts_with("Season pack does not meet") {
        return "diskNotUpgrade";
    }
    CODES.iter().find(|(text, _)| reason.contains(text)).map_or("unknown", |(_, code)| code)
}
/// When this release was sent for these titles before, and when that failed.
fn before(db: &Connection, item: &Value, mids: &[i64]) -> Result<Option<Value>> {
    let row = db
        .prepare_cached("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',min(h.stamp)),(SELECT strftime('%Y-%m-%dT%H:%M:%SZ',max(f.stamp)) FROM job_history f WHERE f.job=j.id AND f.state='Blocked') FROM jobs j JOIN job_history h ON h.job=j.id AND h.state='Sent' LEFT JOIN automation_jobs a ON a.job=j.id LEFT JOIN job_hash x ON x.job=j.id WHERE EXISTS(SELECT 1 FROM job_media g WHERE g.job=j.id AND g.media_id IN(SELECT value FROM json_each(?1))) AND (j.url=?2 OR x.hash=?3 OR j.title=?4 AND a.source=?5) GROUP BY j.id ORDER BY j.id DESC LIMIT 1")?
        .query_row(
            params![json!(mids).to_string(), item["url"].as_str(), item["hash"].as_str().map(str::to_ascii_uppercase), item["title"].as_str(), item["source"].as_str()],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()?;
    Ok(row.map(|(grabbed, failed)| {
        let mut out = json!({"grabbed":grabbed,"failed":failed});
        titles::prune(&mut out);
        out
    }))
}
fn resource(
    db: &Connection,
    item: &Value,
    decision: &Result<automation::Decision>,
    tv: bool,
    v5: bool,
) -> Result<Value> {
    let title = item["title"].as_str().context("Release title missing")?;
    let magnet = item["url"]
        .as_str()
        .unwrap_or_default()
        .starts_with("magnet:");
    let protocol = protocol(item);
    let mut release = json!({"title":title,"guid":item["url"],"indexer":item["source"],"indexerId":item["indexerId"].as_i64().unwrap_or(0),"protocol":protocol,"size":item["bytes"].as_u64().unwrap_or(0)});
    let flags = profiles::flags_for_app(profiles::flag_bits(item["flags"].as_str().unwrap_or_default()), tv);
    release["indexerFlags"] = if tv {
        json!(flags)
    } else {
        profiles::app_flags(false).into_iter().filter(|(n, _)| flags & n != 0).map(|(_, name)| json!(name)).collect()
    };
    release[if magnet { "magnetUrl" } else { "downloadUrl" }] = item["url"].clone();
    if let Some(time) = preferences::published(db, item["date"].as_str().unwrap_or_default())? {
        let (iso, age) = db
            .prepare_cached(
                "SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?1,'unixepoch'),max(0,unixepoch()-?1)",
            )?
            .query_row([time], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
        release["publishDate"] = json!(iso);
        release["age"] = json!(age / 86400);
        release["ageHours"] = json!(age as f64 / 3600.);
        release["ageMinutes"] = json!(age as f64 / 60.);
    }
    for (name, value) in [("seeders", &item["seeders"]), ("infoHash", &item["hash"]), ("infoUrl", &item["info"])] {
        if value.is_number() || value.as_str().is_some_and(|s| !s.is_empty()) {
            release[name] = value.clone();
        }
    }
    if let (Some(seeds), Some(peers)) = (item["seeders"].as_u64(), item["peers"].as_u64()) {
        release["leechers"] = json!(peers.saturating_sub(seeds));
    }
    release["tmdbId"] = json!(item["tmdb"].as_i64().unwrap_or(0));
    if !tv {
        release["imdbId"] = json!(item["imdb"].as_i64().unwrap_or(0));
    } else {
        if let Some(imdb) = item["imdb"].as_i64().filter(|n| *n > 0) {
            release["imdbId"] = json!(format!("tt{imdb:07}"));
        }
        release["tvdbId"] = json!(item["tvdb"].as_i64().unwrap_or(0));
        release["tvRageId"] = json!(0);
    }
    let reasons = match decision {
        Ok(d) => d.reasons.clone(),
        Err(e) => vec![e.to_string()],
    };
    let approved = reasons.is_empty();
    let mut status = json!({"approved":approved,"rejected":!approved,"temporarilyRejected":false,"rejections":[]});
    status["rejections"] = if v5 {
        reasons.iter().map(|r| json!({"message":r,"reason":code(r),"type":"permanent"})).collect()
    } else {
        json!(reasons)
    };
    let mut result = if v5 {
        json!({"release":release,"decision":status})
    } else {
        release
            .as_object_mut()
            .unwrap()
            .extend(status.as_object().unwrap().clone());
        release
    };
    result["id"] = json!(0);
    result["downloadAllowed"] = json!(decision.is_ok());
    result[if tv { "episodeRequested" } else { "movieRequested" }] = json!(decision.as_ref().is_ok_and(|d| d.requested));
    result["customFormatScore"] = json!(decision.as_ref().map(|d| d.format_score).unwrap_or(0));
    let grade = grade::read(title, tv);
    if v5 {
        result["parsedInfo"] = json!({});
    }
    let place = if v5 { &mut result["parsedInfo"] } else { &mut result };
    place["quality"] = grade.json(tv);
    result["qualityWeight"] = json!((grade::weight(grade.quality, tv) - 1) * 100 + grade.real * 10 + grade.version);
    result["customFormats"] = match decision {
        Ok(d) => formats::named(db, &d.matched_formats, tv)?,
        Err(_) => json!([]),
    };
    let heard = languages::heard(item, tv);
    result["languages"] = languages::list(&match decision {
        Ok(d) if !d.mids.is_empty() => formats::Subject::release(title, tv, grade, 0, "").speaking(heard).for_title(db, d.mids[0])?.languages().to_vec(),
        _ => heard,
    });
    let named = decision.as_ref().is_ok_and(|d| d.name.is_some());
    let info = episode::read(title).or_else(|| episode::season_title(title).filter(|_| named));
    if let Some(info) = info.filter(|_| tv) {
        let mut parsed = info.json(title);
        parsed["releaseGroup"] = json!(info.group.clone().or_else(|| grade::release_group(title, true)));
        let fields = [
            "releaseGroup",
            "releaseHash",
            "fullSeason",
            "seasonNumbers",
            "airDate",
            "seriesTitle",
            "episodeNumbers",
            "absoluteEpisodeNumbers",
            "isDaily",
            "isAbsoluteNumbering",
            "isPossibleSpecialEpisode",
            "special",
        ];
        let known: serde_json::Map<String, Value> = fields
            .into_iter()
            .map(|k| (k.to_owned(), parsed[k].take()))
            .collect();
        if v5 {
            result["parsedInfo"].as_object_mut().unwrap().extend(known);
        } else {
            result["seasonNumber"] = json!(info.seasons.first().unwrap_or(&0));
            result["sceneSource"] = json!(false);
            result["languageWeight"] = json!(0);
            result.as_object_mut().unwrap().extend(known);
        }
    }
    if !tv {
        result["movieTitles"] = json!(films::read(title, false).map_or_else(|| vec![library::film(title)], |f| f.titles()));
        result["edition"] = json!(grade::edition(title));
        result["releaseGroup"] = json!(grade::release_group(title, false));
        result["releaseHash"] = json!(episode::hash(title).unwrap_or_default());
        result["sceneSource"] = json!(false);
    }
    if tv {
        for list in ["mappedEpisodeNumbers", "mappedAbsoluteEpisodeNumbers", "mappedEpisodeInfo"] {
            result[list] = json!([]);
        }
    }
    if let Ok(d) = decision {
        if (!tv || v5)
            && let Some(history) = before(db, item, &d.mids)?
        {
            result["history"] = history;
        }
        if let Some(name) = d.name.as_ref() {
            result["sceneMapping"] = name.json();
        }
        if tv {
            let mut st = db.prepare_cached("SELECT a.id,d.season,d.episode,coalesce(d.subtitle,'') FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE d.media_id=?")?;
            let (mut numbers, mut about) = (vec![], vec![]);
            for mid in &d.mids {
                let row = st
                    .query_row([mid], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, String>(3)?,
                        ))
                    })
                    .optional()?;
                if let Some((id, season, number, name)) = row {
                    if numbers.is_empty() {
                        result["mappedSeriesId"] = json!(id);
                        result["mappedSeasonNumber"] = json!(season);
                    }
                    numbers.push(number);
                    about.push(json!({"id":mid,"seriesId":id,"seasonNumber":season,"episodeNumber":number,"title":name}));
                }
            }
            result["mappedEpisodeNumbers"] = json!(numbers);
            let mut about = json!(about);
            compat::number_absolutely(db, &mut about)?;
            let rows = about.as_array_mut().into_iter().flatten();
            let absolute: Vec<i64> = rows.filter_map(|row| {
                row.as_object_mut()?.remove("seriesId");
                row["absoluteEpisodeNumber"].as_i64()
            }).collect();
            result["mappedAbsoluteEpisodeNumbers"] = json!(absolute);
            result["mappedEpisodeInfo"] = about;
        } else {
            result["mappedMovieId"] = json!(d.mids[0]);
        }
    }
    titles::prune(&mut result);
    Ok(result)
}
pub fn search(db: &Connection, app: &str, version: &str, f: &Fields) -> Result<Value> {
    let tv = app == "sonarr";
    let number =
        |k: &str| -> Result<Option<i64>> { Ok(f.get(k).map(|s| s.parse::<i64>()).transpose()?) };
    let mid = number(if tv { "episodeId" } else { "movieId" })?;
    let sid = if tv { number("seriesId")? } else { None };
    let season = number("seasonNumber")?;
    let mut scope = automation::Scope::Any;
    let mut items = if let Some(id) = mid {
        ensure!(
            db.prepare("SELECT 1 FROM media WHERE id=? AND kind=?")?
                .exists(params![id, if tv { "episode" } else { "movie" }])?,
            "Unknown library title"
        );
        scope = automation::Scope::Title(id);
        automation::ask(db, &automation::Wish::Title(id), "interactive")?.0
    } else if sid.is_some() != season.is_some() && tv {
        return Err(Status(400, "seriesId and seasonNumber must be provided together".into()).into());
    } else if let Some(id) = sid {
        let name = db
            .query_row(
                "SELECT label FROM api_ids WHERE id=? AND domain='series'",
                [id],
                |r| r.get::<_, String>(0),
            )
            .context("Unknown series")?;
        if let Some(n) = season {
            let mids: Vec<i64> = resolve::episodes(db, &name)?
                .into_iter()
                .filter(|e| e.season == n)
                .map(|e| e.mid)
                .collect();
            ensure!(!mids.is_empty(), "Unknown season");
            scope = automation::Scope::Some(mids.clone());
            automation::ask(db, &automation::Wish::Season(mids), "interactive")?.0
        } else {
            return Err(Status(400, "seriesId and seasonNumber must be provided together".into()).into())
        }
    } else {
        ensure!(season.is_none(), "seriesId and seasonNumber must be provided together");
        automation::ask(db, &automation::Wish::Feed, "rss")?.0
    };
    if mid.or(sid).is_some() {
        // A person may look for what is not monitored.
        for item in &mut items {
            item["user"] = json!(true);
            item["any"] = json!(true);
        }
    }
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM release_cache WHERE expires<=unixepoch()", [])?;
    let matching = automation::Matching::load(&tx)?;
    let mut rows = Vec::new();
    for item in &items {
        let title = item["title"].as_str().unwrap_or_default();
        let readable = matching.index.release(&tx, title)?.info.is_some() == tv;
        if !readable && matches!(scope, automation::Scope::Any) {
            continue;
        }
        let mut decision = if readable { matching.weigh(&tx, item, &scope) } else { Err(anyhow::anyhow!("Unable to parse release")) };
        if let (Some(sid), Ok(d)) = (sid, &mut decision) {
            let correct=tx.prepare_cached("SELECT 1 FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE d.media_id=? AND a.id=? AND (?3 IS NULL OR d.season=?3)")?.exists(params![d.mids[0],sid,season])?;
            if !correct {
                d.reasons.push("Different series or season".into());
            }
        }
        let mut row = resource(&tx, item, &decision, tv, version == "v5")?;
        let order = decision.as_ref().ok().map(|d| d.order);
        if item["indexerId"].is_i64() {
            let mut cache = item.clone();
            cache["mids"] = json!(decision.map(|d| d.mids).unwrap_or_default());
            let id:i64=tx.prepare_cached("INSERT INTO release_cache(domain,source_id,url,body,expires) VALUES(?,?,?,?,unixepoch()+1800) ON CONFLICT(domain,source_id,url) DO UPDATE SET body=excluded.body,expires=excluded.expires RETURNING id")?.query_row(params![app,item["indexerId"].as_i64(),item["url"].as_str(),cache.to_string()],|r|r.get(0))?;
            row["id"] = json!(id);
        }
        rows.push((order, row))
    }
    tx.commit()?;
    // The one that would be taken comes first.
    rows.sort_by_key(|(order, _)| std::cmp::Reverse(*order));
    let rows = rows.into_iter().enumerate().map(|(n, (_, mut row))| {
        row["releaseWeight"] = json!(n);
        row
    });
    let rows = rows.collect();
    Ok(Value::Array(rows))
}
fn normalize(v: &Value, tv: bool) -> Result<Value> {
    let title = v["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("Missing title")?;
    let url = ["downloadUrl", "magnetUrl", "guid"]
        .iter()
        .filter_map(|&k| v[k].as_str())
        .find(|s| valid(s))
        .context("Provide a release link")?;
    let source = v["indexer"].as_str().filter(|s| !s.trim().is_empty()).unwrap_or("Pushed release");
    let flags = profiles::flag_words(profiles::flags_from_app(v["indexerFlags"].as_u64().unwrap_or(0), tv));
    Ok(
        json!({"title":title,"source":source,"url":url,"indexerId":v["indexerId"].as_i64().unwrap_or(0),"bytes":v["size"].as_u64().unwrap_or(0),"seeders":v["seeders"].as_u64(),"tmdb":v["tmdbId"].as_i64(),"imdb":v["imdbId"].as_i64().or_else(||trackers::number(v["imdbId"].as_str()?)),"tvdb":v["tvdbId"].as_i64(),"flags":flags,"mode":"push","protocol":v["protocol"].as_str().unwrap_or("").to_ascii_lowercase(),"date":v["publishDate"]}),
    )
}
/// The indexer and client a pushed release names, by number or name. Sonarr insists that they exist
/// and agree. Radarr only does so for the number of a client.
fn resolve(db: &Connection, entry: &Value, item: &mut Value, tv: bool) -> Result<()> {
    let text = |k: &str| entry[k].as_str().map(str::trim).filter(|s| !s.is_empty());
    let number = |k: &str| entry[k].as_i64().filter(|n| *n > 0);
    let find = |column: &str, value: &dyn rusqlite::ToSql| {
        db.query_row(&format!("SELECT id,name FROM effective_sources WHERE {column}=? COLLATE NOCASE"), [value], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).optional()
    };
    let named = text("indexer").map(|name| find("name", &name)).transpose()?.flatten();
    let numbered = number("indexerId").map(|id| find("id", &id)).transpose()?.flatten();
    if tv {
        if let Some(id) = number("indexerId") {
            ensure!(numbered.is_some(), "Indexer with ID '{id}' could not be found");
        }
        if let (Some(a), Some(b)) = (&named, &numbered) {
            ensure!(a.0 == b.0, "Indexer with name '{}' does not match indexer with ID '{}'", a.1, b.0);
        }
    }
    let unknown = tv && text("indexer").is_some() && named.is_none();
    match numbered.or(named).filter(|_| !unknown) {
        Some((id, name)) => {
            item["indexerId"] = json!(id);
            item["source"] = json!(name);
        }
        None => item["indexerId"] = json!(0),
    }
    let all = clients::configured(db)?;
    let mut chosen = None;
    if let Some(id) = number("downloadClientId") {
        chosen = Some(all.iter().find(|c| c.0 == id).with_context(|| format!("Download client with ID '{id}' could not be found"))?);
    }
    if let Some(name) = text("downloadClient").or(text("downloadClientName")).filter(|_| tv || chosen.is_none()) {
        let mut same = None;
        for client in &all {
            if clients::label(db, &client.1)?.eq_ignore_ascii_case(name) {
                same = Some(client);
                break;
            }
        }
        ensure!(!tv || same.is_some(), "Download client with name '{name}' could not be found");
        if let (Some(a), Some(b)) = (same, chosen) {
            ensure!(a.0 == b.0, "Download client with name '{name}' does not match download client with ID '{}'", b.0);
        }
        chosen = chosen.or(same);
    }
    if let Some((id, key)) = chosen {
        ensure!(clients::enabled(db, key)?, "Download client '{}' ({id}) is not enabled", clients::label(db, key)?);
        item["client"] = json!(key);
    }
    Ok(())
}
/// A person's choice that no client took is not kept waiting.
fn forget(db: &Connection, url: &Value) -> Result<()> {
    db.execute("DELETE FROM jobs WHERE url=? AND state='Queued' AND NOT EXISTS(SELECT 1 FROM transfers t WHERE t.job=jobs.id)", [url.as_str()])?;
    Ok(())
}
/// Send what a person chose from a search, also when something speaks against it. They may say what
/// it is for, and what it is.
pub fn grab(db: &mut Connection, app: &str, version: &str, body: &Value) -> Result<Value> {
    let tv = app == "sonarr";
    let v5 = version == "v5";
    let row: String = db
        .query_row(
            "SELECT r.body FROM release_cache r JOIN effective_sources s ON s.id=r.source_id AND s.enabled=1 WHERE r.domain=? AND r.source_id=? AND r.url=? AND r.expires>unixepoch()",
            params![app, body["indexerId"].as_i64(), body["guid"].as_str()],
            |r| r.get(0),
        )
        .optional()?
        .context("Couldn't find requested release in cache, try searching again")?;
    let mut item: Value = serde_json::from_str(&row)?;
    let title = item["title"].as_str().context("Missing title")?.to_owned();
    let (chosen, wished) = if v5 { (&body["override"], &body["searchInfo"]) } else { (body, body) };
    let own = if v5 { chosen.is_object() } else { body["shouldOverride"] == true };
    let mut entry = json!({"indexerId":body["indexerId"],"downloadClientId":chosen["downloadClientId"]});
    if !v5 {
        entry["downloadClient"] = body["downloadClient"].clone();
    }
    resolve(db, &entry, &mut item, tv)?;
    let mut mids: Vec<i64> = item["mids"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
    let mut grade = grade::read(&title, tv);
    let number = |v: &Value, key: &str| v[key].as_i64().filter(|n| *n > 0);
    if own {
        mids = if tv {
            number(chosen, "seriesId").context("seriesId must be provided")?;
            serde_json::from_value(chosen["episodeIds"].clone()).context("episodeIds must be provided")?
        } else {
            vec![number(chosen, "movieId").context("movieId must be provided")?]
        };
        let spoken = chosen["languages"].as_array().context("languages must be provided")?;
        item["spoken"] = spoken.iter().filter_map(|l| l["id"].as_i64()).collect();
        let quality = &chosen["quality"];
        let id = quality["quality"]["id"].as_i64().context("quality must be provided")?;
        grade = grade.recorded(Some(grade::accept(id, tv).context("Unknown quality")?), quality);
    } else if mids.is_empty() && !tv {
        mids = vec![number(wished, "movieId").context("Unable to find matching movie, will need to be manually provided")?];
    } else if mids.is_empty() {
        if let Some(id) = number(wished, "episodeId") {
            mids = vec![id];
        } else {
            let sid = number(wished, "seriesId").context("Unable to find matching series and episodes, will need to be manually provided")?;
            let info = episode::read(&title).unwrap_or_default();
            mids = db
                .prepare_cached("SELECT d.media_id FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE a.id=?1 AND d.season IN (SELECT value FROM json_each(?2)) AND (?3 OR d.episode IN (SELECT value FROM json_each(?4))) ORDER BY d.season,d.episode")?
                .query_map(params![sid, json!(info.seasons).to_string(), info.full, json!(info.episodes).to_string()], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
    }
    ensure!(!mids.is_empty(), "Unable to parse episodes in the release, will need to be manually provided");
    let kind = if tv { "episode" } else { "movie" };
    for mid in &mids {
        ensure!(db.prepare_cached("SELECT 1 FROM media WHERE id=? AND kind=?")?.exists(params![mid, kind])?, "Unknown library title");
    }
    hand_over(db, &item, &mids, grade)?;
    Ok(body.clone())
}
/// Send what a person chose at once, or not at all.
fn hand_over(db: &mut Connection, item: &Value, mids: &[i64], grade: grade::Grade) -> Result<()> {
    automation::take(db, item, mids, grade)?;
    if let Err(e) = automation::send_now(db, item["url"].as_str().unwrap_or_default(), item["client"].as_str()) {
        forget(db, &item["url"])?;
        return Err(e);
    }
    Ok(())
}
/// The search over all indexers. The page gets a number for each release, because its address may hold
/// the indexer's key.
pub fn find(db: &Connection, f: &Fields) -> Result<Value> {
    let mut result = indexer::query(db, f, "interactive")?;
    automation::explain(db, &mut result)?;
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM release_cache WHERE expires<=unixepoch()", [])?;
    for item in result["items"].as_array_mut().context("Invalid results")? {
        let id: i64 = tx
            .prepare_cached("INSERT INTO release_cache(domain,source_id,url,body,expires) VALUES('page',?,?,?,unixepoch()+1800) ON CONFLICT(domain,source_id,url) DO UPDATE SET body=excluded.body,expires=excluded.expires RETURNING id")?
            .query_row(params![item["indexerId"].as_i64(), item["url"].as_str(), item.to_string()], |r| r.get(0))?;
        let row = item.as_object_mut().context("Invalid release")?;
        row.remove("url");
        row.remove("guid");
        row.insert("id".into(), json!(id));
    }
    tx.commit()?;
    Ok(result)
}
/// Send a release from the search over all indexers, for the title it fits. One that fits none is sent
/// without a title, as Prowlarr does. When something speaks against it, the answer asks first.
pub fn grab_found(db: &mut Connection, id: i64, sure: bool) -> Result<Value> {
    let row: String = db
        .query_row(
            "SELECT r.body FROM release_cache r JOIN effective_sources s ON s.id=r.source_id AND s.enabled=1 WHERE r.domain='page' AND r.id=? AND r.expires>unixepoch()",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .context("Couldn't find requested release in cache, try searching again")?;
    let item: Value = serde_json::from_str(&row)?;
    let title = item["title"].as_str().context("Missing title")?;
    let (mids, grade, against) = match automation::Matching::load(db)?.weigh(db, &item, &automation::Scope::Any) {
        Ok(d) => (d.mids, d.grade, d.reasons),
        Err(e) if e.is::<rusqlite::Error>() => return Err(e),
        Err(_) => {
            let blocked = db.prepare_cached("SELECT 1 FROM jobs WHERE url=? AND state='Blocked'")?.exists([item["url"].as_str()])?;
            let grade = grade::read(title, library::parse(title).0 == "episode");
            (vec![], grade, if blocked { vec!["Release is blocklisted".to_owned()] } else { vec![] })
        }
    };
    if !sure && !against.is_empty() {
        return Ok(json!({"ask":against.join(". ")}));
    }
    hand_over(db, &item, &mids, grade)?;
    Ok(json!({"message":format!("Grabbed {title}")}))
}
pub fn push(db: &mut Connection, app: &str, version: &str, body: &Value) -> Result<Value> {
    let tv = app == "sonarr";
    let v5 = version == "v5";
    let mut out = vec![];
    let entries = match body.as_array() {
        Some(items) if !v5 => items.iter().collect::<Vec<_>>(),
        _ => vec![body],
    };
    ensure!(
        (1..=100).contains(&entries.len()),
        "Expected 1 to 100 releases"
    );
    let matcher = automation::Matching::load(db)?;
    for entry in entries {
        for name in ["protocol", "publishDate"] {
            ensure!(entry[name].as_str().is_some_and(|s| !s.trim().is_empty()), "'{name}' must not be empty");
        }
        let mut item = normalize(entry, tv)?;
        resolve(db, entry, &mut item, tv)?;
        let title = item["title"].as_str().context("Missing title")?;
        ensure!(
            matcher.index.release(db, title)?.info.is_some() == tv,
            "Wrong release type for this mount"
        );
        let mut decision = matcher.weigh(db, &item, &automation::Scope::Any);
        let sending = catalog::option(db, "dispatch")? == "1";
        let mut waits = false;
        if let Ok(d) = &mut decision
            && d.reasons.is_empty()
        {
            waits = d.delay > 0;
            let queued = automation::queue_matches(
                db,
                std::slice::from_ref(&item),
                &automation::Scope::Some(d.mids.clone()),
                automation::How::Schedule,
            )?;
            if queued == 0 && !waits {
                d.reasons.push("No longer eligible".into());
            } else if queued > 0 && sending {
                let url = item["url"].as_str().unwrap_or_default();
                // It stays queued, and the next cycle tries again.
                if let Err(e) = automation::send_now(db, url, item["client"].as_str()) {
                    db.execute("INSERT INTO events(note) VALUES(?)", [format!("{title} was not sent. {e}")])?;
                }
            }
        }
        let mut r = resource(db, &item, &decision, tv, v5)?;
        if waits {
            const WHY: &str = "Waiting for better quality release";
            let status = if v5 { &mut r["decision"] } else { &mut r };
            status["approved"] = json!(false);
            status["temporarilyRejected"] = json!(true);
            status["rejections"] = if v5 { json!([{"message":WHY,"reason":"minimumAgeDelay","type":"temporary"}]) } else { json!([WHY]) };
        }
        if v5 {
            let mut stored = r["release"].clone();
            stored["rejections"] = match &decision {
                Ok(d) => json!(d.reasons),
                Err(e) => json!([e.to_string()]),
            };
            db.execute(
                "INSERT INTO pushed_releases(domain,body) VALUES(?,?)",
                params![app, stored.to_string()],
            )?;
            r["id"] = json!(db.last_insert_rowid());
        }
        out.push(r);
    }
    Ok(if v5 {
        out.pop().unwrap()
    } else {
        Value::Array(out)
    })
}
pub fn pushed(db: &Connection, id: i64) -> Result<Value> {
    let mut row: Value = serde_json::from_str(&db.query_row(
        "SELECT body FROM pushed_releases WHERE id=? AND domain='sonarr'",
        [id],
        |r| r.get::<_, String>(0),
    )?)?;
    row["id"] = json!(id);
    Ok(row)
}
pub fn manual_search_queue(db: &mut Connection, body: &Value, bulk: bool) -> Result<Value> {
    let entries = if bulk {
        body.as_array()
            .context("Select search results")?
            .iter()
            .collect::<Vec<_>>()
    } else {
        vec![body]
    };
    ensure!(
        (1..=100).contains(&entries.len()),
        "Select up to 100 releases"
    );
    let tx = writing(db)?;
    let mut last = Value::Null;
    for entry in entries {
        let mut local = entry.clone();
        if let Some(token) = entry["guid"]
            .as_str()
            .and_then(|s| s.strip_prefix("slayarr:"))
        {
            let (url, _) = indexer::cached_download(
                &tx,
                entry["indexerId"].as_i64().context("Missing source")?,
                token,
            )?;
            local["downloadUrl"] = json!(url);
        }
        let item = normalize(&local, false)?;
        ensure!(
            tx.execute(
                "INSERT OR IGNORE INTO jobs(title,url) VALUES(?,?)",
                params![item["title"].as_str(), item["url"].as_str()]
            )? == 1,
            "Already queued or blocked"
        );
        last = json!({"id":tx.last_insert_rowid(),"title":item["title"],"guid":entry.get("guid").unwrap_or(&item["url"]),"size":item["bytes"]});
    }
    tx.commit()?;
    Ok(last)
}
