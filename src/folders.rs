//! The folder of each film, series and season, and the patterns that name new ones.
//! A title keeps the folder it was given, so changing a pattern never splits a title in two.
use super::*;
use rusqlite::OptionalExtension;
use std::path::{Path, PathBuf};
use tokens::{Facts, Style, finish, safe, tokens};

pub const PATTERNS: [(&str, &str); 4] = [
    ("movie_folder", "{Movie Title} ({Release Year})"),
    ("series_folder", "{Series Title}"),
    ("season_folder", "Season {season}"),
    ("specials_folder", "Specials"),
];
pub fn pattern(db: &Connection, name: &str) -> Result<String> {
    let own = catalog::option(db, name)?;
    if !own.is_empty() {
        return Ok(own);
    }
    let (_, usual) = PATTERNS
        .iter()
        .find(|(key, _)| *key == name)
        .context("Unknown folder pattern")?;
    Ok((*usual).to_owned())
}
pub fn store_pattern(db: &Connection, name: &str, value: &str) -> Result<()> {
    let value = value.trim();
    ensure!(!value.is_empty(), "A folder format cannot be empty");
    ensure!(
        value.len() <= 400 && !value.chars().any(char::is_control),
        "Contains illegal characters"
    );
    let found = tokens(value, name != "movie_folder");
    let titled = |kind: &str| {
        found.iter().any(|t| {
            t.starts_with(kind)
                && t.contains("title")
                && !t.ends_with("firstcharacter")
        })
    };
    match name {
        "movie_folder" => {
            ensure!(titled("movie"), "Must contain movie title");
            ensure!(
                !found.iter().any(|t| ["original", "quality", "mediainfo", "edition"]
                    .iter()
                    .any(|p| t.starts_with(p))
                    || t == "releasegroup"),
                "Must not contain deprecated tokens derived from file properties"
            );
        }
        "series_folder" => ensure!(titled("series"), "Must contain series title"),
        "season_folder" => ensure!(
            found.iter().any(|t| t == "season"),
            "Must contain season number"
        ),
        _ => (),
    }
    db.execute(
        "INSERT OR REPLACE INTO options(name,value) VALUES(?,?)",
        [name, value],
    )?;
    Ok(())
}
/// Patterns saved in Radarr's and Sonarr's own field names.
pub const FIELDS: [(bool, &str, &str); 4] = [
    (false, "movieFolderFormat", "movie_folder"),
    (true, "seriesFolderFormat", "series_folder"),
    (true, "seasonFolderFormat", "season_folder"),
    (true, "specialsFolderFormat", "specials_folder"),
];
pub fn option_name(field: &str) -> Option<&'static str> {
    FIELDS
        .iter()
        .find(|(_, name, _)| *name == field)
        .map(|(_, _, option)| *option)
}

