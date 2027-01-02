use super::*;
use catalog::{json_rows, option};
use std::path::Path;
pub fn run(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
    let id = || get("id").parse::<i64>();
    let title = get("title");
    let target = || get("target").parse::<i64>();
    // Where the files of a manual import are.
    let base = || -> Result<&'static Path> {
        Ok(match get("base") {
            "" => files::downloads(),
            "media" => Path::new("media"),
            _ => bail!("Unknown folder"),
        })
    };
    let msg = match path {
        "remove-title" | "restore-file" | "ignored-files" => {
            return collection::ui(db, path, f);
        }
        "edit-titles" | "remove-titles" => return bulk::ui(db, path, f),
        "filesystem" => return files::browse(db, "filesystem", f),
        "extras" => return files::extras(db, id()?),
        "mappings" => return files::mappings(db),
        "save-mapping" => {
            files::save_mapping(
                db,
                if get("id").is_empty() {
                    None
                } else {
                    Some(id()?)
                },
                get("host"),
                get("remotePath"),
                get("localPath"),
            )?;
            "Saved path mapping".into()
        }
        "delete-mapping" => {
            ensure!(
                db.execute("DELETE FROM path_mappings WHERE id=?", [id()?])? == 1,
                "Mapping not found"
            );
            "Removed path mapping".into()
        }
        "map-path" => return Ok(json!({"file":files::mapped(db,get("host"),get("path"))?})),
        "applications" | "save-application" => return applications::ui(db, path, f),
        "grab-delay" => {
            automation::grab_delayed(
                db,
                None,
                &[id()?.checked_neg().context("Invalid delay ID")?],
            )?;
            "Queued delayed release".into()
        }
        "bell" | "bell-seen" | "bell-clear" | "bell-events" => return bell::ui(db, path, f),
        "requests" | "decide-request" | "download-request" | "delete-request" | "people" | "save-person" | "delete-person" | "edit-people" | "delete-people" | "request-defaults"
        | "save-request-defaults" | "request-key" => return requests::manage(db, path, f),
        "media-server" | "media-server-tab" | "media-server-people" | "save-media-server" | "link-accounts" | "disconnect-media-server" => return household::manage(db, path, f),
        "managed-roots" | "register-root" | "unregister-root" => {
            let (app, version) = match get("kind") {
                "movie" => ("radarr", "v3"),
                "series" => ("sonarr", "v5"),
                _ => bail!("Choose movies or series"),
            };
            match path {
                "managed-roots" => {
                    let mut all = roots::listing(db, get("kind"), version, get("full") == "1")?;
                    // The usual folder is listed before it exists.
                    for row in all.as_array_mut().into_iter().flatten() {
                        row["made"] = json!(row["path"].as_str().is_some_and(|p| std::path::Path::new(p).is_dir()));
                    }
                    return Ok(all);
                }
                "register-root" => {
                    roots::write(
                        db,
                        app,
                        version,
                        &Method::Post,
                        &[],
                        &json!({"path":get("path")}),
                    )?;
                    "Registered media folder".into()
                }
                _ => {
                    roots::write(
                        db,
                        app,
                        version,
                        &Method::Delete,
                        &[get("id")],
                        &Value::Null,
                    )?;
                    "Removed registration. Files are unchanged.".into()
                }
            }
        }
        "recycled-files" => {
            return json_rows(
                db,
                "SELECT json_object('id',id,'path',path,'kind',kind,'stamp',stamp) FROM recycled_files ORDER BY id DESC",
            );
        }
        "recover-video" => {
            recycle::restore(db, id()?)?;
            "Restored the original filename. Scan media to update the library.".into()
        }
        "local-proxies" => return indexer_proxy::list(db),
        "proxy-providers" => return compat::read(db, "/prowlarr/api/v1/indexer"),
        "assign-proxy" => {
            let tags = if get("tag").is_empty() {
                json!([])
            } else {
                json!([get("tag").parse::<i64>()?])
            };
            indexer::write(db, &Method::Put, &[get("id")], &json!({"tags":tags}))?;
            "Updated indexer tag".into()
        }
        "save-proxy" => {
            let mut v = indexer_proxy::schema()[0].take();
            v["name"] = json!(title);
            v["tags"] = json!([get("tag").parse::<i64>()?]);
            v["fields"][1]["value"] = json!(get("port").parse::<u16>()?);
            if get("id").is_empty() {
                indexer_proxy::write(db, &Method::Post, &[], &v)?;
            } else {
                v["id"] = json!(id()?);
                indexer_proxy::write(db, &Method::Put, &[get("id")], &v)?;
            }
            "Saved local proxy".into()
        }
        "remove-proxy" => {
            indexer_proxy::write(db, &Method::Delete, &[get("id")], &Value::Null)?;
            "Removed local proxy".into()
        }
        "test-proxy" => {
            let item = compat::read(db, &format!("/prowlarr/api/v1/indexerproxy/{}", id()?))?;
            indexer_proxy::write(db, &Method::Post, &["test"], &item)?;
            "Received indexer capabilities through the proxy".into()
        }
        "updates" => return updates::page(db),
        "update-files" => return logs::update_files(db, "sonarr", "v5"),
        "update-text" => return Ok(json!({"text":logs::update_text(db,get("filename"))?})),
        "log-files" => return logs::files(db, "sonarr", "v5"),
        "log-text" => return Ok(json!({"text":logs::contents(db,get("filename"))?})),
        "preferences" => return preferences::overview(db),
        "save-preferences" => return preferences::ui(db, f),
        "metadata" => return tmdb::cached(db, get("kind"), id()?),
        "discover" => {
            return tmdb::discover(
                db,
                &tmdb::Tmdb::new(db)?,
                get("mode"),
                id().unwrap_or(0),
                get("page").parse().unwrap_or(1),
            );
        }
        "list-policy" | "save-list-policy" => return list_sync::ui(db, path, f),
        "lists" | "list-sync" => return lists::ui(db, path, f),
        "monitor-collection" => {
            ensure!(id()? > 0 && !title.is_empty(), "Choose a collection");
            quality::known(db, target()?)?;
            db.execute("INSERT INTO import_lists(name,source,remote,target,enabled) VALUES(?,'collection',?,?,1) ON CONFLICT(source,remote) DO UPDATE SET target=excluded.target,enabled=1,due=0", params![title, id()?, target()?])?;
            let list = db.query_row("SELECT id FROM import_lists WHERE source='collection' AND remote=?", [id()?], |r| r.get(0))?;
            availability::of_list(db, list, &json!(get("minimum")))?;
            format!("{title} is monitored. Its films are added with the next list sync.")
        }
        "exclude" => {
            ensure!(
                matches!(get("kind"), "movie" | "series") && id()? > 0,
                "Invalid title"
            );
            db.execute(
                "INSERT INTO exclusions VALUES(?,?,?) ON CONFLICT(kind,tmdb) DO UPDATE SET title=excluded.title",
                params![get("kind"), id()?, title],
            )?;
            format!("Excluded {title} from lists")
        }
        "restore-exclusion" => {
            db.execute(
                "DELETE FROM exclusions WHERE kind=? AND tmdb=?",
                params![get("kind"), id()?],
            )?;
            "List exclusion removed".into()
        }
        "exclusions" => {
            return json_rows(
                db,
                "SELECT json_object('kind',kind,'title',title,'id',tmdb) FROM exclusions ORDER BY title",
            );
        }
        "run" => automation::cycle(db)?,
        "wanted" => automation::wanted(db, false)?,
        "route" => {
            let client = get("client");
            ensure!(
                client.is_empty() || clients::known(db, client)?,
                "Unsupported client"
            );
            if !client.is_empty() {
                ensure!(
                    !option(db, client)?.is_empty(),
                    "Configure the client under Settings first"
                );
            }
            let tx = writing(db)?;
            ensure!(tx.execute("INSERT OR REPLACE INTO routes(provider,client) SELECT name,? FROM providers WHERE name=?",[client,title])?==1,"Unknown indexer");
            tx.execute(
                "UPDATE automation_jobs SET client='' WHERE source=? AND submitted=0",
                [title],
            )?;
            tx.commit()?;
            format!("Updated routing for {title}")
        }
        "call" => return panel::call(db, f),
        "joined" => return panel::join(db, f),
        "act" => return panel::act(db, f),
        "list-options" => return panel::options(db, get("list")),
        "dashboard" => return overview::dashboard(db),
        "library-titles" => return overview::titles(db),
        "save-library-filter" | "delete-library-filter" => {
            let (app, purpose) = overview::filters_of(get("kind"))?;
            let id = get("id");
            let tail: &[&str] = if id.is_empty() { &[] } else { &[id] };
            if app == panel::OWN {
                return panel::filter(db, purpose, path == "delete-library-filter", f);
            }
            if path == "delete-library-filter" {
                return Ok(resources::write(db, &Method::Delete, app, "v3", "customfilter", tail, &Value::Null)?.0);
            }
            let label = get("label").trim();
            ensure!(!label.is_empty(), "Enter a name for the filter");
            let body = json!({"type":purpose,"label":label,"filters":serde_json::from_str::<Value>(get("filters"))?});
            let method = if id.is_empty() { &Method::Post } else { &Method::Put };
            return Ok(resources::write(db, method, app, "v3", "customfilter", tail, &body)?.0);
        }
        "title-page" => return overview::page(db, get("kind"), get("id")),
        "title-history" => return overview::history(db, get("kind"), id()?),
        "library" => return overview::browse(db, get("q"), get("after"), get("kind")),
        "seasons" => return overview::seasons(db, title),
        "series-type" => {
            ensure!(
                db.prepare("SELECT 1 FROM series_names WHERE series=?")?
                    .exists([title])?,
                "Unknown series"
            );
            resolve::set_kind(db, title, get("type"))?;
            if let Some(on) = f.get("folders") {
                folders::set_seasons(db, title, on == "1")?;
            }
            if let Some(on) = f.get("newSeasons") {
                series::follow(db, title, on == "1")?;
            }
            format!("Saved settings of {title}")
        }
        "check-updates" => updates::check(db)?,
        "search-title" => {
            let mid = id()?;
            let kind: String = db.query_row("SELECT kind FROM media WHERE id=?", [mid], |r| r.get(0)).context("Unknown title")?;
            let (app, body) = if kind == "movie" { ("radarr", json!({"name":"MoviesSearch","movieIds":[mid]})) } else { ("sonarr", json!({"name":"EpisodeSearch","episodeIds":[mid]})) };
            commands::request(db, app, &body)?;
            "Search started. Follow it in System → Tasks.".into()
        }
        "search-series" => {
            let id: i64 = db
                .query_row(
                    "SELECT id FROM api_ids WHERE domain='series' AND label=? COLLATE NOCASE",
                    [title],
                    |r| r.get(0),
                )
                .context("Unknown series")?;
            let body = if get("season").is_empty() {
                json!({"name":"SeriesSearch","seriesId":id})
            } else {
                json!({"name":"SeasonSearch","seriesId":id,"seasonNumber":get("season").parse::<i64>()?})
            };
            commands::request(db, "sonarr", &body)?;
            "Search started. Follow it in System → Tasks.".into()
        }
        "progress" => client::progress(db, id()?)?,
        "sync" => client::sync(db)?,
        "lookup" => return tmdb::typed(&tmdb::Tmdb::new(db)?, get("kind"), title),
        "tmdb-test" => {
            use tmdb::Source;
            tmdb::Tmdb::new(db)?.get("configuration", None)?;
            "TMDB connection succeeded".into()
        }
        "tmdb-due" => {
            let source = tmdb::Tmdb::new(db)?;
            tmdb::due(db, &source)?
        }
        "tmdb-refresh" => {
            let source = tmdb::Tmdb::new(db)?;
            format!(
                "Refreshed {} titles from TMDB",
                tmdb::refresh(db, &source, get("kind"), id()?, false)?
            )
        }
        // One kind of title, or both.
        "update-library" => {
            for (app, kind, name) in [("radarr", "movie", "RefreshMovie"), ("sonarr", "series", "RefreshSeries")] {
                if matches!(get("kind"), chosen if chosen.is_empty() || chosen == kind) {
                    commands::request(db, app, &json!({"name":name}))?;
                }
            }
            "Update started. Follow it in System → Tasks.".into()
        }
        "link-movie" => {
            let source = tmdb::Tmdb::new(db)?;
            tmdb::link_movie(db, &source, id()?, 1080, Some(get("local").parse()?))?;
            "Movie linked to TMDB".into()
        }
        "add-result" => {
            let source = tmdb::Tmdb::new(db)?;
            if !get("root").is_empty() {
                let tv = get("kind") == "series";
                ensure!(tv || get("kind") == "movie", "Unknown TMDB type");
                let data = json!({"tmdbId":id()?,"qualityProfileId":target()?,"rootFolderPath":get("root"),"minimumAvailability":f.get("minimum").filter(|m| !m.is_empty())});
                tmdb::add_in_root(db, &source, tv, &data, get("alias"))?;
                return Ok(json!({"message":format!("Added {title} to the selected folder")}));
            }
            let count = match get("kind") {
                "movie" => {
                    let n = tmdb::movie(db, &source, id()?, target()?)?;
                    if !get("minimum").is_empty() {
                        let mid = db.query_row("SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?", [id()?], |r| r.get(0))?;
                        availability::set(db, mid, &json!(get("minimum")))?;
                    }
                    n
                }
                "series" => tmdb::series(
                    db,
                    &source,
                    tmdb::Show {
                        id: id()?,
                        target: target()?,
                        specials: true,
                        alias: get("alias"),
                        incremental: false,
                    },
                )?,
                _ => bail!("Unknown TMDB type"),
            };
            format!("Linked {title} to TMDB. Saved {count} titles.")
        }
        "info" => {
            let mut info = catalog::info(db, id()?)?;
            info["row"] = overview::own(db, id()?)?;
            return Ok(info);
        }
        "season" => {
            let s = get("season").parse::<u32>()?;
            let n = get("episodes").parse::<u32>()?;
            ensure!((1..=1000).contains(&n), "Choose 1 to 1000 episodes");
            let rows = (1..=n)
                .map(|e| json!({"season":s,"number":e}))
                .collect::<Vec<_>>();
            format!(
                "Saved {} episodes",
                catalog::episodes(db, title, target()?, &rows)?
            )
        }
        "series" => {
            return json_rows(
                db,
                "WITH seasons AS (SELECT series,season,count(*) AS total,sum(quality>=0) AS files,sum(monitored) AS tracked FROM details JOIN media ON media.id=details.media_id WHERE series IS NOT NULL GROUP BY series,season) SELECT json_object('title',coalesce(g.series,s.series),'season',g.season,'count',coalesce(g.total,0),'files',coalesce(g.files,0),'monitor',coalesce(g.tracked,0),'tmdb',s.tmdb,'specials',s.specials,'pending',p.series IS NOT NULL,'name',s.name) FROM seasons g FULL OUTER JOIN shows s ON s.series=g.series LEFT JOIN pending_links p ON p.series=g.series ORDER BY coalesce(g.series,s.series),g.season",
            );
        }
        "group" => format!(
            "Updated {} episodes",
            catalog::group(db, title, get("season"), get("action"))?
        ),
        "importable" if f.contains_key("downloadId") => return Ok(json!(import::by_download(db, f)?)),
        "importable" => return Ok(json!(import::listed(db, get("folder"), get("auto") == "1")?)),
        "import" => {
            let m = import::manual(
                db,
                base()?,
                Path::new("media"),
                get("file"),
                title,
                get("mode"),
                get("extras") == "1",
            )?;
            library::scan(db)?;
            m
        }
        "import-files" => {
            let files: Vec<Value> = serde_json::from_str(get("files"))?;
            let m = import::several(db, base()?, Path::new("media"), &files, get("mode"), get("extras") == "1")?;
            library::scan(db)?;
            m
        }
        "library-import" => return shelf::list(db, get("kind"), get("root"), get("skip"), get("added") == "1"),
        "match-folder" => return shelf::matches(db, &tmdb::Tmdb::new(db)?, get("kind"), get("name")),
        "import-folder" => {
            let source = tmdb::Tmdb::new(db)?;
            shelf::import(db, &source, f)?
        }
        "auto-import" => {
            let source = tmdb::Tmdb::new(db)?;
            return shelf::auto(db, &source, base()?, f);
        }
        "automatic" => format!("Imported {} titles", import::automatic(db)?),
        "connections" | "connection-kinds" | "save-connection" | "test-connection" | "connection-action"
        | "remove-connection" => return connections::ui(db, path, f),
        "client-fields" => return clients::form(db, get("kind")),
        "save-client" => return clients::configure_ui(db, f),
        "remove-client" => {
            providers::write(
                db,
                &Method::Delete,
                "prowlarr",
                "v1",
                &[get("id")],
                &Value::Null,
                providers::Trial::default(),
            )?;
            return Ok(json!({"message":"Client removed"}));
        }
        // A new installation offers its setup until then.
        "finish-setup" => {
            db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('setup','done')", [])?;
            "Setup finished".into()
        }
        "pause-tmdb" => {
            ensure!(matches!(get("pause"), "1" | "0"), "Invalid pause setting");
            let pause = get("pause") == "1";
            outbound::pause_tmdb(pause)?;
            if pause {
                "Paused new TMDB requests".into()
            } else {
                "Resumed TMDB access. Existing cooldowns still apply.".into()
            }
        }
        "resume-xem" => {
            outbound::resume_xem()?;
            "Resumed TheXEM. Waiting times still apply.".into()
        }
        "options" => {
            let mut all =
                json!({"tmdbPaused":outbound::tmdb_paused().unwrap_or(true),"tmdbWait":outbound::remaining().unwrap_or(-1),"clients":clients::list(db,false,"")?,"qb":option(db,"qb")?,"nzb":option(db,"nzb")?,"sab":option(db,"sab")?,"aria":option(db,"aria")?,"tmdb":!option(db,"tmdb")?.is_empty(),"auto":option(db,"auto")?=="1","api_write":option(db,"api_write")?=="1","api_key":!option(db,"api_key")?.is_empty(),"interval":option(db,"interval")?,"dispatch":option(db,"dispatch")?=="1","metadata":option(db,"metadata")?=="1","xem":scene::on(db)?,"id_search":indexer::by_id(db)?,"more_pages":indexer::by_page(db)?,"episode_search":option(db,"episode_search")?=="1","definition_source":option(db,"definition_source")?,"definition_updates":option(db,"definition_updates")?=="1","xemPaused":outbound::xem_paused().unwrap_or(true),"xemWait":outbound::xem_wait().unwrap_or(-1),"send_limit":option(db,"send_limit")?,"block_files":watch::blocking(db)?,"blocked_files":watch::blocked(db)?,"hung_hours":watch::hours(db)?,"backlog":option(db,"backlog")?,"backup_days":option(db,"backup_days")?,"image_check":nudity::on(db)?,"image_share":nudity::share(db)?,"image_model":nudity::installed(),"screen_check":screens::on(db)?,"protected":account::guarded(db)?});
            all["import_waiting"] = serde_json::from_str(&option(db, "import_waiting")?).unwrap_or_else(|_| json!([]));
            audio::describe(db, &mut all)?;
            return Ok(all);
        }
        "configure" => {
            // Loading a model takes a while, so it comes before the database is locked.
            if get("image_check") == "1" && !nudity::on(db)? {
                nudity::test()?;
            }
            let tx = writing(db)?;
            for k in [
                "tmdb",
                "sab",
                "sab_key",
                "aria",
                "aria_key",
                "qb",
                "qb_key",
                "nzb",
                "nzb_key",
                "auto",
                "interval",
                "dispatch",
                "metadata",
                "xem",
                "api_key",
                "api_write",
                "send_limit",
                "backlog",
                "block_files",
                "blocked_files",
                "hung_hours",
                "image_check",
                "image_share",
                "screen_check",
                "id_search",
                "more_pages",
                "episode_search",
                "definition_source",
                "definition_updates",
                "home_language",
                "audio_anime",
                "audio_anime_rule",
                "audio_other",
                "audio_other_rule",
            ] {
                if f.contains_key(k) {
                    let v = get(k);
                    if k == "blocked_files" {
                        let types = watch::types(v)?;
                        // The defaults are not stored, so that later versions can extend them.
                        let own = if types == watch::DEFAULTS { "" } else { &types };
                        tx.execute("INSERT OR REPLACE INTO options VALUES(?,?)", [k, own])?;
                        watch::recheck(&tx)?;
                        continue;
                    }
                    if k == "block_files" {
                        watch::recheck(&tx)?;
                    }
                    if k == "image_share" {
                        ensure!((1..=100).contains(&v.parse::<u32>()?), "Choose 1 to 100 percent");
                    }
                    if k == "hung_hours" {
                        ensure!(v.parse::<u32>()? <= 720, "Choose 0 to 720 hours");
                    }
                    if v.is_empty()
                        && matches!(k, "tmdb" | "sab_key" | "aria_key" | "qb_key" | "nzb_key")
                    {
                        continue;
                    }
                    if k == "api_key" {
                        tx.execute("DELETE FROM options WHERE name='api_write'", [])?;
                    }
                    if k == "api_write" && v == "1" {
                        ensure!(
                            !option(&tx, "api_key")?.is_empty(),
                            "Set a local API key first"
                        );
                    }
                    if k == "api_key" && !v.is_empty() {
                        ensure!(
                            v.len() >= 16 && v.bytes().all(|b| b.is_ascii_graphic()),
                            "Provide at least 16 visible ASCII characters"
                        );
                    }
                    if matches!(k, "auto" | "dispatch" | "metadata" | "xem" | "api_write" | "block_files" | "image_check" | "screen_check" | "id_search" | "more_pages" | "episode_search" | "definition_updates") {
                        ensure!(matches!(v, "0" | "1"), "Use 0 or 1");
                    }
                    if k == "home_language" || k.starts_with("audio_") {
                        audio::check(k, v)?;
                    }
                    if k == "definition_source" && !v.is_empty() {
                        ensure!(valid(v) && v.starts_with("https://"), "Enter an https:// address");
                    }
                    if k == "definition_updates" && v == "1" {
                        ensure!(!option(&tx, "definition_source")?.is_empty(), "Enter the address for updates first");
                    }
                    if k == "backlog" {
                        ensure!(v.parse::<u32>()? <= 10, "Choose 0 to 10 wanted searches");
                    }
                    if k == "send_limit" {
                        ensure!(
                            v.parse::<u32>()? <= 20,
                            "Choose 1 to 20 submissions, or 0 to send all"
                        );
                    }
                    if k == "dispatch" && v == "0" {
                        tx.execute("DELETE FROM deferred_routes", [])?;
                        tx.execute("UPDATE automation_jobs SET client='' WHERE submitted=0", [])?;
                    }
                    if k == "interval" {
                        ensure!(
                            (5..=1440).contains(&v.parse::<u32>()?),
                            "Choose 5 to 1440 minutes"
                        )
                    }
                    if matches!(k, "sab" | "aria" | "qb" | "nzb") {
                        clients::endpoint(&tx, k, v)?;
                        continue;
                    }
                    tx.execute("INSERT OR REPLACE INTO options VALUES(?,?)", [k, v])?;
                }
            }
            tx.commit()?;
            for client in ["sab", "aria", "qb", "nzb"] {
                if f.contains_key(client) || f.contains_key(&format!("{client}_key")) {
                    outbound::settings_saved(&option(db, client)?)?;
                }
            }
            if f.get("tmdb").is_some_and(|key| !key.is_empty()) {
                tmdb::catch_up(db)?;
            }
            "Settings saved".into()
        }
        "client" if get("id").is_empty() => client::test(db, get("client"))?,
        "client" => client::send(db, get("client"), id()?)?,
        "forget" => {
            db.execute(
                "DELETE FROM transfers WHERE job=? AND status<>'Sending'",
                [id()?],
            )?;
            "Submission record cleared".into()
        }
        "rules" => return restrictions::page(db),
        "rule" => {
            restrictions::edit(db, f)?;
            "Release profile saved".into()
        }
        "unrule" => {
            db.execute("DELETE FROM rules WHERE id=?", [id()?])?;
            "Release profile removed".into()
        }
        "quality" | "quality-for" | "quality-assign" | "save-quality" | "delete-quality"
        | "quality-limit" | "quality-limits" | "quality-names" | "quality-propers" => return quality::api(db, path, f),
        "sync-profiles" | "language-profiles" | "assign-language" | "save-profile"
        | "delete-profile" | "flag-filters" | "save-flags" => return profiles::api(db, path, f),
        "metrics" => {
            let mut rows = json_rows(
                db,
                "SELECT json_object('title',name,'enabled',enabled,'profile',coalesce((SELECT profile FROM sync_assignment WHERE source=name),0),'id',a.id,'priority',coalesce(i.priority,25),'rss',coalesce(i.rss,1),'automatic',coalesce(i.automatic,1),'interactive',coalesce(i.interactive,1),'cats',coalesce(i.cats,''),'seed_ratio',(SELECT ratio FROM seed_goals WHERE source=name),'seed_time',(SELECT minutes FROM seed_goals WHERE source=name),'retry',iif(i.retry_after>unixepoch(),datetime(i.retry_after,'unixepoch'),null),'calls',coalesce(calls,0),'failed',coalesce(failed,0),'results',coalesce(results,0),'ms',elapsed/calls,'last',last_run,'ok',last_ok,'route',coalesce((SELECT client FROM routes WHERE provider=name),'')) FROM providers JOIN api_ids a ON a.domain='indexer' AND a.label=name LEFT JOIN metrics ON provider=name LEFT JOIN indexer_policy i ON i.source=name ORDER BY coalesce(i.priority,25),name",
            )?;
            trackers::show_categories(db, &mut rows)?;
            return Ok(rows);
        }
        "tracker-types" | "tracker-setup" | "save-tracker" | "definitions" | "import-definition"
        | "remove-definition" => return site::api(db, path, f),
        "definition-list" => return Ok(site::offered(db)?.into()),
        "fetch-definition" => return site::choose(db, get("id")),
        "update-definitions" => site::update(db)?,
        "test-indexer" => indexer::test(db, title)?,
        "caps" => return indexer::caps(db, title),
        "policy" => indexer::policy(db, title, f)?,
        "indexer-history" => {
            return json_rows(
                db,
                "SELECT json_object('title',source,'date',stamp,'ok',success,'elapsed',elapsed,'hits',hits,'mode',mode) FROM indexer_events ORDER BY id DESC LIMIT 250",
            );
        }
        "health" => {
            return json_rows(
                db,
                concat!("SELECT json_object('version','", env!("CARGO_PKG_VERSION"), "','database',sqlite_version(),'journal',(SELECT journal_mode FROM pragma_journal_mode),'check',(SELECT quick_check FROM pragma_quick_check LIMIT 1),'movies',(SELECT count(*) FROM media WHERE kind='movie'),'episodes',(SELECT count(*) FROM media WHERE kind='episode'),'missing',(SELECT count(*) FROM media WHERE monitored=1 AND quality=-1),'queued',(SELECT count(*) FROM jobs WHERE state='Queued'),'last',datetime(last_run,'unixepoch'),'enabled',enabled) FROM settings"),
            );
        }
        "naming" => {
            return Ok(json!({"movies":preferences::read(db,"radarr","naming")?,"series":preferences::read(db,"sonarr","naming")?,"examples":[naming::examples(db,false)?,naming::examples(db,true)?]}));
        }
        "preview-renames" => {
            return naming::batch(
                db,
                &get("ids")
                    .split(',')
                    .map(|v| v.parse::<i64>())
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
        "apply-renames" => naming::apply_batch(db, &serde_json::from_str(get("plans"))?)?,
        "rename" => naming::apply(db, id()?, get("existingPath"), get("newPath"))?,
        "commands" => return commands::listed(db),
        "signs" => return system::signs(db, get("health") == "1"),
        "command" => {
            let job = commands::enqueue(db, title, get("priority"))?;
            format!("Command {} entered the queue", job["id"])
        }
        "cancel-command" => {
            commands::cancel(db, id()?)?;
            "Cancelled command".into()
        }
        "disk" => return roots::disks(db, ""),
        "health-issues" => return system::problems(db),
        // Asks every download client again. Otherwise their answers count for some hours.
        "look-health" => health::look(db, true)?.unwrap_or_else(|| "No download client is switched on".into()),
        "save-tag" => {
            if get("id").is_empty() {
                tags::add(db, title)?;
            } else {
                tags::rename(db, id()?, title)?;
            }
            format!("Saved tag {title}")
        }
        "tag-uses" => return tags::uses(db),
        "delete-tag" => {
            tags::delete(db, id()?)?;
            "Removed tag".into()
        }
        "tags" => {
            return json_rows(
                db,
                "SELECT json_object('id',id,'title',label,'count',(SELECT count(DISTINCT coalesce(d.series,m.id)) FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE EXISTS(SELECT 1 FROM json_each(m.tags) WHERE value=api_ids.id))) FROM api_ids WHERE domain='tag' ORDER BY label",
            );
        }
        "bulk" => {
            let tx = writing(db)?;
            let mut n = 0;
            for s in get("ids").split(',') {
                let mid = s.parse::<i64>()?;
                n += match get("action") {
                    "monitor" | "ignore" => tx.execute(
                        "UPDATE media SET monitored=? WHERE id=?",
                        params![get("action") == "monitor", mid],
                    )?,
                    change @ ("add" | "remove" | "replace") => {
                        tags::edit(&tx, mid, change, &tags::typed(&tx, get("tag"))?)?
                    }
                    profile => {
                        quality::assign(&tx, mid, profile.parse().context("Unknown edit")?)?;
                        1
                    }
                };
            }
            tx.commit()?;
            format!("Updated {n} titles")
        }
        _ => return policy::api(db, path, f),
    };
    db.execute("INSERT INTO events(note) VALUES(?)", [&msg])?;
    Ok(json!({"message":msg}))
}
