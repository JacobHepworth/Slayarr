//! One metadata boundary for TV and movies. Do not hold a database transaction during HTTP.
use super::*;
use rusqlite::OptionalExtension;
use std::{io::Write, process::Stdio};

pub trait Source {
    fn get(&self, path: &str, query: Option<&str>) -> Result<Value>;
    /// The same in a language that one series has. Without one, it is that of the settings.
    fn get_in(&self, path: &str, query: Option<&str>, _language: Option<i64>) -> Result<Value> {
        self.get(path, query)
    }
    /// Reads from the account behind `token`, or posts one step of signing in to it.
    fn account(&self, _path: &str, _token: Option<&str>, _body: Option<&Value>) -> Result<Value> {
        bail!("TMDB accounts are not available")
    }
}
pub struct Tmdb {
    secret: String,
    /// For films and for series.
    languages: [String; 2],
    /// Films keep the title of the country they are from.
    original: bool,
}
impl Tmdb {
    pub fn new(db: &Connection) -> Result<Self> {
        let secret = catalog::option(db, "tmdb")?;
        ensure!(
            !secret.is_empty(),
            "Save a TMDB API key or read access token in Settings first"
        );
        ensure!(
            secret
                .bytes()
                .all(|x| x.is_ascii_alphanumeric() || b"-._~=".contains(&x)),
            "Invalid TMDB credential format"
        );
        let (languages, original) = preferences::metadata_languages(db)?;
        Ok(Self { secret, languages, original })
    }
    /// Whether the person saved a read access token rather than an API key.
    fn bearer(&self) -> bool {
        self.secret.contains('.') || self.secret.len() > 64
    }
}
impl Source for Tmdb {
    fn get(&self, path: &str, query: Option<&str>) -> Result<Value> {
        self.get_in(path, query, None)
    }
    fn get_in(&self, path: &str, query: Option<&str>, own: Option<i64>) -> Result<Value> {
        let tv = path.split('/').take(2).any(|part| part == "tv");
        let language = own.and_then(preferences::tmdb_language).unwrap_or(&self.languages[usize::from(tv)]);
        let cache_key = (
            path.to_owned(),
            query.unwrap_or_default().to_owned(),
            language.to_owned(),
        );
        let film = self.original && path.strip_prefix("movie/").is_some_and(|id| id.parse::<u64>().is_ok());
        let finish = |mut v: Value| {
            if film {
                keep_original(&mut v);
            }
            v
        };
        let mut cache = RESPONSES
            .lock()
            .map_err(|_| anyhow::anyhow!("Metadata cache unavailable"))?;
        if cache.credential != self.secret {
            cache.entries.clear();
            cache.credential = self.secret.clone();
        }
        cache
            .entries
            .retain(|entry| entry.when.elapsed() < Duration::from_secs(300));
        // A list is read because it may have changed.
        let list = path.starts_with("list/");
        if let Some(hit) = cache.entries.iter().find(|e| !list && e.key == cache_key) {
            return Ok(finish(serde_json::from_slice(&hit.data)?));
        }
        let mut cmd = outbound::command("https://api.themoviedb.org");
        cmd.args([
            "-q",
            "--globoff",
            "--proto",
            "=https",
            "-sS",
            "--connect-timeout",
            "6",
            "--max-time",
            "20",
            "--max-filesize",
            "16777216",
            "-G",
            "--config",
            "-",
            "--user-agent",
            "Slayarr/0.3",
        ]);
        cmd.args(["--data-urlencode", &format!("language={language}")]);
        if let Some((kind, id)) = path.split_once('/')
            && matches!(kind, "movie" | "tv")
            && id.parse::<u64>().is_ok()
        {
            cmd.args([
                "--data-urlencode",
                if path.starts_with("movie/") {
                    "append_to_response=credits,alternative_titles,release_dates,external_ids,translations,keywords,videos,recommendations"
                } else {
                    "append_to_response=credits,alternative_titles,content_ratings,external_ids,translations,keywords"
                },
            ]);
        }
        if let Some(term) = query {
            cmd.args(["--data-urlencode", &format!("query={term}")]);
        }
        // Credentials travel on stdin rather than appearing in the process list.
        let cfg = if self.bearer() {
            format!("header = \"Authorization: Bearer {}\"\n", self.secret)
        } else {
            format!("data-urlencode = \"api_key={}\"\n", self.secret)
        };
        let data = outbound::run("https://api.themoviedb.org", || {
            let mut proc = cmd
                .args(["--", &format!("https://api.themoviedb.org/3/{path}")])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            proc.stdin
                .take()
                .context("Cannot open metadata request")?
                .write_all(cfg.as_bytes())?;
            Ok(proc.wait_with_output()?)
        })?;
        let parsed = serde_json::from_slice(&data)?;
        while cache.entries.len() >= 128
            || cache.entries.iter().map(|e| e.data.len()).sum::<usize>() + data.len()
                > 16 * 1024 * 1024
        {
            if cache.entries.pop_front().is_none() {
                break;
            }
        }
        if list {
            return Ok(parsed);
        }
        cache.entries.push_back(Reply {
            key: cache_key,
            when: std::time::Instant::now(),
            data,
        });
        Ok(finish(parsed))
    }
    fn account(&self, path: &str, token: Option<&str>, body: Option<&Value>) -> Result<Value> {
        ensure!(token.is_some() || self.bearer(), "Signing in needs a TMDB read access token. Save one in Settings in place of the API key.");
        let mut cfg = format!("header = {}\n", http::quoted(&format!("Authorization: Bearer {}", token.unwrap_or(&self.secret)))?);
        if let Some(body) = body {
            cfg.push_str(&format!("header = \"Content-Type: application/json\"\ndata-raw = {}\n", http::quoted(&body.to_string())?));
        }
        let data = outbound::run("https://api.themoviedb.org", || {
            let mut proc = outbound::command("https://api.themoviedb.org")
                .args(["-q", "--globoff", "--proto", "=https", "-sS", "--connect-timeout", "6", "--max-time", "20", "--max-filesize", "16777216", "--config", "-", "--user-agent", "Slayarr/0.3"])
                .args(["--", &format!("https://api.themoviedb.org/{path}")])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            proc.stdin.take().context("Cannot open metadata request")?.write_all(cfg.as_bytes())?;
            Ok(proc.wait_with_output()?)
        })?;
        Ok(serde_json::from_slice(&data)?)
    }
}
/// Title and summary in the language the film was made in.
fn keep_original(v: &mut Value) {
    let language = v["original_language"].clone();
    let own = v["translations"]["translations"]
        .as_array()
        .and_then(|all| all.iter().find(|t| !language.is_null() && t["iso_639_1"] == language))
        .map(|t| t["data"]["overview"].clone())
        .filter(|s| s.as_str().is_some_and(|s| !s.is_empty()));
    if let Some(summary) = own {
        v["overview"] = summary;
    }
    if v["original_title"].as_str().is_some_and(|s| !s.is_empty()) {
        v["title"] = v["original_title"].clone();
    }
}
#[test]
fn films_can_keep_their_original_language() {
    let mut v = json!({"title":"Spring","original_title":"Vår","original_language":"no","overview":"English","translations":{"translations":[{"iso_639_1":"no","data":{"overview":"Norsk"}}]}});
    keep_original(&mut v);
    assert_eq!((&v["title"], &v["overview"]), (&json!("Vår"), &json!("Norsk")));
}
struct Reply {
    key: (String, String, String),
    when: std::time::Instant,
    data: Vec<u8>,
}
#[derive(Default)]
struct Cache {
    credential: String,
    entries: std::collections::VecDeque<Reply>,
}
static RESPONSES: std::sync::LazyLock<std::sync::Mutex<Cache>> =
    std::sync::LazyLock::new(Default::default);
fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}
fn positive(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64().filter(|n| *n > 0).context("Invalid TMDB ID")
}
fn movie_title(v: &Value) -> Result<String> {
    let t = text(v, "title");
    ensure!(!t.is_empty(), "Missing movie title");
    Ok(
        format!("{} {}", t, text(v, "release_date").get(..4).unwrap_or(""))
            .trim()
            .to_owned(),
    )
}
pub fn lookup(source: &impl Source, kind: &str, query: &str) -> Result<Value> {
    Ok(look(source, kind, query, None, None)?.into_iter().map(|(item, _)| item).collect())
}
/// One title by its number, with the whole answer.
pub fn single(source: &impl Source, kind: &str, id: i64) -> Result<Option<(Value, Value)>> {
    Ok(look(source, kind, &format!("tmdb:{id}"), None, None)?.into_iter().next())
}
/// The site and ID in the address of a page at TMDB, IMDb or TheTVDB.
fn address(term: &str, tv: bool) -> Result<Option<(String, String)>> {
    static PAGE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:https?://)?(?:www\.|m\.)?(?:themoviedb\.org/(movie|tv)/(\d+)|imdb\.com/title/(tt\d+)|thetvdb\.com/dereferrer/series/(\d+))(?:[-/?#].*)?$").unwrap()
    });
    let Some(found) = PAGE.captures(term) else { return Ok(None) };
    Ok(Some(if let Some(own) = found.get(1) {
        ensure!(own.as_str().eq_ignore_ascii_case("tv") == tv, "This page is for {}", if tv { "a movie" } else { "a series" });
        ("tmdb".to_owned(), found[2].to_owned())
    } else if let Some(id) = found.get(3) {
        ("imdb".to_owned(), id.as_str().to_owned())
    } else {
        ("tvdb".to_owned(), found[4].to_owned())
    }))
}
/// The site and ID that a person typed, as an ID such as tvdb:123 or as the address of a page.
pub fn named(term: &str, tv: bool) -> Result<Option<(String, String)>> {
    static ID: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^(tmdb|imdb|tvdb)(?:id)?\s*:\s*((?:tt)?\d+)$").unwrap());
    match ID.captures(term) {
        Some(found) => Ok(Some((found[1].to_lowercase(), found[2].to_owned()))),
        None => address(term, tv),
    }
}
/// The same for what a person types: a title, or whatever `named` understands.
pub fn typed(source: &impl Source, kind: &str, term: &str) -> Result<Value> {
    let (term, tv) = (term.trim(), kind == "series");
    let Some((site, id)) = named(term, tv)? else { return lookup(source, kind, term) };
    let id = if site == "tmdb" { Some(id.parse()?) } else { elsewhere(source, &site, &id, tv)? };
    match id {
        Some(id) => lookup(source, kind, &format!("tmdb:{id}")),
        None => Ok(json!([])),
    }
}
/// What was found, each with the answer it was read from.
fn look(source: &impl Source, kind: &str, query: &str, year: Option<&str>, language: Option<i64>) -> Result<Vec<(Value, Value)>> {
    ensure!(!query.is_empty(), "Enter a title");
    let path = match kind {
        "movie" => "search/movie",
        "series" => "search/tv",
        _ => bail!("Invalid media kind"),
    };
    let response = if let Some(id) = query.trim().strip_prefix("tmdb:") {
        let id = id.trim().parse::<u64>()?;
        ensure!(id > 0, "Invalid TMDB ID");
        let v = source.get_in(&format!("{}/{id}", if kind == "movie" { "movie" } else { "tv" }), None, language)?;
        ensure!(v["id"].as_u64() == Some(id), "Unexpected TMDB ID");
        json!({"results":[v]})
    } else {
        match year {
            Some(year) if kind == "movie" => source.get_in(&format!("{path}?year={year}"), Some(query), language)?,
            Some(year) => source.get_in(&format!("{path}?first_air_date_year={year}"), Some(query), language)?,
            None => source.get_in(path, Some(query), language)?,
        }
    };
    let mut items = vec![];
    for v in response["results"]
        .as_array()
        .context("Missing TMDB results")?
    {
        let (name, date) = if kind == "movie" {
            (movie_title(v)?, text(v, "release_date"))
        } else {
            (text(v, "name").to_string(), text(v, "first_air_date"))
        };
        if name.is_empty() {
            continue;
        }
        items.push((json!({"kind":kind,"id":positive(v,"id")?,"title":name,"air":date,"summary":text(v,"overview"),"poster":text(v,"poster_path")}), v.clone()));
    }
    Ok(items)
}
fn refreshed(db: &Connection, kind: &str, id: i64) -> Result<()> {
    db.execute(
        "INSERT INTO refresh_queue(kind,tmdb,due) VALUES(?,?,unixepoch()+86400) ON CONFLICT(kind,tmdb) DO UPDATE SET due=excluded.due",
        params![kind, id],
    )?;
    db.prepare_cached("DELETE FROM gone_titles WHERE kind=? AND tmdb=?")?.execute(params![kind, id])?;
    Ok(())
}
/// The title itself is missing at TMDB, and not only something that belongs to it.
#[derive(Debug)]
pub struct Removed;
impl std::fmt::Display for Removed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The title was not found. It may have been removed from TMDB.")
    }
}
impl std::error::Error for Removed {}
fn title(source: &impl Source, path: &str, language: Option<i64>) -> Result<Value> {
    source.get_in(path, None, language).map_err(|e| if e.downcast_ref::<outbound::Gone>().is_some() { Removed.into() } else { e })
}
/// Mark a title of the library that TMDB no longer has. It is looked up again the next day.
fn vanished(db: &Connection, kind: &str, id: i64) -> Result<()> {
    if db.prepare_cached("INSERT OR IGNORE INTO gone_titles(kind,tmdb) VALUES(?,?)")?.execute(params![kind, id])? > 0 {
        db.execute("INSERT INTO events(note) VALUES(?)", [format!("TMDB {kind} {id} was not found. It may have been removed from TMDB.")])?;
    }
    db.execute("UPDATE refresh_queue SET due=unixepoch()+86400 WHERE kind=? AND tmdb=?", params![kind, id])?;
    Ok(())
}
pub fn movie(db: &mut Connection, source: &impl Source, id: i64, target: i64) -> Result<usize> {
    link_movie(db, source, id, target, None)
}
pub fn link_movie(
    db: &mut Connection,
    source: &impl Source,
    id: i64,
    target: i64,
    local: Option<i64>,
) -> Result<usize> {
    Ok(write_movie(db, source, id, target, local, None)?.0)
}
/// How a title came to the library, as the web page or a list says.
fn how(add: Option<&Value>) -> &str {
    add.and_then(|v| v["addOptions"]["addMethod"].as_str()).unwrap_or("manual")
}
fn write_movie(
    db: &Connection,
    source: &impl Source,
    id: i64,
    target: i64,
    local: Option<i64>,
    add: Option<&Value>,
) -> Result<(usize, i64)> {
    ensure!(id > 0, "Invalid movie");
    quality::known(db, target)?;
    let v = title(source, &format!("movie/{id}"), None)?;
    ensure!(positive(&v, "id")? == id, "Unexpected TMDB movie ID");
    let title = movie_title(&v)?;
    let date = text(&v, "release_date");
    let own = if db.is_autocommit() {
        Some(db.unchecked_transaction()?)
    } else {
        None
    };
    let tx = db;
    let prior:Option<i64>=tx.query_row("SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?",[id],|r|r.get(0)).optional()?;
    // Two films may share a title and year. TMDB's ID tells them apart.
    let other: Option<bool> = tx.query_row("SELECT EXISTS(SELECT 1 FROM details d WHERE d.media_id=m.id AND d.provider='tmdb' AND d.external_id<>?2) FROM media m WHERE m.key=?1 AND m.id IS NOT ?3",params![library::key(&title, "movie"),id,prior.or(local)],|r|r.get(0)).optional()?;
    if add.is_some() {
        ensure!(
            prior.is_none() && other != Some(false),
            "Movie already in library. Link a local title through the library."
        );
    }
    if let Some(mid) = local {
        ensure!(
            prior.is_none_or(|n| n == mid),
            "That TMDB ID is already linked to another local movie"
        );
        ensure!(
            tx.prepare("SELECT 1 FROM media WHERE id=? AND kind='movie'")?
                .exists([mid])?,
            "Select a local movie"
        );
        ensure!(
            other != Some(false),
            "Another movie already uses that title and year"
        );
    }
    let mid = if let Some(mid) = prior.or(local) {
        // Changes in title or year must never orphan a file already in the library.
        tx.execute(
            "UPDATE media SET air=? WHERE id=? AND air<>?",
            params![date, mid, date],
        )?;
        mid
    } else {
        catalog::save(tx, &title, "movie", target, date, (other == Some(true)).then_some(id))?
    };
    ensure!(tx.execute("INSERT INTO details(media_id,provider,external_id,summary) VALUES(?,'tmdb',?,?) ON CONFLICT(media_id) DO UPDATE SET provider='tmdb',external_id=excluded.external_id,summary=excluded.summary WHERE details.external_id IS NULL OR details.external_id=excluded.external_id",params![mid,id,text(&v,"overview")])?==1,"A different movie is already linked to this title and year");
    if prior.is_none() && local.is_none() {
        library::index_alias(&tx, mid, &title, "movie")?;
    }
    let remote = library::key(&library::plain(&title), "movie");
    tx.execute(
        "INSERT OR IGNORE INTO external_names SELECT id,?1 FROM media WHERE id=?2 AND key<>?1",
        params![remote, mid],
    )?;
    // A film may also be known by the year of its premiere.
    if let Some(year) = titles::credits_of(&v)["premiere"].as_i64() {
        let other = library::key(&library::plain(&format!("{} {year}", text(&v, "title"))), "movie");
        tx.execute("INSERT OR IGNORE INTO external_names SELECT id,?1 FROM media WHERE id=?2 AND key<>?1", params![other, mid])?;
    }
    cache(&tx, "movie", id, &v)?;
    availability::store(tx, mid, &v)?;
    refreshed(&tx, "movie", id)?;
    if let Some(v) = add {
        let (profile, tag, monitored) = add_fields(&tx, v)?;
        roots::assign(tx, "movie", id, v)?;
        availability::set(tx, mid, &v["minimumAvailability"])?;
        if let Some(path) = v["path"].as_str().filter(|p| !p.is_empty()) {
            folders::keep_film(tx, mid, &folders::chosen(tx, path)?)?;
        }
        quality::assign(&tx, mid, profile)?;
        tx.execute(
            "UPDATE media SET monitored=?,tags=coalesce(?,tags) WHERE id=?",
            params![monitored, tag, mid],
        )?;
    }
    if prior.is_none() && local.is_none() {
        let folder = folders::film(tx, std::path::Path::new("media"), Some(mid), &title)?;
        folders::keep_film(tx, mid, &folder)?;
        notices::added(tx, false, mid, how(add));
    }
    if let Some(own) = own {
        own.commit()?;
    }
    Ok((1, mid))
}

