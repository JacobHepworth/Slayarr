use super::*;
use rusqlite::TransactionBehavior;

/// An edit may leave the ID out of its address, as in the originals. Then the one in the body counts.
fn addressed(method: &Method, url: &str, data: &[u8]) -> Option<String> {
    let (path, query) = url.split_at(url.find('?').unwrap_or(url.len()));
    let path = path.trim_end_matches('/');
    let bare = match path.trim_matches('/').split('/').collect::<Vec<_>>().as_slice() {
        ["radarr" | "sonarr", "api", _, resource, tail @ ..] => tail.len() == usize::from(matches!(*resource, "config" | "settings")),
        _ => false,
    };
    if method != &Method::Put || !bare {
        return None;
    }
    let id = serde_json::from_slice::<Value>(data).ok()?["id"].as_i64().filter(|n| *n > 0)?;
    Some(format!("{path}/{id}{query}"))
}
pub fn write(db: &mut Connection, method: &Method, url: &str, data: &[u8]) -> Result<(Value, u16)> {
    let full = addressed(method, url, data);
    let url = full.as_deref().unwrap_or(url);
    let mut done = answer(db, method, url, data)?;
    let path: Vec<&str> = url.split('?').next().unwrap_or_default().trim_matches('/').split('/').collect();
    if let [app, "api", version, resource, tail @ ..] = path.as_slice() {
        done.1 = system::code(app, version, method, resource, tail, done.1);
    }
    // Changes to films and episodes are noticed by the database. A series is spread over tables.
    if matches!(method, Method::Put | Method::Post) && url.starts_with("/sonarr/") && url.contains("/series") {
        let body: Value = serde_json::from_slice(data).unwrap_or_default();
        autotag::edited(db, &body)?;
    }
    Ok(done)
}
fn answer(db: &mut Connection, method: &Method, url: &str, data: &[u8]) -> Result<(Value, u16)> {
    let path = url
        .split('?')
        .next()
        .unwrap()
        .trim_matches('/')
        .split('/')
        .collect::<Vec<_>>();
    let [app, "api", version, resource, tail @ ..] = path.as_slice() else {
        bail!("Invalid path")
    };
    ensure!(
        matches!(
            (*app, *version),
            ("radarr", "v3") | ("sonarr", "v3" | "v5") | ("prowlarr", "v1")
        ),
        "Unsupported API version"
    );
    let modern = *app == "radarr" || *version == "v5";
    let body: Value = if data.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(data)?
    };
    if (*resource == "notification" && *version != "v5")
        || (*resource == "connection" && *app == "sonarr" && *version == "v5")
    {
        return connections::write(db, method, app, version, tail, url, &body);
    }
    if *resource == "importlist" && *app != "prowlarr" && tail != ["movie"] {
        return lists::write(db, method, app, version, tail, url, &body);
    }
    if method == &Method::Post
        && let ["action", name] = tail
    {
        if *resource == "indexer" {
            return Ok((providers::action(db, app, resource, name, &body)?, 200));
        }
        return Ok((
            providers::provider_action(db, app, version, resource, name, &body)?,
            200,
        ));
    }
    if method == &Method::Post
        && matches!(tail, ["test"] | ["testall"])
        && providers::testable(resource, app)
    {
        return providers::test(db, app, version, resource, tail[0] == "testall", &body);
    }
    if *resource == "metadata" && *app != "prowlarr" {
        return sidecar::write(db, method, app, version, tail, &body);
    }
    if *app != "prowlarr"
        && *resource == "queue"
        && method == &Method::Post
        && let ["grab", key] = tail
    {
        let ids = if *key == "bulk" {
            body["ids"]
                .as_array()
                .context("Select queue items")?
                .iter()
                .map(|v| queue::job_of(db, v.as_i64().context("Expected queue ID")?))
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![queue::job_of(db, key.parse()?)?]
        };
        automation::grab_delayed(
            db,
            Some(if *app == "radarr" { "movie" } else { "episode" }),
            &ids,
        )?;
        return Ok((Value::Null, if *version == "v5" { 204 } else { 200 }));
    }
    if *resource == "system"
        && method == &Method::Post
        && let ["backup", "restore", id] = tail
    {
        maintenance::schedule_restore(db, id.parse()?, None, false)?;
        return Ok((
            if modern {
                json!({"restartRequired":true})
            } else {
                Value::Null
            },
            200,
        ));
    }
    if *resource == "system"
        && method == &Method::Post
        && let [action @ ("restart" | "shutdown")] = tail
    {
        request_stop(if *action == "restart" { RELOAD } else { STOP })?;
        return Ok((if modern { json!({}) } else { Value::Null }, 200));
    }
    if *resource == "system"
        && method == &Method::Delete
        && let ["backup", id] = tail
    {
        maintenance::retire(db, id.parse()?, false)?;
        return Ok((Value::Null, if *version == "v5" { 204 } else { 200 }));
    }
    if *resource == "rootfolder" && *app != "prowlarr" {
        return roots::write(db, app, version, method, tail, &body);
    }
    if *resource == "indexerproxy" && *app == "prowlarr" {
        return indexer_proxy::write(db, method, tail, &body);
    }
    if *resource == "indexer" && *app != "prowlarr" {
        return indexer::library_write(db, app, version, method, tail, &body, providers::Trial::of(url, version, method));
    }
    if *resource == "indexer" && *app == "prowlarr" {
        return indexer::write(db, method, tail, &body);
    }
    if *app != "prowlarr"
        && matches!(
            (method, *resource),
            (Method::Delete, "blocklist" | "queue") | (Method::Post, "history")
        )
    {
        return queue::write(db, app, version, url, &body);
    }
    if matches!(
        (*app, *resource),
        ("radarr", "moviefile") | ("sonarr", "episodefile")
    ) && matches!(method, &Method::Put | &Method::Delete)
        && let [op] = tail
    {
        if method == &Method::Delete {
            return recycle::remove(
                db,
                if *app == "radarr" { "movie" } else { "episode" },
                version,
                op,
                &body,
            );
        }
        return file_editor::write(
            db,
            if *app == "radarr" { "movie" } else { "episode" },
            version,
            op,
            &body,
        );
    }
    if *resource == "downloadclient" {
        return providers::write(db, method, app, version, tail, &body, providers::Trial::of(url, version, method));
    }
    if *resource == "applications" && *app == "prowlarr" {
        return applications::write(db, method, tail, &body);
    }
    if (*resource == "appprofile" && *app == "prowlarr")
        || (*resource == "languageprofile" && *app == "sonarr" && *version == "v3")
    {
        return match (method, tail) {
            (Method::Post, []) => Ok((profiles::save(db, resource, None, &body)?, 200)),
            (Method::Put, [n]) => Ok((profiles::save(db, resource, Some(n.parse()?), &body)?, 200)),
            (Method::Delete, [n]) => {
                profiles::delete(db, resource, n.parse()?)?;
                Ok((Value::Null, 200))
            }
            _ => bail!("Unsupported profile action"),
        };
    }
    if matches!(*resource, "qualityprofile" | "qualitydefinition") && *app != "prowlarr" {
        return quality::write(db, method, app, version, resource, tail, &body);
    }
    if *app != "prowlarr"
        && *resource == "release"
        && method == &Method::Post
        && matches!(tail, [] | ["push"])
    {
        return Ok((
            if tail.is_empty() {
                releases::grab(db, app, version, &body)?
            } else {
                releases::push(db, app, version, &body)?
            },
            200,
        ));
    }
    if *app == "prowlarr"
        && *resource == "search"
        && method == &Method::Post
        && matches!(tail, [] | ["bulk"])
    {
        return Ok((
            releases::manual_search_queue(db, &body, !tail.is_empty())?,
            200,
        ));
    }
    if *resource == "manualimport"
        && *app != "prowlarr"
        && tail.is_empty()
        && method == &Method::Post
    {
        return Ok((
            import::preview(db, *app == "sonarr", version, &Fields::new(), Some(&body))?,
            200,
        ));
    }
    if *app == "radarr" && *resource == "collection" && method == &Method::Put {
        return collection::update_collections(db, tail, &body);
    }
    if *app != "prowlarr"
        && *resource == "delayprofile"
        && method == &Method::Put
        && let ["reorder", id] = tail
    {
        let query = url.split_once('?').map_or("", |v| v.1);
        let after = form_urlencoded::parse(query.as_bytes())
            .find(|(k, _)| k == "after")
            .map(|(_, v)| v.parse::<i64>())
            .transpose()?
            .unwrap_or(0);
        return resources::reorder(db, app, version, id.parse()?, after);
    }
    if resources::handles(app, resource) {
        return resources::write(db, method, app, version, resource, tail, &body);
    }
    if *app == "sonarr" && *resource == "seasonpass" && method == &Method::Post && tail.is_empty() {
        collection::seasonpass(db, &body)?;
        return Ok(if *version == "v5" { (Value::Null, 204) } else { (json!({}), 202) });
    }
    let library = matches!(
        (*app, *resource),
        ("sonarr", "series" | "episode") | ("radarr", "movie")
    );
    if method == &Method::Post
        && ((library && *resource != "episode" && tail == ["import"])
            || (*app == "radarr" && *resource == "importlist" && tail == ["movie"]))
    {
        let source = tmdb::Tmdb::new(db)?;
        return Ok((tmdb::batch(db, &source, app, version, &body)?, 200));
    }
    if library && *resource != "episode" && method == &Method::Post && tail.is_empty() {
        let source = tmdb::Tmdb::new(db)?;
        return tmdb::add_resource(db, &source, app, version, &body);
    }
    if library
        && method == &Method::Put
        && ((tail.len() == 1 && tail[0] != "monitor" && tail[0] != "editor")
            || (*resource == "series" && *version == "v5" && matches!(tail, [_, "season"])))
    {
        let files = url
            .split_once('?')
            .is_some_and(|(_, q)| form_urlencoded::parse(q.as_bytes()).any(|(k, v)| k == "moveFiles" && v.eq_ignore_ascii_case("true")));
        return collection::update(db, app, version, resource, tail, &body, files);
    }
    if library && *resource != "episode" && method == &Method::Delete && tail.len() == 1 {
        let query: Fields =
            form_urlencoded::parse(url.split_once('?').map_or("", |p| p.1).as_bytes())
                .into_owned()
                .collect();
        let flag = |key: &str| {
            body[key] == true
                || query
                    .get(key)
                    .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        };
        let many = tail[0] == "editor";
        let ids = if many {
            bulk::ids(*app == "sonarr", &body)?
        } else {
            vec![tail[0].parse::<i64>()?]
        };
        collection::remove_many(
            db,
            resource,
            &ids,
            flag("addImportListExclusion") || flag("addImportExclusion"),
            flag("deleteFiles"),
        )?;
        let answer = if many { json!({}) } else { Value::Null };
        return Ok(if *version == "v5" { (Value::Null, 204) } else { (answer, 200) });
    }
    if *resource
        == if *version == "v5" {
            "settings"
        } else {
            "config"
        }
        && method == &Method::Put
        && let [section, "1"] = tail
    {
        return Ok((
            preferences::update(db, app, if *version == "v5" && *section == "ui" { "ui5" } else { section }, &body)?,
            if modern || *app == "sonarr" { 202 } else { 200 },
        ));
    }
    let label = || body["label"].as_str().context("Missing label");
    let result = match (method, *resource, tail) {
        (Method::Post, "remotepathmapping", []) | (Method::Put, "remotepathmapping", [_])
            if *app != "prowlarr" =>
        {
            let id = tail.first().map(|s| s.parse::<i64>()).transpose()?;
            let text = |key: &str| body[key].as_str().context("Missing mapping field");
            (
                files::save_mapping(
                    db,
                    id,
                    text("host")?,
                    text("remotePath")?,
                    text("localPath")?,
                )?,
                if modern && id.is_none() { 201 } else { 200 },
            )
        }
        (Method::Delete, "remotepathmapping", [id]) if *app != "prowlarr" => {
            ensure!(
                db.execute("DELETE FROM path_mappings WHERE id=?", [id.parse::<i64>()?])? == 1,
                "Mapping not found"
            );
            (Value::Null, if *version == "v5" { 204 } else { 200 })
        }
        (Method::Post, "command", []) => {
            let data = commands::request(db, app, &body)?;
            (data, 201)
        }
        (Method::Delete, "command", [id]) => {
            commands::cancel(db, id.parse()?)?;
            (Value::Null, if *version == "v5" { 204 } else { 200 })
        }
        (Method::Post, "tag", []) => {
            let id = tags::add(db, label()?)?;
            (
                compat::read(db, &format!("/{app}/api/{version}/tag/{id}"))?,
                if modern { 201 } else { 200 },
            )
        }
        (Method::Put, "tag", [id]) => {
            let id = id.parse::<i64>()?;
            ensure!(body.get("id").is_none_or(|v| v == id), "Tag ID mismatch");
            tags::rename(db, id, label()?)?;
            (
                compat::read(db, &format!("/{app}/api/{version}/tag/{id}"))?,
                if modern { 202 } else { 200 },
            )
        }
        (Method::Delete, "tag", [id]) => {
            tags::delete(db, id.parse()?)?;
            (Value::Null, if *version == "v5" { 204 } else { 200 })
        }
        (Method::Put, "episode", ["monitor"]) if *app == "sonarr" => {
            let ids = body["episodeIds"]
                .as_array()
                .context("Missing episodeIds")?;
            ensure!(
                !ids.is_empty(),
                "Select episodes"
            );
            let on = body["monitored"]
                .as_bool()
                .context("Expected monitored flag")?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            for entry in ids {
                let id = entry.as_i64().context("Invalid episode ID")?;
                ensure!(
                    tx.prepare_cached(
                        "UPDATE media SET monitored=? WHERE kind='episode' AND id=?"
                    )?
                    .execute(params![on, id])?
                        == 1,
                    "Episode {id} does not exist"
                );
            }
            let chosen = ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
            let rows = compat::read(&tx, &format!("/sonarr/api/{version}/episode?episodeIds={chosen}"))?;
            tx.execute(
                "INSERT INTO events(note) VALUES(?)",
                [format!(
                    "API set monitoring to {on} for {} episodes",
                    ids.len()
                )],
            )?;
            tx.commit()?;
            (rows, if *version == "v5" { 200 } else { 202 })
        }
        (Method::Put, "movie", ["editor"]) if *app == "radarr" => {
            bulk::edit(db, app, version, &body)?
        }
        (Method::Put, "series", ["editor"]) if *app == "sonarr" => {
            bulk::edit(db, app, version, &body)?
        }
        _ => bail!("Unsupported write"),
    };
    Ok(result)
}