/// The folder of a film or series. A pattern may put it inside further folders.
fn title_name(db: &Connection, facts: &Facts) -> Result<String> {
    let mut parts = vec![];
    let name = if facts.tv { "series_folder" } else { "movie_folder" };
    for part in pattern(db, name)?.split(['/', '\\']) {
        let name = finish(&facts.render(part))?;
        if !name.is_empty() {
            parts.push(name);
        }
    }
    ensure!(!parts.is_empty(), "The folder format gives no name");
    Ok(parts.join("/"))
}
fn season_name(db: &Connection, facts: &Facts) -> Result<String> {
    let format = pattern(
        db,
        if facts.season == Some(0) {
            "specials_folder"
        } else {
            "season_folder"
        },
    )?;
    let name = finish(&safe(&facts.render(&format), &Style::default()))?;
    Ok(name.trim_matches([' ', '.', '-', '_']).to_owned())
}
/// "Title 2010" as its title and year.
pub fn dated(title: &str) -> (&str, &str) {
    title
        .rsplit_once(' ')
        .filter(|(_, y)| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or((title, ""))
}
pub fn film_facts(db: &Connection, mid: Option<i64>, title: &str) -> Result<Facts> {
    let (name, year) = dated(title);
    let mut facts = Facts {
        style: naming::style(db, false)?,
        title: name.to_owned(),
        year: year.to_owned(),
        ..Facts::default()
    };
    let found = db
        .prepare_cached("SELECT d.external_id,coalesce(t.body,'{}'),substr(m.air,1,4) FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' LEFT JOIN metadata t ON t.kind='movie' AND t.tmdb=d.external_id WHERE m.id=?")?
        .query_row([mid], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .optional()?;
    if let Some((tmdb, body, released)) = found {
        let body: Value = serde_json::from_str(&body)?;
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        if facts.year.is_empty() {
            facts.year = released;
        }
        facts.tmdb = tmdb.map(|n| n.to_string()).unwrap_or_default();
        facts.imdb = text(&body["imdb"]);
        facts.original = text(&body["original"]);
        facts.titles = body["names"].as_object().cloned().unwrap_or_default();
        facts.collection = text(&body["collection"]["name"]);
        facts.certification = text(&body["ratings"][preferences::country(db)?.as_str()]);
    }
    Ok(facts)
}
pub fn series_facts(db: &Connection, series: &str) -> Result<Facts> {
    let show = db
        .prepare_cached("SELECT s.tmdb,substr(s.premiered,1,4),coalesce(json_extract(t.body,'$.imdb'),''),coalesce(json_extract(t.body,'$.tvdb'),''),coalesce(json_extract(t.body,'$.names'),'{}') FROM shows s LEFT JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb WHERE s.series=?")?
        .query_row([series], |r| {
            Ok((r.get::<_, i64>(0)?.to_string(), r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, rusqlite::types::Value>(3)?, r.get::<_, String>(4)?))
        })
        .optional()?;
    let (tmdb, year, imdb, tvdb, titles) = show.map_or_else(Default::default, |(tmdb, year, imdb, tvdb, titles)| {
        let tvdb = match tvdb {
            rusqlite::types::Value::Integer(n) => n.to_string(),
            _ => String::new(),
        };
        (tmdb, year, imdb, tvdb, titles)
    });
    Ok(Facts {
        tv: true,
        style: naming::style(db, true)?,
        title: series.to_owned(),
        year,
        tmdb,
        imdb,
        tvdb,
        titles: serde_json::from_str(&titles).unwrap_or_default(),
        ..Facts::default()
    })
}
/// The folder a film would get that is not in the library.
pub fn unlisted_film(db: &Connection, title: &str, tmdb: Option<i64>) -> Result<Option<String>> {
    let facts = Facts { tmdb: tmdb.map(|n| n.to_string()).unwrap_or_default(), ..film_facts(db, None, title)? };
    Ok(title_name(db, &facts).ok())
}
/// The folder a series would get that is not in the library.
pub fn unlisted_series(db: &Connection, title: &str, premiered: &str, tmdb: Option<i64>, body: &Value) -> Result<Option<String>> {
    let facts = Facts {
        tv: true,
        style: naming::style(db, true)?,
        title: title.to_owned(),
        year: premiered.get(..4).unwrap_or_default().to_owned(),
        tmdb: tmdb.map(|n| n.to_string()).unwrap_or_default(),
        imdb: body["imdb"].as_str().unwrap_or_default().to_owned(),
        tvdb: body["tvdb"].as_i64().map(|n| n.to_string()).unwrap_or_default(),
        ..Facts::default()
    };
    Ok(title_name(db, &facts).ok())
}
/// The name a new folder would get, without the root above it.
pub fn new_film(db: &Connection, mid: Option<i64>, title: &str) -> Result<String> {
    title_name(db, &film_facts(db, mid, title)?)
}
pub fn new_series(db: &Connection, series: &str) -> Result<String> {
    title_name(db, &series_facts(db, series)?)
}
/// A made-up title for the examples.
pub fn sample(db: &Connection, tv: bool) -> Result<Facts> {
    Ok(Facts {
        tv,
        style: naming::style(db, tv)?,
        title: if tv { "The Fjord's End!" } else { "The Weather: Summer Rain" }.into(),
        year: "2025".into(),
        original: "Sommerregen".into(),
        collection: "The Weather Collection".into(),
        certification: "PG".into(),
        imdb: "tt0000001".into(),
        tmdb: "1".into(),
        tvdb: "2".into(),
        ..Facts::default()
    })
}
pub fn examples(db: &Connection, tv: bool) -> Result<Value> {
    let facts = |season| -> Result<Facts> { Ok(Facts { season, ..sample(db, tv)? }) };
    Ok(if tv {
        json!({"seriesFolderExample":title_name(db,&facts(None)?).ok(),"seasonFolderExample":season_name(db,&facts(Some(1))?).ok(),"specialsFolderExample":season_name(db,&facts(Some(0))?).ok()})
    } else {
        json!({"movieFolderExample":title_name(db,&facts(None)?).ok()})
    })
}
fn text(path: &Path) -> Result<String> {
    Ok(path
        .to_str()
        .context("Unsupported folder name")?
        .replace('\\', "/"))
}
/// Every folder that holds titles rather than being one.
fn roots(db: &Connection, base: &Path) -> Result<Vec<PathBuf>> {
    let mut found = vec![base.to_owned(), base.join("Movies"), base.join("Series")];
    let mut st = db.prepare_cached("SELECT path FROM managed_roots")?;
    for path in st.query_map([], |r| r.get::<_, String>(0))? {
        found.push(PathBuf::from(path?));
    }
    Ok(found)
}
/// The nearest root above a folder.
pub fn root_of(db: &Connection, base: &Path, folder: &Path) -> Result<PathBuf> {
    let all = roots(db, base)?;
    Ok(all
        .into_iter()
        .filter(|root| folder.starts_with(root) && folder != root)
        .max_by_key(|root| root.components().count())
        .unwrap_or_else(|| base.to_owned()))
}
/// '0' is the character after '/', so this range covers everything inside the folder.
fn inside(folder: &Path) -> Result<[String; 2]> {
    let name = text(folder)?;
    Ok([format!("{name}/"), format!("{name}0")])
}
fn stored(db: &Connection, sql: &str, by: &dyn rusqlite::ToSql, base: &Path) -> Result<Option<PathBuf>> {
    Ok(db
        .prepare_cached(sql)?
        .query_row([by], |r| r.get::<_, Option<String>>(0))
        .optional()?
        .flatten()
        .map(PathBuf::from)
        .filter(|p| p.starts_with(base)))
}
/// The root a title goes to: the chosen one, or the default of its library.
fn home_root(db: &Connection, base: &Path, mid: Option<i64>, series: Option<&str>) -> Result<PathBuf> {
    if let Some(root) = roots::destination(db, base, mid, series)? {
        return Ok(root);
    }
    let kind = if series.is_some() { "series" } else { "movie" };
    Ok(if base == Path::new("media") { roots::default(db, kind)? } else { base.join(if series.is_some() { "Series" } else { "Movies" }) })
}
const FILM: &str = "SELECT folder FROM films WHERE media_id=?";
const SERIES: &str = "SELECT path FROM series_folders WHERE series=?";
/// Where a film lives: its own folder, the one its file is already alone in, or a new one.
pub fn film(db: &Connection, base: &Path, mid: Option<i64>, title: &str) -> Result<PathBuf> {
    if let Some(mid) = mid {
        if let Some(own) = stored(db, FILM, &mid, base)? {
            return Ok(own);
        }
        let file = stored(db, "SELECT path FROM media WHERE id=?", &mid, base)?;
        if let Some(folder) = file.as_deref().and_then(Path::parent)
            && !roots(db, base)?.iter().any(|root| root == folder)
        {
            let [from, to] = inside(folder)?;
            if !db
                .prepare_cached("SELECT 1 FROM media WHERE path>=? AND path<? AND id<>?")?
                .exists(params![from, to, mid])?
            {
                return Ok(folder.to_owned());
            }
        }
    }
    let root = home_root(db, base, mid, None)?;
    Ok(root.join(new_film(db, mid, title)?))
}
pub fn series(db: &Connection, base: &Path, name: &str) -> Result<PathBuf> {
    if let Some(own) = stored(db, SERIES, &name, base)? {
        return Ok(own);
    }
    let file = stored(db, "SELECT m.path FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE AND m.path IS NOT NULL ORDER BY d.season DESC,d.episode LIMIT 1", &name, base)?;
    if let Some(mut folder) = file.as_deref().and_then(Path::parent) {
        static SEASON: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?i)^(?:(?:season|series|staffel|saison|temporada|s)[ ._-]*\d+|\d{1,2}|specials?|extras)$").unwrap()
        });
        if folder
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| SEASON.is_match(s))
        {
            folder = folder.parent().unwrap_or(folder);
        }
        if !roots(db, base)?.iter().any(|root| root == folder) {
            let [from, to] = inside(folder)?;
            if !db
                .prepare_cached("SELECT 1 FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE m.path>=? AND m.path<? AND d.series IS NOT ? COLLATE NOCASE")?
                .exists(params![from, to, name])?
            {
                return Ok(folder.to_owned());
            }
        }
    }
    let root = home_root(db, base, None, Some(name))?;
    Ok(root.join(new_series(db, name)?))
}
pub fn seasons(db: &Connection, name: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT seasons FROM series_folders WHERE series=?")?
        .query_row([name], |r| r.get(0))
        .optional()?
        .unwrap_or(true))
}
/// The folder for one season's files, which is the series folder when it has no season folders.
pub fn season(db: &Connection, base: &Path, name: &str, number: i64) -> Result<PathBuf> {
    let folder = series(db, base, name)?;
    if !seasons(db, name)? {
        return Ok(folder);
    }
    let own = season_name(
        db,
        &Facts {
            season: Some(number),
            ..series_facts(db, name)?
        },
    )?;
    Ok(if own.is_empty() { folder } else { folder.join(own) })
}
pub fn set_seasons(db: &Connection, name: &str, on: bool) -> Result<()> {
    db.execute(
        "INSERT INTO series_folders(series,seasons) VALUES(?,?) ON CONFLICT(series) DO UPDATE SET seasons=excluded.seasons",
        params![name, on],
    )?;
    Ok(())
}
/// Another title already has this folder.
#[derive(Debug)]
pub struct Taken(String, &'static str);
impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Path '{}' is already configured for an existing {}",
            self.0, self.1
        )
    }
}
impl std::error::Error for Taken {}
/// Remember a folder. Two titles never share one.
pub fn keep_film(db: &Connection, mid: i64, folder: &Path) -> Result<()> {
    let path = text(folder)?;
    if db
        .prepare_cached("SELECT 1 FROM films WHERE folder=? AND media_id<>?")?
        .exists(params![path, mid])?
    {
        return Err(Taken(path, "movie").into());
    }
    // A namesake added before folders were stored still lives in the folder its name gives.
    let title: String = db.query_row("SELECT title FROM media WHERE id=?", [mid], |r| r.get(0))?;
    for other in library::same_film(db, &title)? {
        if other != mid && film(db, Path::new("media"), Some(other), &title)? == folder {
            return Err(Taken(path, "movie").into());
        }
    }
    db.prepare_cached("INSERT INTO films(media_id,folder) VALUES(?,?) ON CONFLICT(media_id) DO UPDATE SET folder=excluded.folder")?
        .execute(params![mid, path])?;
    Ok(())
}
pub fn keep_series(db: &Connection, name: &str, folder: &Path) -> Result<()> {
    let path = text(folder)?;
    if db
        .prepare_cached("SELECT 1 FROM series_folders WHERE path=? AND series<>?")?
        .exists(params![path, name])?
    {
        return Err(Taken(path, "series").into());
    }
    db.prepare_cached("INSERT INTO series_folders(series,path) VALUES(?,?) ON CONFLICT(series) DO UPDATE SET path=excluded.path")?
        .execute(params![name, path])?;
    Ok(())
}
fn series_of(db: &Connection, mid: i64) -> Result<Option<String>> {
    Ok(db
        .prepare_cached("SELECT series FROM details WHERE media_id=?")?
        .query_row([mid], |r| r.get(0))
        .optional()?
        .flatten())
}
/// Where a file of this title goes, and the title's own folder.
pub fn target(
    db: &Connection,
    base: &Path,
    mid: Option<i64>,
    kind: &str,
    title: &str,
) -> Result<(PathBuf, PathBuf)> {
    if kind == "movie" {
        let home = film(db, base, mid, title)?;
        return Ok((home.clone(), home));
    }
    let (name, code) = title.rsplit_once(" S").context("Missing season")?;
    let number = code.split_once('E').map_or(code, |(n, _)| n).parse()?;
    let name = mid
        .map(|mid| series_of(db, mid))
        .transpose()?
        .flatten()
        .unwrap_or_else(|| name.to_owned());
    Ok((season(db, base, &name, number)?, series(db, base, &name)?))
}
/// Remember the folder of the title that a film or episode belongs to.
pub fn keep(db: &Connection, mid: i64, home: &Path) -> Result<()> {
    match series_of(db, mid)? {
        Some(name) => keep_series(db, &name, home),
        None if db
            .prepare_cached("SELECT 1 FROM media WHERE id=? AND kind='movie'")?
            .exists([mid])? =>
        {
            keep_film(db, mid, home)
        }
        None => Ok(()),
    }
}
/// The folders that must be made before this one can hold files, outermost first.
pub fn missing(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for part in folder.ancestors() {
        if part.as_os_str().is_empty() || part.try_exists()? {
            break;
        }
        out.push(part.to_owned());
    }
    out.reverse();
    Ok(out)
}
pub fn create(missing: &[PathBuf]) -> Result<()> {
    for (made, folder) in missing.iter().enumerate() {
        if let Err(e) = std::fs::create_dir(folder) {
            discard(&missing[..made]);
            return Err(e.into());
        }
    }
    Ok(())
}
/// Take back folders made for work that failed. Only empty ones can go.
pub fn discard(made: &[PathBuf]) -> bool {
    made.iter()
        .rev()
        .all(|folder| !folder.is_dir() || std::fs::remove_dir(folder).is_ok())
}
/// A folder a person typed or an API client sent. It may not exist yet.
pub fn chosen(db: &Connection, raw: &str) -> Result<PathBuf> {
    let given = Path::new(raw);
    let cwd = std::env::current_dir()?;
    let path = if given.is_absolute() {
        given
            .strip_prefix(&cwd)
            .context("Choose a folder inside media")?
    } else {
        given
    };
    let mut out = PathBuf::new();
    for part in path.components() {
        let std::path::Component::Normal(name) = part else {
            bail!("Only child paths are allowed")
        };
        files::component(name.to_str().context("Unsupported folder name")?)?;
        out.push(name);
        if out.symlink_metadata().is_ok() {
            import::safe(&out)?;
        }
    }
    ensure!(
        out.starts_with("media") && !roots(db, Path::new("media"))?.contains(&out),
        "Choose a folder for this title inside a media folder"
    );
    Ok(out)
}
/// The folder of the title that one film or episode belongs to, and its series.
pub fn home(db: &Connection, mid: i64) -> Result<(Option<PathBuf>, Option<String>)> {
    let base = Path::new("media");
    let name = series_of(db, mid)?;
    let folder = match &name {
        Some(name) => series(db, base, name).ok(),
        None => {
            let title: String = db.prepare_cached("SELECT title FROM media WHERE id=?")?.query_row([mid], |r| r.get(0))?;
            film(db, base, Some(mid), &title).ok()
        }
    };
    Ok((folder, name))
}
/// Add the folder fields that both APIs show.
pub fn describe(db: &Connection, row: &mut Value, tv: bool) -> Result<()> {
    let base = Path::new("media");
    let title = row["title"].as_str().unwrap_or_default().to_owned();
    let folder = if tv {
        row["seasonFolder"] = json!(seasons(db, &title)?);
        series(db, base, &title)
    } else {
        film(db, base, row["id"].as_i64(), &title)
    };
    // A title that cannot be a folder name is reported when something is imported for it.
    let Ok(folder) = folder else { return Ok(()) };
    let cwd = std::env::current_dir()?;
    row["rootFolderPath"] = json!(cwd.join(root_of(db, base, &folder)?));
    row["path"] = json!(cwd.join(folder));
    if !tv {
        row["folderName"] = row["path"].clone();
    }
    Ok(())
}
/// Folders that belong to one title, for recognising the files inside.
#[derive(Default)]
pub struct Homes(HashMap<String, Option<Home>>);
#[derive(Clone, Debug, PartialEq)]
pub enum Home {
    Film(i64),
    Series(String),
}
impl Homes {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut out = Self::default();
        let base = Path::new("media");
        let mut st = db.prepare_cached("SELECT id,title FROM media WHERE kind='movie'")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let mid = r.get(0)?;
            let title: String = r.get(1)?;
            let folder = match stored(db, FILM, &mid, base)? {
                Some(own) => own,
                None => {
                    let Ok(name) = new_film(db, Some(mid), &title) else {
                        continue;
                    };
                    home_root(db, base, Some(mid), None)?
                        .join(name)
                }
            };
            out.add(&folder, Home::Film(mid))?;
        }
        let mut st = db.prepare_cached("SELECT series FROM series_names")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(0)?;
            let folder = match stored(db, SERIES, &name, base)? {
                Some(own) => own,
                None => {
                    let Ok(folder) = new_series(db, &name) else {
                        continue;
                    };
                    home_root(db, base, None, Some(&name))?
                        .join(folder)
                }
            };
            out.add(&folder, Home::Series(name))?;
        }
        Ok(out)
    }
    fn add(&mut self, folder: &Path, home: Home) -> Result<()> {
        self.0
            .entry(text(folder)?)
            .and_modify(|old| *old = None)
            .or_insert(Some(home));
        Ok(())
    }
    /// The title that owns a file, and the part of the path below that title's folder.
    pub fn find<'a>(&self, file: &'a Path) -> Option<(&Home, &'a Path)> {
        file.ancestors().skip(1).find_map(|folder| {
            let home = self.0.get(folder.to_str()?)?.as_ref()?;
            Some((home, file.strip_prefix(folder).ok()?))
        })
    }
}