pub struct Show<'a> {
    pub id: i64,
    pub alias: &'a str,
    pub target: i64,
    pub specials: bool,
    pub incremental: bool,
}
pub fn series(db: &mut Connection, source: &impl Source, request: Show<'_>) -> Result<usize> {
    Ok(write_series(db, source, request, None)?.0)
}
fn write_series(
    db: &Connection,
    source: &impl Source,
    request: Show<'_>,
    add: Option<&Value>,
) -> Result<(usize, i64)> {
    let Show {
        id,
        alias,
        target,
        specials,
        incremental,
    } = request;
    ensure!(id > 0, "Invalid series");
    quality::known(db, target)?;
    let existing: Option<String> = db
        .query_row("SELECT series FROM shows WHERE tmdb=?", [id], |r| r.get(0))
        .optional()?;
    let asked = add.map(series::asked_language).transpose()?.flatten();
    let spoken = series::own_language(db, existing.as_deref().unwrap_or(alias.trim()))?;
    let language = asked.or(spoken.map(|s| s.0));
    // After a change of language, the older seasons are read again, too.
    let incremental = incremental && !spoken.is_some_and(|s| s.1);
    let v = title(source, &format!("tv/{id}"), language)?;
    let name = text(&v, "name");
    ensure!(
        positive(&v, "id")? == id && !name.is_empty(),
        "Unexpected TMDB series"
    );
    let series = if !alias.trim().is_empty() {
        alias.trim()
    } else {
        existing.as_deref().unwrap_or(name)
    };
    ensure!(
        existing.as_deref().is_none_or(|n| n == series),
        "That TMDB ID is already linked to another local series"
    );
    let conflict: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM shows WHERE series=? AND tmdb<>?)",
        params![series, id],
        |r| r.get(0),
    )?;
    // A second series of the same name is told apart by its year, as TheTVDB does for Sonarr.
    let twin;
    let series = if conflict && existing.is_none() && alias.trim().is_empty() {
        let year = text(&v, "first_air_date").get(..4).unwrap_or("");
        let dated = format!("{name} ({year})");
        let used = |label: &str| -> Result<bool> {
            Ok(db
                .prepare_cached("SELECT 1 FROM series_names WHERE series=?")?
                .exists([label])?)
        };
        twin = if year.is_empty() || used(&dated)? {
            format!("{name} (TMDB {id})")
        } else {
            dated
        };
        twin.as_str()
    } else {
        ensure!(
            !conflict,
            "Series name is linked to another TMDB show. Use a unique local name."
        );
        series
    };
    let mut seasons = std::collections::BTreeMap::new();
    for s in v["seasons"]
        .as_array()
        .context("TMDB did not return seasons")?
    {
        let num = s["season_number"]
            .as_u64()
            .filter(|x| *x <= 999)
            .context("Invalid season number")?;
        if num != 0 || specials {
            seasons.insert(num, s["episode_count"].as_u64());
        }
    }
    let latest = seasons.keys().next_back().copied();
    let mut episodes = vec![];
    for (season, expected) in seasons {
        if incremental && Some(season) != latest {
            let stable:u64=db.query_row("SELECT count(*) FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? AND season=? AND d.provider='tmdb' AND air<>'' AND air<date('now')",params![series,season],|r|r.get(0))?;
            if stable > 0 && Some(stable) == expected {
                continue;
            }
        }
        let data = source.get_in(&format!("tv/{id}/season/{season}"), None, language)?;
        ensure!(
            data["season_number"].as_u64() == Some(season),
            "TMDB season mismatch"
        );
        let mut seen = std::collections::HashSet::new();
        let rows = data["episodes"]
            .as_array()
            .context("Missing episodes in TMDB season")?;
        ensure!(
            !rows.is_empty() || expected.unwrap_or_default() == 0,
            "Incomplete TMDB season"
        );
        for row in rows {
            let ep = row["episode_number"]
                .as_u64()
                .filter(|n| *n <= 9999)
                .context("Invalid episode number")?;
            ensure!(
                seen.insert(ep) && row["season_number"].as_u64() == Some(season),
                "Inconsistent TMDB episode numbering"
            );
            episodes.push((season, ep, positive(row, "id")?, row.clone()));
        }
    }
    let own = if db.is_autocommit() {
        Some(db.unchecked_transaction()?)
    } else {
        None
    };
    let tx = db;
    if add.is_some() {
        ensure!(
            !tx.prepare_cached("SELECT 1 FROM series_names WHERE series=?")?
                .exists([series])?
                && !tx
                    .prepare_cached("SELECT 1 FROM shows WHERE tmdb=?")?
                    .exists([id])?,
            "Series already in library. Link a local series through the library."
        );
    }
    tx.execute("INSERT INTO shows(tmdb,series,name,premiered,summary,target,specials) VALUES(?,?,?,?,?,?,?) ON CONFLICT(tmdb) DO UPDATE SET name=excluded.name,premiered=excluded.premiered,summary=excluded.summary,specials=excluded.specials WHERE shows.series=excluded.series",params![id,series,name,text(&v,"first_air_date"),text(&v,"overview"),target,specials])?;
    // The plain name belongs to another series when both are in the library.
    let named: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM series_names WHERE series=?1 AND series<>?2)",
        [name, series],
        |r| r.get(0),
    )?;
    let mut count = 0;
    {
        let mut defaults=tx.prepare("SELECT coalesce(p.target,s.target) FROM shows s LEFT JOIN season_policy p ON p.series=s.series AND p.season=? WHERE s.tmdb=? AND s.series=?")?;
        // A season that is new follows the choice for new seasons, and specials are not monitored.
        let follow = series::choices(tx, series)?.1;
        let mut watched = series::season_choices(tx, series)?;
        for number in episodes.iter().map(|e| e.0 as i64).collect::<std::collections::BTreeSet<_>>() {
            if let std::collections::btree_map::Entry::Vacant(place) = watched.entry(number) {
                let on = number > 0 && follow;
                series::note_season(tx, series, number, on)?;
                place.insert(on);
            }
        }
        let mut existing = tx.prepare(
            "SELECT media_id FROM details WHERE series=? AND season=? AND episode=? LIMIT 2",
        )?;
        let mut save=tx.prepare("INSERT INTO media(title,key,kind,target,air,monitored) VALUES(?,?,'episode',?,?,?) ON CONFLICT(key) DO UPDATE SET air=excluded.air RETURNING id")?;
        let mut detail=tx.prepare("INSERT INTO details(media_id,provider,external_id,series,season,episode,subtitle,summary) VALUES(?,'tmdb',?,?,?,?,?,?) ON CONFLICT(media_id) DO UPDATE SET provider='tmdb',external_id=excluded.external_id,series=excluded.series,season=excluded.season,episode=excluded.episode,subtitle=excluded.subtitle,summary=excluded.summary WHERE details.external_id IS NULL OR details.external_id=excluded.external_id")?;
        for (s, e, eid, ep) in episodes {
            let title = format!("{series} S{s:02}E{e:02}");
            let date = text(&ep, "air_date");
            let target: i64 = defaults.query_row(params![s, id, series], |r| r.get(0))?;
            let on = (e > 0 || s == 1) && watched[&(s as i64)];
            let mut same = existing.query(params![series, s, e])?;
            let mid = if let Some(row) = same.next()? {
                let mid: i64 = row.get(0)?;
                ensure!(
                    same.next()?.is_none(),
                    "More than one local entry for {title}. Resolve duplicates before linking."
                );
                tx.prepare_cached("UPDATE media SET air=? WHERE id=? AND air<>?")?
                    .execute(params![date, mid, date])?;
                mid
            } else {
                save.query_row(
                    params![title, library::key(&title, "episode"), target, date, on],
                    |r| r.get::<_, i64>(0),
                )?
            };
            ensure!(
                detail.execute(params![
                    mid,
                    eid,
                    series,
                    s,
                    e,
                    text(&ep, "name"),
                    text(&ep, "overview")
                ])? == 1,
                "Episode numbering conflicts with an existing ID for {title}. Refresh cancelled."
            );
            tx.prepare_cached("INSERT OR REPLACE INTO episode_runtime(media_id,minutes) VALUES(?,?)")?
                .execute(params![mid, ep["runtime"].as_i64().unwrap_or(0)])?;
            let finale = match text(&ep, "episode_type") {
                "finale" => Some("season"),
                "mid_season" => Some("midseason"),
                _ => None,
            };
            tx.prepare_cached("INSERT OR REPLACE INTO episode_extra(media_id,still,finale) VALUES(?,?,?)")?
                .execute(params![mid, ep["still_path"].as_str(), finale])?;
            library::index_alias(&tx, mid, &title, "episode")?;
            if series != name && !named {
                let remote_title = title.replacen(series, name, 1);
                let remote = library::key(&library::plain(&remote_title), "episode");
                tx.prepare_cached("INSERT OR IGNORE INTO external_names VALUES(?,?)")?
                    .execute(params![mid, remote])?;
            }
            count += 1;
        }
    }
    tx.execute(
        "DELETE FROM pending_links WHERE series=? COLLATE NOCASE",
        [series],
    )?;
    cache(&tx, "series", id, &v)?;
    refreshed(&tx, "series", id)?;
    if let Some(language) = language.filter(|id| spoken != Some((*id, false))) {
        series::keep_language(tx, series, language, false)?;
    }
    let mut local = 0;
    if let Some(v) = add {
        let (profile, tag, monitored) = add_fields(&tx, v)?;
        local = tx.query_row(
            "SELECT id FROM api_ids WHERE domain='series' AND label=? COLLATE NOCASE",
            [series],
            |r| r.get(0),
        )?;
        roots::assign(tx, "series", id, v)?;
        if let Some(path) = v["path"].as_str().filter(|p| !p.is_empty()) {
            folders::keep_series(tx, series, &folders::chosen(tx, path)?)?;
        }
        if let Some(on) = v["seasonFolder"].as_bool() {
            folders::set_seasons(tx, series, on)?;
        }
        collection::assign_series(&tx, series, profile)?;
        if let Some(on) = series::new_items(&v["monitorNewItems"])? {
            series::follow(tx, series, on)?;
        }
        collection::seasons_update(tx, series, &v["seasons"], true)?;
        series::monitor(tx, series, monitored)?;
        collection::choose(tx, series, &v["addOptions"])?;
        if let Some(tag) = tag {
            tx.execute("UPDATE media SET tags=? WHERE id IN(SELECT media_id FROM details WHERE series=? COLLATE NOCASE)",params![tag,series])?;
        }
    }
    if existing.is_none() && alias.trim().is_empty() {
        let folder = folders::series(tx, std::path::Path::new("media"), series)?;
        folders::keep_series(tx, series, &folder)?;
    }
    if existing.is_none() {
        notices::added(tx, true, local, how(add));
    }
    if let Some(own) = own {
        own.commit()?;
    }
    Ok((count, local))
}
pub fn refresh(
    db: &mut Connection,
    source: &impl Source,
    kind: &str,
    id: i64,
    incremental: bool,
) -> Result<usize> {
    let done = match kind {
        "movie" => movie(db, source, id, 1080),
        "series" => {
            let (target, specials): (i64, bool) = db.query_row(
                "SELECT target,specials FROM shows WHERE tmdb=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            series(
                db,
                source,
                Show {
                    id,
                    alias: "",
                    target,
                    specials,
                    incremental,
                },
            )
        }
        _ => bail!("Invalid TMDB refresh type"),
    };
    // The other titles are still refreshed.
    if done.as_ref().is_err_and(|e| e.downcast_ref::<Removed>().is_some()) {
        vanished(db, kind, id)?;
        return Ok(0);
    }
    done
}
/// The body of the command that runs `unread`.
pub fn unread_only() -> Value {
    json!({"unread":true})
}
/// Lets titles that came without details, as an import brings them, get these and their pictures right away.
pub fn catch_up(db: &Connection) -> Result<()> {
    if !catalog::option(db, "tmdb")?.is_empty()
        && db.prepare_cached("SELECT 1 FROM refresh_queue WHERE due=0")?.exists([])?
        && outbound::tmdb_idle()?
    {
        commands::insert(db, "RefreshMetadata", "low", Some(unread_only()))?;
        commands::wake();
    }
    Ok(())
}
/// Reads the titles that were never read. It ends early when another command waits, or when TMDB should have a rest.
/// The scheduler starts it again while there is something left.
pub fn unread(db: &mut Connection, source: &impl Source) -> Result<String> {
    let (mut n, mut failed) = (0, 0);
    while running() && outbound::tmdb_idle()? {
        let Some((kind, id)) = db
            .query_row("SELECT kind,tmdb FROM refresh_queue WHERE due=0 ORDER BY kind,tmdb LIMIT 1", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .optional()?
        else {
            break;
        };
        match refresh(db, source, &kind, id, true) {
            Ok(_) => n += 1,
            // It was TMDB, not the title.
            Err(_) if !outbound::tmdb_idle()? => break,
            Err(e) => {
                failed += 1;
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("Could not read TMDB {kind} {id}. {e}")])?;
            }
        }
        // Whatever happened, no title is read twice here.
        db.execute("UPDATE refresh_queue SET due=unixepoch()+3600 WHERE kind=? AND tmdb=? AND due=0", params![kind, id])?;
        if db.prepare_cached("SELECT 1 FROM commands WHERE status='queued'")?.exists([])? {
            break;
        }
    }
    Ok(format!("Read {n} new titles from TMDB{}", if failed > 0 { format!(". {failed} failed") } else { String::new() }))
}
pub fn due(db: &mut Connection, source: &impl Source) -> Result<String> {
    let items=db.prepare("SELECT kind,tmdb FROM refresh_queue WHERE due<=unixepoch() ORDER BY due,kind,tmdb LIMIT 10")?.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut n = 0;
    for (kind, id) in items {
        if let Err(e) = refresh(db, source, &kind, id, true) {
            db.execute(
                "UPDATE refresh_queue SET due=unixepoch()+3600 WHERE kind=? AND tmdb=?",
                params![kind, id],
            )?;
            bail!("TMDB {kind} {id} failed after {n} refreshes. {e}");
        }
        n += 1;
    }
    for id in titles::collections_due(db)? {
        titles::read_collection(db, source, id).with_context(|| format!("TMDB collection {id} failed"))?;
    }
    Ok(format!("Refreshed {n} TMDB titles"))
}