pub fn disk_at(raw: &str) -> Result<Value> {
    let path = files::scoped(raw)?;
    ensure!(
        path.starts_with("media") && path.is_dir(),
        "Media root unavailable"
    );
    let (available, total) = disk_bytes(&path)?;
    Ok(json!([{"id":1,"path":"media","label":"Slayarr","freeSpace":available,"totalSpace":total}]))
}
pub fn disk_bytes(path: &std::path::Path) -> Result<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // statvfs initializes the entire result on success. Use caller-available blocks.
    let stats = unsafe {
        if libc::statvfs(name.as_ptr(), stats.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        stats.assume_init()
    };
    let unit = stats.f_frsize as u64;
    Ok((
        (stats.f_bavail as u64).saturating_mul(unit),
        (stats.f_blocks as u64).saturating_mul(unit),
    ))
}

fn ical_line(out: &mut String, line: &str) {
    let mut bytes = 0;
    for c in line.chars() {
        if bytes + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            bytes = 1;
        }
        out.push(c);
        bytes += c.len_utf8();
    }
    out.push_str("\r\n");
}
pub fn calendar(db: &Connection, url: &str) -> Result<String> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let kind = match path.to_ascii_lowercase().as_str() {
        "/sonarr/feed/v3/calendar/sonarr.ics" | "/sonarr/feed/v5/calendar/sonarr.ics" => "episode",
        "/radarr/feed/v3/calendar/radarr.ics" => "movie",
        _ => bail!("Unknown feed"),
    };
    // Radarr repeats the name for each type of release.
    let mut f = Fields::new();
    for (key, value) in form_urlencoded::parse(query.as_bytes()).into_owned() {
        f.entry(key).and_modify(|all| *all = format!("{all},{value}")).or_insert(value);
    }
    let days = |key: &str, def: u32| -> Result<u32> {
        Ok(f.get(key)
            .map(|s| s.parse::<u32>())
            .transpose()?
            .unwrap_or(def)
            .min(3650))
    };
    let past = days("pastDays", 7)?;
    let future = days("futureDays", 28)?;
    let flag = |key: &str, def: bool| {
        f.get(key)
            .map_or(def, |s| s.eq_ignore_ascii_case("true") || s == "1")
    };
    let tags = f
        .get("tags")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // A film whose cinema, digital or physical date is in range is listed with all three.
    let types = f
        .get("releaseTypes")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mut st=db.prepare(&format!("SELECT m.id,m.title||c.label,strftime('%Y%m%d',c.day),m.tags,{},strftime('%Y%m%dT%H%M%SZ','now'),c.label,EXISTS(SELECT 1 FROM film_release r WHERE r.id=m.id AND r.status='announced') FROM release_days c JOIN media m ON m.id=c.id LEFT JOIN details d ON d.media_id=m.id WHERE m.kind=?1 AND EXISTS(SELECT 1 FROM release_days n WHERE n.id=m.id AND n.day BETWEEN date('now','-'||?2||' days') AND date('now','+'||?3||' days')) AND (?4 OR m.monitored=1) AND (?5 OR d.episode=1) AND (?6 OR d.season<>0) ORDER BY c.day,m.key",tags::labels("m.tags")))?;
    let mut rows = st.query(params![
        kind,
        past,
        future,
        flag("unmonitored", false),
        kind == "movie" || !flag("premieresOnly", false),
        kind == "movie" || flag("includeSpecials", true)
    ])?;
    let mut out =
        String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Slayarr//Calendar//EN\r\n");
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let ids = tags::read(&row.get::<_, String>(3)?);
        let names: String = row.get(4)?;
        if !tags.is_empty()
            && !names.split(", ").any(|n| tags.contains(&n))
            && !ids.iter().any(|n| tags.contains(&n.to_string().as_str()))
        {
            continue;
        }
        let label: String = row.get(6)?;
        let part = if label.contains("Theatrical") {
            "-cinema"
        } else if label.contains("Digital") {
            "-digital"
        } else if label.contains("Physical") {
            "-physical"
        } else {
            ""
        };
        if !types.is_empty() && !types.contains(part.trim_start_matches('-')) {
            continue;
        }
        let status = if row.get::<_, bool>(7)? {
            "STATUS:TENTATIVE\r\n"
        } else {
            ""
        };
        let date: Option<String> = row.get(2)?;
        let Some(date) = date else { continue };
        let stamp: String = row.get(5)?;
        let title = row
            .get::<_, String>(1)?
            .replace('\\', "\\\\")
            .replace('\r', "")
            .replace('\n', "\\n")
            .replace(';', "\\;")
            .replace(',', "\\,");
        out += &format!(
            "BEGIN:VEVENT\r\nUID:{kind}-{id}{part}@slayarr\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:{date}\r\n{status}"
        );
        ical_line(&mut out, &format!("SUMMARY:{title}"));
        out += "END:VEVENT\r\n";
    }
    out += "END:VCALENDAR\r\n";
    Ok(out)
}

