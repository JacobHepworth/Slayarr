use super::*;
fn db() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    upgrade::install(&db).unwrap();
    db
}
/// A database as the last resolution-only version left it.
fn db5() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(upgrade::SCHEMA_5).unwrap();
    db
}
fn call(db: &mut Connection, path: &str, pairs: &[(&str, &str)]) -> Result<Value> {
    api(
        db,
        path,
        &pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    )
}
#[test]
fn password_verifier_matches_pbkdf2_sha256() -> Result<()> {
    let bytes = account::credentials::derive("fixture password", &[7; 32])?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "f92325488fcb1ae7f90b217ba1d93257eb2190376dcd342e353e965cebdcae6b"
    );
    Ok(())
}
#[test]
fn manual_save_requires_matching_id_to_change_a_title() -> Result<()> {
    let mut db = db();
    let mut item = [
        ("title", "Twin Name 2014"),
        ("kind", "movie"),
        ("target", "720"),
        ("tag", "first"),
    ];
    call(&mut db, "save", &item)?;
    call(&mut db, "save", &item)?;
    item[2].1 = "1080";
    item[3].1 = "second";
    assert!(call(&mut db, "save", &item).is_err());
    let mut edit = item.to_vec();
    edit.push(("id", "99"));
    assert!(call(&mut db, "save", &edit).is_err());
    let rows = library::list(&db, "movie", "", "")?;
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["tag"], "first");
    assert_eq!(rows[0]["target"], 720);
    edit[4].1 = "1";
    call(&mut db, "save", &edit)?;
    assert_eq!(library::list(&db, "movie", "", "")?[0]["target"], 1080);
    Ok(())
}
#[test]
fn scans_are_atomic_and_incremental() -> Result<()> {
    let root = std::path::PathBuf::from(format!("work/fixture-{}", std::process::id()));
    std::fs::create_dir_all(&root)?;
    let low = root.join("Northern.Light.S01E04.720p.mkv");
    let high = root.join("Northern Light S01E04 1080p.mp4");
    std::fs::write(&low, [])?;
    std::fs::write(&high, [])?;
    let mut db = db();
    assert_eq!(library::scan_dir(&mut db, &root)?, 1);
    assert_eq!(library::scan_dir(&mut db, &root)?, 0);
    assert_eq!(
        library::list(&db, "episode", "northern", "")?[0]["quality"],
        9
    );
    assert!(library::scan_dir(&mut db, &root.join("absent")).is_err());
    assert_eq!(library::list(&db, "wanted", "", "")?, json!([]));
    std::fs::remove_file(high)?;
    library::scan_dir(&mut db, &root)?;
    assert_eq!(library::list(&db, "wanted", "", "")?[0]["quality"], 4);
    // An empty folder looks like an unmounted drive. Another file shows the drive is connected.
    let other = root.join("notes.txt");
    std::fs::rename(low, &other)?;
    library::scan_dir(&mut db, &root)?;
    assert_eq!(
        library::list(&db, "missing", "", "")?[0]["title"],
        "Northern Light S01E04"
    );
    std::fs::remove_file(other)?;
    std::fs::remove_dir(root)?;
    Ok(())
}
#[test]
fn movie_year() {
    assert_eq!(
        library::parse("North.Wind.(2024).2160p.BluRay"),
        ("movie".into(), "North Wind 2024".into(), 19)
    )
}
#[test]
fn monitor_and_calendar() -> Result<()> {
    let mut db = db();
    let item = [
        ("title", "A"),
        ("kind", "movie"),
        ("target", "1080"),
        ("air", "2099-04-11"),
    ];
    call(&mut db, "save", &item)?;
    call(&mut db, "save", &item)?;
    assert_eq!(call(&mut db, "calendar", &[])?.as_array().unwrap().len(), 1);
    call(&mut db, "toggle", &[("id", "1")])?;
    assert_eq!(library::list(&db, "wanted", "", "")?, json!([]));
    Ok(())
}
#[test]
fn pages() -> Result<()> {
    let mut db = db();
    for i in 0..120 {
        call(
            &mut db,
            "save",
            &[
                ("title", &format!("A{i:03}")),
                ("target", "720"),
                ("kind", "movie"),
            ],
        )?;
    }
    let page = library::list(&db, "movie", "a", "")?;
    let next = library::list(&db, "movie", "a", page[49]["key"].as_str().unwrap())?;
    assert_eq!(page[50], next[0]);
    assert_eq!(next[0]["title"], "A050");
    Ok(())
}
#[test]
fn indexer_round_trip() -> Result<()> {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api?apikey=fixture", server.server_addr());
    let handle = std::thread::spawn(move || {
        let req = server
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(req.url().contains("t=search&q="));
        req.respond(Response::from_string(r#"<rss><channel><item><title>Test 1080p</title><enclosure length="123" url="https://example.invalid/file"/></item><item><title>Invalid</title><link>file:///bad</link></item></channel></rss>"#)).unwrap();
    });
    let mut db = db();
    call(&mut db, "provider", &[("title", "fixture"), ("url", &url)])?;
    let items = call(&mut db, "search", &[("title", "Test")])?;
    handle.join().unwrap();
    assert_eq!(items["items"].as_array().unwrap().len(), 1);
    assert_eq!(items["items"][0]["bytes"], 123);
    let args = [("title", "Test"), ("url", "https://example.invalid/file")];
    call(&mut db, "queue", &args)?;
    call(&mut db, "state", &[("id", "1"), ("state", "Blocked")])?;
    assert!(call(&mut db, "queue", &args).is_err());
    Ok(())
}
#[test]
fn matching() -> Result<()> {
    let mut db = db();
    call(
        &mut db,
        "save",
        &[
            ("title", "North 2022"),
            ("kind", "movie"),
            ("target", "1080"),
        ],
    )?;
    let items=["North 2022 720p","North 2023 1080p","North 2022 1080p","North 2022 2160p"].map(|title|json!({"title":title,"url":format!("https://example.invalid/{}",title.replace(" ","."))}));
    assert_eq!(automation::match_items(&mut db, &items)?, 1);
    assert_eq!(automation::match_items(&mut db, &items)?, 0);
    assert_eq!(call(&mut db, "jobs", &[])?[0]["title"], "North 2022 1080p");
    assert_eq!(call(&mut db, "settings", &[])?["enabled"], false);
    Ok(())
}
#[test]
fn browser_origin_uses_request_authority() {
    let host = Some("nas.local:7879");
    assert!(origin_matches(Some("http://NAS.local:7879"), "http://", host));
    assert!(origin_matches(None, "http://", host));
    for origin in [
        "http://0.0.0.0:7879",
        "http://nas.local:7880",
        "http://nas.local.example:7879",
        "http://nas.local:7879/path",
        "null",
    ] {
        assert!(!origin_matches(Some(origin), "http://", host));
    }
    assert!(!origin_matches(Some("http://nas.local:7879"), "http://", None));
    for (from, networks, trusted) in [
        ("127.0.0.1", "", true),
        ("172.18.0.2", "", false),
        ("172.18.0.2", "10.0.0.0/8, 172.16.0.0/12", true),
        ("172.32.0.2", "10.0.0.0/8, 172.16.0.0/12", false),
        ("::ffff:10.1.1.1", "10.1.1.1", true),
        ("fd00::5", "fd00::/8", true),
        ("fd00::5", "nonsense, 10.0.0.0/99", false),
    ] {
        assert_eq!(forwarded_https(from.parse().unwrap(), Some("https"), networks), trusted, "{from} in {networks}");
        assert!(!forwarded_https(from.parse().unwrap(), Some("http"), networks));
    }
    let (body, mime, status) = forbidden();
    assert_eq!((mime, status), ("application/json", 403));
    assert!(serde_json::from_str::<Value>(&body).unwrap()["error"].is_string());
}
#[test]
fn http_flow() -> Result<()> {
    // As at a start. Until then, everything counts as public.
    account::listening("127.0.0.1");
    let server = server::Server::open("127.0.0.1", 0)?;
    let addr = server.address().to_string();
    let worker = std::thread::spawn(move || {
        let mut db = db();
        for _ in 0..6 {
            handle(
                server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap(),
                &mut db,
            )
            .unwrap()
        }
    });
    for (path, origin, expected) in [
        ("/", "127.0.0.1:7879", "<title>Slayarr"),
        ("/villain.svg", "127.0.0.1:7879", "<svg"),
        ("/save", "outside.invalid", "Forbidden"),
        ("/save", "127.0.0.1:7879", "Saved Verity"),
        ("/list", "127.0.0.1:7879", "Verity 2025"),
        ("/settings", "127.0.0.1:7879", "false"),
    ] {
        let mut cmd = crate::http_command();
        cmd.args([
            "-q",
            "--noproxy",
            "*",
            "--max-time",
            "4",
            "-sS",
            "-H",
            "Host: 127.0.0.1:7879",
        ]);
        if path != "/" && path != "/villain.svg" {
            cmd.args([
                "-H",
                "X-Slayarr: 1",
                "-H",
                &format!("Origin: http://{origin}"),
                "-d",
                "title=Verity+2025&kind=movie&target=1080",
            ]);
        }
        let r = cmd.arg(format!("http://{addr}{path}")).output()?;
        let body = String::from_utf8(r.stdout)?;
        assert!(body.contains(expected), "{path} {body}");
    }
    worker.join().unwrap();
    Ok(())
}
#[test]
fn snapshot() -> Result<()> {
    let mut db = db();
    let value = call(&mut db, "backup", &[])?;
    let name = value["message"]
        .as_str()
        .unwrap()
        .strip_prefix("Created ")
        .unwrap();
    maintenance::verify(name)?;
    let copy = Connection::open(name)?;
    assert_eq!(
        copy.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    drop(copy);
    std::fs::remove_file(name)?;
    Ok(())
}
#[test]
fn season_and_bulk_edits() -> Result<()> {
    let mut db = db();
    let rows = [
        json!({"season":2,"number":1,"name":"The Crossing","id":471,"airdate":"2020-01-15"}),
        json!({"season":2,"number":2,"id":472}),
    ];
    catalog::episodes(&mut db, "River", 1080, &rows)?;
    call(
        &mut db,
        "season",
        &[
            ("title", "River"),
            ("season", "1"),
            ("episodes", "8"),
            ("target", "720"),
        ],
    )?;
    assert_eq!(call(&mut db, "series", &[])?[0]["count"], 8);
    assert_eq!(
        call(&mut db, "info", &[("id", "1")])?["subtitle"],
        "The Crossing"
    );
    assert_eq!(
        compat::read(&db, "/sonarr/api/v5/calendar?start=2020-01-01&end=2020-01-31")?[0]["title"],
        "The Crossing"
    );
    catalog::group(&db, "River", "2", "ignore")?;
    catalog::episodes(&mut db, "River", 1080, &rows)?;
    assert_eq!(call(&mut db, "series", &[])?[1]["monitor"], 0);
    assert_eq!(catalog::group(&db, "River", "", "2160")?, 10);
    call(
        &mut db,
        "bulk",
        &[("ids", "1,2"), ("action", "add"), ("tag", "Kids")],
    )?;
    assert_eq!(call(&mut db, "tags", &[])?[0]["count"], 1);
    assert!(call(&mut db, "bulk", &[("ids", "1,bad"), ("action", "monitor")]).is_err());
    assert_eq!(call(&mut db, "series", &[])?[1]["monitor"], 0);
    Ok(())
}
#[test]
fn release_profiles() -> Result<()> {
    let mut db = db();
    call(
        &mut db,
        "save",
        &[
            ("title", "Dawn 2026"),
            ("kind", "movie"),
            ("target", "1080"),
            ("tag", "HD"),
        ],
    )?;
    call(
        &mut db,
        "rule",
        &[
            ("tag", "HD"),
            ("required", "web,bluray"),
            ("preferred", "HEVC"),
            ("excluded", "cam"),
            ("limit_mb", "2"),
        ],
    )?;
    let rows=["Cam WEB HEVC","Web","Bluray HEVC","Web HEVC","HEVC"].iter().enumerate().map(|(n,t)|json!({"title":format!("Dawn.2026.1080p.{t}"),"bytes":if n==2{9999999}else{100},"url":format!("https://example.invalid/{n}")})).collect::<Vec<_>>();
    assert_eq!(automation::match_items(&mut db, &rows)?, 1);
    assert_eq!(
        call(&mut db, "jobs", &[])?[0]["url"],
        "https://example.invalid/3"
    );
    Ok(())
}
#[test]
fn client_submission() -> Result<()> {
    for (k, response) in [
        ("sab", r#"{"status":true,"nzo_ids":["abc"]}"#),
        ("aria", r#"{"result":"abc"}"#),
    ] {
        let mut db = db();
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/api", server.server_addr());
        let link = if k == "sab" { format!("{endpoint}/a.nzb") } else { "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into() };
        let t = std::thread::spawn(move || {
            if k == "sab" {
                let req = server.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
                assert_eq!(req.url(), "/api/a.nzb");
                req.respond(Response::from_string("<nzb><file/></nzb>")).unwrap();
            }
            let mut req = server
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap();
            let mut body = String::new();
            req.as_reader().read_to_string(&mut body).unwrap();
            assert!(body.contains(if k == "sab" { "<nzb><file/></nzb>" } else { "magnet:" }));
            assert!(body.contains(if k == "sab" { "addfile" } else { "aria2.addUri" }));
            req.respond(Response::from_string(response)).unwrap();
            // SABnzbd is asked for its queue and then its history.
            let steps: &[(bool, &str)] = if k == "sab" {
                &[(false, "queue"), (false, ""), (true, ""), (true, "history")]
            } else {
                &[(false, ""), (true, "")]
            };
            for &(done, list) in steps {
                let req = server
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap();
                let body = if k == "sab" {
                    json!({list:{"slots":[{"nzo_id":"abc","percentage":"50","status":if done{"Completed"}else{"Downloading"}}]}})
                } else {
                    json!({"result":{"status":if done{"complete"}else{"active"},"totalLength":"1024","completedLength":"512"}})
                };
                req.respond(Response::from_string(body.to_string()))
                    .unwrap();
            }
        });
        call(&mut db, "configure", &[(k, &endpoint)])?;
        call(
            &mut db,
            "queue",
            &[("title", "Demo"), ("url", &link)],
        )?;
        client::send(&db, k, 1)?;
        assert!(client::send(&db, k, 1).is_err());
        client::progress(&db, 1)?;
        assert_eq!(call(&mut db, "jobs", &[])?[0]["progress"], 50);
        client::sync(&db)?;
        assert_eq!(call(&mut db, "jobs", &[])?[0]["state"], "Completed");
        t.join().unwrap();
        assert_eq!(call(&mut db, "jobs", &[])?[0]["remote"], "abc");
        assert!(client::send(&db, k, 1).is_err());
    }
    Ok(())
}
#[test]
fn import_boundary() -> Result<()> {
    let mut db = db();
    let root = std::path::PathBuf::from(format!("work/import-test-{}", std::process::id()));
    let base = root.join("inbox");
    let out = root.join("library");
    std::fs::create_dir_all(&base)?;
    std::fs::create_dir_all(&out)?;
    let name = "Bridge.S01E02.1080p.mkv";
    std::fs::write(base.join(name), b"sample")?;
    assert!(import::link(&db, &base, &out, "../anything", "").is_err());
    assert!(import::link(&db, &base, &out, name, "../anything").is_err());
    import::link(&db, &base, &out, name, "")?;
    assert!(import::link(&db, &base, &out, name, "").is_err());
    library::scan_dir(&mut db, &out)?;
    assert_eq!(call(&mut db, "series", &[])?[0]["files"], 1);
    let season = out.join("Series/Bridge/Season 1");
    // Its title is not in the library, so the name has to give it.
    let file = season.join("Bridge S01E02 HDTV-1080p.mkv");
    assert_eq!(std::fs::read(&file)?, b"sample");
    std::fs::remove_file(file)?;
    std::fs::remove_dir(&season)?;
    std::fs::remove_dir(out.join("Series/Bridge"))?;
    // The folder now looks disconnected, so nothing may be written into it.
    std::fs::write(base.join("Bridge.S01E09.mkv"), b"later")?;
    assert!(import::link(&db, &base, &out, "Bridge.S01E09.mkv", "").is_err());
    std::fs::remove_file(base.join("Bridge.S01E09.mkv"))?;
    let connected = out.join("Series/notes.txt");
    std::fs::write(&connected, [])?;
    std::fs::remove_file(base.join(name))?;
    let multi = "Bridge.S01E03E05.1080p";
    let video = format!("{multi}.mkv");
    let sub = format!("{multi}.en.forced.srt");
    std::fs::write(base.join(&video), b"source")?;
    std::fs::write(base.join(&sub), b"subtitle")?;
    assert!(import::manual(&db, &base, &out, &video, "Bridge S01E03", "copy", true).is_err());
    import::manual(&db, &base, &out, &video, "", "copy", true)?;
    let copy = season.join("Bridge S01E03E05 HDTV-1080p.mkv");
    let related = season.join("Bridge S01E03E05 HDTV-1080p.en.forced.srt");
    std::fs::write(base.join(&video), b"modified")?;
    assert_eq!(std::fs::read(&copy)?, b"source");
    assert_eq!(std::fs::read(&related)?, b"subtitle");
    for p in [copy, related, connected, base.join(&video), base.join(&sub)] {
        std::fs::remove_file(p)?;
    }
    for p in [season, out.join("Series/Bridge"), out.join("Series"), base, out, root] {
        std::fs::remove_dir(p)?
    }
    Ok(())
}
#[test]
fn status_and_settings() -> Result<()> {
    let mut db = db();
    upgrade::install(&db)?;
    call(
        &mut db,
        "configure",
        &[("auto", "1"), ("interval", "60"), ("tmdb", "private")],
    )?;
    let o = call(&mut db, "options", &[])?;
    assert!(!o.to_string().contains("private"));
    assert_eq!(o["auto"], true);
    assert_eq!(call(&mut db, "health", &[])?[0]["check"], "ok");
    assert!(call(&mut db, "configure", &[("interval", "0")]).is_err());
    Ok(())
}
#[test]
fn queue_cursor_and_filter() -> Result<()> {
    let mut db = db();
    for n in 1..=100 {
        call(
            &mut db,
            "queue",
            &[
                ("title", "Demo"),
                ("url", &format!("https://example.invalid/{n}")),
            ],
        )?;
    }
    call(&mut db, "state", &[("id", "1"), ("state", "Blocked")])?;
    let page = call(&mut db, "queue-page", &[])?;
    assert_eq!(page.as_array().unwrap().len(), 51);
    assert_eq!(page[0]["id"], 100);
    let page = call(
        &mut db,
        "queue-page",
        &[("before", "51"), ("state", "Queued")],
    )?;
    assert_eq!(page[0]["id"], 50);
    assert_eq!(page.as_array().unwrap().len(), 49);
    assert_eq!(
        call(&mut db, "queue-page", &[("state", "Blocked")])?[0]["id"],
        1
    );
    Ok(())
}

struct Metadata {
    rows: HashMap<String, Value>,
}
impl tmdb::Source for Metadata {
    fn get(&self, path: &str, query: Option<&str>) -> Result<Value> {
        if path.starts_with("search/") {
            ensure!(query == Some("Cedar"), "Unexpected lookup");
        }
        self.rows
            .get(path)
            .cloned()
            .context("Missing mock TMDB response")
    }
}
fn metadata() -> Metadata {
    let series = json!({"id":8,"name":"Cedar","first_air_date":"2020-01-01","overview":"A series","seasons":[{"season_number":0,"episode_count":1},{"season_number":1,"episode_count":1}]});
    let movie = json!({"id":9,"title":"Cedar","release_date":"2020-02-07","overview":"A movie"});
    Metadata {
        rows: HashMap::from([
            ("search/tv".into(), json!({"results":[series]})),
            ("search/movie".into(), json!({"results":[movie]})),
            ("movie/9".into(), movie),
            ("tv/8".into(), series),
            (
                "tv/8/season/1".into(),
                json!({"season_number":1,"episodes":[{"id":9,"name":"Pilot","season_number":1,"episode_number":1,"overview":"Opening","air_date":"2020-01-01"}]}),
            ),
            (
                "tv/8/season/0".into(),
                json!({"season_number":0,"episodes":[{"id":10,"name":"Bonus","season_number":0,"episode_number":1,"air_date":null}]}),
            ),
        ]),
    }
}
fn show_request() -> tmdb::Show<'static> {
    tmdb::Show {
        id: 8,
        alias: "",
        target: 1080,
        specials: false,
        incremental: false,
    }
}
#[test]
fn film_dates_come_from_every_country_and_decide_availability() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    data.rows.get_mut("movie/9").unwrap()["release_dates"] = json!({"results":[
        {"iso_3166_1":"DE","release_dates":[{"type":1,"release_date":"2020-01-20T00:00:00.000Z"},{"type":3,"release_date":"2020-02-09T00:00:00.000Z"}]},
        {"iso_3166_1":"US","release_dates":[{"type":2,"release_date":"2020-02-01T00:00:00.000Z"},{"type":5,"release_date":"2999-07-01T00:00:00.000Z"},{"type":4,"release_date":"2999-06-01T00:00:00.000Z"}]}]});
    tmdb::movie(&mut db, &data, 9, 1080)?;
    let read = |db: &Connection| -> Result<(String, Option<String>, Option<String>, String, bool)> {
        Ok(db.query_row("SELECT cinema,digital,physical,released,available FROM film_release", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?)
    };
    assert_eq!(
        read(&db)?,
        ("2020-02-01".into(), Some("2999-06-01".into()), Some("2999-07-01".into()), "2999-06-01".into(), false)
    );
    assert!(!db.prepare("SELECT 1 FROM eligible")?.exists([])?);
    assert!(db.prepare("SELECT 1 FROM wantable")?.exists([])?);
    availability::set(&db, 1, &json!("inCinemas"))?;
    // A refresh keeps the person's choice.
    tmdb::movie(&mut db, &data, 9, 1080)?;
    assert!(read(&db)?.4);
    // Expired TMDB dates are removed, and the primary date takes their place.
    db.execute("UPDATE tmdb_fetched SET fetched=0", [])?;
    tmdb::expire(&db)?;
    assert_eq!(read(&db)?, ("2020-02-07".into(), None, None, "2020-02-07".into(), true));
    // A local title without a date can always be searched for.
    db.execute("INSERT INTO media(title,key,kind) VALUES('Local','local|movie','movie')", [])?;
    assert!(db.prepare("SELECT 1 FROM eligible WHERE title='Local'")?.exists([])?);
    Ok(())
}
#[test]
fn delta_fixture_checks_dates_identity_and_request_budget() -> Result<()> {
    use tmdb::Source;
    struct Peer(std::cell::RefCell<HashMap<String, Value>>);
    impl Source for Peer {
        fn get(&self, path: &str, query: Option<&str>) -> Result<Value> {
            ensure!(query.is_none(), "Unexpected query");
            self.0
                .borrow_mut()
                .remove(path)
                .context("Unexpected or duplicate request")
        }
    }
    let dates = [
        vec![None],
        vec![Some("2029-12-15"), Some("2029-12-16")],
        vec![Some("2030-01-15"), Some("2030-01-16")],
    ];
    let mut responses = HashMap::new();
    let mut seasons = Vec::new();
    for (season, air) in dates.iter().enumerate() {
        seasons.push(json!({"season_number":season,"episode_count":air.len()}));
        let episodes = air
            .iter()
            .enumerate()
            .map(|(i, date)| {
                json!({
                    "id":1000+season*10+i,"name":format!("Episode {}",i+1),
                    "season_number":season,"episode_number":i+1,"air_date":date
                })
            })
            .collect::<Vec<_>>();
        responses.insert(
            format!("tv/101/season/{season}"),
            json!({"season_number":season,"episodes":episodes}),
        );
    }
    responses.insert(
        "tv/101".into(),
        json!({"id":101,"name":"Delta","seasons":seasons}),
    );
    let peer = Peer(std::cell::RefCell::new(responses));
    let mut db = db();
    db.execute("INSERT INTO media(kind,title,key,quality,path) VALUES('episode','Delta S01E01','delta s01e01|episode',9,'media/Delta.S01E01.1080p.mkv')",[])?;
    tmdb::series(
        &mut db,
        &peer,
        tmdb::Show {
            id: 101,
            specials: true,
            ..show_request()
        },
    )?;
    assert!(peer.0.borrow().is_empty());
    assert!(peer.get("tv/101", None).is_err());
    assert!(
        db.prepare("SELECT 1 FROM shows WHERE series='Delta' AND tmdb=101")?
            .exists([])?
    );
    let rows = library::list(&db, "episode", "", "")?;
    assert_eq!(rows.as_array().unwrap().len(), 5);
    assert_eq!(rows[1]["quality"], 9);
    for (row, date) in rows.as_array().unwrap().iter().zip(dates.iter().flatten()) {
        assert_eq!(row["air"], date.unwrap_or(""));
    }
    Ok(())
}
#[test]
fn tmdb_namespaces_and_settings() -> Result<()> {
    let mut db = db();
    let data = metadata();
    assert!(tmdb::Tmdb::new(&db).is_err());
    assert_eq!(tmdb::lookup(&data, "series", "Cedar")?[0]["title"], "Cedar");
    assert_eq!(
        tmdb::lookup(&data, "movie", "Cedar")?[0]["title"],
        "Cedar 2020"
    );
    tmdb::movie(&mut db, &data, 9, 720)?;
    tmdb::series(&mut db, &data, show_request())?;
    tmdb::series(
        &mut db,
        &data,
        tmdb::Show {
            specials: true,
            ..show_request()
        },
    )?;
    let d = overview::dashboard(&db)?;
    assert_eq!(d["movies"], 1);
    assert_eq!(d["episodes"], 2);
    assert_eq!(d["series"], 1);
    assert_eq!(d["linked"], 2);
    assert_eq!(catalog::info(&db, 1)?["external"], 9);
    assert_eq!(catalog::info(&db, 2)?["external"], 9);
    assert_eq!(catalog::info(&db, 2)?["show"], 8);
    assert_eq!(catalog::info(&db, 2)?["summary"], "Opening");
    assert_eq!(
        automation::match_items(
            &mut db,
            &[json!({"title":"Cedar S00E01 1080p","url":"https://example.invalid/null"})]
        )?,
        0
    );
    Ok(())
}
#[test]
fn legacy_links_and_refresh_rollback() -> Result<()> {
    let mut db = db5();
    db.execute_batch("INSERT INTO media VALUES(1,'episode','Cedar S01E01','cedar s01e01|episode',0,720,720,'local.mkv','2019-12-31','kids');
 INSERT INTO details VALUES(1,'legacy',888,'Cedar',1,1,'Old','Old');PRAGMA user_version=2;")?;
    for _ in 0..2 {
        let tx = db.transaction()?;
        upgrade::install(&tx)?;
        tx.commit()?;
    }
    let old = catalog::info(&db, 1)?;
    assert_eq!(old["external"], Value::Null);
    assert_eq!(old["summary"], "Old");
    assert_eq!(overview::dashboard(&db)?["legacy"], 1);
    let mut data = metadata();
    tmdb::series(&mut db, &data, show_request())?;
    assert_eq!(overview::dashboard(&db)?["legacy"], 0);
    let row = &library::list(&db, "episode", "", "")?[0];
    assert_eq!(row["tag"], "kids");
    assert_eq!(row["monitor"], false);
    assert_eq!(row["target"], 720);
    assert_eq!(row["path"], "local.mkv");
    catalog::group(&db, "Cedar", "1", "ignore")?;
    catalog::group(&db, "Cedar", "1", "2160")?;
    data.rows.get_mut("tv/8/season/1").unwrap()["episodes"].as_array_mut().unwrap().push(json!({"id":44,"name":"Two","season_number":1,"episode_number":2,"air_date":"2023-02-02"}));
    db.execute("UPDATE refresh_queue SET due=0", [])?;
    tmdb::due(&mut db, &data)?;
    let second = &library::list(&db, "episode", "", "")?[1];
    assert_eq!(second["monitor"], false);
    assert_eq!(second["target"], 2160);
    data.rows.get_mut("tv/8/season/1").unwrap()["episodes"][0]["overview"] = json!("bad");
    data.rows.get_mut("tv/8/season/1").unwrap()["episodes"][1]["id"] = json!(99);
    assert!(tmdb::series(&mut db, &data, show_request()).is_err());
    assert_eq!(catalog::info(&db, 1)?["summary"], "Opening");
    data.rows.remove("tv/8/season/1");
    assert!(tmdb::series(&mut db, &data, show_request()).is_err());
    assert_eq!(overview::dashboard(&db)?["episodes"], 2);
    Ok(())
}
#[test]
fn merged_library_keysets() -> Result<()> {
    let mut db = db();
    for n in 1..=65 {
        let name = format!("Shared {n:02}");
        catalog::save(&db, &name, "movie", 720, "", None)?;
        catalog::episodes(
            &mut db,
            &name,
            1080,
            &[
                json!({"season":1,"number":1}),
                json!({"season":2,"number":1}),
            ],
        )?;
    }
    let mut keys = std::collections::HashSet::new();
    let mut cursor = String::new();
    loop {
        let page = overview::browse(&db, "sha", &cursor, "")?;
        for v in page.as_array().unwrap().iter().take(50) {
            if v["kind"] == "series" {
                assert_eq!(v["episodes"], 2);
                assert_eq!(v["seasons"], 2);
            }
            cursor = v["key"].as_str().unwrap().into();
            assert!(keys.insert(cursor.clone()));
        }
        if page.as_array().unwrap().len() <= 50 {
            break;
        }
    }
    assert_eq!(keys.len(), 130);
    assert_eq!(
        overview::browse(&db, "Shared 01", "", "movie")?
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(overview::dashboard(&db)?["episodes"], 130);
    Ok(())
}

#[test]
fn titles_that_share_a_name_and_year_coexist() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    let twin = json!({"id":19,"title":"Cedar","release_date":"2020-09-01","overview":"Another movie"});
    data.rows.insert("movie/19".into(), twin.clone());
    data.rows.insert("tv/18".into(), json!({"id":18,"name":"Cedar","first_air_date":"2021-01-01","seasons":[{"season_number":1,"episode_count":1}]}));
    data.rows.insert("tv/18/season/1".into(), json!({"season_number":1,"episodes":[{"id":99,"name":"Pilot","season_number":1,"episode_number":1,"air_date":"2021-01-01"}]}));
    let add = |db: &mut Connection, body: Value| tmdb::add_resource(db, &data, "radarr", "v3", &body);
    let (first, _) = add(&mut db, json!({"tmdbId":9}))?;
    // The default folder is taken, as in Radarr, so the second film needs a path.
    let refused = add(&mut db, json!({"tmdbId":19})).unwrap_err();
    assert!(refused.to_string().contains("already configured for an existing movie"), "{refused}");
    let count = |db: &Connection| -> Result<i64> { Ok(db.query_row("SELECT count(*) FROM media WHERE kind='movie'", [], |r| r.get(0))?) };
    assert_eq!(count(&db)?, 1);
    let path = format!("{}/Cedar (2020) {{tmdb-19}}", std::path::Path::new(first["path"].as_str().unwrap()).parent().unwrap().display());
    let (second, _) = add(&mut db, json!({"tmdbId":19,"path":path}))?;
    assert_ne!(first["id"], second["id"]);
    assert_eq!(first["title"], second["title"]);
    // Refreshing either one changes nothing about the other.
    for id in [19, 9] {
        tmdb::movie(&mut db, &data, id, 1080)?;
    }
    assert_eq!(count(&db)?, 2);
    let index = resolve::Index::load(&db)?;
    let look = index.release(&db, "Cedar.2020.1080p.WEB-GRP")?;
    assert_eq!((look.mids.len(), look.same.len()), (0, 2));

    tmdb::series(&mut db, &data, show_request())?;
    for _ in 0..2 {
        tmdb::series(&mut db, &data, tmdb::Show { id: 18, ..show_request() })?;
    }
    let names: Vec<String> = db.prepare("SELECT series FROM shows ORDER BY tmdb")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(names, ["Cedar", "Cedar (2021)"]);
    let index = resolve::Index::load(&db)?;
    for (name, series) in [("Cedar.S01E01.1080p.WEB-GRP", "Cedar"), ("Cedar.2021.S01E01.1080p.WEB-GRP", "Cedar (2021)")] {
        assert_eq!(index.release(&db, name)?.series.as_deref(), Some(series), "{name}");
    }
    Ok(())
}
#[test]
fn series_excluded_by_thetvdb_id_are_known_to_lists() -> Result<()> {
    let db = db();
    let mut data = metadata();
    data.rows.insert("find/5001?external_source=tvdb_id".into(), json!({"tv_results":[{"id":8}]}));
    data.rows.insert("find/5002?external_source=tvdb_id".into(), json!({"tv_results":[]}));
    for (site, title) in [(5001, "Cedar"), (5002, "Birch")] {
        exclusions::save(&db, true, None, &json!({"tvdbId":site,"title":title}))?;
    }
    exclusions::settle(&db, &data)?;
    let known: Vec<i64> = db.prepare("SELECT tmdb FROM exclusions ORDER BY title DESC")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(known, [8, -5002]);
    assert_eq!(exclusions::list(&db, true)?[0]["tvdbId"], 5001);
    // Films have their year in the library's title.
    exclusions::add(&db, false, 9, "Birch 2020", 0, 0)?;
    assert_eq!(exclusions::list(&db, false)?[0], json!({"id":3,"tmdbId":9,"movieTitle":"Birch","movieYear":2020}));
    Ok(())
}
// Called from the test below, because only one list may sync at a time.
fn a_list_passes_over_a_film_whose_folder_is_taken() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    data.rows.insert("movie/19".into(), json!({"id":19,"title":"Cedar","release_date":"2020-09-01"}));
    data.rows.insert("movie/29".into(), json!({"id":29,"title":"Birch","release_date":"2020-09-01"}));
    data.rows.insert("list/7?page=1".into(), json!({"name":"Favourites","items":[{"id":19,"title":"Cedar","release_date":"2020-09-01","media_type":"movie"},{"id":29,"title":"Birch","release_date":"2020-09-01","media_type":"movie"}]}));
    tmdb::movie(&mut db, &data, 9, 1080)?;
    a_film_list(&db)?;
    lists::sync(&mut db, &data, Some(1), Duration::from_secs(60))?;
    let ids: Vec<i64> = db.prepare("SELECT external_id FROM details ORDER BY external_id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(ids, [9, 29]);
    assert!(db.prepare("SELECT 1 FROM events WHERE note LIKE 'Did not add Cedar%TMDB 19%'")?.exists([])?);
    Ok(())
}
fn a_film_list(db: &Connection) -> Result<()> {
    db.execute_batch(r#"INSERT INTO lists(app,name,kind,settings,options) VALUES('radarr','Favourites','TMDbListImport','{"listId":"7"}','{"enabled":true,"qualityProfileId":720}')"#)?;
    Ok(())
}
#[test]
fn version_7_lists_become_one_for_films_and_one_for_series() -> Result<()> {
    let old = Connection::open_in_memory()?;
    upgrade::install_7(&old, 7)?;
    old.execute_batch("INSERT INTO import_lists(id,name,source,remote,target,enabled) VALUES(3,'Favourites','list',7,720,1),(4,'Set','collection',10,1080,1); INSERT INTO list_availability VALUES(3,'announced');")?;
    upgrade::install(&old)?;
    let (films, series) = (lists::list(&old, "radarr")?, lists::list(&old, "sonarr")?);
    assert_eq!((&films[0]["enabled"], &films[0]["qualityProfileId"], &films[0]["minimumAvailability"], &films[0]["fields"][0]["value"]), (&json!(true), &json!(720), &json!("announced"), &json!("7")));
    assert_eq!((&series[0]["enableAutomaticAdd"], &series[0]["fields"][3]["value"]), (&json!(true), &json!(7)));
    let left: i64 = old.query_row("SELECT id FROM import_lists", [], |r| r.get(0))?;
    assert_eq!(left, 4);
    Ok(())
}
fn titles_on_no_list_are_cleaned_up() -> Result<()> {
    use rusqlite::OptionalExtension;
    let sync = |db: &mut Connection, data: &Metadata, only| lists::sync(db, data, only, Duration::from_secs(60));
    let again = |db: &Connection| db.execute_batch("UPDATE lists SET synced=0,level=0,failed=NULL,paused=NULL");
    let ids = |db: &Connection| -> Result<Vec<i64>> {
        Ok(db.prepare("SELECT external_id FROM details WHERE series IS NULL ORDER BY external_id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    };
    for (level, left) in [("disabled", vec![9, 29]), ("logOnly", vec![9, 29]), ("keepAndUnmonitor", vec![9, 29]), ("removeAndKeep", vec![29]), ("removeAndDelete", vec![29])] {
        let mut db = db();
        let mut data = metadata();
        data.rows.insert("movie/29".into(), json!({"id":29,"title":"Birch","release_date":"2020-09-01"}));
        let page = |items: Value| json!({"name":"Favourites","page":1,"total_pages":1,"items":items});
        data.rows.insert("list/7?page=1".into(), page(json!([{"id":29,"title":"Birch","release_date":"2020-09-01","media_type":"movie"}])));
        // This film was added by hand, before any list.
        tmdb::movie(&mut db, &data, 9, 1080)?;
        // A film without a TMDB match can't be compared with a list.
        catalog::save(&db, "Local 2020", "movie", 1080, "", None)?;
        list_sync::save(&db, false, &json!({"listSyncLevel":level}))?;
        a_film_list(&db)?;
        db.execute_batch(r#"INSERT INTO lists(app,name,kind,settings,options) VALUES('radarr','Other','TMDbListImport','{"listId":"8"}','{"enabled":true,"qualityProfileId":720}')"#)?;
        sync(&mut db, &data, None)?;
        assert_eq!(ids(&db)?, [9, 29], "{level}: a list failed");
        data.rows.insert("list/8?page=1".into(), page(json!([])));
        again(&db)?;
        sync(&mut db, &data, Some(1))?;
        assert_eq!(ids(&db)?, [9, 29], "{level}: a single list does not clean films");
        again(&db)?;
        sync(&mut db, &data, None)?;
        assert_eq!(ids(&db)?, left, "{level}");
        let watched = |title: &str| -> Result<Option<bool>> { Ok(db.query_row("SELECT monitored FROM media WHERE title LIKE ?||'%' AND kind='movie'", [title], |r| r.get(0)).optional()?) };
        assert_eq!(watched("Local")?, Some(true));
        assert_eq!(watched("Birch")?, Some(true));
        if left.len() == 2 {
            assert_eq!(watched("Cedar")?, Some(level != "keepAndUnmonitor"), "{level}");
        }
        assert_eq!(db.prepare("SELECT 1 FROM events WHERE note LIKE 'Cedar%on none of your lists%'")?.exists([])?, level != "disabled", "{level}");
        assert!(!db.prepare("SELECT 1 FROM exclusions")?.exists([])?);
    }
    // Sonarr looks once a series left a list, and then at every series on no list.
    let mut db = db();
    let mut data = metadata();
    data.rows.insert("list/7?page=1".into(), json!({"name":"Favourites","page":1,"total_pages":1,"items":[{"id":8,"name":"Cedar","first_air_date":"2023-01-01","media_type":"tv"}]}));
    list_sync::save(&db, true, &json!({"listSyncLevel":"keepAndUnmonitor"}))?;
    db.execute_batch(r#"INSERT INTO lists(app,name,kind,settings,options) VALUES('sonarr','Favourites','TmdbListImport','{"listId":7}','{"enableAutomaticAdd":true,"qualityProfileId":720}')"#)?;
    sync(&mut db, &data, None)?;
    let watched = |db: &Connection| -> Result<i64> { Ok(db.query_row("SELECT count(*) FROM media WHERE kind='episode' AND monitored=1", [], |r| r.get(0))?) };
    let all = watched(&db)?;
    assert!(all > 0);
    data.rows.insert("list/7?page=1".into(), json!({"name":"Favourites","page":1,"total_pages":1,"item_count":0,"items":[]}));
    sync(&mut db, &data, Some(1))?;
    assert_eq!(watched(&db)?, 0);
    db.execute("UPDATE series_choices SET monitored=1", [])?;
    sync(&mut db, &data, Some(1))?;
    assert_eq!(watched(&db)?, all, "nothing left the list since");
    Ok(())
}
#[test]
fn discovery_and_exclusions() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    data.rows.insert("list/7?page=1".into(),json!({"name":"Favourites","items":[{"id":8,"name":"Cedar","media_type":"tv"},{"id":9,"title":"Cedar","release_date":"2020-02-07","media_type":"movie"}]}));
    data.rows.insert(
        "collection/10".into(),
        json!({"name":"Franchise","parts":[{"id":9,"title":"Cedar"}]}),
    );
    data.rows.get_mut("movie/9").unwrap()["credits"] =
        json!({"cast":[{"id":31,"credit_id":"c1","name":"Example","character":"Hero","order":0,"profile_path":"/face.jpg"},{"id":32,"credit_id":"c2","name":"Other","character":"","order":1}],
            "crew":[{"id":31,"credit_id":"c3","name":"Example","department":"Directing","job":"Director"}]});
    call(
        &mut db,
        "exclude",
        &[("title", "Cedar"), ("kind", "series"), ("id", "8")],
    )?;
    let sync = |db: &mut Connection, data: &Metadata| lists::sync(db, data, None, Duration::from_secs(60));
    assert!(sync(&mut db, &data)?.contains("Added 0"));
    a_film_list(&db)?;
    db.execute_batch(r#"INSERT INTO lists(app,name,kind,settings,options) VALUES('sonarr','Favourites','TmdbListImport','{"listId":7}','{"enableAutomaticAdd":true,"qualityProfileId":720}')"#)?;
    sync(&mut db, &data)?;
    assert_eq!(overview::dashboard(&db)?["movies"], 1);
    assert_eq!(overview::dashboard(&db)?["episodes"], 0);
    assert_eq!(tmdb::cached(&db, "movie", 9)?["cast"][0]["role"], "Hero");
    let credits = |db: &Connection| compat::read(db, "/radarr/api/v3/credit?movieId=1");
    let before = credits(&db)?;
    assert_eq!(before.as_array().unwrap().len(), 3);
    assert_eq!(before[2]["job"], "Director");
    // A refresh drops people who left and keeps the numbers of those who stay.
    let kept = data.rows["movie/9"]["credits"]["crew"].clone();
    data.rows.get_mut("movie/9").unwrap()["credits"] = json!({"cast":[],"crew":kept});
    tmdb::refresh(&mut db, &data, "movie", 9, false)?;
    assert_eq!(credits(&db)?, json!([before[2]]));
    db.execute("UPDATE tmdb_fetched SET fetched=0", [])?;
    tmdb::expire(&db)?;
    assert_eq!(credits(&db)?, json!([]));
    tmdb::refresh(&mut db, &data, "movie", 9, false)?;
    assert_eq!(
        tmdb::discover(&db, &data, "collection", 10, 1)?["items"][0]["added"],
        true
    );
    call(
        &mut db,
        "restore-exclusion",
        &[("id", "8"), ("kind", "series")],
    )?;
    sync(&mut db, &data)?;
    assert_eq!(overview::dashboard(&db)?["episodes"], 0, "the interval has not passed");
    db.execute_batch("UPDATE lists SET synced=0")?;
    sync(&mut db, &data)?;
    // The special comes along, but nobody waits for it.
    assert_eq!(overview::dashboard(&db)?["episodes"], 2);
    let episodes = library::list(&db, "episode", "", "")?;
    assert_eq!(episodes[0]["target"], 720);
    assert_eq!(db.query_row("SELECT group_concat(d.season||':'||m.monitored) FROM (SELECT * FROM details WHERE series='Cedar' ORDER BY season) d JOIN media m ON m.id=d.media_id", [], |r| r.get::<_, String>(0))?, "0:0,1:1");
    a_list_passes_over_a_film_whose_folder_is_taken()?;
    titles_on_no_list_are_cleaned_up()
}
#[test]
fn capabilities_and_target_identity() -> Result<()> {
    let mut db = db();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/api?apikey=test", server.server_addr());
    let responder = std::thread::spawn(move || {
        for i in 0..2 {
            let req = server
                .recv_timeout(Duration::from_secs(6))
                .unwrap()
                .unwrap();
            if i == 0 {
                assert!(req.url().contains("t=caps"));
                req.respond(Response::from_string(r#"<caps><searching><tv-search available="yes" supportedParams="q,tmdbid,season,ep"/></searching><categories><category id="5000" name="TV"/></categories></caps>"#)).unwrap();
            } else {
                assert!(
                    req.url().contains("tmdbid=8")
                        && req.url().contains("season=1")
                        && req.url().contains("ep=1")
                        && req.url().contains("cat=5000")
                        && req.url().contains("t=tvsearch")
                );
                req.respond(Response::from_string(r#"<rss xmlns:torznab="urn:fixture"><channel>
<item><title>Cedar S01E01 2160p</title><link>https://example.invalid/wrong</link><torznab:attr name="tmdbid" value="100"/></item>
<item><title>Cedar S01E01 1080p</title><link>https://example.invalid/right</link><torznab:attr name="tmdbid" value="8"/></item>
</channel></rss>"#)).unwrap();
            }
        }
    });
    call(
        &mut db,
        "provider",
        &[("url", &endpoint), ("title", "Local")],
    )?;
    let caps = call(&mut db, "caps", &[("title", "Local")])?;
    assert_eq!(caps["categories"][0]["name"], "TV");
    call(
        &mut db,
        "policy",
        &[("title", "Local"), ("interactive", "0"), ("cats", "5000")],
    )?;
    assert_eq!(
        call(&mut db, "search", &[("title", "Cedar")])?["sources"],
        0
    );
    tmdb::series(&mut db, &metadata(), show_request())?;
    automation::wanted(&mut db, false)?;
    responder.join().unwrap();
    assert_eq!(
        call(&mut db, "jobs", &[])?[0]["url"],
        "https://example.invalid/right"
    );
    Ok(())
}

#[test]
fn restore_checked_snapshot() -> Result<()> {
    let mut db = db();
    db.execute("UPDATE settings SET enabled=1", [])?;
    catalog::save(&db, "Snapshot", "movie", 1080, "", None)?;
    let path = maintenance::snapshot(&db, "backup")?;
    assert!(maintenance::verify(&format!("../{path}")).is_err());
    assert!(maintenance::verify(&path)?.contains("1 library entries"));
    catalog::save(&db, "Extra", "movie", 1080, "", None)?;
    let result = maintenance::restore(&mut db, &path)?;
    assert_eq!(overview::dashboard(&db)?["movies"], 1);
    assert_eq!(overview::dashboard(&db)?["scheduled"], 0);
    let prior = result
        .split("saved to ")
        .nth(1)
        .unwrap()
        .split(". Scheduling")
        .next()
        .unwrap();
    assert!(maintenance::verify(prior)?.contains("2 library entries"));
    std::fs::remove_file(path)?;
    std::fs::remove_file(prior)?;
    Ok(())
}

#[test]
fn delayed_rules_and_counters() -> Result<()> {
    let mut db = db();
    call(&mut db, "tag-rule", &[("term", "Elm"), ("tag", "Test")])?;
    call(
        &mut db,
        "provider",
        &[("title", "Local"), ("url", "https://example.invalid/api")],
    )?;
    let id = catalog::save(&db, "Elm 2018", "movie", 1080, "2018-03-13", None)?;
    assert_eq!(library::list(&db, "movie", "", "")?[0]["tag"], "test");
    call(
        &mut db,
        "restriction",
        &[
            ("tag", "Test"),
            ("minimum", "1"),
            ("seeders", "2"),
            ("score", "0"),
            ("usenet_delay", "10"),
            ("torrent_delay", "10"),
        ],
    )?;
    call(
        &mut db,
        "format",
        &[
            ("title", "Preferred codec"),
            ("tag", "Test"),
            ("expression", "hevc|x265"),
            ("mode", "prefer"),
            ("score", "10"),
        ],
    )?;
    let items=["plain","HEVC","x265"].iter().enumerate().map(|(n,codec)|json!({"title":format!("Elm 2018 1080p {codec}"),"source":"Local","bytes":3000000,"url":format!("https://example.invalid/{n}"),"seeders":if n==2{1}else{5}})).collect::<Vec<_>>();
    assert_eq!(automation::queue_matches(&mut db, &items, &automation::Scope::Any, automation::How::Schedule)?, 0);
    assert_eq!(call(&mut db, "delayed", &[])?.as_array().unwrap().len(), 2);
    automation::release_due(&mut db)?;
    assert_eq!(overview::dashboard(&db)?["queued"], 0);
    db.execute("INSERT INTO routes VALUES('Local','sab')", [])?;
    db.execute("INSERT OR REPLACE INTO options VALUES('dispatch','1')", [])?;
    db.execute("UPDATE deferred SET body=json_set(body,'$.date','2018-03-13')", [])?;
    automation::release_due(&mut db)?;
    assert_eq!(
        call(&mut db, "jobs", &[])?[0]["url"],
        "https://example.invalid/1"
    );
    let assigned: String = db.query_row("SELECT client FROM automation_jobs LIMIT 1", [], |r| {
        r.get(0)
    })?;
    assert!(
        assigned.is_empty(),
        "enabling dispatch must not promote old matches"
    );
    let tx = db.transaction()?;
    tx.execute("UPDATE media SET monitored=0 WHERE id=?", [id])?;
    tx.rollback()?;
    assert_eq!(overview::dashboard(&db)?["missing"], 1);
    db.execute("UPDATE media SET quality=720 WHERE id=?", [id])?;
    assert_eq!(overview::dashboard(&db)?["cutoff"], 1);
    db.execute("DELETE FROM media WHERE id=?", [id])?;
    assert_eq!(overview::dashboard(&db)?["movies"], 0);
    assert_eq!(overview::dashboard(&db)?["cutoff"], 0);
    Ok(())
}
#[test]
fn local_movie_and_show_aliases() -> Result<()> {
    let mut db = db();
    let data = metadata();
    let movie = catalog::save(&db, "Cedar Local", "movie", 720, "", None)?;
    tags::add(&db, "festival")?;
    db.execute(
        "UPDATE media SET monitored=0,tags=json_array((SELECT id FROM api_ids WHERE label='festival')),path='media/test.mkv',quality=720",
        [],
    )?;
    tmdb::link_movie(&mut db, &data, 9, 1080, Some(movie))?;
    let row = &library::list(&db, "movie", "", "")?[0];
    assert_eq!(row["path"], "media/test.mkv");
    assert_eq!(row["monitor"], false);
    assert_eq!(row["target"], 720);
    assert_eq!(row["tag"], "festival");
    assert_eq!(
        library::resolved_key(&db, "Cedar 2020", "movie")?,
        "cedar local|movie"
    );
    let mut request = show_request();
    request.alias = "Cedar Regional";
    tmdb::series(&mut db, &data, request)?;
    let (kind, name, q) = library::parse("Cedar.1x01.1080p");
    assert_eq!(q, 9);
    assert_eq!(
        library::resolved_key(&db, &name, &kind)?,
        "cedar regional s01e01|episode"
    );
    assert_eq!(library::parse("Cedar.s1e1.720p").1, "Cedar S01E01");
    assert_eq!(library::parse("Cedar.1920x1080").0, "movie");
    Ok(())
}

#[test]
fn mixed_file_patterns_and_renaming_safety() -> Result<()> {
    assert_eq!(
        library::episode_titles("Oak.S01E01E02.1080p")?,
        vec!["Oak S01E01", "Oak S01E02"]
    );
    assert_eq!(
        library::episode_titles("Oak S02E07-E09 1080p")?,
        vec!["Oak S02E07", "Oak S02E08", "Oak S02E09"]
    );
    assert!(library::episode_titles("Oak S02E09-E01").is_err());
    assert!(library::episode_titles("Oak S02E01-500").is_err());
    assert!(files::scoped("../test").is_err());
    assert!(files::scoped("work").is_err());
    Ok(())
}
#[test]
fn release_rules_and_push_receipts() -> Result<()> {
    let mut db = db();
    catalog::save(&db, "Iron 2018", "movie", 1080, "2018-01-01", None)?;
    let v = json!({"name":"French preferred","languages":[{"language":{"id":2},"allowed":true}],"cutoff":{"id":2}});
    let p = profiles::save(&db, "languageprofile", None, &v)?;
    db.execute(
        "INSERT INTO language_assignment VALUES('',?)",
        [p["id"].as_i64()],
    )?;
    // The profile's own wish for the original language is not what is tested here.
    db.execute("UPDATE profile_language SET language=-1", [])?;
    let mut release =
        json!({"title":"Iron.2018.1080p.English","downloadUrl":"https://example.invalid/one","protocol":"torrent","publishDate":"2018-01-01T00:00:00Z"});
    let decision = releases::push(&mut db, "radarr", "v3", &release)?;
    assert_eq!(decision[0]["approved"], false);
    release["title"] = json!("Iron.2018.1080p.French");
    assert_eq!(
        releases::push(&mut db, "radarr", "v3", &release)?[0]["approved"],
        true
    );
    assert_eq!(
        releases::push(&mut db, "radarr", "v3", &release)?[0]["approved"],
        false
    );
    assert_eq!(call(&mut db, "jobs", &[])?.as_array().unwrap().len(), 1);
    assert_eq!(
        db.query_row("SELECT client FROM automation_jobs", [], |r| r
            .get::<_, String>(0))?,
        ""
    );
    assert_eq!(profiles::flag_words(profiles::flag_bits("freeleech, internal,other")), "freeleech,internal");
    Ok(())
}
#[test]
fn minimum_seeds_and_flag_exclusions_apply() -> Result<()> {
    let mut db = db();
    call(
        &mut db,
        "provider",
        &[("title", "Source"), ("url", "https://example.invalid/")],
    )?;
    let p = profiles::save(
        &db,
        "appprofile",
        None,
        &json!({"name":"Torrents","enableRss":false,"minimumSeeders":4}),
    )?;
    db.execute(
        "INSERT INTO sync_assignment VALUES('Source',?)",
        [p["id"].as_i64()],
    )?;
    call(
        &mut db,
        "save-flags",
        &[("required", "freeleech"), ("excluded", "nuked")],
    )?;
    let c = profiles::Constraints::load(&db)?;
    for (mode, seeds, flags, ok) in [
        ("rss", 6, "freeleech", false),
        ("automatic", 3, "freeleech", false),
        ("automatic", 6, "freeleech,nuked", false),
        ("automatic", 6, "freeleech", true),
    ] {
        let mut why = vec![];
        c.score(&[], false, &[languages::UNKNOWN], "Source", Some(seeds), flags, mode, &mut why);
        assert_eq!(why.is_empty(), ok);
    }
    assert!(profiles::delete(&db, "appprofile", p["id"].as_i64().unwrap()).is_err());
    Ok(())
}
#[test]
fn quality_assignment_and_size_checks() -> Result<()> {
    let mut db = db();
    tmdb::movie(&mut db, &metadata(), 9, 1080)?;
    let mut choice = quality::list(&db, false)?[0].clone();
    choice["name"] = json!("Flexible");
    let id = quality::save(&db, None, &choice, false)?["id"]
        .as_i64()
        .unwrap();
    quality::assign(&db, 1, id)?;
    assert!(quality::remove(&db, id).is_err());
    let web = 5;
    assert!(quality::check_size(&db, &[1], false, 1080, web, 1).is_ok());
    let limits = quality::definitions(&db, false)?;
    let row = limits
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["quality"]["id"] == web)
        .unwrap();
    quality::set_limits(
        &db,
        false,
        "v3",
        row["id"].as_i64().unwrap(),
        &json!({"minSize":1,"preferredSize":2,"maxSize":3}),
    )?;
    assert!(quality::check_size(&db, &[1], false, 1080, web, 1).is_err());
    assert!(quality::check_size(&db, &[1], false, 1080, web, 0).is_ok());
    assert!(quality::check_size(&db, &[1], false, 1080, 6, 1).is_ok());
    db.execute("UPDATE metadata SET body=json_set(body,'$.runtime',90)", [])?;
    assert!(quality::check_size(&db, &[1], false, 1080, web, 200 * 1048576).is_ok());
    assert!(quality::check_size(&db, &[1], false, 1080, web, 280 * 1048576).is_err());
    quality::assign(&db, 1, 1080)?;
    quality::remove(&db, id)?;
    Ok(())
}
#[test]
fn season_pass_and_catalog_removal_are_atomic() -> Result<()> {
    let mut db = db();
    call(
        &mut db,
        "season",
        &[
            ("title", "Vale"),
            ("season", "1"),
            ("episodes", "3"),
            ("target", "1080"),
        ],
    )?;
    let id = compat::read(&db, "/sonarr/api/v5/series")?[0]["id"]
        .as_i64()
        .unwrap();
    let v = json!({"series":[{"id":id}],"monitoringOptions":{"monitor":"pilot"}});
    collection::seasonpass(&mut db, &v)?;
    assert_eq!(overview::dashboard(&db)?["missing"], 1);
    db.execute(
        "UPDATE media SET path='media/Vale.S01E01.mkv' WHERE id=1",
        [],
    )?;
    assert!(collection::remove_many(&mut db, "series", &[id, 54321], false, false).is_err());
    assert_eq!(overview::dashboard(&db)?["episodes"], 3);
    collection::remove_many(&mut db, "series", &[id], false, false)?;
    assert_eq!(overview::dashboard(&db)?["episodes"], 0);
    assert_eq!(overview::dashboard(&db)?["series"], 0);
    assert_eq!(
        call(&mut db, "ignored-files", &[])?
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}
#[test]
fn list_and_filter_routes_commit_together() -> Result<()> {
    let mut db = db();
    let post = |d: &mut Connection, s: &str, v: Value| {
        integration::write(d, &Method::Post, s, &serde_json::to_vec(&v)?)
    };
    let url = "/radarr/api/v3/exclusions/bulk";
    assert!(
        post(
            &mut db,
            url,
            json!([{"tmdbId":1,"movieTitle":"A"},{"movieTitle":"B"}])
        )
        .is_err()
    );
    assert_eq!(compat::read(&db, "/radarr/api/v3/exclusions")?, json!([]));
    let (items, _) = post(
        &mut db,
        url,
        json!([{"tmdbId":1,"movieTitle":"A"},{"tmdbId":2,"movieTitle":"B"}]),
    )?;
    assert_eq!(items.as_array().unwrap().len(), 2);
    let terms = json!([{"key":"title","type":"startsWith","value":"A"}]);
    let (f, _) = post(&mut db, "/prowlarr/api/v1/customfilter", json!({"label":"First","type":"movie","filters":terms}))?;
    assert_eq!(f["filters"], terms);
    Ok(())
}

#[test]
fn records_of_forgotten_releases_are_cleared_at_start() -> Result<()> {
    let db = db();
    // Job 2 was deleted by an older version, which left these. Job 1 is still there.
    db.execute_batch(
        "INSERT INTO jobs(id,title,url) VALUES(1,'Spring 2019','https://example.invalid/1');
INSERT INTO automation_jobs(job,source,client,bytes) VALUES(1,'Local','',1),(2,'Local','',1);
INSERT INTO release_data(job,seeds) VALUES(1,1),(2,1);
INSERT INTO job_checks VALUES(1,1),(2,1);
INSERT INTO transfers(job,client) VALUES(1,'nzb'),(2,'nzb');
INSERT INTO job_history(job,state) VALUES(2,'Queued'),(2,'Imported'),(NULL,'Deleted');
INSERT INTO file_history SELECT id,1,'Spring 2019','{}' FROM job_history WHERE state='Imported';",
    )?;
    upgrade::install(&db)?;
    let left = |table: &str| -> Result<String> {
        Ok(db.query_row(&format!("SELECT group_concat(coalesce(job,'-')) FROM (SELECT job FROM {table} ORDER BY rowid)"), [], |r| r.get(0))?)
    };
    for table in ["automation_jobs", "release_data", "job_checks", "transfers"] {
        assert_eq!(left(table)?, "1", "{table}");
    }
    // What happened to files stays in History.
    assert_eq!(left("job_history")?, "1,2,-");
    Ok(())
}

#[test]
fn application_indexers_rechecked_on_dispatch() -> Result<()> {
    let mut db = db();
    db.execute(
        "INSERT INTO providers(name,url) VALUES('Local','https://example.invalid')",
        [],
    )?;
    db.execute(
        "INSERT INTO automation_jobs(job,source,client,bytes) VALUES(7,'Local','sab',100)",
        [],
    )?;
    let ok = |db: &Connection, title: &str| {
        profiles::job_ok(db, &profiles::Constraints::load(db)?, 7, &[], title, None)
    };
    assert!(ok(&db, "Cedar 2020")? && ok(&db, "Cedar S01E01")?);
    let route = "/prowlarr/api/v1/applications/2";
    integration::write(&mut db, &Method::Put, route, br#"{"syncLevel":"disabled"}"#)?;
    assert!(!ok(&db, "Cedar 2020")? && ok(&db, "Cedar S01E01")?);
    assert_eq!(compat::read(&db, "/radarr/api/v3/indexer")?, json!([]));
    assert!(
        integration::write(
            &mut db,
            &Method::Put,
            "/prowlarr/api/v1/applications/bulk",
            br#"{"ids":[1,3],"syncLevel":"disabled"}"#
        )
        .is_err()
    );
    assert!(ok(&db, "Cedar S01E01")?);
    Ok(())
}

#[test]
fn publication_dates_and_preferences_rollback() -> Result<()> {
    let mut db = db();
    assert_eq!(
        preferences::published(&db, "Sun, 06 Nov 1994 08:49:37 GMT")?,
        Some(784111777)
    );
    assert_eq!(
        preferences::published(&db, "Sun, 06 Nov 1994 09:49:37 +0100")?,
        Some(784111777)
    );
    assert_eq!(
        preferences::published(&db, "1994-11-06T08:49:37Z")?,
        Some(784111777)
    );
    assert!(
        preferences::update(
            &mut db,
            "sonarr",
            "indexer",
            &json!({"minimumAge":60,"rssSyncInterval":2})
        )
        .is_err()
    );
    assert_eq!(
        preferences::read(&db, "sonarr", "indexer")?["minimumAge"],
        0
    );
    preferences::update(
        &mut db,
        "sonarr",
        "indexer",
        &json!({"minimumAge":60,"retention":10,"maximumSize":2}),
    )?;
    let limits = preferences::ReleaseLimits::load(&db)?;
    let date: String = db.query_row("SELECT datetime('now','-2 hours')", [], |r| r.get(0))?;
    assert!(limits.check(&db, &date, 2097152).is_ok());
    assert!(limits.check(&db, &date, 2097153).is_err());
    assert!(limits.check(&db, "", 100).is_err());
    assert!(limits.check(&db, "1994-11-06T08:49:37Z", 100).is_err());
    preferences::update(
        &mut db,
        "prowlarr",
        "ui",
        &json!({"uiLanguage":"fr","firstDayOfWeek":1}),
    )?;
    assert_eq!(
        compat::read(&db, "/sonarr/api/v5/settings/ui/1")?["uiLanguage"],
        2
    );
    assert_eq!(words::strings(words::locale(&db)?)["Dashboard"], "Tableau de bord");
    Ok(())
}
#[test]
fn tmdb_add_links_and_rolls_back_season_errors() -> Result<()> {
    let mut db = db();
    let data = metadata();
    let params = Fields::from([("tmdbId".to_owned(), "9".to_owned())]);
    let matched = tmdb::lookup_resource(&db, &data, false, "movie/lookup/tmdb", &params)?;
    assert_eq!(matched["title"], "Cedar");
    let v = json!({"tmdbId":9,"monitored":false,"qualityProfileId":720});
    let (film, code) = tmdb::add_resource(&mut db, &data, "radarr", "v3", &v)?;
    assert_eq!(code, 201);
    assert_eq!(film["monitored"], false);
    assert_eq!(film["qualityProfileId"], 720);
    assert!(tmdb::add_resource(&mut db, &data, "radarr", "v3", &v).is_err());
    let (series, code) = tmdb::add_resource(
        &mut db,
        &data,
        "sonarr",
        "v5",
        &json!({"tmdbId":8,"addOptions":{"monitor":"pilot"}}),
    )?;
    assert_eq!(code, 201);
    assert_eq!(series["tmdbId"], 8);
    assert_eq!(series["statistics"]["monitoredEpisodeCount"], 1);
    Ok(())
}
/// Which episodes of a series are monitored, in order.
fn monitored(db: &Connection, id: &Value) -> Result<Vec<(i64, i64, bool)>> {
    Ok(compat::read(db, &format!("/sonarr/api/v3/episode?seriesId={id}"))?
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["seasonNumber"].as_i64().unwrap(), e["episodeNumber"].as_i64().unwrap(), e["monitored"] == true))
        .collect())
}
#[test]
fn new_series_and_new_seasons_follow_their_choices() -> Result<()> {
    let mut data = metadata();
    data.rows.insert("find/70?external_source=tvdb_id".into(), json!({"tv_results":[{"id":8}]}));
    let season = |n: i64| json!({"season_number":n,"episodes":[{"id":800+n,"name":"First","season_number":n,"episode_number":1,"air_date":"2023-02-02"}]});
    data.rows.get_mut("tv/8").unwrap()["seasons"].as_array_mut().unwrap().push(json!({"season_number":2,"episode_count":1}));
    data.rows.insert("tv/8/season/2".into(), season(2));
    let add = |db: &mut Connection, body: Value| -> Result<Value> { Ok(tmdb::add_resource(db, &data, "sonarr", "v3", &body)?.0) };

    // Without options the seasons decide, and specials are left out.
    let mut one = db();
    let series = add(&mut one, json!({"tvdbId":70,"monitored":true}))?;
    assert_eq!((&series["tmdbId"], &series["monitored"], &series["monitorNewItems"]), (&json!(8), &json!(true), &json!("all")));
    assert!(monitored(&one, &series["id"])?.iter().all(|e| e.2 == (e.0 > 0)), "{:?}", monitored(&one, &series["id"])?);
    let mut two = db();
    let body = json!({"tmdbId":8,"monitored":true,"monitorNewItems":"none","seasons":[{"seasonNumber":0,"monitored":false},{"seasonNumber":1,"monitored":false},{"seasonNumber":2,"monitored":true},{"seasonNumber":9,"monitored":true}],"addOptions":{"searchForMissingEpisodes":true}});
    let other = add(&mut two, body)?;
    assert!(monitored(&two, &other["id"])?.iter().all(|e| e.2 == (e.0 == 2)));
    let queued: String = two.query_row("SELECT i.body FROM commands c JOIN command_inputs i ON i.command=c.id WHERE c.name='MissingEpisodeSearch'", [], |r| r.get(0))?;
    assert_eq!(serde_json::from_str::<Value>(&queued)?["seriesId"], other["id"]);
    let mut three = db();
    let off = add(&mut three, json!({"tmdbId":8,"monitored":true,"addOptions":{"monitor":"none"}}))?;
    assert_eq!((&off["monitored"], monitored(&three, &off["id"])?.iter().any(|e| e.2)), (&json!(false), false));

    // A season that appears later, and an episode in a season that is known.
    data.rows.get_mut("tv/8").unwrap()["seasons"].as_array_mut().unwrap().push(json!({"season_number":3,"episode_count":1}));
    data.rows.insert("tv/8/season/3".into(), season(3));
    data.rows.get_mut("tv/8/season/2").unwrap()["episodes"].as_array_mut().unwrap().push(json!({"id":850,"name":"Later","season_number":2,"episode_number":2,"air_date":"2024-02-02"}));
    for (db, id, third) in [(&mut one, &series["id"], true), (&mut two, &other["id"], false)] {
        tmdb::refresh(db, &data, "series", 8, false)?;
        let now = monitored(db, id)?;
        assert!(now.contains(&(2, 2, true)) && now.contains(&(3, 1, third)), "{now:?}");
    }
    Ok(())
}
#[test]
fn series_are_monitored_apart_from_their_episodes_after_an_upgrade() -> Result<()> {
    let old = Connection::open_in_memory()?;
    upgrade::install_7(&old, 7)?;
    old.execute_batch("INSERT INTO shows(tmdb,series,name,premiered,summary,target,monitored) VALUES(1,'Cedar','Cedar','','',1080,0),(2,'Lake','Lake','','',1080,1),(3,'Pine','Pine','','',1080,0);
INSERT INTO media(id,kind,title,key,monitored) VALUES(1,'episode','Cedar S01E01','cedar s01e01|episode',0),(2,'episode','Lake S01E01','lake s01e01|episode',0),(3,'episode','Pine S01E01','pine s01e01|episode',1);
INSERT INTO details(media_id,series,season,episode) VALUES(1,'Cedar',1,1),(2,'Lake',1,1),(3,'Pine',1,1);")?;
    upgrade::install(&old)?;
    let choices = |name| series::choices(&old, name);
    assert_eq!((choices("Cedar")?, choices("Lake")?, choices("Pine")?), ((false, false), (true, true), (true, false)));
    Ok(())
}
#[test]
fn multi_episode_parse_and_incremental_queue() -> Result<()> {
    let mut db = db();
    for t in ["Lake S01E01", "Lake S01E02"] {
        call(
            &mut db,
            "save",
            &[("title", t), ("kind", "episode"), ("target", "1080")],
        )?;
    }
    let data = compat::read(&db, "/sonarr/api/v5/parse?title=Lake.S01E01E02.720p")?;
    assert_eq!(data["parsedEpisodeInfo"]["episodeNumbers"], json!([1, 2]));
    assert_eq!(data["episodes"].as_array().unwrap().len(), 2);
    assert_eq!(
        db.query_row("SELECT count(*) FROM episode_index_queue", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    Ok(())
}
#[test]
fn log_pages_are_virtual_and_bounded() -> Result<()> {
    let db = db();
    db.execute("INSERT INTO events(id,note) VALUES(1,'URL https://example.invalid/api?key=private'),(1001,'second')",[])?;
    let files = logs::files(&db, "sonarr", "v5")?;
    assert_eq!(files[0]["filename"], "slayarr-2.txt");
    let text = logs::download(&db, files[1]["contentsUrl"].as_str().unwrap())?;
    assert!(!text.contains("private") && !text.contains("second"));
    assert!(logs::download(&db, "/sonarr/api/v5/log/file/../example").is_err());
    assert!(logs::contents(&db, "slayarr-0.txt").is_err());
    Ok(())
}
#[test]
fn ratings_follow_cached_country_preference() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    data.rows.get_mut("movie/9").unwrap()["release_dates"] = json!({"results":[{"iso_3166_1":"US","release_dates":[{"certification":"PG"}]},{"iso_3166_1":"GB","release_dates":[{"certification":"12"}]}]});
    tmdb::movie(&mut db, &data, 9, 1080)?;
    assert_eq!(tmdb::cached(&db, "movie", 9)?["certification"], "US PG");
    preferences::update(
        &mut db,
        "radarr",
        "metadata",
        &json!({"certificationCountry":"gb"}),
    )?;
    assert_eq!(tmdb::cached(&db, "movie", 9)?["certification"], "GB 12");
    Ok(())
}

#[test]
fn client_settings_keep_credentials_private_and_clear_on_change() -> Result<()> {
    let mut db = db();
    let url = "/sonarr/api/v5/downloadclient";
    let create = json!({"implementation":"Sabnzbd","name":"Primary","enable":true,"fields":[{"name":"endpoint","value":"https://example.invalid/api"},{"name":"credential","value":"test-secret"}]});
    let (res, code) =
        integration::write(&mut db, &Method::Post, &format!("{url}?skipTesting=true"), &serde_json::to_vec(&create)?)?;
    assert_eq!(code, 201);
    assert!(!res.to_string().contains("test-secret"));
    assert_eq!(catalog::option(&db, "sab_key")?, "test-secret");
    assert!(
        integration::write(
            &mut db,
            &Method::Put,
            &format!("{url}/bulk"),
            br#"{"ids":[1,8],"enable":false}"#
        )
        .is_err()
    );
    assert!(clients::enabled(&db, "sab")?);
    integration::write(
        &mut db,
        &Method::Put,
        &format!("{url}/1?skipTesting=true"),
        br#"{"fields":[{"name":"endpoint","value":"https://changed.invalid/api"}]}"#,
    )?;
    assert!(catalog::option(&db, "sab_key")?.is_empty());
    integration::write(&mut db, &Method::Delete, &format!("{url}/1"), &[])?;
    assert_eq!(compat::read(&db, url)?, json!([]));
    Ok(())
}
#[test]
fn shared_file_edits_are_atomic() -> Result<()> {
    let mut db = db();
    call(
        &mut db,
        "season",
        &[
            ("title", "Bay"),
            ("season", "1"),
            ("episodes", "2"),
            ("target", "1080"),
        ],
    )?;
    db.execute(
        "UPDATE media SET path='media/Bay.S01E01E02.mkv',quality=4",
        [],
    )?;
    let edit = json!({"quality":{"quality":{"id":3}},"languages":[{"id":1}],"releaseGroup":"Group"});
    file_editor::write(&mut db, "episode", "v5", "1", &edit)?;
    let second = file_editor::read(&db, "episode", 2)?;
    assert_eq!(second["quality"]["quality"]["resolution"], 1080);
    assert_eq!(second["languages"][0]["name"], "English");
    assert_eq!(overview::dashboard(&db)?["cutoff"], 0);
    let bad = json!([{"id":2,"releaseGroup":"Undo"},{"id":99,"releaseGroup":"Unknown"}]);
    assert!(file_editor::write(&mut db, "episode", "v5", "bulk", &bad).is_err());
    assert_eq!(
        file_editor::read(&db, "episode", 1)?["releaseGroup"],
        "Group"
    );
    Ok(())
}
#[test]
fn queue_uses_history_ids_and_preserves_removed_events() -> Result<()> {
    let mut db = db();
    db.execute_batch("INSERT INTO media(kind,title,key) VALUES('movie','Fjord','fjord|movie');INSERT INTO jobs(id,title,url,media_id) VALUES(90,'Fjord','https://example.invalid/item',1);")?;
    assert!(
        integration::write(
            &mut db,
            &Method::Delete,
            "/radarr/api/v3/queue/bulk",
            br#"{"ids":[90,10]}"#
        )
        .is_err()
    );
    assert_eq!(overview::dashboard(&db)?["queued"], 1);
    integration::write(
        &mut db,
        &Method::Delete,
        "/radarr/api/v3/queue/90?blocklist=true",
        &[],
    )?;
    let page = compat::read(&db, "/radarr/api/v3/blocklist")?;
    let history = page["records"][0]["id"]
        .as_i64()
        .context("Missing blocklist row")?;
    assert_ne!(history, 90);
    integration::write(
        &mut db,
        &Method::Delete,
        &format!("/radarr/api/v3/blocklist/{history}"),
        &[],
    )?;
    assert_eq!(overview::dashboard(&db)?["blocked"], 0);
    assert_eq!(
        db.query_row("SELECT count(*) FROM job_history WHERE job=90", [], |r| r
            .get::<_, i64>(
            0
        ))?,
        3
    );
    assert_eq!(
        db.execute(
            "INSERT INTO jobs(title,url) VALUES('Fjord','https://example.invalid/item')",
            []
        )?,
        1
    );
    Ok(())
}
#[test]
fn indexer_edits_are_transactional_and_redacted() -> Result<()> {
    let mut db = db();
    let url = "/prowlarr/api/v1/indexer";
    let (row,_)=integration::write(&mut db,&Method::Post,url,br#"{"name":"Local","enable":true,"fields":[{"name":"endpoint","value":"https://example.invalid/?key=private"},{"name":"categories","value":[2000,5000]}]}"#)?;
    assert!(!row.to_string().contains("private"));
    let id = row["id"].as_i64().context("Missing indexer ID")?;
    let body = json!({"ids":[id,999],"priority":7});
    assert!(
        integration::write(
            &mut db,
            &Method::Put,
            &format!("{url}/bulk"),
            &serde_json::to_vec(&body)?
        )
        .is_err()
    );
    assert_eq!(compat::read(&db, url)?[0]["priority"], 25);
    Ok(())
}

#[test]
fn batch_import_and_collection_edits_are_atomic() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    data.rows.get_mut("movie/9").unwrap()["belongs_to_collection"] =
        json!({"id":55,"name":"Cedar collection"});
    data.rows.insert(
        "movie/10".into(),
        json!({"id":10,"title":"Cedar","release_date":"2020-02-07"}),
    );
    for second in [9, 10] {
        assert!(
            tmdb::batch(
                &mut db,
                &data,
                "radarr",
                "v3",
                &json!([{"tmdbId":9},{"tmdbId":second}])
            )
            .is_err()
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM media", [], |r| r.get::<_, i64>(0))?,
            0
        );
    }
    let added = tmdb::batch(&mut db, &data, "radarr", "v3", &json!([{"tmdbId":9}]))?;
    assert_eq!(added[0]["tmdbId"], 9);
    assert!(
        collection::update_collections(
            &mut db,
            &[],
            &json!({"collectionIds":[55,99],"monitored":true})
        )
        .is_err()
    );
    assert_eq!(
        compat::read(&db, "/radarr/api/v3/collection/55")?["monitored"],
        false
    );
    let (result, status) = collection::update_collections(
        &mut db,
        &["55"],
        &json!({"monitored":true,"monitorMovies":false,"qualityProfileId":720}),
    )?;
    assert_eq!(status, 202);
    assert_eq!(result["qualityProfileId"], 720);
    assert_eq!(
        compat::read(&db, "/radarr/api/v3/movie")?[0]["monitored"],
        false
    );
    let series = tmdb::batch(&mut db, &data, "sonarr", "v5", &json!([{"tmdbId":8}]))?;
    assert_eq!(series[0]["tmdbId"], 8);
    Ok(())
}

#[test]
fn queue_grab_validates_scope_and_rolls_back() -> Result<()> {
    let mut db = db();
    call(
        &mut db,
        "provider",
        &[("title", "Local"), ("url", "https://example.invalid/api")],
    )?;
    let mid = catalog::save(&db, "Elm 2018", "movie", 1080, "2018-03-13", None)?;
    db.execute("UPDATE restrictions SET usenet_delay=10", [])?;
    let item = json!({"title":"Elm 2018 1080p","source":"Local","bytes":3000000,"url":"https://example.invalid/sample"});
    assert_eq!(
        automation::queue_matches(&mut db, &[item], &automation::Scope::Title(mid), automation::How::Schedule)?,
        0
    );
    let page = compat::read(
        &db,
        &format!("/radarr/api/v3/queue?movieIds={mid}&status=delay&sortKey=size"),
    )?;
    let id = page["records"][0]["id"]
        .as_i64()
        .context("No delayed record")?;
    assert!(id < 0);
    assert!(automation::grab_delayed(&mut db, Some("episode"), &[id]).is_err());
    assert!(automation::grab_delayed(&mut db, Some("movie"), &[id, id]).is_err());
    assert_eq!(
        compat::read(&db, "/radarr/api/v3/queue?status=delay")?["totalRecords"],
        1
    );
    // It is sent at once. Without a client it says so and stays queued.
    let sent = integration::write(
        &mut db,
        &Method::Post,
        &format!("/radarr/api/v3/queue/grab/{id}"),
        &[],
    );
    assert!(sent.err().context("Sent without a client")?.to_string().ends_with("yet. The release stays in the queue."));
    assert_eq!(
        compat::read(&db, "/radarr/api/v3/queue?status=queued")?["totalRecords"],
        1
    );
    assert!(automation::grab_delayed(&mut db, None, &[id]).is_err());
    Ok(())
}

#[test]
fn routes_update_history_and_proxy_config() -> Result<()> {
    let mut db = db();
    for path in [
        "/sonarr/api/v5/system/routes",
        "/content/../file",
        "/radarr/login",
        "/settings/../../cache",
    ] {
        assert!(!ui_page(ui_path(path)))
    }
    for path in [
        "/",
        "/sonarr/series",
        "/radarr/movies/collections",
        "/prowlarr/indexers",
    ] {
        assert!(ui_page(ui_path(path)))
    }
    let routes = compat::read(&db, "/sonarr/api/v5/system/routes")?;
    assert!(
        routes
            .as_str()
            .unwrap()
            .contains("POST /api/v5/series/import")
    );
    assert!(!routes.as_str().unwrap().contains("/api/v3/"));
    assert_eq!(
        compat::duplicates(&[
            "GET /foo/{id}".into(),
            "GET /foo/{key}".into(),
            "PUT /foo/{id}".into()
        ])["get /foo/{}"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    logs::record_version(&db, 3, "0.3")?;
    logs::record_version(&db, upgrade::VERSION, "0.3")?;
    let files = compat::read(&db, "/sonarr/api/v5/log/file/update")?;
    assert_eq!(files.as_array().unwrap().len(), 1);
    assert!(
        logs::download(&db, files[0]["contentsUrl"].as_str().unwrap())?.contains(&format!("schema 3 to {}", upgrade::VERSION))
    );
    assert!(logs::update_text(&db, "../update-1.txt").is_err());
    assert!(
        preferences::update(
            &mut db,
            "sonarr",
            "update",
            &json!({"updateAutomatically":true})
        )
        .is_err()
    );
    let tag = tags::add(&db, "test")?;
    let mut proxy = indexer_proxy::schema()[0].take();
    proxy["tags"] = json!([tag]);
    indexer_proxy::write(&mut db, &Method::Post, &[], &proxy)?;
    proxy["fields"][0]["value"] = json!("example.invalid");
    assert!(indexer_proxy::write(&mut db, &Method::Post, &[], &proxy).is_err());
    let indexer = json!({"name":"Test","tags":[tag],"fields":[{"name":"endpoint","value":"https://example.invalid/api"}]});
    indexer::write(&mut db, &Method::Post, &[], &indexer)?;
    assert_eq!(indexer_proxy::port(&db, "Test")?, Some(8080));
    assert!(indexer_proxy::write(&mut db, &Method::Delete, &["1"], &Value::Null).is_err());
    Ok(())
}

#[test]
fn custom_format_bulk_and_delay_order() -> Result<()> {
    let mut db = db();
    db.execute_batch("INSERT INTO formats VALUES('Codec','[]','x265',1,'prefer'); INSERT INTO restrictions(tags,position) VALUES('[1]',1),('[2]',2);")?;
    let mid = catalog::save(&db, "Elm 2018", "movie", 1080, "2018-01-01", None)?;
    let bulk = "/radarr/api/v3/customformat/bulk";
    assert!(
        integration::write(
            &mut db,
            &Method::Put,
            bulk,
            br#"{"ids":[1,999],"includeCustomFormatWhenRenaming":true}"#
        )
        .is_err()
    );
    let labels = |db: &Connection, name: &str| {
        naming::format_labels(db, mid, &formats::Subject::release(name, false, grade::read(name, false), 0, ""), name)
    };
    assert_eq!(labels(&db, "Elm x265")?, Vec::<String>::new());
    integration::write(
        &mut db,
        &Method::Put,
        bulk,
        br#"{"ids":[1],"includeCustomFormatWhenRenaming":true}"#,
    )?;
    assert_eq!(labels(&db, "Elm X265")?, ["Codec"]);
    let (ordered, _) = integration::write(
        &mut db,
        &Method::Put,
        "/sonarr/api/v5/delayprofile/reorder/3?after=0",
        &[],
    )?;
    let order: Vec<_> = ordered.as_array().unwrap().iter().map(|p| (p["id"].as_i64().unwrap(), p["order"].as_i64().unwrap())).collect();
    assert_eq!(order, [(1, 2147483647), (2, 2), (3, 1)]);
    Ok(())
}

#[test]
fn storage_identifiers_and_provider_options_are_scoped() -> Result<()> {
    let db = db();
    let id = maintenance::snapshot_id(&db, "backup-1111111111111.db", 512)?;
    assert_ne!(
        id,
        maintenance::snapshot_id(&db, "backup-2222222222222.db", 512)?
    );
    assert_eq!(
        id,
        maintenance::snapshot_id(&db, "backup-1111111111111.db", 512)?
    );
    assert!(maintenance::snapshot_id(&db, "../backup-1111111111111.db", 512).is_err());
    db.execute_batch("INSERT INTO media(id,title,key,kind,path) VALUES(1,'Elm 2018','elm','movie','media/Elm.mkv'),(2,'Pine S01E01','pine1','episode','media/Pine.mkv'),(3,'Pine S01E02','pine2','episode','media/Pine.mkv');
 INSERT INTO metadata VALUES('movie',9,'/test.jpg','{}');
 INSERT INTO details(media_id,provider,external_id) VALUES(1,'tmdb',9);")?;
    // One episode stands for the whole file.
    assert_eq!(recycle::selection(&db, "episode", &[2])?.len(), 1);
    assert_eq!(
        recycle::selection(&db, "episode", &[2, 3])?,
        vec!["media/Pine.mkv"]
    );
    assert!(recycle::selection(&db, "movie", &[2]).is_err());
    assert_eq!(
        covers::resolve(&db, "/radarr/api/v3/mediacover/1/poster.jpg")?,
        (
            "https://image.tmdb.org/t/p/w500/test.jpg".to_owned(),
            std::path::Path::new("MediaCover/movie/9/w500-test.jpg").to_owned()
        )
    );
    assert!(covers::resolve(&db, "/radarr/api/v3/mediacover/1/../poster.jpg").is_err());
    db.execute("UPDATE metadata SET poster='/../test.jpg'", [])?;
    assert!(covers::resolve(&db, "/radarr/api/v3/mediacover/1/poster.jpg").is_err());
    indexer::configure(&db, "Local", "https://example.invalid/api?secret=fixture")?;
    let indexer: i64 = db.query_row(
        "SELECT id FROM effective_sources WHERE name='Local'",
        [],
        |r| r.get(0),
    )?;
    let options = providers::action(
        &db,
        "prowlarr",
        "indexer",
        "getUrls",
        &json!({"id":indexer}),
    )?;
    assert_eq!(options["options"][0]["value"], "https://example.invalid");
    assert!(!options.to_string().contains("fixture"));
    Ok(())
}

#[test]
fn naming_convention_is_added_and_older_backups_are_known() -> Result<()> {
    let old = db();
    upgrade::with_one_server(&old)?;
    upgrade::without_naming(&old)?;
    old.execute_batch("INSERT INTO media(id,kind,title,key,path) VALUES(1,'movie','Sintel 2010','sintel 2010|movie','media/Movies/Sintel (2010)/other.mkv'),(2,'movie','Spring 2019','spring 2019|movie',NULL)")?;
    let restored = maintenance::staged_copy(&old, "")?;
    upgrade::install(&old)?;
    let current = maintenance::staged_copy(&old, "")?;
    for db in [&old, &restored, &current] {
        for _ in 0..2 {
            naming::settle(db)?;
            let found = db.prepare("SELECT naming_convention FROM media ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<bool>>>()?;
            assert_eq!(found, [true, false]);
        }
        db.execute("UPDATE media SET path=NULL WHERE id=1", [])?;
        naming::settle(db)?;
        assert_eq!(db.query_row("SELECT sum(naming_convention) FROM media", [], |r| r.get::<_, i64>(0))?, 0);
    }
    Ok(())
}
#[test]
fn version_8_accounts_keep_their_media_server() -> Result<()> {
    let old = db();
    upgrade::with_one_server(&old)?;
    old.execute_batch("INSERT INTO people(id,name,salt,verifier) VALUES(1,'olga','',''),(2,'rex','',''),(3,'gone','','');
INSERT INTO media_server(id,kind,server,name,address,key,owner,newcomers,inherit) VALUES(1,'ferrofin','one','Living room','http://127.0.0.1:1','fixture','',0,1);
INSERT INTO account_links(person,server,subject,admin,present) VALUES(1,'one','a',1,1),(2,'one','b',0,1),(3,'before','c',1,1);")?;
    let restored = maintenance::staged_copy(&old, "")?;
    upgrade::install(&old)?;
    let current = maintenance::staged_copy(&old, "")?;
    for db in [&old, &restored, &current] {
        upgrade::install(db)?;
        let server = db.query_row("SELECT kind,name,newcomers,inherit FROM media_server", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?, r.get::<_, bool>(3)?)))?;
        assert_eq!(server, ("jellyfin".into(), "Living room".into(), false, true));
        let people = db.prepare("SELECT name,here,admin,able FROM accounts ORDER BY id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<Vec<(String, bool, bool, bool)>>>()?;
        assert_eq!(people, [("olga".into(), true, true, true), ("rex".into(), true, false, true), ("gone".into(), false, false, false)]);
        assert_eq!(db.query_row("SELECT count(*) FROM account_links", [], |r| r.get::<_, i64>(0))?, 3);
        db.execute("INSERT INTO account_links(person,server,subject,admin) VALUES(2,'two','7',0)", [])?;
        db.execute("DELETE FROM account_links WHERE server='two'", [])?;
    }
    Ok(())
}
#[test]
fn restore_candidate_isolated_and_upload_constrained() -> Result<()> {
    let snapshot = db();
    snapshot.execute_batch("UPDATE settings SET enabled=1; INSERT OR REPLACE INTO options VALUES('api_key','old'),('api_write','1'),('dispatch','1');INSERT INTO commands(name,priority) VALUES('Backup','normal');")?;
    let staged = maintenance::staged_copy(&snapshot, "current")?;
    assert_eq!(catalog::option(&staged, "api_key")?, "current");
    assert_eq!(catalog::option(&snapshot, "api_key")?, "old");
    assert_eq!(catalog::option(&staged, "api_write")?, "0");
    assert_eq!(catalog::option(&staged, "dispatch")?, "0");
    assert_eq!(
        staged.query_row("SELECT enabled FROM settings", [], |r| r.get::<_, i64>(0))?,
        0
    );
    assert_eq!(
        staged.query_row("SELECT status FROM commands", [], |r| r.get::<_, String>(0))?,
        "cancelled"
    );
    snapshot.execute_batch("CREATE TABLE unexpected(id INTEGER)")?;
    assert!(maintenance::staged_copy(&snapshot, "current").is_err());
    assert!(maintenance::payload(b"random", "application/octet-stream").is_err());
    let mut bytes = vec![0; 512];
    bytes[..16].copy_from_slice(b"SQLite format 3\0");
    let mut part =
        b"--test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.db\"\r\n\r\n"
            .to_vec();
    part.extend_from_slice(&bytes);
    part.extend_from_slice(b"\r\n--test--\r\n");
    assert_eq!(
        maintenance::payload(&part, "multipart/form-data; boundary=test")?,
        bytes.as_slice()
    );
    assert!(maintenance::payload(&part, "multipart/form-data; boundary=bad").is_err());
    assert!(maintenance::upload_route(
        "/sonarr/api/v5/system/backup/restore/upload"
    ));
    assert!(!maintenance::upload_route(
        "/radarr/api/v5/system/backup/restore/upload"
    ));
    Ok(())
}

#[test]
fn actions_resolve_types_and_never_echo_fields() -> Result<()> {
    let mut db = db();
    let (data, status) = integration::write(
        &mut db,
        &Method::Post,
        "/radarr/api/v3/downloadclient/action/getProtocol",
        br#"{"implementation":"QBittorrent","fields":[{"name":"password","value":"fixture"}]}"#,
    )?;
    assert_eq!(status, 200);
    assert_eq!(data, json!({"protocol":"torrent"}));
    assert!(
        integration::write(
            &mut db,
            &Method::Post,
            "/prowlarr/api/v1/metadata/action/preview",
            br#"{"implementation":"KodiNfo"}"#
        )
        .is_err()
    );
    assert!(
        integration::write(
            &mut db,
            &Method::Post,
            "/radarr/api/v3/downloadclient/action/getProtocol",
            br#"{"implementation":"Unknown"}"#
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn profile_format_weights_are_isolated() -> Result<()> {
    let db = db();
    db.execute(
        "INSERT INTO formats VALUES('Codec','[]','x265',2,'prefer')",
        [],
    )?;
    let mut choice = quality::list(&db, false)?[0].clone();
    choice["name"] = json!("Small files");
    choice["formatItems"][0]["score"] = json!(-8);
    let saved = quality::save(&db, None, &choice, false)?;
    let id = saved["id"].as_i64().unwrap();
    let title = "Lake 1080p x265";
    let subject =
        formats::Subject::release(title, false, grade::read(title, false), 123, "");
    let evaluate = |profile| -> Result<i64> {
        Ok(policy::Profiles::load(&db)?
            .evaluate(profile, &[], title, &subject, None, &mut vec![])
            .0)
    };
    assert_eq!(evaluate(id)?, -8);
    assert_eq!(evaluate(0)?, 2);
    let entry = &saved["formatItems"][0];
    for invalid in [
        json!([entry, entry]),
        json!([{"format":999,"score":1}]),
        json!([{"format":1,"score":2147483648_i64}]),
        json!([]),
    ] {
        choice["formatItems"] = invalid;
        assert!(quality::save(&db, Some(id), &choice, false).is_err());
        assert_eq!(evaluate(id)?, -8);
    }
    choice.as_object_mut().unwrap().remove("formatItems");
    quality::save(&db, Some(id), &choice, false)?;
    assert_eq!(evaluate(id)?, -8);
    Ok(())
}
#[test]
fn version_5_profiles_and_files_keep_their_meaning() -> Result<()> {
    let db = db5();
    db.execute_batch("INSERT INTO quality_profiles(id,name,cutoff,allowed,upgrades,min_score) VALUES(10001,'Mine',720,'[720,1080]',1,5);
INSERT INTO media(id,kind,title,key,monitored,quality,target,path) VALUES
 (1,'movie','Sintel 2010','sintel 2010|movie',1,1080,720,'media/Movies/Sintel.2010.1080p.WEB-DL.mkv'),
 (2,'movie','Elephants Dream 2006','elephants dream 2006|movie',1,720,1080,'media/Movies/Elephants Dream 2006 720p.mp4'),
 (3,'episode','Caminandes S01E01','caminandes s01e01|episode',1,1080,1080,'media/Series/Caminandes S01E01.mkv'),
 (4,'movie','Spring 2019','spring 2019|movie',1,-1,1080,NULL),
 (5,'movie','Tears of Steel 2012','tears of steel 2012|movie',1,2160,2160,'media/Movies/Tears.of.Steel.2012.2160p.BluRay.REMUX.mkv');
INSERT INTO quality_assignment VALUES(1,10001);
INSERT INTO quality_bounds VALUES(720,1,2,3);
INSERT INTO jobs(id,title,url,media_id) VALUES(9,'Spring.2019.PROPER.1080p.WEBRip-GRP','https://example.invalid/9',4);
INSERT INTO expected_quality VALUES(9,1080);")?;
    let wanted = |db: &Connection| -> Result<Vec<i64>> {
        Ok(db
            .prepare("SELECT id FROM media WHERE unmet=1 ORDER BY id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    };
    for _ in 0..2 {
        upgrade::install(&db)?;
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?, upgrade::VERSION);
        let files: Vec<(i64, i64)> = db
            .prepare("SELECT quality,target FROM media ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(
            files,
            [(3, 10001), (4, 1080), (9, 1080), (-1, 1080), (31, 2160)]
        );
        // The same titles are below their cutoff as before.
        assert_eq!(wanted(&db)?, [2, 4]);
        assert_eq!(
            db.query_row("SELECT total,available,missing,below FROM library_counts WHERE kind='movie'", [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))?,
            (4, 3, 1, 1)
        );
        let job = upgrade::job_grade(&db, 9)?.unwrap();
        assert_eq!((job.quality, job.version), (15, 2));
    }
    let profiles = quality::list(&db, false)?;
    let names: Vec<_> = profiles
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["1080p", "2160p", "480p", "720p", "Mine"]);
    let mine = &profiles[4];
    assert_eq!(
        (&mine["cutoff"], &mine["upgradeAllowed"], &mine["minFormatScore"]),
        (&json!(4), &json!(true), &json!(5))
    );
    let allowed: Vec<_> = mine["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["allowed"] == true)
        .map(|i| i["name"].as_str().or(i["quality"]["name"].as_str()).unwrap())
        .collect();
    assert_eq!(
        allowed,
        [
            "HDTV-720p",
            "WEB 720p",
            "Bluray-720p",
            "HDTV-1080p",
            "WEB 1080p",
            "Bluray-1080p",
            "Remux-1080p"
        ]
    );
    let sizes = quality::definitions(&db, false)?;
    let size = |id: i64| {
        sizes
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["quality"]["id"] == id)
            .map(|d| d["maxSize"].clone())
            .unwrap()
    };
    assert_eq!((size(6), size(7)), (json!(3.0), Value::Null));
    assert!(!db.prepare("SELECT 1 FROM sqlite_schema WHERE name IN ('quality_profiles','quality_assignment','quality_bounds','expected_quality')")?.exists([])?);
    Ok(())
}
#[test]
fn version_6_jobs_keep_their_title() -> Result<()> {
    let old = Connection::open_in_memory()?;
    upgrade::install_7(&old, 6)?;
    old.execute_batch("DROP TRIGGER link_job; DROP TRIGGER link_job_later; DROP TRIGGER unlink_job; DROP TRIGGER unlink_job_title;
DROP TABLE job_media; DROP TABLE series_types; PRAGMA user_version=6;
INSERT INTO media(id,kind,title,key,monitored,quality,target) VALUES(1,'episode','Caminandes S01E01','caminandes s01e01|episode',1,-1,1080);
INSERT INTO jobs(id,title,url,media_id) VALUES(4,'Caminandes.S01E01.1080p.WEB-GRP','https://example.invalid/4',1);")?;
    let restored = maintenance::staged_copy(&old, "")?;
    upgrade::install(&old)?;
    for db in [&old, &restored] {
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(version, upgrade::VERSION);
        let link = db.query_row("SELECT job,media_id,done FROM job_media", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
        })?;
        assert_eq!(link, (4, 1, 0));
        assert!(!db.prepare("SELECT 1 FROM eligible")?.exists([])?);
        let waiting: i64 = db.query_row("SELECT count(*) FROM combined_queue", [], |r| r.get(0))?;
        assert_eq!(waiting, 1);
    }
    Ok(())
}
#[test]
fn version_7_webhooks_become_connections() -> Result<()> {
    let old = Connection::open_in_memory()?;
    upgrade::install_7(&old, 7)?;
    old.execute_batch("INSERT INTO options(name,value) VALUES('webhook','https://example.invalid/hook'),('webhook_name','Kitchen'),('hook_grab','0');")?;
    let restored = maintenance::staged_copy(&old, "")?;
    upgrade::install(&old)?;
    for db in [&old, &restored] {
        let row = connections::list(db, "radarr")?[0].clone();
        assert_eq!((&row["name"], &row["onGrab"], &row["onDownload"], &row["onUpgrade"]), (&json!("Kitchen"), &json!(false), &json!(true), &json!(true)));
        assert_eq!(row["fields"][0]["value"], "https://example.invalid/hook");
        assert!(!db.prepare("SELECT 1 FROM sqlite_schema WHERE name IN ('deliveries','on_link')")?.exists([])?);
        assert!(catalog::option(db, "webhook")?.is_empty());
    }
    Ok(())
}
#[test]
fn health_changes_are_reported_once() -> Result<()> {
    let db = db();
    db.execute_batch(r#"INSERT INTO connections(id,name,kind,events) VALUES(1,'Errors','Webhook','["health","restored"]'),(2,'All','Webhook','["health","warnings","restored"]')"#)?;
    let sent = || -> Result<Vec<(i64, String)>> {
        let rows = db.prepare("DELETE FROM notices RETURNING connection,json_extract(body,'$.message')")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    };
    let mut known = HashMap::new();
    let found = json!([{"id":1,"source":"RootFolder","type":"error","message":"Gone"},{"id":2,"source":"Backup","type":"warning","message":"Old"}]);
    notices::health(&db, &mut known, &found)?;
    let mut first = sent()?;
    first.sort();
    assert_eq!(first, [(1, "Gone".into()), (2, "Gone".into()), (2, "Old".into())]);
    notices::health(&db, &mut known, &found)?;
    assert!(sent()?.is_empty());
    notices::health(&db, &mut known, &json!([found[1]]))?;
    assert_eq!(sent()?, [(1, "The following issue is now resolved: Gone".into()), (2, "The following issue is now resolved: Gone".into())]);
    Ok(())
}
#[test]
fn the_bell_keeps_a_problem_until_it_is_solved() -> Result<()> {
    let db = db();
    let shown = || -> Result<Vec<(String, String, bool)>> {
        Ok(db.prepare("SELECT title,message,seen FROM bell WHERE NOT gone ORDER BY message")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
    };
    let row = |title: &str, message: &str, seen| (title.to_owned(), message.to_owned(), seen);
    let found = json!([{"id":1,"source":"RootFolder","type":"error","message":"Gone"},{"id":2,"source":"Backup","type":"warning","message":"Old"}]);
    notices::health(&db, &mut HashMap::new(), &found)?;
    assert_eq!(shown()?, [row("Problem", "Gone", false), row("Warning", "Old", false)]);
    // A restart forgets what connections were told, but not the bell. What was cleared stays away while it lasts.
    db.execute_batch("UPDATE bell SET seen=1; UPDATE bell SET created=created-90*86400;")?;
    let old: i64 = db.query_row("SELECT id FROM bell WHERE message='Old'", [], |r| r.get(0))?;
    bell::ui(&db, "bell-clear", &[("id".to_owned(), old.to_string())].into_iter().collect())?;
    notices::health(&db, &mut HashMap::new(), &found)?;
    bell::ui(&db, "bell", &Fields::new())?;
    assert_eq!(shown()?, [row("Problem", "Gone", true)]);
    notices::health(&db, &mut HashMap::new(), &json!([]))?;
    assert_eq!(shown()?, [row("Problem Solved", "Gone", false)]);
    notices::health(&db, &mut HashMap::new(), &found)?;
    assert_eq!(shown()?.len(), 3);
    Ok(())
}
#[test]
fn version_7_labels_become_tag_lists() -> Result<()> {
    let old = Connection::open_in_memory()?;
    upgrade::install_7(&old, 7)?;
    old.execute_batch("INSERT INTO media(id,kind,title,key,tag) VALUES(1,'movie','Sintel 2010','a','Kids TV'),(2,'movie','Spring 2019','b','kids-tv'),(3,'movie','Charge 2022','c','');
INSERT INTO rules(rowid,tag,required,excluded,preferred,limit_mb) VALUES(4,'Kids TV','web','','',0),(9,'','','cam','',0);
INSERT INTO rule_names VALUES('releaseprofile',9,'Everyone',0);
INSERT INTO restrictions(rowid,tag,delay,minimum,seeders,score) VALUES(2,'kids-tv',5,0,0,0),(3,'Kids TV',6,0,0,0),(7,'',7,0,0,0);
INSERT INTO delay_positions VALUES('Kids TV',1),('kids-tv',2);
INSERT INTO formats(rowid,name,tag,expression,score,mode) VALUES(3,'F','kids-tv','x',1,'prefer');
INSERT INTO tag_rules VALUES(5,'Sin','','Kids TV');
INSERT INTO assigned_tags VALUES(1,5);
INSERT INTO filters VALUES(1,'Mine','','','unused','');
INSERT INTO language_profiles VALUES(1,'L','[1]',1);
INSERT INTO language_assignment VALUES('kids-tv',1);
INSERT INTO options VALUES('separator','dot'),('brackets','1');")?;
    let restored = maintenance::staged_copy(&old, "")?;
    let fresh = db();
    upgrade::install(&old)?;
    for db in [&old, &restored] {
        let (found, wanted) = (maintenance::definitions(db)?, maintenance::definitions(&fresh)?);
        assert_eq!(found.symmetric_difference(&wanted).collect::<Vec<_>>(), Vec::<&(String, String, String)>::new());
        let films = library::list(db, "movie", "", "")?;
        let labels: Vec<_> = films.as_array().unwrap().iter().map(|m| m["tag"].as_str().unwrap()).collect();
        assert_eq!(labels, ["kids-tv-2", "kids-tv", ""]);
        let rules = compat::read(db, "/radarr/api/v3/releaseprofile")?;
        assert_eq!((&rules[0]["id"], &rules[1]["id"]), (&json!(4), &json!(9)));
        assert_eq!((&rules[0]["tags"], &rules[1]["tags"]), (&json!([tags::of_title(db, 1)?[0]]), &json!([])));
        assert_eq!((&rules[1]["name"], &rules[1]["enabled"]), (&json!("Everyone"), &json!(false)));
        let delays = compat::read(db, "/radarr/api/v3/delayprofile")?;
        let order: Vec<_> = delays.as_array().unwrap().iter().map(|d| (d["id"].as_i64().unwrap(), d["order"].as_i64().unwrap(), d["torrentDelay"].as_i64().unwrap())).collect();
        assert_eq!(order, [(1, 2147483647, 7), (2, 2, 5), (3, 1, 6)]);
        assert_eq!(policy::Profiles::load(db)?.labels(&tags::of_title(db, 2)?, "x", &formats::Subject::release("x", false, grade::read("x", false), 0, "")), [3]);
        assert_eq!(compat::read(db, "/radarr/api/v3/tag")?[2]["label"], "unused");
        // Files go on being named as they were.
        let naming = compat::read(db, "/radarr/api/v3/config/naming")?;
        assert_eq!((&naming["renameMovies"], &naming["standardMovieFormat"]), (&json!(true), &json!("{Movie.Title}.{Release.Year}.[{Quality.Full}]")));
        let naming = compat::read(db, "/sonarr/api/v3/config/naming")?;
        assert_eq!((&naming["multiEpisodeStyle"], &naming["animeEpisodeFormat"]), (&json!(2), &json!("{Series.Title}.S{season:00}E{episode:00}.[{Quality.Full}]")));
    }
    // A snapshot of the new version is recognised too.
    maintenance::staged_copy(&old, "")?;
    Ok(())
}
#[test]
fn other_titles_identify_series_and_films() -> Result<()> {
    let mut db = db();
    let mut data = metadata();
    data.rows.get_mut("tv/8").unwrap()["alternative_titles"] =
        json!({"results":[{"iso_3166_1":"DE","title":"Zeder Serie"}]});
    data.rows.get_mut("movie/9").unwrap()["alternative_titles"] =
        json!({"titles":[{"iso_3166_1":"DE","title":"Die Zeder"}]});
    let mut request = show_request();
    request.alias = "Cedar Regional";
    tmdb::series(&mut db, &data, request)?;
    tmdb::link_movie(&mut db, &data, 9, 1080, None)?;
    let index = resolve::Index::load(&db)?;
    let episode: i64 = db.query_row(
        "SELECT media_id FROM details WHERE season=1 AND episode=1",
        [],
        |r| r.get(0),
    )?;
    for name in [
        "Zeder.Serie.S01E01.1080p.WEB-GRP",
        "Zeder.Serie.S01.1080p.WEB-GRP",
        "Cedar.S01E01.1080p.WEB-GRP",
        "Cedar.2020.S01E01.1080p.WEB-GRP",
        "Cedar.Regional.S01E01.1080p.WEB-GRP",
    ] {
        assert_eq!(index.release(&db, name)?.mids, [episode], "{name}");
    }
    assert!(index.release(&db, "Oak.S01E01.1080p.WEB-GRP")?.series.is_none());
    let film = index.release(&db, "Die.Zeder.2020.1080p.WEB-GRP")?;
    assert!(film.info.is_none() && film.mids.len() == 1 && film.mids != [episode]);
    // The wrong year is another film.
    assert!(index.release(&db, "Die.Zeder.1999.1080p.WEB-GRP")?.mids.is_empty());
    let (_, titles) = index.file(&db, "Zeder.Serie.S01E01.1080p.mkv", false)?.unwrap();
    assert_eq!(titles, ["Cedar Regional S01E01"]);
    Ok(())
}
#[test]
fn absolute_numbers_count_through_seasons() {
    let list = |all: &[(i64, i64)]| {
        let all: Vec<_> = all
            .iter()
            .enumerate()
            .map(|(n, (season, number))| resolve::Episode {
                mid: n as i64,
                season: *season,
                number: *number,
                air: String::new(),
            })
            .collect();
        let found = resolve::absolute(&all);
        all.iter().map(|e| found.get(&e.mid).copied()).collect::<Vec<_>>()
    };
    assert_eq!(
        list(&[(0, 1), (1, 1), (1, 2), (2, 1), (2, 2)]),
        [None, Some(1), Some(2), Some(3), Some(4)]
    );
    // A season that already continues the numbering is left as it is.
    assert_eq!(
        list(&[(1, 1), (1, 2), (2, 3), (2, 4), (3, 1)]),
        [Some(1), Some(2), Some(3), Some(4), Some(5)]
    );
}
#[test]
fn scene_numbers_are_continued_but_never_guessed() {
    // Two seasons on TheTVDB: 1x01-02 and 2x01-04, then season 3. Releases split season 2 in two.
    let all: Vec<_> = [(0, 1), (1, 1), (1, 2), (2, 1), (2, 2), (2, 3), (2, 4), (3, 1), (3, 2)]
        .into_iter()
        .enumerate()
        .map(|(n, (season, number))| resolve::Episode {
            mid: n as i64,
            season,
            number,
            air: String::new(),
        })
        .collect();
    let pair = |scene: (i64, i64, i64), tvdb: (i64, i64, i64)| {
        let numbers = |(season, episode, absolute)| scene::Numbers { season, episode, absolute };
        scene::Pair { scene: numbers(scene), tvdb: numbers(tvdb) }
    };
    let full = vec![
        pair((1, 1, 1), (1, 1, 1)),
        pair((1, 2, 2), (1, 2, 2)),
        pair((2, 1, 3), (2, 1, 3)),
        pair((2, 2, 4), (2, 2, 4)),
        pair((3, 1, 5), (2, 3, 5)),
        pair((3, 2, 6), (2, 4, 6)),
    ];
    // Scene season, episode, absolute number and whether it is unverified, for one episode.
    let look = |maps: &[scene::Pair], season, number| {
        let mid = all.iter().find(|e| (e.season, e.number) == (season, number)).unwrap().mid;
        let row = scene::apply(&all, maps).into_iter().find(|r| r.mid == Some(mid)).unwrap_or_default();
        (row.season, row.episode, row.absolute, row.unverified)
    };
    let none = (None, None, None, false);
    assert_eq!(look(&full, 2, 3), (Some(3), Some(1), Some(5), false));
    // Later seasons shift along, without an absolute number.
    assert_eq!(look(&full, 3, 2), (Some(4), Some(2), None, true));
    // A new episode in a mapped season follows the last one.
    assert_eq!(look(&full[..5], 2, 4), (Some(3), Some(2), Some(6), true));
    // Seasons that were never shifted need no numbers.
    assert_eq!(look(&full[..4], 3, 1), none);
    assert_eq!(look(&full[..2], 2, 1), none);
    // An earlier gap is only doubtful when a release number collides with it.
    let mut gap = full.clone();
    gap.remove(2);
    assert_eq!(look(&gap, 2, 1), none);
    gap[2].scene.episode = 1;
    assert_eq!(look(&gap, 2, 1), (None, None, None, true));
    // Nothing follows from a scene season that ends in a special, nor from an empty mapping.
    let mut special = full[..5].to_vec();
    special.push(pair((3, 2, 0), (0, 1, 0)));
    assert_eq!(look(&special, 2, 4), (None, None, None, true));
    let mut empty = full.clone();
    empty.push(pair((0, 0, 0), (3, 1, 7)));
    assert_ne!(look(&empty, 3, 1).0, Some(0));
    // TheTVDB has one more episode in season 1, so everything after it is out of step.
    let shifted = vec![
        pair((1, 1, 1), (1, 1, 1)),
        pair((1, 3, 3), (1, 3, 3)),
        pair((3, 1, 4), (2, 1, 4)),
    ];
    assert_eq!(look(&shifted, 1, 1), (Some(1), Some(1), Some(1), false));
    for (season, number) in [(1, 2), (2, 1), (2, 2), (3, 1)] {
        assert_eq!(look(&shifted, season, number), none, "{season}x{number}");
    }
    let unmatched: Vec<_> = scene::apply(&all, &shifted)
        .into_iter()
        .filter(|r| r.mid.is_none())
        .map(|r| (r.season, r.episode, r.absolute))
        .collect();
    assert_eq!(unmatched, [(Some(1), Some(3), None), (Some(3), Some(1), None)]);
}
#[test]
fn seasons_released_under_their_own_title() {
    let title = |s: &str| episode::season_title(s).map(|i| i.title);
    for (name, want) in [
        ("[GRP] Caminandes Llamigos (BD 1280x720 x264 AAC) [ABCD1234]", Some("Caminandes Llamigos")),
        ("Caminandes: Llamigos [Dual Audio 1080p][HEVC].mkv", Some("Caminandes: Llamigos")),
        ("[GRP][Caminandes Llamigos][1080p]", None),
        ("[GRP] Caminandes Llamigos () (1080p)", None),
        ("[GRP] Caminandes Llamigos (OVA)", None),
    ] {
        assert_eq!(title(name).as_deref(), want, "{name}");
        assert!(want.is_none() || episode::read(name).is_none(), "{name}");
    }
}
#[test]
fn thexem_is_asked_only_about_linked_series_and_keeps_old_data_on_failure() -> Result<()> {
    struct Peer {
        asked: std::cell::RefCell<Vec<String>>,
        works: std::cell::Cell<bool>,
    }
    impl scene::Source for Peer {
        fn get(&self, path: &str, query: &str) -> Result<Value> {
            self.asked.borrow_mut().push(format!("{path}{query}"));
            ensure!(self.works.get(), "Unavailable");
            Ok(match path {
                "havemap" => json!({"result":"success","data":["70"]}),
                "allNames" => json!({"result":"success","data":{"70":[{"Cedar Saga":-1}]}}),
                _ => json!({"result":"success","data":[{"scene":{"season":5,"episode":1,"absolute":1},"tvdb":{"season":1,"episode":1,"absolute":1}}]}),
            })
        }
    }
    let peer = Peer { asked: Default::default(), works: std::cell::Cell::new(true) };
    let mut db = db();
    let mut data = metadata();
    tmdb::series(&mut db, &data, show_request())?;
    assert_eq!(scene::due(&db, &peer)?, None);
    assert!(peer.asked.borrow().is_empty());
    data.rows.get_mut("tv/8").unwrap()["external_ids"] = json!({"tvdb_id":70});
    tmdb::series(&mut db, &data, show_request())?;
    assert_eq!(scene::due(&db, &peer)?, None, "only anime is asked about");
    resolve::set_kind(&db, "Cedar", "anime")?;
    assert!(peer.asked.borrow().is_empty());
    assert!(scene::due(&db, &peer)?.is_some());
    assert_eq!(peer.asked.take(), ["havemap", "allNames&seasonNumbers=1", "all&id=70"]);
    let mid: i64 = db.query_row("SELECT media_id FROM details WHERE season=1", [], |r| r.get(0))?;
    let released = |db: &Connection| -> Result<Vec<i64>> {
        Ok(resolve::Index::load(db)?.release(db, "Cedar.Saga.S05E01.1080p.WEB-GRP")?.mids)
    };
    assert_eq!(released(&db)?, [mid]);
    // Everything is due again, but TheXEM is down.
    peer.works.set(false);
    db.execute_batch("UPDATE tmdb_fetched SET fetched=fetched-60;")?;
    assert!(scene::due(&db, &peer).is_err());
    assert_eq!(peer.asked.take(), ["havemap"], "nothing follows a failure");
    assert_eq!(released(&db)?, [mid]);
    // Removing the series removes its numbers.
    db.execute_batch("DELETE FROM shows")?;
    assert!(!db.prepare("SELECT 1 FROM scene_numbers")?.exists([])?);
    Ok(())
}
#[test]
fn searches_use_the_numbering_of_the_series() -> Result<()> {
    let db = db();
    for (n, air) in [(1, "2016-01-28"), (2, "2016-01-29")] {
        let id = catalog::save(&db, &format!("Caminandes S02E{n:02}"), "episode", 1080, air, None)?;
        assert_eq!(id, n);
    }
    db.execute_batch("INSERT OR IGNORE INTO details(media_id,provider,series,season,episode) SELECT id,'local','Caminandes',2,id FROM media")?;
    let ask = |wish: automation::Wish| -> Result<Vec<String>> {
        Ok(automation::queries(&db, &wish)?
            .into_iter()
            // Only for indexers that also search anime by season and episode.
            .filter(|f| !f.contains_key("target_standard"))
            .map(|mut f| f.remove("q").unwrap())
            .collect())
    };
    use automation::Wish::{Season, Title};
    for (kind, one, all) in [
        ("standard", "Caminandes S02E02", vec!["Caminandes S02"]),
        ("daily", "Caminandes 2016 01 29", vec!["Caminandes 2016"]),
        ("anime", "Caminandes 02", vec!["Caminandes 01", "Caminandes 02"]),
    ] {
        resolve::set_kind(&db, "Caminandes", kind)?;
        assert_eq!(ask(Title(2))?, [one]);
        assert_eq!(ask(Season(vec![1, 2]))?, all);
    }
    assert!(resolve::set_kind(&db, "Caminandes", "weekly").is_err());
    Ok(())
}
#[test]
fn saved_file_names_state_their_quality() {
    for tv in [false, true] {
        for q in grade::ALL.iter().filter(|q| q.id > 0) {
            if tv && grade::tv_id(q.id).is_none() {
                continue;
            }
            for version in [1, 2] {
                let grade = grade::Grade {
                    version,
                    ..grade::Grade::of(q.id)
                };
                let title = if tv { "Caminandes S01E01" } else { "Sintel 2010" };
                let name = format!("{title} {}", grade.label(tv));
                let found = grade::read(&name, tv);
                assert_eq!((found.quality, found.version), (q.id, version), "{name}");
                assert_eq!(library::parse(&name).1, title, "{name}");
            }
        }
    }
}

#[test]
fn disconnected_folders_keep_their_titles() -> Result<()> {
    let root = std::path::PathBuf::from(format!("work/offline-{}", std::process::id()));
    let movies = root.join("Movies");
    std::fs::create_dir_all(&movies)?;
    std::fs::write(movies.join("Sintel 2010 1080p.mkv"), b"a")?;
    std::fs::write(movies.join("Sintel 2010 1080p.en.srt"), b"a")?;
    std::fs::write(root.join("Tears of Steel 2012 1080p.mkv"), b"a")?;
    let mut db = db();
    library::scan_dir(&mut db, &root)?;
    let held = |db: &Connection| -> Result<(i64, i64)> {
        Ok(db.query_row(
            "SELECT (SELECT count(*) FROM media WHERE path IS NOT NULL),(SELECT count(*) FROM extras)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    };
    assert_eq!(held(&db)?, (2, 1));
    // Only the Movies folder disconnects. A file removed elsewhere is still noticed.
    let away = root.with_extension("away");
    std::fs::rename(&movies, &away)?;
    std::fs::create_dir(&movies)?;
    std::fs::remove_file(root.join("Tears of Steel 2012 1080p.mkv"))?;
    library::scan_dir(&mut db, &root)?;
    assert_eq!(library::offline(&db, &root)?, [movies.clone()]);
    assert_eq!(held(&db)?, (1, 1));
    // Reconnecting clears the warning without further changes.
    std::fs::remove_dir(&movies)?;
    std::fs::rename(&away, &movies)?;
    assert_eq!(library::scan_dir(&mut db, &root)?, 0);
    assert!(library::offline(&db, &root)?.is_empty());
    assert_eq!(held(&db)?, (1, 1));
    std::fs::remove_dir_all(root)?;
    Ok(())
}
/// The stored details of a file are dropped by triggers on the tables they were read from. A table that is read
/// without a trigger would leave them stale.
#[test]
fn every_table_behind_stored_file_details_drops_them() -> Result<()> {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let db = db();
    db.execute_batch(
        "INSERT INTO media(id,key,kind,title,quality,path) VALUES(1,'movie:a','movie','A 2000',7,'media/a.mkv'),(2,'episode:s s1e1','episode','S S01E01',7,'media/s.mkv');
         INSERT INTO details(media_id,provider,external_id,series,season,episode,subtitle) VALUES(1,'tmdb',5,NULL,NULL,NULL,NULL),(2,'tmdb',6,'S',1,1,'French');",
    )?;
    let read = std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new()));
    let seen = read.clone();
    db.authorizer(Some(move |context: AuthContext<'_>| {
        if let AuthAction::Read { table_name, .. } = context.action {
            seen.lock().unwrap().insert(table_name.to_owned());
        }
        Authorization::Allow
    }));
    formats::Subject::file(&db, 1, "media/a.mkv", 7, false)?;
    formats::Subject::file(&db, 2, "media/s.mkv", 7, true)?;
    db.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    let read = read.lock().unwrap().clone();
    assert!(read.contains("media") && read.contains("details"), "{read:?}");
    for table in read.iter().filter(|t| !t.starts_with("json_")) {
        let triggers: i64 = db.query_row("SELECT count(*) FROM sqlite_master WHERE type='trigger' AND name LIKE 'subjects\\_%' ESCAPE '\\' AND tbl_name=?", [table], |r| r.get(0))?;
        assert!(triggers > 0, "{table} is read for a file's details, but no trigger drops them when it changes");
    }
    Ok(())
}

/// The totals of whole histories come from quicker queries than their pages. They have to agree with the rows.
#[test]
fn history_totals_match_their_rows() -> Result<()> {
    let db = db();
    db.execute_batch(
        "INSERT INTO media(id,kind,key,title) VALUES(1,'movie','sintel 2010','Sintel 2010'),(2,'episode','caminandes s01e01','Caminandes S01E01'),(3,'episode','caminandes s01e02','Caminandes S01E02');
INSERT INTO details(media_id,series,season,episode) VALUES(2,'Caminandes',1,1),(3,'Caminandes',1,2);
INSERT INTO jobs(id,title,url,media_id) VALUES(1,'Sintel 2010','https://example.invalid/1',1),(2,'Caminandes S01','https://example.invalid/2',2),(3,'Elsewhere','https://example.invalid/3',NULL);
INSERT OR IGNORE INTO job_media(job,media_id) VALUES(2,3);
DELETE FROM job_history;
INSERT INTO job_history(id,job,state) VALUES(1,1,'Sent'),(2,1,'Completed'),(3,1,'Imported'),(4,2,'Sent'),(5,2,'Completed'),(6,2,'Queued'),(7,3,'Sent'),(8,NULL,'Deleted'),(9,NULL,'Renamed'),(10,1,'Blocked'),(11,2,'Ignored');
INSERT INTO file_history(id,media_id,title,body) VALUES(3,1,'Sintel 2010','{}'),(8,1,'Sintel 2010','{}'),(9,2,'Caminandes S01E01','{}');
INSERT INTO providers(name,url) VALUES('One','https://example.invalid/1'),('Two','https://example.invalid/2');
INSERT INTO indexer_events(source,success,elapsed,hits,mode) VALUES('One',1,1,1,'rss'),('One',0,1,0,'search'),('Two',1,1,1,'search'),('Forgotten',1,1,1,'rss');",
    )?;
    let check = |path: &str, query: &str, expected: i64| -> Result<()> {
        let page = compat::read(&db, &format!("{path}?pageSize=1000&{query}"))?;
        assert_eq!(page["records"].as_array().unwrap().len() as i64, expected, "{path} {query}");
        assert_eq!(page["totalRecords"], expected, "{path} {query}");
        Ok(())
    };
    // The end of a download that was imported is left out. A pack counts once for each of its episodes.
    check("/radarr/api/v3/history", "", 4)?;
    check("/radarr/api/v3/history", "eventType=1", 1)?;
    check("/radarr/api/v3/history", "movieIds=1", 4)?;
    check("/sonarr/api/v3/history", "", 7)?;
    check("/sonarr/api/v3/history", "eventType=1", 2)?;
    check("/sonarr/api/v3/history", "episodeId=3", 3)?;
    check("/prowlarr/api/v1/history", "", 3)?;
    let one: i64 = db.query_row("SELECT id FROM api_ids WHERE domain='indexer' AND label='One'", [], |r| r.get(0))?;
    check("/prowlarr/api/v1/history", &format!("indexerId={one}"), 2)?;
    Ok(())
}
