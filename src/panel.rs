//! What the web page asks of the Radarr and Sonarr parts. It needs only the page's sign-in, and works
//! without an API key and while API writes are off.
use super::*;

/// Settings and providers that are read, created, changed and removed in the same way.
const KEPT: &str = "tag qualityprofile customformat delayprofile releaseprofile autotagging importlist notification downloadclient indexer rootfolder remotepathmapping metadata importlistexclusion";
/// What else the page may call. `#` stands for a number and `*` for a word.
const BOTH: [(&str, &str); 4] = [
    ("GET", "queue queue/status queue/details history blocklist wanted/missing wanted/cutoff calendar release rename manualimport parse language indexerflag qualitydefinition qualitydefinition/limits config/* config/naming/examples tag/detail health diskspace log update command system/status system/task system/backup"),
    ("POST", "release queue/grab/# queue/grab/bulk history/failed/# manualimport command"),
    ("PUT", "config/*/# qualitydefinition/# qualitydefinition/update delayprofile/reorder/#"),
    ("DELETE", "queue/# queue/bulk blocklist/# blocklist/bulk command/#"),
];
const FILMS: [(&str, &str); 4] = [
    ("GET", "movie movie/# movie/#/folder movie/lookup moviefile moviefile/# history/movie alttitle credit extrafile collection collection/# importlist/movie"),
    ("POST", "movie movie/import importlist/movie importlistexclusion/bulk"),
    ("PUT", "movie/# movie/editor moviefile/# moviefile/bulk moviefile/editor collection collection/#"),
    ("DELETE", "movie/# movie/editor moviefile/# moviefile/bulk"),
];
const SERIES: [(&str, &str); 4] = [
    ("GET", "series series/# series/#/folder series/#/season series/lookup episode episode/# episodefile episodefile/# history/series history/episode statistics"),
    ("POST", "series series/import seasonpass"),
    ("PUT", "series/# series/editor series/#/season episode/# episode/monitor episodefile/# episodefile/bulk"),
    ("DELETE", "series/# series/editor episodefile/# episodefile/bulk"),
];
fn allowed(tv: bool, method: &str, path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase());
    if KEPT.split(' ').any(|k| k == parts[0]) {
        let fits = match (method, &parts[1..]) {
            ("GET", [] | ["schema"]) | ("POST", [] | ["test" | "testall"]) | ("PUT" | "DELETE", ["bulk"]) => true,
            ("GET" | "PUT" | "DELETE", [id]) => number(id),
            ("POST", ["action", name]) => name.bytes().all(|b| b.is_ascii_alphanumeric()),
            _ => false,
        };
        if fits {
            return true;
        }
    }
    let own = if tv { &SERIES } else { &FILMS };
    BOTH.iter().chain(own).filter(|(m, _)| *m == method).flat_map(|(_, all)| all.split(' ')).any(|shape| {
        let shape: Vec<&str> = shape.split('/').collect();
        shape.len() == parts.len()
            && shape.iter().zip(&parts).all(|(s, p)| match *s {
                "#" => number(p),
                "*" => word(p),
                s => s == *p,
            })
    })
}
/// The page uses one name for what the two APIs call differently.
fn address(tv: bool, path: &str, query: &str) -> String {
    let (first, rest) = path.split_at(path.find('/').unwrap_or(path.len()));
    let first = match first {
        "notification" if tv => "connection",
        "config" if tv => "settings",
        "importlistexclusion" if !tv => "exclusions",
        same => same,
    };
    let base = if tv { "/sonarr/api/v5/" } else { "/radarr/api/v3/" };
    format!("{base}{first}{rest}{}{query}", if query.is_empty() { "" } else { "?" })
}
/// Addresses of releases may hold the indexer's key.
fn clean(v: &mut Value) {
    match v {
        Value::Array(all) => all.iter_mut().for_each(clean),
        Value::Object(fields) => {
            fields.retain(|key, _| !matches!(key.as_str(), "downloadUrl" | "magnetUrl" | "guid"));
            fields.values_mut().for_each(clean);
        }
        _ => {}
    }
}
/// The page names a found release by its number.
fn chosen(db: &Connection, tv: bool, body: &mut Value) -> Result<()> {
    use rusqlite::OptionalExtension;
    let (source, url) = db
        .query_row(
            "SELECT source_id,url FROM release_cache WHERE id=? AND domain=?",
            params![body["id"].as_i64(), if tv { "sonarr" } else { "radarr" }],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        .context("Couldn't find requested release in cache, try searching again")?;
    body["indexerId"] = json!(source);
    body["guid"] = json!(url);
    Ok(())
}
/// One call to one part. The type is `movie` or `series`.
pub fn call(db: &mut Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    let tv = show(get("kind"))?;
    let (method, path) = (get("method"), get("path"));
    ensure!(allowed(tv, method, path), "The page may not call {method} {path}");
    let url = address(tv, path, get("query"));
    let mut value = if method == "GET" {
        compat::read(db, &url)?
    } else {
        let mut data = vec![];
        if !get("body").is_empty() {
            let mut body: Value = serde_json::from_str(get("body"))?;
            languages::inward(&mut body, tv)?;
            if path == "release" {
                chosen(db, tv, &mut body)?;
            }
            data = body.to_string().into_bytes();
        }
        let method = match method {
            "POST" => Method::Post,
            "PUT" => Method::Put,
            _ => Method::Delete,
        };
        integration::write(db, &method, &url, &data)?.0
    };
    value = languages::outward(value, tv);
    clean(&mut value);
    Ok(value)
}

/// How each part names a column that a joined list is sorted by. A part without a name doesn't know it.
fn column(list: &str, key: &str) -> Option<(Option<&'static str>, Option<&'static str>)> {
    let both = |name| Some((Some(name), Some(name)));
    let (films, series) = (|name| Some((Some(name), None)), |name| Some((None, Some(name))));
    match (list, key) {
        ("queue", "title") => Some((Some("movies.sortTitle"), Some("series.sortTitle"))),
        (_, "title") => Some((Some("movieMetadata.sortTitle"), Some("series.sortTitle"))),
        ("queue", "year") => films("year"),
        ("queue", "episode") => series("episode"),
        ("queue", "episodeTitle") => series("episodes.title"),
        ("queue", "airDate") => series("episodes.airDateUtc"),
        ("queue", "sourceTitle") => both("title"),
        ("queue", "timeLeft") => both("timeleft"),
        ("queue", "status") => both("status"),
        ("queue", "protocol") => both("protocol"),
        ("queue", "downloadClient") => both("downloadClient"),
        ("queue", "size") => both("size"),
        ("queue", "estimatedCompletionTime") => both("estimatedCompletionTime"),
        ("queue", "added") => both("added"),
        ("queue", "progress") => both("progress"),
        ("queue" | "blocklist", "indexer") => both("indexer"),
        ("queue" | "history" | "blocklist", "quality") => both("quality"),
        ("queue" | "history" | "blocklist", "languages") => both("languages"),
        ("history" | "blocklist", "date") => both("date"),
        ("blocklist", "sourceTitle") => both("sourceTitle"),
        ("missing" | "cutoff", "year") => films("movieMetadata.year"),
        ("missing" | "cutoff", "inCinemas") => films("movieMetadata.inCinemas"),
        ("missing" | "cutoff", "digitalRelease") => films("movieMetadata.digitalRelease"),
        ("missing" | "cutoff", "physicalRelease") => films("movieMetadata.physicalRelease"),
        ("cutoff", "quality") => both("quality"),
        ("missing" | "cutoff", "airDate") => series("episodes.airDateUtc"),
        ("missing" | "cutoff", "lastSearched") => Some((Some("movies.lastSearchTime"), Some("episodes.lastSearchTime"))),
        _ => None,
    }
}
/// The filters of a joined list in the words and numbers of one part, or nothing when they leave none of its rows.
fn filtered(list: &str, tv: bool, filters: &Value) -> Result<Option<Vec<(&'static str, String)>>> {
    let mut out = vec![];
    for (key, value) in filters.as_object().into_iter().flatten() {
        if list == "queue" && key == "known" {
            continue;
        }
        if matches!(list, "missing" | "cutoff") && matches!(key.as_str(), "monitored" | "specials") {
            // A filter of the person's own has its values in a list.
            let on = value.as_bool().or(value[0].as_bool()).with_context(|| format!("Expected {key} flag"))?;
            out.push((if key == "monitored" { "monitored" } else { "includeSpecials" }, on.to_string()));
            continue;
        }
        let all = value.as_array().with_context(|| format!("Unknown filter {key}"))?;
        if all.is_empty() {
            continue;
        }
        let texts = || all.iter().map(|v| v.as_str().map(str::to_owned).with_context(|| format!("Invalid filter {key}"))).collect::<Result<Vec<_>>>();
        let numbers = || all.iter().map(|v| v.as_i64().with_context(|| format!("Invalid filter {key}"))).collect::<Result<Vec<_>>>();
        let (name, wanted): (_, Vec<String>) = match (list, key.as_str()) {
            (_, "titles") => {
                let mut own = vec![];
                for text in texts()? {
                    let (kind, id) = text.split_once(':').context("Invalid filter titles")?;
                    if show(kind)? == tv {
                        own.push(id.parse::<i64>()?.to_string());
                    }
                }
                (if tv { "seriesIds" } else { "movieIds" }, own)
            }
            ("history", "event") => {
                let names = texts()?.into_iter().map(|text| {
                    Ok(match text.as_str() {
                        "grabbed" => "grabbed",
                        "imported" => "downloadFolderImported",
                        "failed" => "downloadFailed",
                        "deleted" if tv => "episodeFileDeleted",
                        "deleted" => "movieFileDeleted",
                        "renamed" if tv => "episodeFileRenamed",
                        "renamed" => "movieFileRenamed",
                        "ignored" => "downloadIgnored",
                        _ => bail!("Unknown event type"),
                    }
                    .to_owned())
                });
                ("eventType", names.collect::<Result<_>>()?)
            }
            ("queue" | "history", "quality") => {
                let known = numbers()?.into_iter().filter_map(|id| if tv { grade::tv_id(id) } else { Some(id) });
                ("quality", known.map(|id| id.to_string()).collect())
            }
            ("queue" | "history", "languages") => {
                let known = numbers()?.into_iter().filter_map(|id| languages::to_app(id, tv));
                ("languages", known.map(|id| id.to_string()).collect())
            }
            ("missing" | "cutoff", "profiles") => ("qualityProfileIds", numbers()?.iter().map(ToString::to_string).collect()),
            ("missing" | "cutoff", "tags") => (if tv { "seriesTags" } else { "movieTags" }, numbers()?.iter().map(ToString::to_string).collect()),
            // Films have no such type.
            ("missing" | "cutoff", "seriesType") => ("seriesType", if tv { texts()? } else { vec![] }),
            ("cutoff", "quality") => {
                let known = numbers()?.into_iter().filter_map(|id| if tv { grade::tv_id(id) } else { Some(id) });
                ("quality", known.map(|id| id.to_string()).collect())
            }
            ("queue", "protocol") => ("protocol", texts()?),
            ("blocklist", "protocol") => ("protocols", texts()?),
            ("queue", "status") => ("status", texts()?),
            _ => bail!("Unknown filter {key}"),
        };
        if wanted.is_empty() {
            return Ok(None);
        }
        out.push((name, wanted.join(",")));
    }
    Ok(Some(out))
}
fn show(kind: &str) -> Result<bool> {
    match kind {
        "movie" => Ok(false),
        "series" => Ok(true),
        _ => bail!("Choose movies or series"),
    }
}
/// The rows of one part, read a page at a time as they are needed.
struct Side<'a> {
    db: &'a Connection,
    url: String,
    size: usize,
    /// Whether this part knows the column that the list is sorted by.
    sorted: bool,
    total: usize,
    pages: std::collections::HashMap<usize, Vec<Value>>,
}
impl Side<'_> {
    fn load(&mut self, page: usize) -> Result<()> {
        if !self.pages.contains_key(&page) {
            let mut got = compat::ranked(self.db, &format!("{}&page={}&pageSize={}", self.url, page + 1, self.size))?;
            if page == 0 {
                self.total = got["totalRecords"].as_u64().unwrap_or(0) as usize;
            }
            self.pages.insert(page, got["records"].as_array_mut().map(std::mem::take).unwrap_or_default());
        }
        Ok(())
    }
    fn row(&mut self, n: usize) -> Result<&Value> {
        self.load(n / self.size)?;
        self.pages[&(n / self.size)].get(n % self.size).context("The list has changed. Refresh it.")
    }
    /// What this row is sorted by.
    fn order(&mut self, n: usize) -> Result<Option<Value>> {
        let sorted = self.sorted;
        Ok(Some(self.row(n)?["order"].clone()).filter(|_| sorted))
    }
}
/// Whether the film stands before the episode. One of a kind that doesn't know the column comes last.
fn first(film: &Option<Value>, episode: &Option<Value>, down: bool) -> bool {
    match (film, episode) {
        (Some(a), Some(b)) => {
            let order = history::compare(a, b);
            (if down { order.reverse() } else { order }).is_le()
        }
        (film, _) => film.is_some(),
    }
}
/// A list that both parts have, as one: filtered, sorted and paged together. Every row has its type.
pub fn join(db: &Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    let list = get("list");
    let (path, usual) = match list {
        "queue" => ("queue", "timeLeft"),
        "history" => ("history", "date"),
        "blocklist" => ("blocklist", "date"),
        "missing" => ("wanted/missing", "title"),
        "cutoff" => ("wanted/cutoff", "title"),
        _ => bail!("Unknown list"),
    };
    let key = if get("sort").is_empty() { usual } else { get("sort") };
    let down = match get("down") {
        "" => key == "date",
        text => text == "1",
    };
    let size = get("size").parse::<usize>().unwrap_or(20).clamp(1, 1000);
    let names = column(list, key).with_context(|| format!("This list can't be sorted by {key}"))?;
    let filters: Value = if get("filters").is_empty() { Value::Null } else { serde_json::from_str(get("filters"))? };
    if !get("kind").is_empty() {
        show(get("kind"))?;
    }
    let mut sides = vec![];
    for (tv, name) in [(false, names.0), (true, names.1)] {
        let kind = if tv { "series" } else { "movie" };
        let mut side = Side { db, url: String::new(), size, sorted: name.is_some(), total: 0, pages: Default::default() };
        if let Some(own) = filtered(list, tv, &filters)?.filter(|_| get("kind").is_empty() || get("kind") == kind) {
            let mut query = form_urlencoded::Serializer::new(String::new());
            for part in ["includeMovie", "includeSeries", "includeEpisode", "includeEpisodeFile"] {
                query.append_pair(part, "true");
            }
            query.append_pair("sortDirection", if down { "descending" } else { "ascending" });
            if let Some(name) = name {
                query.append_pair("sortKey", name);
            }
            for (key, value) in own {
                query.append_pair(key, &value);
            }
            // What belongs to no title stands among the films, but only while everything shows.
            if matches!(list, "queue" | "history" | "blocklist") && !tv && get("kind").is_empty() && filters["known"] != json!(true) {
                query.append_pair(queue::NAMELESS, "1");
            }
            side.url = address(tv, path, &query.finish());
            side.load(0)?;
        }
        sides.push(side);
    }
    let [films, series] = sides.as_mut_slice() else { bail!("Invalid list") };
    let total = films.total + series.total;
    let page = get("page").parse::<usize>().unwrap_or(1).clamp(1, total.div_ceil(size).max(1));
    // How many of the rows before this page are films. Both parts are sorted, so halving finds it.
    let skip = (page - 1) * size;
    let (mut low, mut high) = (skip.saturating_sub(series.total), skip.min(films.total));
    while low < high {
        let middle = (low + high) / 2;
        if first(&films.order(middle)?, &series.order(skip - middle - 1)?, down) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let (mut film, mut episode) = (low, skip - low);
    let mut records = vec![];
    while records.len() < size && film + episode < total {
        let tv = if film == films.total {
            true
        } else if episode == series.total {
            false
        } else {
            !first(&films.order(film)?, &series.order(episode)?, down)
        };
        let (side, at) = if tv { (&mut *series, &mut episode) } else { (&mut *films, &mut film) };
        let mut row = side.row(*at)?.clone();
        *at += 1;
        if list == "blocklist" {
            about(db, tv, &mut row)?;
        }
        if list == "queue" {
            own_facts(db, &mut row)?;
        }
        // A client without a name of its own goes by that of its application.
        for key in ["/downloadClient", "/data/downloadClient"] {
            if let Some(name) = row.pointer_mut(key)
                && let Some(client) = name.as_str().filter(|c| clients::kind(c).is_ok())
            {
                *name = json!(clients::label(db, client)?);
            }
        }
        if matches!(list, "history" | "blocklist") {
            row["job"] = db.prepare_cached("SELECT job FROM job_history WHERE id=?")?.query_row([row["id"].as_i64()], |r| r.get::<_, Option<i64>>(0))?.into();
        }
        let nameless = matches!(list, "queue" | "history" | "blocklist") && !tv && row["movieId"].is_null();
        row = languages::outward(row, tv);
        clean(&mut row);
        // A download has seasons of its own.
        if list != "queue" {
            slim(&mut row);
        }
        for part in ["movie", "series"] {
            slim(&mut row[part]);
        }
        let all = row.as_object_mut().context("Invalid row")?;
        all.retain(|key, v| key != "order" && !v.is_null());
        all.insert("kind".into(), json!(if nameless { "other" } else if tv { "series" } else { "movie" }));
        records.push(row);
    }
    Ok(json!({"page":page,"pageSize":size,"totalRecords":total,"movies":films.total,"series":series.total,"sortKey":key,"sortDirection":if down{"descending"}else{"ascending"},"records":records}))
}
/// What only Slayarr knows about a download: its own number, whether it was sent, and whether it hangs.
fn own_facts(db: &Connection, row: &mut Value) -> Result<()> {
    let job = queue::job_of(db, row["id"].as_i64().context("Invalid queue entry")?)?;
    if job > 0 {
        row["job"] = json!(job);
        let (state, sent, hung) = db.prepare_cached("SELECT state,EXISTS(SELECT 1 FROM transfers WHERE job=jobs.id),EXISTS(SELECT 1 FROM download_watch WHERE job=jobs.id AND hung>0 AND jobs.state='Queued') FROM jobs WHERE id=?")?.query_row([job], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, bool>(2)?)))?;
        (row["state"], row["sent"], row["hung"]) = (json!(state), json!(sent), json!(hung));
    }
    Ok(())
}
/// The title of a blocked release, which the APIs leave out.
fn about(db: &Connection, tv: bool, row: &mut Value) -> Result<()> {
    if tv {
        row["series"] = compat::read(db, &address(tv, &format!("series/{}", row["seriesId"]), ""))?;
        let ids = row["episodeIds"].as_array().into_iter().flatten().map(ToString::to_string).collect::<Vec<_>>().join(",");
        row["episodes"] = compat::read(db, &address(tv, "episode", &format!("episodeIds={ids}")))?;
    } else if row["movieId"].is_i64() {
        row["movie"] = compat::read(db, &address(tv, &format!("movie/{}", row["movieId"]), ""))?;
    }
    Ok(())
}
/// Leaves out what no list shows and is most of the answer.
fn slim(title: &mut Value) {
    if let Some(all) = title.as_object_mut() {
        for key in ["alternateTitles", "translations", "overview", "images", "seasons"] {
            all.remove(key);
        }
    }
}
/// One action on a selection of both types. Each part does its own share, and one that fails is named.
pub fn act(db: &mut Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    // Clearing needs no selection, only the type that is shown.
    if get("action") == "blocklist-clear" {
        let kind = get("kind");
        let done = if kind.is_empty() { vec!["movie", "series"] } else { vec![kind] };
        for kind in &done {
            queue::clear(db, show(kind)?)?;
        }
        if kind.is_empty() {
            let rest = db.prepare("SELECT id FROM jobs WHERE state='Blocked' AND media_id IS NULL")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
            for job in rest {
                queue::ui(db, job, "unblock")?;
            }
        }
        return Ok(json!({"done":done,"failed":[],"problem":""}));
    }
    if get("action") == "wanted-search-all" {
        return search_shown(db, f);
    }
    let items: Value = serde_json::from_str(get("items")).context("Select at least one row")?;
    let mut chosen = [vec![], vec![], vec![]];
    for item in items.as_array().into_iter().flatten() {
        let part = match item["kind"].as_str().unwrap_or_default() {
            "other" => 2,
            kind => show(kind)? as usize,
        };
        chosen[part].push(item["id"].as_i64().context("Expected numeric ID")?);
    }
    ensure!(chosen.iter().any(|ids| !ids.is_empty()), "Select at least one row");
    let (mut done, mut failed, mut problems) = (vec![], vec![], vec![]);
    for ((kind, name), ids) in [("movie", "Movies"), ("series", "Series"), ("other", "Without a title")].into_iter().zip(&chosen).filter(|(_, ids)| !ids.is_empty()) {
        match share(db, get("action"), kind, ids, f) {
            Ok(()) => done.push(kind),
            Err(e) => {
                problems.push(format!("{name}: {e}"));
                failed.push(json!({"kind":kind,"error":e.to_string()}));
            }
        }
    }
    let problem = problems.join(". ");
    ensure!(!done.is_empty(), "{problem}");
    Ok(json!({"done":done,"failed":failed,"problem":problem}))
}
/// Searches for everything that a list of wanted titles shows, on all its pages.
fn search_shown(db: &mut Connection, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    let (list, kind) = (get("list"), get("kind"));
    ensure!(matches!(list, "missing" | "cutoff"), "Unknown list");
    let filters: Value = if get("filters").is_empty() { json!({}) } else { serde_json::from_str(get("filters"))? };
    let mut done = vec![];
    if kind.is_empty() || !show(kind)? {
        let plain = filters.as_object().is_some_and(|all| all.iter().all(|(key, v)| key == "specials" || key == "monitored" && *v == json!(true)));
        let mut body = json!({"name":if list == "missing" { "MissingMoviesSearch" } else { "CutoffUnmetMoviesSearch" }});
        if !plain {
            // Radarr's command knows no filters, so the films are named.
            let mut ids = vec![];
            for page in 1.. {
                let part = [("list", list), ("kind", "movie"), ("size", "1000"), ("filters", get("filters")), ("page", &page.to_string())].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
                let got = join(db, &part)?;
                ids.extend(got["records"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_i64()));
                if got["totalRecords"].as_u64().unwrap_or(0) <= page * 1000 {
                    break;
                }
            }
            body = json!({"name":"MoviesSearch","movieIds":ids});
        }
        if body["movieIds"].as_array().is_none_or(|ids| !ids.is_empty()) {
            integration::write(db, &Method::Post, &address(false, "command", ""), body.to_string().as_bytes())?;
            done.push("movie");
        }
    }
    if (kind.is_empty() || show(kind)?)
        && let Some(own) = filtered(list, true, &filters)?
    {
        let mut body = json!({"name":if list == "missing" { "MissingEpisodeSearch" } else { "CutoffUnmetEpisodeSearch" }});
        for (key, value) in own {
            match key {
                "monitored" => body[key] = json!(value == "true"),
                "includeSpecials" => (),
                "seriesType" => body[key] = value.split(',').collect(),
                _ => body[key] = value.split(',').map(str::parse::<i64>).collect::<std::result::Result<Vec<_>, _>>()?.into(),
            }
        }
        integration::write(db, &Method::Post, &address(true, "command", ""), body.to_string().as_bytes())?;
        done.push("series");
    }
    Ok(json!({"done":done,"failed":[],"problem":""}))
}
fn share(db: &mut Connection, action: &str, kind: &str, ids: &[i64], f: &Fields) -> Result<()> {
    let tv = kind == "series";
    let option = |key: &str, usual: &'static str, known: &[&str]| -> Result<String> {
        let value = f.get(key).map(String::as_str).filter(|v| !v.is_empty()).unwrap_or(usual);
        ensure!(known.contains(&value), "Unknown choice for {key}");
        Ok(value.to_owned())
    };
    let mut query = String::new();
    let some = json!({"ids":ids});
    if kind == "other" && action == "blocklist-remove" {
        for id in ids {
            let job = db.query_row("SELECT job FROM job_history WHERE id=?", [id], |r| r.get(0))?;
            queue::ui(db, job, "unblock")?;
        }
        return Ok(());
    }
    ensure!(kind != "other" || action == "queue-remove", "These belong to no title");
    let (method, path, body) = match action {
        "queue-remove" => {
            let how = option("removalMethod", "removeFromClient", &["removeFromClient", "changeCategory", "ignore"])?;
            let block = option("blocklistMethod", "doNotBlocklist", &["doNotBlocklist", "blocklistAndSearch", "blocklistOnly"])?;
            if kind == "other" {
                return queue::remove_nameless(db, ids, &how, block != "doNotBlocklist");
            }
            query = if tv {
                format!("removalMethod={how}&blocklistMethod={block}")
            } else {
                format!("removeFromClient={}&changeCategory={}&blocklist={}&skipRedownload={}", how == "removeFromClient", how == "changeCategory", block != "doNotBlocklist", block == "blocklistOnly")
            };
            (Method::Delete, "queue/bulk", some)
        }
        "queue-grab" => (Method::Post, "queue/grab/bulk", some),
        "blocklist-remove" => (Method::Delete, "blocklist/bulk", some),
        "history-failed" => {
            for id in ids {
                integration::write(db, &Method::Post, &address(tv, &format!("history/failed/{id}"), ""), b"")?;
            }
            return Ok(());
        }
        "wanted-search" if tv => (Method::Post, "command", json!({"name":"EpisodeSearch","episodeIds":ids})),
        "wanted-search" => (Method::Post, "command", json!({"name":"MoviesSearch","movieIds":ids})),
        "wanted-monitor" | "wanted-unmonitor" => {
            let on = action == "wanted-monitor";
            if tv {
                (Method::Put, "episode/monitor", json!({"episodeIds":ids,"monitored":on}))
            } else {
                (Method::Put, "movie/editor", json!({"movieIds":ids,"monitored":on}))
            }
        }
        _ => bail!("Unknown action"),
    };
    integration::write(db, &method, &address(tv, path, &query), body.to_string().as_bytes())?;
    Ok(())
}