/// What is kept of an answer about one title.
fn body(kind: &str, v: &Value) -> Value {
    let values = |array: &Value, field: &str| {
        array
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row[field].as_str())
            .take(24)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let cast = v["credits"]["cast"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .map(|row| json!({"name":row["name"],"role":row["character"],"photo":row["profile_path"]}))
        .collect::<Vec<_>>();
    let key = if kind == "series" {
        "content_ratings"
    } else {
        "release_dates"
    };
    let mut ratings = json!({});
    for area in v[key]["results"].as_array().into_iter().flatten() {
        let code = text(area, "iso_3166_1").to_ascii_lowercase();
        if !preferences::COUNTRIES.contains(&code.as_str()) {
            continue;
        }
        let value = if kind == "series" {
            text(area, "rating")
        } else {
            area["release_dates"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| text(v, "certification"))
                .find(|s| !s.is_empty())
                .unwrap_or("")
        };
        if !value.is_empty() {
            ratings[code] = json!(value);
        }
    }
    let mut body = json!({"imdb":v["imdb_id"].as_str().or(v["external_ids"]["imdb_id"].as_str()),"original":v[if kind=="series"{"original_name"}else{"original_title"}],"vote":v["vote_average"],"ratings":ratings,"genres":values(&v["genres"],"name"),"cast":cast,"runtime":v["runtime"].as_i64().or_else(||v["episode_run_time"][0].as_i64()),"language":v["original_language"],"status":v["status"],"collection":v["belongs_to_collection"],"backdrop":v["backdrop_path"],"poster":v["poster_path"],"summary":v["overview"],"titles":values(&v["alternative_titles"][if kind=="series"{"results"}else{"titles"}],"title")});
    if let Some(id) = v["external_ids"]["tvdb_id"].as_i64().filter(|n| *n > 0 && kind == "series") {
        body["tvdb"] = json!(id);
    }
    if kind != "series" {
        body["wikidata"] = json!(v["external_ids"]["wikidata_id"].as_str().filter(|s| !s.is_empty()));
    }
    if kind == "series" {
        body["imdb"] = v["external_ids"]["imdb_id"].clone();
        body["network"] = v["networks"][0]["name"].clone();
        body["country"] = json!(v["origin_country"][0].as_str().map(str::to_lowercase));
        body["last"] = v["last_air_date"].clone();
        body["vote"] = v["vote_average"].clone();
        body["votes"] = v["vote_count"].clone();
        body["season_posters"] = v["seasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some((s["season_number"].as_i64()?.to_string(), s["poster_path"].as_str()?.into())))
            .collect::<serde_json::Map<_, Value>>()
            .into();
        body["translated"] = v["translations"]["translations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["data"]["name"].as_str().is_some_and(|s| !s.is_empty()))
            .map(|t| json!({"language":t["iso_639_1"],"title":t["data"]["name"],"overview":t["data"]["overview"]}))
            .collect();
        body["names"] = v["seasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some((s["season_number"].as_i64()?.to_string(), s["name"].as_str()?.into())))
            .collect::<serde_json::Map<_, Value>>()
            .into();
    } else {
        // File names can ask for the title in another language.
        body["names"] = v["translations"]["translations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| Some((t["iso_639_1"].as_str()?.to_owned(), t["data"]["title"].as_str().filter(|s| !s.is_empty())?.into())))
            .collect::<serde_json::Map<_, Value>>()
            .into();
        // The same for what .nfo files say about it.
        body["plots"] = v["translations"]["translations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| Some((t["iso_639_1"].as_str()?.to_owned(), t["data"]["overview"].as_str().filter(|s| !s.is_empty())?.into())))
            .collect::<serde_json::Map<_, Value>>()
            .into();
        if let (Some(body), Value::Object(more)) = (body.as_object_mut(), titles::credits_of(v)) {
            body.extend(more);
        }
    }
    body
}
fn cache(db: &Connection, kind: &str, id: i64, v: &Value) -> Result<()> {
    let body = body(kind, v);
    db.execute(
        "INSERT OR REPLACE INTO metadata VALUES(?,?,?,?)",
        params![kind, id, v["poster_path"].as_str(), body.to_string()],
    )?;
    if kind == "movie" {
        credits(db, id, &v["credits"])?;
        recommended(db, id, &v["recommendations"]["results"])?;
    }
    db.execute(
        "INSERT INTO tmdb_fetched(kind,tmdb,fetched) VALUES(?,?,unixepoch()) ON CONFLICT(kind,tmdb) DO UPDATE SET fetched=excluded.fetched",
        params![kind, id],
    )?;
    Ok(())
}
/// Keep which films TMDB recommends beside this one.
fn recommended(db: &Connection, id: i64, rows: &Value) -> Result<()> {
    let Some(rows) = rows.as_array() else { return Ok(()) };
    db.prepare_cached("DELETE FROM recommended WHERE film=?")?.execute([id])?;
    for item in rows.iter().filter(|r| r["adult"] != true).filter_map(|r| list_kinds::described(r, false)) {
        lists::catalogue(db, &item)?;
        db.prepare_cached("INSERT OR IGNORE INTO recommended(film,tmdb) VALUES(?,?)")?.execute([id, item.tmdb])?;
    }
    Ok(())
}
/// Keep a film's whole cast and crew. A credit keeps its number for as long as TMDB lists it.
fn credits(db: &Connection, id: i64, v: &Value) -> Result<()> {
    db.execute("UPDATE credits SET position=-1 WHERE tmdb=?", [id])?;
    let mut add = db.prepare_cached("INSERT INTO credits(tmdb,crew,credit,person,name,role,department,job,position,photo) VALUES(?,?,?,?,?,?,?,?,?,?)
        ON CONFLICT(tmdb,crew,credit) DO UPDATE SET person=excluded.person,name=excluded.name,role=excluded.role,department=excluded.department,job=excluded.job,position=excluded.position,photo=excluded.photo")?;
    for (crew, group) in ["cast", "crew"].into_iter().enumerate() {
        for (n, row) in v[group].as_array().into_iter().flatten().enumerate() {
            let known = |key: &str| row[key].as_str();
            add.execute(params![
                id,
                crew,
                known("credit_id").map_or_else(|| format!("{group}-{n}"), str::to_owned),
                row["id"].as_i64().unwrap_or(0),
                text(row, "name"),
                known("character"),
                known("department"),
                known("job"),
                row["order"].as_i64().unwrap_or(n as i64),
                known("profile_path"),
            ])?;
        }
    }
    db.execute("DELETE FROM credits WHERE tmdb=? AND position=-1", [id])?;
    Ok(())
}
pub fn expire(db: &Connection) -> Result<usize> {
    db.prepare_cached("DELETE FROM collection_info WHERE fetched<=(SELECT cutoff FROM retention_window) OR fetched>(SELECT current_time_s FROM retention_window)")?
        .execute([])?;
    // Requests hold a title and a poster from TMDB.
    db.prepare_cached("DELETE FROM requests WHERE created<=(SELECT cutoff FROM retention_window)")?.execute([])?;
    let count: i64 = db
        .prepare_cached(
            "SELECT (SELECT count(*) FROM stale_details)+(SELECT count(*) FROM stale_list)",
        )?
        .query_row([], |r| r.get(0))?;
    if count == 0 {
        return Ok(0);
    }
    let tx = if db.is_autocommit() {
        Some(db.unchecked_transaction()?)
    } else {
        None
    };
    db.execute_batch(include_str!("expire.sql"))?;
    if let Some(tx) = tx {
        tx.commit()?;
    }
    Ok(count as usize)
}
pub fn cached(db: &Connection, kind: &str, id: i64) -> Result<Value> {
    expire(db)?;
    let body = db
        .query_row(
            "SELECT body FROM metadata WHERE kind=? AND tmdb=?",
            params![kind, id],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    let mut metadata: Value = serde_json::from_str(body.as_deref().unwrap_or("{}"))?;
    if let Some(values) = metadata.get("ratings") {
        let country = preferences::country(db)?;
        if let Some(rating) = values[&country].as_str() {
            metadata["certification"] =
                json!(format!("{} {}", country.to_ascii_uppercase(), rating));
        }
    }
    Ok(metadata)
}
pub fn discover(
    db: &Connection,
    source: &impl Source,
    mode: &str,
    id: i64,
    page: i64,
) -> Result<Value> {
    ensure!((1..=500).contains(&page), "Page out of range");
    let (route, field) = match mode {
        "movie" | "tv" => (format!("{mode}/popular?page={page}"), "results"),
        "trending" => (format!("trending/movie/week?page={page}"), "results"),
        "recommend" if id > 0 => (format!("movie/{id}/recommendations?page={page}"), "results"),
        "list" if id > 0 => (format!("list/{id}?page={page}"), "items"),
        "collection" if id > 0 => (format!("collection/{id}"), "parts"),
        _ => bail!("Choose a supported list or collection"),
    };
    let data = source.get(&route, None)?;
    let mut rows = vec![];
    let mut status=db.prepare_cached("SELECT EXISTS(SELECT 1 FROM refresh_queue WHERE kind=?1 AND tmdb=?2), EXISTS(SELECT 1 FROM exclusions WHERE kind=?1 AND tmdb=?2)")?;
    for item in data[field]
        .as_array()
        .context("No titles in TMDB response")?
    {
        if item["adult"] == true {
            continue;
        }
        let (kind, title, date) = match text(item, "media_type") {
            "tv" => (
                "series",
                text(item, "name").to_owned(),
                text(item, "first_air_date"),
            ),
            "movie" => ("movie", movie_title(item)?, text(item, "release_date")),
            "" if mode == "tv" => (
                "series",
                text(item, "name").to_owned(),
                text(item, "first_air_date"),
            ),
            "" if matches!(mode, "movie" | "collection" | "trending" | "recommend") => {
                ("movie", movie_title(item)?, text(item, "release_date"))
            }
            _ => continue,
        };
        let remote = positive(item, "id")?;
        let (added, excluded) = status.query_row(params![kind, remote], |r| {
            Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?))
        })?;
        rows.push(json!({"kind":kind,"title":title,"air":date,"summary":item["overview"],"poster":item["poster_path"],"id":remote,"added":added,"excluded":excluded,"about":if kind=="movie"{titles::brief(item)}else{Value::Null}}));
    }
    let snapshot = (mode == "collection"
        || data["page"] == page
            && data["total_pages"]
                .as_i64()
                .is_some_and(|p| p >= page && p <= 500))
        && data[field].as_array().is_some_and(|items| {
            items.len() == rows.len()
                && (!items.is_empty() || mode == "collection" || data["item_count"] == 0)
        });
    Ok(
        json!({"snapshot":snapshot,"title":data["name"],"page":page,"pages":data["total_pages"].as_i64().unwrap_or(1).clamp(1,500),"items":rows}),
    )
}
fn add_fields(db: &Connection, v: &Value) -> Result<(i64, Option<String>, bool)> {
    let profile = v
        .get("qualityProfileId")
        .map(|p| p.as_i64().context("Invalid profile"))
        .transpose()?
        .unwrap_or(quality::DEFAULT);
    quality::known(db, profile)?;
    let monitored = v
        .get("monitored")
        .map(|v| v.as_bool().context("Invalid monitoring flag"))
        .transpose()?
        .unwrap_or(true);
    let tag = v.get("tags").map(|ids| tags::chosen(db, ids)).transpose()?;
    Ok((profile, tag, monitored))
}
/// The TMDB ID of a title known by its number at IMDb or TheTVDB.
pub fn elsewhere(source: &impl Source, site: &str, id: &str, tv: bool) -> Result<Option<i64>> {
    let data = source.get(&format!("find/{id}?external_source={site}_id"), None)?;
    Ok(data[if tv { "tv_results" } else { "movie_results" }][0]["id"].as_i64().filter(|n| *n > 0))
}
pub fn add_resource(
    db: &Connection,
    source: &impl Source,
    app: &str,
    version: &str,
    v: &Value,
) -> Result<(Value, u16)> {
    let tv = app == "sonarr";
    let id = match v["tvdbId"].as_i64().filter(|n| tv && *n > 0 && v["tmdbId"].as_i64().unwrap_or(0) == 0) {
        Some(tvdb) => elsewhere(source, "tvdb", &tvdb.to_string(), true)?.context("TMDB does not know this TheTVDB ID")?,
        None => positive(v, "tmdbId")?,
    };
    roots::selected(db, if tv { "series" } else { "movie" }, v)?;
    let (target, _, _) = add_fields(db, v)?;
    let (resource, local) = if tv {
        let request = Show {
            id,
            alias: "",
            target,
            specials: true,
            incremental: false,
        };
        let kind = v["seriesType"].as_str().unwrap_or("standard");
        ensure!(resolve::Kind::read(kind).is_some(), "Unknown series type");
        let local = write_series(db, source, request, Some(v))?.1;
        let name: String = db.query_row(
            "SELECT label FROM api_ids WHERE domain='series' AND id=?",
            [local],
            |r| r.get(0),
        )?;
        resolve::set_kind(db, &name, kind)?;
        ("series", local)
    } else {
        (
            "movie",
            write_movie(db, source, id, target, None, Some(v))?.1,
        )
    };
    let options = &v["addOptions"];
    if !tv && options["monitor"] == "movieAndCollection" {
        collection::follow(db, id, v)?;
    }
    let wanted = if tv { json!({"monitored":true,"seriesId":local}) } else { json!({"ids":[local]}) };
    for (asked, search) in [
        (!tv && options["searchForMovie"] == true, "MoviesSearch"),
        (tv && options["searchForMissingEpisodes"] == true, "MissingEpisodeSearch"),
        (tv && options["searchForCutoffUnmetEpisodes"] == true, "CutoffUnmetEpisodeSearch"),
    ] {
        if asked {
            commands::insert(db, search, "normal", Some(wanted.clone()))?;
        }
    }
    Ok((
        compat::read(db, &format!("/{app}/api/{version}/{resource}/{local}"))?,
        if tv && version == "v3" { 200 } else { 201 },
    ))
}
pub fn lookup_resource(
    db: &Connection,
    source: &impl Source,
    tv: bool,
    route: &str,
    f: &Fields,
) -> Result<Value> {
    let term = f.get("term").map(|s| s.trim()).unwrap_or_default();
    let kind = if tv { "series" } else { "movie" };
    let single = route.ends_with("/tmdb") || route.ends_with("/imdb");
    let query = if route.ends_with("/tmdb") {
        format!(
            "tmdb:{}",
            f.get("tmdbId").context("Provide tmdbId")?.parse::<u64>()?
        )
    } else if route.ends_with("/imdb") {
        let id = f.get("imdbId").context("Provide imdbId")?;
        ensure!(
            id.starts_with("tt")
                && (9..=14).contains(&id.len())
                && id[2..].bytes().all(|b| b.is_ascii_digit()),
            "Invalid IMDb ID"
        );
        format!("tmdb:{}", elsewhere(source, "imdb", id, false)?.context("No matching movie")?)
    } else if let Some((site, id)) = term
        .to_ascii_lowercase()
        .split_once(':')
        .map(|(site, id)| (site.trim_end_matches("id").to_owned(), id.trim().to_owned()))
        .filter(|(site, _)| site == "tmdb" || site == "imdb" || tv && site == "tvdb")
    {
        ensure!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()), "Invalid {site} ID");
        if site == "tmdb" {
            format!("tmdb:{id}")
        } else {
            match elsewhere(source, &site, &id, tv)? {
                Some(tmdb) => format!("tmdb:{tmdb}"),
                None => return Ok(json!([])),
            }
        }
    } else if let Some((site, id)) = address(term, tv)? {
        match if site == "tmdb" { Some(id.parse()?) } else { elsewhere(source, &site, &id, tv)? } {
            Some(tmdb) => format!("tmdb:{tmdb}"),
            None => return Ok(json!([])),
        }
    } else {
        term.to_owned()
    };
    let mut out = Vec::new();
    let mut find=db.prepare_cached(if tv{
    "SELECT a.id FROM shows s JOIN api_ids a ON a.domain='series' AND a.label=s.series WHERE s.tmdb=?"
 }else{
    "SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=?"
 })?;
    let films = titles::Films::load(db, None)?;
    let language = match f.get("language").filter(|_| tv) {
        Some(asked) => {
            let id = asked.parse().ok().and_then(|n| languages::from_app(n, true)).filter(|id| preferences::tmdb_language(*id).is_some());
            Some(id.ok_or_else(|| Status(400, format!("Invalid language: {asked}")))?)
        }
        None => None,
    };
    let shows = series::Shows::load(db, f.get("version").is_some_and(|v| v == "v5"), false)?.speaking(language);
    // TMDB finds nothing by "Sintel 2010", so a year at the end is asked for by itself. It may also be part of the title.
    static DATED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(.*\S)\s+[(\[]?((?:18|19|20)\d\d)[)\]]?$").unwrap());
    let mut found = match DATED.captures(&query) {
        Some(parts) => look(source, kind, &parts[1], Some(&parts[2]), language)?,
        None => vec![],
    };
    if found.is_empty() {
        found = look(source, kind, &query, None, language)?;
    }
    for (row, answer) in &found {
        let id = positive(row, "id")?;
        let date = text(row, "air");
        let year = date
            .get(..4)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let mut title = text(row, "title");
        if !tv && year > 0 {
            title = title.strip_suffix(&format!(" {year}")).unwrap_or(title);
        }
        let mut item = json!({"tmdbId":id,"title":title,"sortTitle":title.to_lowercase(),"year":year,"overview":row["summary"]});
        if let Some(local) = find.query_row([id], |r| r.get::<_, i64>(0)).optional()? {
            item["id"] = json!(local);
        }
        if let Some(iso) = db
            .prepare_cached("SELECT strftime('%Y-%m-%dT00:00:00Z',?)")?
            .query_row([date], |r| r.get::<_, Option<String>>(0))?
        {
            item[if tv { "firstAired" } else { "inCinemas" }] = json!(iso);
        }
        if let Some(poster) = row["poster"]
            .as_str()
            .filter(|s| s.starts_with('/') && !s.contains(".."))
        {
            item["images"] = json!([{"coverType":"poster","remoteUrl":format!("https://image.tmdb.org/t/p/w500{poster}")}]);
        }
        if !tv {
            films.found(answer, &mut item, text(row, "title"), &body(kind, answer))?;
        } else {
            shows.found(answer, &mut item, &body(kind, answer))?;
        }
        out.push(item);
    }
    if single {
        out.pop().context("No matching movie")
    } else {
        Ok(Value::Array(out))
    }
}

// Fetch the provider responses first. The transaction below can only read the staged data.
struct Staged(std::cell::RefCell<HashMap<String, Vec<u8>>>);
fn stage(
    staged: &mut HashMap<String, Vec<u8>>,
    budget: &mut usize,
    key: String,
    item: &Value,
) -> Result<()> {
    ensure!(
        staged.len() < 500,
        "Split large imports into smaller groups"
    );
    let bytes = serde_json::to_vec(item)?;
    *budget = budget
        .checked_sub(bytes.len())
        .context("Metadata exceeds 64 MiB. Split this import.")?;
    ensure!(
        staged.insert(key, bytes).is_none(),
        "Repeated TMDB response path"
    );
    Ok(())
}
impl Source for Staged {
    fn get(&self, path: &str, _query: Option<&str>) -> Result<Value> {
        let raw = self
            .0
            .borrow_mut()
            .remove(path)
            .context("Missing staged TMDB response")?;
        Ok(serde_json::from_slice(&raw)?)
    }
}
pub fn batch(
    db: &mut Connection,
    source: &impl Source,
    app: &str,
    version: &str,
    body: &Value,
) -> Result<Value> {
    batch_after(db, source, app, version, body, |_| Ok(()))
}
/// The same with something to do first, which is undone when a title cannot be added.
pub fn batch_after(
    db: &mut Connection,
    source: &impl Source,
    app: &str,
    version: &str,
    body: &Value,
    first: impl FnOnce(&Connection) -> Result<()>,
) -> Result<Value> {
    let items = body
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 100)
        .context("Choose 1 to 100 titles")?;
    let mut staged = HashMap::new();
    let mut budget = 64 * 1024 * 1024;
    let mut seen = std::collections::HashSet::new();
    let tv = app == "sonarr";
    for v in items {
        let id = positive(v, "tmdbId")?;
        ensure!(seen.insert(id), "Duplicate TMDB ID {id}");
        add_fields(db, v)?;
        roots::selected(db, if tv { "series" } else { "movie" }, v)?;
        series::asked_language(if tv { v } else { &Value::Null })?;
    }
    for v in items {
        let id = positive(v, "tmdbId")?;
        let path = format!("{}/{id}", if tv { "tv" } else { "movie" });
        let language = if tv { series::asked_language(v)? } else { None };
        let data = source.get_in(&path, None, language)?;
        ensure!(positive(&data, "id")? == id, "Unexpected TMDB response");
        if tv {
            for season in data["seasons"].as_array().context("Missing season list")? {
                let number = season["season_number"]
                    .as_u64()
                    .filter(|n| *n <= 999)
                    .context("Invalid season")?;
                ensure!(
                    staged.len() < 500,
                    "Split large imports into smaller groups"
                );
                let key = format!("tv/{id}/season/{number}");
                let season = source.get_in(&key, None, language)?;
                stage(&mut staged, &mut budget, key, &season)?;
            }
        }
        stage(&mut staged, &mut budget, path, &data)?;
    }
    let staged = Staged(std::cell::RefCell::new(staged));
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    first(&tx)?;
    let mut added = vec![];
    for item in items {
        added.push(
            add_resource(&tx, &staged, app, version, item)
                .with_context(|| format!("Could not import TMDB {}", item["tmdbId"]))?
                .0,
        );
    }
    tx.commit()?;
    Ok(Value::Array(added))
}

pub fn add_in_root(
    db: &Connection,
    source: &impl Source,
    tv: bool,
    item: &Value,
    alias: &str,
) -> Result<()> {
    let kind = if tv { "series" } else { "movie" };
    roots::selected(db, kind, item)?;
    let id = positive(item, "tmdbId")?;
    let (target, _, _) = add_fields(db, item)?;
    if tv {
        let request = Show {
            id,
            alias,
            target,
            specials: true,
            incremental: false,
        };
        write_series(db, source, request, Some(item))?;
    } else {
        write_movie(db, source, id, target, None, Some(item))?;
    }
    Ok(())
}