pub fn parse(db: &Connection, tv: bool, version: &str, f: &Fields) -> Result<Value> {
    let input = f
        .get("title")
        .or_else(|| f.get("path"))
        .context("Provide a release title")?;
    // A release title may hold a slash. Only a path has folders.
    let title = match f.get("title") {
        Some(title) => title.trim(),
        None => input.rsplit(['\\', '/']).next().unwrap_or("").trim(),
    };
    ensure!(!title.is_empty(), "Provide a release title");
    let index = resolve::Index::load(db)?;
    let (info, mids) = if tv {
        let mut info = episode::read(title);
        let look = index.release(db, title)?;
        let mids = if look.info.is_some() { look.mids } else { vec![] };
        // A season released under its own title is only recognised by that title.
        info = info.or(look.info);
        if f.get("path").is_some() {
            info = episode::read_path(input).or(info);
        }
        if info.is_none() {
            return Ok(json!({"id":0,"title":title}));
        }
        (info, mids)
    } else {
        let mut found = None;
        for name in library::film_names(title) {
            found = index.film(db, &name)?;
            if found.is_some() {
                break;
            }
        }
        (None, Vec::from_iter(found))
    };
    let mid = mids.first().copied();
    let grade = grade::read(title, tv);
    let quality = grade.json(tv);

    let group = grade::release_group(title, tv);
    let (profile, tags) = match mid {
        Some(mid) => db.query_row("SELECT target,tags FROM media WHERE id=?", [mid], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?,
        None => (0, String::new()),
    };
    let subject =
        formats::Subject::release(title, tv, grade, 0, "").for_title(db, mid.unwrap_or(0))?;
    let languages = languages::list(subject.languages());
    let (score, matched) = policy::Profiles::load(db)?.score(profile, &tags::read(&tags), title, &subject);
    let mut result = json!({"id":0,"title":title,"languages":languages,"customFormats":formats::named(db,&matched,tv)?,"customFormatScore":if mid.is_some(){score}else{0}});
    if tv {
        let read = info.as_ref().context("Expected an episode")?;
        let mut info = read.json(title);
        info["quality"] = quality;
        info["languages"] = languages;
        info["releaseGroup"] = json!(read.group.clone().or(group));
        if version == "v3" {
            info["seasonNumber"] = json!(info["seasonNumbers"][0].as_i64().unwrap_or(-1));
        }
        result["parsedEpisodeInfo"] = info;
        let mut matches = vec![];
        for id in &mids {
            matches.push(compat::read(db, &format!("/sonarr/api/{version}/episode/{id}"))?);
        }
        if let Some(sid) = matches
            .first()
            .and_then(|ep| ep["seriesId"].as_i64())
            .filter(|id| *id > 0)
        {
            result["series"] = compat::read(db, &format!("/sonarr/api/{version}/series/{sid}"))?;
            result["episodes"] = json!(matches);
        }
    } else {
        let Some(film) = films::read(title, false) else {
            return Ok(json!({"id":0,"title":title}));
        };
        let titles = film.titles();
        let (short, imdb, tmdb) = grade::film_words(title);
        result["parsedMovieInfo"] = json!({"originalTitle":title,"simpleReleaseTitle":short,"releaseHash":film.hash.unwrap_or_default(),"imdbId":imdb,"tmdbId":tmdb,"hardcodedSubs":grade::hardcoded(title),"movieTitles":titles,"movieTitle":titles[0],"primaryMovieTitle":titles[0],"releaseTitle":title,"year":film.year,"quality":quality,"languages":languages,"releaseGroup":group,"edition":grade::edition(title)});
        if let Some(mid) = mid {
            result["movie"] = compat::read(db, &format!("/radarr/api/v3/movie/{mid}"))?;
        }
        titles::prune(&mut result);
    }
    Ok(result)
}