/// Custom filters of lists with films and series belong to Slayarr. Neither API shows or changes them.
pub const OWN: &str = "page";
pub fn filters(db: &Connection, list: &str) -> Result<Value> {
    let rows = db
        .prepare_cached("SELECT id,label,body FROM custom_filters WHERE app=? AND type=? ORDER BY id")?
        .query_map([OWN, list], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(|(id, label, body)| Ok(json!({"id":id,"type":list,"label":label,"filters":serde_json::from_str::<Value>(&body)?}))).collect()
}
/// Saves or removes one of them.
pub fn filter(db: &Connection, list: &str, remove: bool, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map_or("", |s| s.trim());
    let id = if get("id").is_empty() { None } else { Some(get("id").parse::<i64>()?) };
    if remove {
        ensure!(db.execute("DELETE FROM custom_filters WHERE id=? AND app=? AND type=?", params![id, OWN, list])? == 1, "Filter not found");
        return Ok(json!({}));
    }
    ensure!(!get("label").is_empty(), "Enter a name for the filter");
    let terms: Value = serde_json::from_str(get("filters"))?;
    ensure!(terms.as_array().is_some_and(|all| all.iter().all(Value::is_object)), "Expected filter terms");
    if let Some(id) = id {
        let changed = db.execute("UPDATE custom_filters SET label=?,body=? WHERE id=? AND app=? AND type=?", params![get("label"), terms.to_string(), id, OWN, list])?;
        ensure!(changed == 1, "Filter not found");
        return Ok(json!({"id":id}));
    }
    db.execute("INSERT INTO custom_filters(app,type,label,body) VALUES(?,?,?,?)", params![OWN, list, get("label"), terms.to_string()])?;
    Ok(json!({"id":db.last_insert_rowid()}))
}
/// What the page needs to know to offer the filters of a joined list. Languages have Slayarr's own numbers.
pub fn options(db: &Connection, list: &str) -> Result<Value> {
    let mut spoken = vec![(languages::UNKNOWN, "Unknown".to_owned())];
    spoken.extend(languages::names());
    let mut kept = filters(db, list)?;
    // The filters of a search belong to the application that searches, and those of Discover to Radarr.
    let (app, purpose) = overview::filters_of(list)?;
    if app != OWN {
        kept = compat::read(db, &format!("/{app}/api/v3/customfilter"))?;
        if let Some(rows) = kept.as_array_mut() {
            rows.retain(|f| f["type"] == purpose);
        }
    }
    Ok(json!({"filters":kept,"languages":spoken}))
}