/// Extras beside a film or series, by folder or by the end of the file name.
pub fn bonus(below: &Path, tv: bool) -> bool {
    const FOLDERS: [&str; 14] = [
        "extras",
        "extrafanart",
        "behind the scenes",
        "deleted scenes",
        "featurettes",
        "interviews",
        "other",
        "scenes",
        "samples",
        "shorts",
        "trailers",
        "@eadir",
        ".@__thumb",
        "plex versions",
    ];
    const ENDINGS: [&str; 8] = [
        "-trailer",
        "-other",
        "-behindthescenes",
        "-deleted",
        "-featurette",
        "-interview",
        "-scene",
        "-short",
    ];
    let lower = |s: Option<&std::ffi::OsStr>| {
        s.map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    below.parent().is_some_and(|folders| {
        folders.iter().any(|part| {
            let part = lower(Some(part));
            part.starts_with('.')
                || FOLDERS.contains(&part.as_str())
                || !tv && part == "sample"
                || tv && matches!(part.as_str(), "backdrops" | "theme music" | "theme-music" | "theme_music" | "theme.music")
        })
    }) || ENDINGS
        .iter()
        .any(|end| lower(below.file_stem()).ends_with(end))
}

#[test]
fn folder_patterns() -> Result<()> {
    let facts = |title: &str| Facts {
        titles: serde_json::Map::from_iter([("de".to_owned(), json!("Stinkfrucht"))]),
        title: title.into(),
        year: "2010".into(),
        tmdb: "7".into(),
        ..Facts::default()
    };
    for (pattern, title, expected) in [
        ("{Movie Title} ({Release Year})", "Durian: The Film", "Durian - The Film (2010)"),
        ("{Movie.Title}.{Release.Year}", "Durian Open Movie", "Durian.Open.Movie.2010"),
        ("{movie title}", "Durian", "durian"),
        ("{MOVIE TITLE}", "Durian", "DURIAN"),
        ("{Movie TitleThe}", "The Durian", "Durian, The"),
        ("{Movie TitleThe}", "The Durian (Uncut)", "Durian, The (Uncut)"),
        ("{Movie CleanTitle}", "Léo's & Mia: Who?", "Leos and Mia Who"),
        ("{Movie Title:10} ({Release Year})", "Durian Open Movie", "Durian... (2010)"),
        ("{Movie Title} {tmdb-{TmdbId}}", "Durian", "Durian {tmdb-7}"),
        ("{Movie Title} {imdb-{ImdbId}}", "Durian", "Durian"),
        ("{Movie Title}{ [Movie Collection]}", "Durian", "Durian"),
        ("{Movie Title}", "What/If?", "What+If!"),
        ("{Movie Title}", "Con.Air", "Con_Air"),
        ("{Movie TitleFirstCharacter}", "The Été", "E"),
        ("{Movie Title:DE|FR}", "Durian", "Stinkfrucht"),
        ("{Movie Title:FR|DE}", "Durian", "Durian"),
        ("{Movie Title:XX|DE}", "Durian", "Stinkfrucht"),
    ] {
        assert_eq!(finish(&facts(title).render(pattern))?, expected, "{pattern} {title}");
    }
    let show = |title: &str, year: &str, season| Facts {
        tv: true,
        title: title.into(),
        year: year.into(),
        season,
        titles: serde_json::Map::from_iter([("3".to_owned(), json!("Winter"))]),
        ..Facts::default()
    };
    for (pattern, title, expected) in [
        ("{Series TitleYear}", "Llama", "Llama (2013)"),
        ("{Series TitleYear}", "Llama (2016)", "Llama (2016)"),
        ("{Series TitleWithoutYear}", "Llama (2016)", "Llama"),
        ("{Series CleanTitleTheYear}", "The Llama", "Llama, The 2013"),
        ("Season {season:00}", "Llama", "Season 03"),
        ("Season {season}", "Llama", "Season 3"),
        ("{{{Series Title}}}", "Llama", "{Llama}"),
        ("Season {season}{ - Season Title}", "Llama", "Season 3 - Winter"),
    ] {
        assert_eq!(finish(&show(title, "2013", Some(3)).render(pattern))?, expected, "{pattern} {title}");
    }
    Ok(())
}
