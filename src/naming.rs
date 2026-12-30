//! Preview and apply validated batches of renames within the media directory.
use super::*;
use rusqlite::TransactionBehavior;
use std::{fs, path::Path};
use tokens::{Facts, Style};

/// The options behind each format: one for films, and one for each type of series.
pub const FORMATS: [(bool, &str, &str, &str); 4] = [
    (false, "standardMovieFormat", "movie_template", "{Movie Title} ({Release Year}) {Quality Full}"),
    (true, "standardEpisodeFormat", "episode_template", "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}"),
    (true, "dailyEpisodeFormat", "daily_template", "{Series Title} - {Air-Date} - {Episode Title} {Quality Full}"),
    (true, "animeEpisodeFormat", "anime_template", "{Series Title} - S{season:00}E{episode:00} - {Episode Title} {Quality Full}"),
];
pub fn pattern(db: &Connection, field: &str) -> Result<String> {
    let (_, _, option, usual) = FORMATS.iter().find(|f| f.1 == field).context("Unknown file name format")?;
    let own = catalog::option(db, option)?;
    Ok(if own.is_empty() { (*usual).to_owned() } else { own })
}
/// Whether imported files get a name of Slayarr's own instead of the one they came with.
fn renames(db: &Connection, tv: bool) -> Result<bool> {
    preferences::flag(db, if tv { "rename_episodes" } else { "rename_movies" })
}
pub fn style(db: &Connection, tv: bool) -> Result<Style> {
    Ok(if tv {
        Style {
            replace: preferences::flag(db, "episode_replace")?,
            colon: preferences::whole(db, "episode_colon")?,
            custom: catalog::option(db, "episode_colon_text")?,
        }
    } else {
        let colon = preferences::text(db, "movie_colon")?;
        Style {
            replace: preferences::flag(db, "movie_replace")?,
            colon: tokens::COLONS.iter().position(|c| *c == colon).unwrap_or(4) as i64,
            custom: String::new(),
        }
    })
}
/// Store a format after the checks Radarr and Sonarr make.
pub fn store_pattern(db: &Connection, field: &str, value: &str) -> Result<()> {
    let (_, _, option, _) = FORMATS.iter().find(|f| f.1 == field).context("Unknown file name format")?;
    let value = value.trim();
    ensure!(!value.is_empty(), "{field} cannot be empty");
    ensure!(value.len() <= 1000 && !value.chars().any(char::is_control), "{field} contains illegal characters");
    let found = tokens::tokens(value, field != "standardMovieFormat");
    let has = |names: &[&str]| found.iter().any(|t| names.contains(&t.as_str()));
    let original = has(&["originaltitle", "originalfilename"]);
    match field {
        "standardMovieFormat" => ensure!(
            original
                || has(&["releaseyear"])
                    && has(&["movietitle", "moviecleantitle", "movietitlethe", "moviecleantitlethe", "movieoriginaltitle", "moviecleanoriginaltitle"]),
            "Must contain either movie title and release year OR Original Title/Filename"
        ),
        "dailyEpisodeFormat" => ensure!(
            original || tokens::numbered(value) || tokens::dated(value),
            "Must contain Air Date OR Season and Episode OR Original Title"
        ),
        "animeEpisodeFormat" => ensure!(
            original || tokens::numbered(value) || tokens::absolute(value),
            "Must contain Absolute Episode number OR Season and Episode OR Original Title"
        ),
        _ => ensure!(original || tokens::numbered(value), "Must contain season and episode numbers OR Original Title"),
    }
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", [option, value])?;
    Ok(())
}
/// Everything about a file that its name may mention.
pub struct Video<'a> {
    /// The film or episodes in it, in order.
    pub mids: &'a [i64],
    pub tv: bool,
    pub grade: grade::Grade,
    /// What was recorded about the file when it was imported.
    pub body: &'a Value,
    pub path: &'a Path,
    pub info: Option<Value>,
    pub formats: Vec<String>,
    pub fresh: bool,
}
fn extension(path: &Path) -> &str {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default()
}
fn media(info: &Value, release: &str) -> tokens::Media {
    let shown = probe::resource(info, release);
    let text = |key: &str| shown[key].as_str().unwrap_or_default().to_owned();
    let codes = |key: &str| text(key).split('/').map(str::to_owned).collect();
    tokens::Media {
        video: text("videoCodec"),
        audio: text("audioCodec"),
        channels: shown["audioChannels"].as_f64().unwrap_or_default(),
        depth: shown["videoBitDepth"].as_i64().unwrap_or_default(),
        range: text("videoDynamicRangeType"),
        three: info["three"] == true,
        spoken: codes("audioLanguages"),
        subtitles: codes("subtitles"),
    }
}
fn quality_words(title: String, grade: grade::Grade, anime: bool) -> [String; 3] {
    let proper = match grade.version {
        ..=1 => String::new(),
        n if anime => format!("v{n}"),
        _ => "Proper".to_owned(),
    };
    [title, proper, if grade.real > 0 { "REAL" } else { "" }.to_owned()]
}
/// The name of a video, without its extension: the one the settings give, or the one it came with.
pub fn stem(db: &Connection, video: &Video) -> Result<String> {
    let numbers = if video.tv {
        let first = *video.mids.first().context("No library title for this file")?;
        resolve::absolute(&resolve::episodes(db, &automation::place(db, first)?.series)?)
    } else {
        Default::default()
    };
    let (facts, kind) = described(db, video, &numbers)?;
    compose(db, &facts, kind, extension(video.path).len() + 1)
}
/// What a name may say about a video. `numbers` are the absolute numbers of its series.
fn described(db: &Connection, video: &Video, numbers: &std::collections::HashMap<i64, i64>) -> Result<(Facts, resolve::Kind)> {
    let tv = video.tv;
    let first = *video.mids.first().context("No library title for this file")?;
    let place = automation::place(db, first)?;
    let mut facts = if tv { folders::series_facts(db, &place.series)? } else { folders::film_facts(db, Some(first), &place.title)? };
    let text = |key: &str| video.body[key].as_str().unwrap_or_default().to_owned();
    let current = video.path.file_stem().and_then(|s| s.to_str()).context("Unsupported filename")?;
    let scene = text("sceneName");
    let kind = if tv { resolve::kind(db, &place.series)? } else { resolve::Kind::Standard };
    let mut file = tokens::File {
        media: video.info.as_ref().map(|info| media(info, if scene.is_empty() { current } else { &scene })),
        scene,
        current: current.to_owned(),
        fresh: video.fresh,
        group: text("releaseGroup"),
        hash: text("releaseHash"),
        edition: text("edition"),
        quality: quality_words(quality::title(db, video.grade.quality, tv)?, video.grade, kind == resolve::Kind::Anime),
        formats: video.formats.clone(),
        air: place.air.clone(),
        anime: kind == resolve::Kind::Anime,
        ..tokens::File::default()
    };
    if tv {
        for mid in video.mids {
            let one = automation::place(db, *mid)?;
            ensure!(one.series == place.series && one.season == place.season, "Conflicting shared file metadata");
            file.episodes.push(tokens::Part { number: one.episode, absolute: numbers.get(mid).copied(), title: one.subtitle });
        }
        file.episodes.sort_by_key(|e| e.number);
        facts.season = Some(place.season);
    }
    facts.file = Some(file);
    Ok((facts, kind))
}
/// Which of the formats applies to these episodes.
fn format_for(db: &Connection, kind: resolve::Kind, season: i64, counted: bool) -> Result<String> {
    let anime = pattern(db, "animeEpisodeFormat")?;
    Ok(match kind {
        resolve::Kind::Daily if season > 0 => pattern(db, "dailyEpisodeFormat")?,
        resolve::Kind::Anime if counted || !tokens::absolute(&anime) => anime,
        _ => pattern(db, "standardEpisodeFormat")?,
    })
}
fn compose(db: &Connection, facts: &Facts, kind: resolve::Kind, extension: usize) -> Result<String> {
    let file = facts.file.as_ref().context("Missing file details")?;
    if !renames(db, facts.tv)? {
        let name = if file.scene.trim().is_empty() { &file.current } else { &file.scene };
        let name = tokens::safe(name, &Style::default());
        files::component(&name)?;
        return Ok(name);
    }
    formatted(db, facts, kind, extension)
}
/// The name that the format gives, whether or not files are renamed.
fn formatted(db: &Connection, facts: &Facts, kind: resolve::Kind, extension: usize) -> Result<String> {
    let file = facts.file.as_ref().context("Missing file details")?;
    let format = if facts.tv {
        let counted = file.episodes.iter().all(|e| e.absolute.is_some());
        format_for(db, kind, facts.season.unwrap_or_default(), counted)?
    } else {
        pattern(db, "standardMovieFormat")?
    };
    tokens::file_name(&format, facts, preferences::whole(db, "multi_style")?, extension)
}
/// What the formats make of a made-up film or episode. A name that could not be read back is null.
pub fn examples(db: &Connection, tv: bool) -> Result<Value> {
    let mut out = folders::examples(db, tv)?;
    let info = json!({"codec":"h264","depth":10,"range":"HLG","three":true,"audio":[{"language":if tv{"jpn"}else{"ger"},"codec":"dts","channels":6,"layout":"5.1"}],"subtitles":[{"language":"eng"},{"language":"ger"}]});
    let sample = |scene: &str, kind: resolve::Kind, count: i64| -> Result<String> {
        let anime = kind == resolve::Kind::Anime;
        let grade = grade::Grade { version: 2, ..grade::read(scene, tv) };
        let mut facts = folders::sample(db, tv)?;
        facts.season = tv.then_some(1);
        facts.file = Some(tokens::File {
            media: Some(media(&info, scene)),
            scene: scene.to_owned(),
            current: scene.to_owned(),
            group: "Example".into(),
            edition: "extended edition".into(),
            quality: quality_words(quality::title(db, grade.quality, tv)?, grade, anime),
            formats: vec!["Surround Sound".into(), "x264".into()],
            air: "2025-10-30".into(),
            anime,
            episodes: (1..=count).map(|n| tokens::Part { number: n, absolute: Some(n), title: format!("First Light ({n})") }).collect(),
            ..tokens::File::default()
        });
        compose(db, &facts, kind, 0)
    };
    if !tv {
        out["movieExample"] = json!(sample("The.Weather.Summer.Rain.2025.1080p.BluRay.DTS.x264-Example", resolve::Kind::Standard, 1).ok());
        return Ok(out);
    }
    for (field, scene, kind, count) in [
        ("singleEpisodeExample", "The.Fjords.End.S01E01.1080p.WEB-DL.x264-Example", resolve::Kind::Standard, 1),
        ("multiEpisodeExample", "The.Fjords.End.S01E01-E03.1080p.WEB-DL.x264-Example", resolve::Kind::Standard, 3),
        ("dailyEpisodeExample", "The.Fjords.End.2025.10.30.1080p.WEB-DL.x264-Example", resolve::Kind::Daily, 1),
        ("animeEpisodeExample", "[Example] The Fjords End - 001 [1080p]", resolve::Kind::Anime, 1),
        ("animeMultiEpisodeExample", "[Example] The Fjords End - 001-003 [1080p]", resolve::Kind::Anime, 3),
    ] {
        let name = sample(scene, kind, count).ok();
        let read = name.as_deref().and_then(episode::read_path);
        let whole = read.is_some_and(|info| match kind {
            resolve::Kind::Daily if info.date.is_some() => info.date.as_deref() == Some("2025-10-30"),
            resolve::Kind::Anime if !info.absolute.is_empty() => info.absolute[0] == 1,
            _ => info.seasons.contains(&1) && info.episodes.iter().map(|n| *n as i64).eq(1..=count),
        });
        out[field] = if whole { json!(name) } else { Value::Null };
    }
    Ok(out)
}
/// Formats that make names nobody could read back are refused.
pub fn check(db: &Connection, tv: bool) -> Result<()> {
    if tv && preferences::whole(db, "episode_colon")? == 5 {
        let custom = preferences::text(db, "episode_colon_text")?;
        ensure!(!custom.contains(['\\', '/', '<', '>', '?', '*', '|', '"', ':']), "The colon replacement contains illegal characters");
    }
    let shown = examples(db, tv)?;
    for (field, format) in [
        ("singleEpisodeExample", "Standard"),
        ("multiEpisodeExample", "Standard"),
        ("dailyEpisodeExample", "Daily"),
        ("animeEpisodeExample", "Anime"),
        ("animeMultiEpisodeExample", "Anime"),
    ] {
        ensure!(!tv || !shown[field].is_null(), "{format} episode format produces invalid file names");
    }
    Ok(())
}
/// Examples of settings that are only being typed. Nothing is kept.
pub fn trial(db: &Connection, tv: bool, f: &Fields) -> Result<Value> {
    if f.get("id").or(f.get("Id")).is_none_or(|id| id == "0") {
        return examples(db, tv);
    }
    let tx = db.unchecked_transaction()?;
    preferences::trial(&tx, if tv { "sonarr" } else { "radarr" }, f)?;
    // Dropping the transaction forgets them again.
    examples(&tx, tv)
}
fn check_file(path: &Path) -> Result<()> {
    ensure!(
        path.starts_with("media"),
        "Only scanned media can be renamed"
    );
    let current = files::scoped(path.to_str().context("Unsupported filename")?)?;
    ensure!(current.is_file(), "Scan media again");
    Ok(())
}
fn preview(db: &Connection, id: i64) -> Result<Value> {
    let old: String = db
        .query_row(
            "SELECT path FROM media WHERE id=? AND path IS NOT NULL",
            [id],
            |r| r.get(0),
        )
        .context("No local file for this title")?;
    let group = members(db, &old)?;
    let (id, title, kind, quality, _) = group.first().context("No local media")?.clone();
    let episodes = episode_numbers(&group)?;
    let path = Path::new(&old);
    check_file(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .context("No file extension")?;
    ensure!(
        files::video(path),
        "Unsupported file"
    );
    let tv = kind == "episode";
    let ids: Vec<_> = group.iter().map(|r| r.0).collect();
    let body: String = db
        .prepare_cached("SELECT coalesce((SELECT body FROM file_attributes WHERE path=?),'{}')")?
        .query_row([&old], |r| r.get(0))?;
    let name = stem(
        db,
        &Video {
            mids: &ids,
            tv,
            grade: quality::file_grade(db, &old, quality, tv)?,
            body: &serde_json::from_str(&body)?,
            path,
            info: probe::known(db, &old)?,
            formats: format_labels(db, id, &formats::Subject::file(db, id, &old, quality, tv)?, &quality::release_name(db, &old)?)?,
            fresh: false,
        },
    )?;
    let (folder, _) = folders::target(db, Path::new("media"), Some(id), &kind, &title)?;
    let new = folder.join(format!("{name}.{ext}"));
    let same = path == new;
    ensure!(
        same || !new.try_exists()?,
        "A file already has the proposed name"
    );
    let extras = companions(db, path, &new)?;
    Ok(
        json!({"id":id,"mediaIds":ids,"episodeNumbers":episodes,"existingPath":old,"newPath":new,"unchanged":same,"stamp":probe::stamp(path)?,"companions":extras}),
    )
}

pub fn suggestions(db: &Connection, tv: bool, f: &Fields) -> Result<Value> {
    let mut out = vec![];
    let mut ids = Vec::new();
    for key in if tv {
        ["seriesId", "seriesIds"]
    } else {
        ["movieId", "movieIds"]
    } {
        if let Some(v) = f.get(key) {
            for value in v.split(',') {
                ids.push(value.trim().parse::<i64>()?);
            }
        }
    }
    ensure!(
        !ids.is_empty() && ids.len() <= 1000,
        "Supply movieId or seriesId"
    );
    let season = f
        .get("seasonNumber")
        .map(|v| v.parse::<i64>())
        .transpose()?;
    let mut st=db.prepare("SELECT m.id,d.season,d.episode FROM media m JOIN details d ON d.media_id=m.id JOIN api_ids a ON a.label=d.series COLLATE NOCASE AND a.domain='series' WHERE a.id=?1 AND m.path IS NOT NULL AND (?2 IS NULL OR d.season=?2) ORDER BY d.season,d.episode")?;
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        let files = if tv {
            st.query_map(params![id, season], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        } else if db
            .prepare_cached("SELECT 1 FROM media WHERE kind='movie' AND id=?")?
            .exists([id])?
        {
            vec![(id, 0, 0)]
        } else {
            continue;
        };
        for (mid, s, _) in files {
            if seen.contains(&mid) {
                continue;
            }
            let Ok(mut p) = preview(db, mid) else {
                continue;
            };
            for member in p["mediaIds"].as_array().unwrap() {
                seen.insert(member.as_i64().unwrap());
            }
            for key in ["mediaIds", "stamp", "companions"] {
                p.as_object_mut().unwrap().remove(key);
            }
            if p["unchanged"] == true {
                continue;
            }
            p.as_object_mut().unwrap().remove("unchanged");
            if tv {
                p["seriesId"] = json!(id);
                p["episodeFileId"] = p["id"].clone();
                p["seasonNumber"] = json!(s);
            } else {
                p.as_object_mut().unwrap().remove("episodeNumbers");
                p["movieId"] = json!(id);
                p["movieFileId"] = json!(id);
            }
            out.push(p)
        }
    }
    Ok(Value::Array(out))
}

/// Stores for each item that is due whether its folder and file are named as the formats say, also while renaming is off.
pub fn settle(db: &Connection) -> Result<()> {
    let due = db.prepare_cached("SELECT mid FROM naming_due")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    if due.is_empty() {
        return Ok(());
    }
    // What changes from here on is due again.
    let list = json!(due).to_string();
    db.execute("DELETE FROM naming_due WHERE mid IN (SELECT value FROM json_each(?))", [&list])?;
    let result = judge(db, &due);
    if result.is_err() {
        db.execute("INSERT OR IGNORE INTO naming_due SELECT value FROM json_each(?)", [&list])?;
    }
    result
}
/// The episodes of a series are judged together, because they share its folder and count through its seasons.
fn judge(db: &Connection, due: &[i64]) -> Result<()> {
    let list = json!(due).to_string();
    let scope: Vec<i64> = if due.contains(&0) {
        db.prepare("SELECT id FROM media")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    } else {
        db.prepare_cached("SELECT value FROM json_each(?1) UNION SELECT e.media_id FROM details d JOIN details e ON e.series=d.series COLLATE NOCASE WHERE d.media_id IN (SELECT value FROM json_each(?1))")?
            .query_map([&list], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let scope = json!(scope).to_string();
    let odd = json!(abnormal(db, &scope)?).to_string();
    let tx = writing(db)?;
    tx.execute(
        "UPDATE media SET naming_convention=1-naming_convention WHERE id IN (SELECT value FROM json_each(?1)) AND naming_convention<>(id IN (SELECT value FROM json_each(?2)))",
        [&scope, &odd],
    )?;
    tx.commit()?;
    Ok(())
}
/// Which of these items are not named as the formats say. It reads the library and not the disk. A file for which no
/// name can be made counts as standard.
fn abnormal(db: &Connection, scope: &str) -> Result<Vec<i64>> {
    let base = Path::new("media");
    let mut odd = vec![];
    let needs = Needs::load(db, false)?;
    let mut st = db.prepare_cached("SELECT id,path,quality,title FROM media WHERE kind='movie' AND path IS NOT NULL AND id IN (SELECT value FROM json_each(?))")?;
    let films = st.query_map([scope], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, path, quality, title) in films {
        let Ok(home) = folders::film(db, base, Some(id), &title) else { continue };
        if misplaced(&home, folders::new_film(db, Some(id), &title)) || misnamed(&path, &home, needs.name(db, &[id], &path, quality, &Default::default())) {
            odd.push(id);
        }
    }
    let needs = Needs::load(db, true)?;
    let mut st = db.prepare_cached("SELECT d.series,d.season,m.id,m.path,m.quality FROM media m JOIN details d ON d.media_id=m.id WHERE m.kind='episode' AND m.path IS NOT NULL AND d.series IS NOT NULL AND m.id IN (SELECT value FROM json_each(?)) ORDER BY d.series COLLATE NOCASE,m.path,d.season,d.episode")?;
    type Row = (String, i64, i64, String, i64);
    let files = st.query_map([scope], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<rusqlite::Result<Vec<Row>>>()?;
    for show in files.chunk_by(|a, b| a.0.eq_ignore_ascii_case(&b.0)) {
        let series = &show[0].0;
        let Ok(home) = folders::series(db, base, series) else { continue };
        if misplaced(&home, folders::new_series(db, series)) {
            odd.extend(show.iter().map(|r| r.2));
            continue;
        }
        let numbers = resolve::absolute(&resolve::episodes(db, series)?);
        let mut seasons = std::collections::HashMap::new();
        // One file may hold several episodes.
        for file in show.chunk_by(|a, b| a.3 == b.3) {
            let (_, season, _, path, quality) = &file[0];
            let folder = seasons.entry(*season).or_insert_with(|| folders::season(db, base, series, *season).ok());
            let Some(folder) = folder else { continue };
            let mids: Vec<_> = file.iter().map(|r| r.2).collect();
            if misnamed(path, folder, needs.name(db, &mids, path, *quality, &numbers)) {
                odd.extend(mids);
            }
        }
    }
    Ok(odd)
}
/// Whether the folder of a title has another name than the one its format gives.
fn misplaced(home: &Path, name: Result<String>) -> bool {
    name.is_ok_and(|name| !home.ends_with(name))
}
/// Whether a file has another name or is in another folder than it should.
fn misnamed(path: &str, folder: &Path, stem: Result<String>) -> bool {
    stem.is_ok_and(|stem| folder.join(format!("{stem}.{}", extension(Path::new(path)))) != Path::new(path))
}
/// What takes long to find out about a file, and is left out unless a format mentions it.
struct Needs {
    tv: bool,
    media: bool,
    formats: bool,
}
impl Needs {
    fn load(db: &Connection, tv: bool) -> Result<Self> {
        let mut names = vec![];
        for (_, field, ..) in FORMATS.iter().filter(|f| f.0 == tv) {
            names.extend(tokens::tokens(&pattern(db, field)?, tv));
        }
        let any = |start: &str| names.iter().any(|n| n.starts_with(start));
        Ok(Self { tv, media: any("mediainfo"), formats: any("customformat") })
    }
    fn name(&self, db: &Connection, mids: &[i64], path: &str, quality: i64, numbers: &std::collections::HashMap<i64, i64>) -> Result<String> {
        let tv = self.tv;
        let first = *mids.first().context("No library title for this file")?;
        let video = Video {
            mids,
            tv,
            grade: quality::file_grade(db, path, quality, tv)?,
            body: &quality::attributes(db, path)?.unwrap_or_default(),
            path: Path::new(path),
            info: if self.media { probe::known(db, path)? } else { None },
            formats: if self.formats { format_labels(db, first, &formats::Subject::file(db, first, path, quality, tv)?, &quality::release_name(db, path)?)? } else { vec![] },
            fresh: false,
        };
        let (facts, kind) = described(db, &video, numbers)?;
        formatted(db, &facts, kind, extension(video.path).len() + 1)
    }
}

/// Why the name of a new episode file should wait for the episode's title. One that was broadcast
/// two days ago is not going to get a better title.
pub fn untitled(db: &Connection, mids: &[i64]) -> Result<Option<(&'static str, &'static str)>> {
    let when = preferences::text(db, "title_required")?;
    if when == "never" || !renames(db, true)? {
        return Ok(None);
    }
    let mut all = vec![];
    for mid in mids {
        all.push(automation::place(db, *mid)?);
    }
    let Some(first) = all.first() else { return Ok(None) };
    let numbers = resolve::absolute(&resolve::episodes(db, &first.series)?);
    let counted = mids.iter().all(|mid| numbers.contains_key(mid));
    let format = format_for(db, resolve::kind(db, &first.series)?, first.season, counted)?;
    if !tokens::tokens(&format, true).iter().any(|t| matches!(t.as_str(), "episodetitle" | "episodecleantitle")) {
        return Ok(None);
    }
    let together = |air: &str| air.is_empty() || air == first.air;
    if when == "bulkSeasonReleases" && !first.air.is_empty() && all.iter().all(|e| together(&e.air)) {
        let same: i64 = db.query_row(
            "SELECT count(*) FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? AND d.season=? AND m.air IN ('',?)",
            params![first.series, first.season, first.air],
            |r| r.get(0),
        )?;
        if same < 4 {
            return Ok(None);
        }
    }
    for episode in &all {
        let old: bool = db.query_row("SELECT coalesce(unixepoch(nullif(?,''))<unixepoch()-172800,0)", [&episode.air], |r| r.get(0))?;
        if old {
            continue;
        }
        match episode.subtitle.trim() {
            "" => return Ok(Some(("titleMissing", "Episode does not have a title and recently aired"))),
            "TBA" => return Ok(Some(("titleTba", "Episode has a TBA title and recently aired"))),
            _ => (),
        }
    }
    Ok(None)
}
/// The custom formats a file matches that are meant for file names.
pub fn format_labels(db: &Connection, id: i64, subject: &formats::Subject, scene: &str) -> Result<Vec<String>> {
    let tags: String = db.query_row("SELECT tags FROM media WHERE id=?", [id], |r| r.get(0))?;
    let ids = policy::Profiles::load(db)?.labels(&tags::read(&tags), scene, subject);
    let mut names = db
        .prepare_cached("SELECT f.rowid,f.name FROM formats f JOIN naming_formats n ON n.name=f.name ORDER BY f.name COLLATE NOCASE,f.name")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    names.retain(|(id, _)| ids.contains(id));
    Ok(names.into_iter().map(|(_, name)| name).collect())
}

type Member = (i64, String, String, i64, String);
fn number(title: &str) -> Result<(&str, u32, u32)> {
    let (series, code) = title.rsplit_once(" S").context("Missing season")?;
    let (s, e) = code.split_once('E').context("Missing episode")?;
    Ok((series, s.parse()?, e.parse()?))
}
fn members(db: &Connection, path: &str) -> Result<Vec<Member>> {
    let mut st=db.prepare_cached("SELECT id,title,kind,quality,key FROM media WHERE path=? COLLATE NOCASE ORDER BY id LIMIT 101")?;
    let mut group = st
        .query_map([path], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<Member>>>()?;
    ensure!(group.len() <= 100, "Too many associated episodes");
    group.sort_by_key(|m| number(&m.1).map(|v| v.2).unwrap_or_default());
    Ok(group)
}
fn episode_numbers(group: &[Member]) -> Result<Vec<u32>> {
    if group.len() == 1 && group[0].2 == "movie" {
        return Ok(vec![]);
    }
    let first = group.first().context("Missing media")?;
    let (series, season, _) = number(&first.1)?;
    let mut eps = Vec::new();
    for m in group {
        let (show, s, e) = number(&m.1)?;
        ensure!(
            m.2 == "episode"
                && show == series
                && s == season
                && m.3 == first.3
                && !eps.contains(&e),
            "Conflicting shared file metadata"
        );
        eps.push(e);
    }
    Ok(eps)
}
fn companions(db: &Connection, old: &Path, new: &Path) -> Result<Vec<Value>> {
    let stem = old
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Missing stem")?;
    let dest = new
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Missing destination")?;
    let mut st=db.prepare_cached("SELECT x.path FROM media m JOIN extras x ON x.media_id=m.id WHERE m.path=? COLLATE NOCASE ORDER BY x.path")?;
    let mut out = Vec::new();
    for row in st.query_map([old.to_string_lossy().as_ref()], |r| r.get::<_, String>(0))? {
        let source = row?;
        let p = Path::new(&source);
        if p.parent() != old.parent() {
            continue;
        }
        let Some(suffix) = p
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(stem))
            .filter(|s| s.starts_with('.'))
        else {
            continue;
        };
        if files::related(p).is_none() {
            continue;
        }
        check_file(p)?;
        let name = format!("{dest}{suffix}");
        files::component(&name)?;
        let target = new.with_file_name(name);
        ensure!(
            target == p || !target.try_exists()?,
            "A related file already has the proposed name"
        );
        out.push(json!({"existingPath":source,"newPath":target,"stamp":probe::stamp(p)?}));
    }
    Ok(out)
}
pub fn batch(db: &Connection, ids: &[i64]) -> Result<Value> {
    ensure!(
        !ids.is_empty() && ids.len() <= 100,
        "Select between 1 and 100 titles"
    );
    let mut seen = std::collections::HashSet::new();
    let mut destinations = std::collections::HashSet::new();
    let mut plans = vec![];
    for id in ids {
        if seen.contains(id) {
            continue;
        }
        let p = preview(db, *id)?;
        for m in p["mediaIds"].as_array().unwrap() {
            seen.insert(m.as_i64().unwrap());
        }
        for entry in std::iter::once(&p).chain(p["companions"].as_array().unwrap()) {
            ensure!(
                destinations.insert(entry["newPath"].as_str().unwrap().to_lowercase()),
                "Duplicate destination in selection"
            );
        }
        plans.push(p);
    }
    let value = Value::Array(plans);
    ensure!(
        form_urlencoded::byte_serialize(value.to_string().as_bytes())
            .map(str::len)
            .sum::<usize>() as u64
            <= LARGEST / 2,
        "Preview too large. Select fewer files."
    );
    Ok(value)
}

fn moves(plans: &Value) -> Vec<(&str, &str, &str, bool)> {
    let mut rows = Vec::new();
    for p in plans.as_array().unwrap() {
        for (index, item) in std::iter::once(p)
            .chain(p["companions"].as_array().unwrap())
            .enumerate()
        {
            let old = item["existingPath"].as_str().unwrap();
            let new = item["newPath"].as_str().unwrap();
            if old != new {
                rows.push((old, new, item["stamp"].as_str().unwrap(), index == 0))
            }
        }
    }
    rows
}
/// Rename the files of these titles, one after another. False when some could not be renamed.
pub fn rename(db: &mut Connection, ids: &[i64]) -> Result<(String, bool)> {
    let mut seen = std::collections::HashSet::new();
    let (mut done, mut notes) = (0, vec![]);
    for id in ids {
        if seen.contains(id) {
            continue;
        }
        let result = batch(db, &[*id]).and_then(|plan| {
            seen.extend(plan[0]["mediaIds"].as_array().unwrap().iter().filter_map(Value::as_i64));
            if !moves(&plan).is_empty() {
                apply_batch(db, &plan)?;
                done += 1;
            }
            Ok(())
        });
        if let Err(e) = result {
            notes.push(e.to_string());
        }
    }
    notes.insert(0, format!("Renamed {done} files"));
    Ok((notes.join(". "), notes.len() == 1))
}
pub fn apply_batch(db: &mut Connection, expected: &Value) -> Result<String> {
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Media operation interrupted"))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ids = expected
        .as_array()
        .context("Missing preview")?
        .iter()
        .map(|p| p["id"].as_i64().context("Invalid preview"))
        .collect::<Result<Vec<_>>>()?;
    let actual = batch(&tx, &ids)?;
    ensure!(
        &actual == expected,
        "Files or preferences changed. Preview again."
    );
    let changes = moves(&actual);
    ensure!(!changes.is_empty(), "All files already match preferences");
    for &(old, new, _, media) in &changes {
        if media {
            tx.execute("UPDATE OR REPLACE file_times SET path=? WHERE path=?", [new, old])?;
            ensure!(
                tx.execute(
                    "UPDATE media SET path=? WHERE path=? COLLATE NOCASE",
                    [new, old]
                )? > 0,
                "Missing source file"
            );
            tx.execute("UPDATE OR REPLACE file_attributes SET path=? WHERE path=?", [new, old])?;
            tx.execute("UPDATE OR REPLACE media_info SET path=? WHERE path=?", [new, old])?;
            tx.execute(
                "UPDATE imported SET destination=? WHERE destination=?",
                [new, old],
            )?;
        } else {
            ensure!(
                tx.execute("UPDATE extras SET path=? WHERE path=?", [new, old])? == 1,
                "Missing companion file"
            );
        }
        tx.execute(
            "INSERT INTO events(note) VALUES(?)",
            [format!("Renamed {old} to {new}")],
        )?;
    }
    let mut renamed = vec![];
    let mut homes = vec![];
    for plan in actual.as_array().unwrap() {
        let (id, old) = (plan["id"].as_i64().unwrap(), plan["existingPath"].as_str().unwrap());
        let (kind, title): (String, String) =
            tx.query_row("SELECT kind,title FROM media WHERE id=?", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let (_, home) = folders::target(&tx, Path::new("media"), Some(id), &kind, &title)?;
        homes.push((home, Path::new(old)));
        let new = plan["newPath"].as_str().unwrap_or_default();
        renamed.push((id, old.to_owned(), new.to_owned()));
    }
    let (mut linked, mut removed) = (0, 0);
    let mut made = vec![];
    let result = (|| -> Result<()> {
        for &(_, new, _, _) in &changes {
            let folder = Path::new(new).parent().context("Missing destination")?;
            let missing = folders::missing(folder)?;
            folders::create(&missing)?;
            made.extend(missing);
            files::scoped(folder.to_str().context("Unsupported folder name")?)?;
        }
        for &(old, new, expected_stamp, _) in &changes {
            check_file(Path::new(old))?;
            ensure!(
                probe::stamp(Path::new(old))? == expected_stamp,
                "File changed during rename"
            );
            fs::hard_link(old, new)
                .context("Cannot reserve destination. Hard links are required.")?;
            linked += 1;
        }
        for &(old, new, expected_stamp, _) in &changes {
            for name in [old, new] {
                check_file(Path::new(name))?;
                ensure!(
                    probe::stamp(Path::new(name))? == expected_stamp,
                    "File changed during rename"
                );
            }
            fs::remove_file(old)?;
            removed += 1;
        }
        notices::renamed(&tx, &renamed);
        for &(old, new, _, media) in &changes {
            if media && let Some(facts) = history::facts(&tx, new)? {
                facts.renamed(&tx, old)?;
            }
        }
        tx.commit()?;
        Ok(())
    })();
    if let Err(failure) = result {
        let mut incomplete = false;
        for (i, &(old, new, expected_stamp, _)) in changes[..linked].iter().enumerate().rev() {
            if check_file(Path::new(new)).is_err()
                || probe::stamp(Path::new(new)).as_deref().ok() != Some(expected_stamp)
                || (i < removed && fs::hard_link(new, old).is_err())
                || fs::remove_file(new).is_err()
            {
                incomplete = true;
            }
        }
        incomplete |= !folders::discard(&made);
        ensure!(
            !incomplete,
            "Rollback incomplete. Review both filenames before rescanning. {failure}"
        );
        return Err(failure);
    }
    let new = made.iter().map(std::path::PathBuf::as_path).chain(changes.iter().map(|c| Path::new(c.1)));
    attributes::permit(db, new)?;
    // Season folders left empty go, but never the title's own folder.
    for (home, old) in homes {
        for folder in old.ancestors().skip(1) {
            if folder == home || !folder.starts_with(&home) || fs::remove_dir(folder).is_err() {
                break;
            }
        }
    }
    Ok(format!("Renamed {} files", changes.len()))
}
pub fn apply(db: &mut Connection, id: i64, old: &str, new: &str) -> Result<String> {
    let p = batch(db, &[id])?;
    ensure!(
        p[0]["existingPath"] == old
            && p[0]["newPath"] == new
            && p[0]["companions"] == json!([])
            && p[0]["mediaIds"] == json!([id]),
        "Use the full file preview before renaming"
    );
    apply_batch(db, &p)
}

#[cfg(test)]
mod rename_tests {
    use super::*;
    #[test]
    fn shared_file_rejects_conflicting_metadata() -> Result<()> {
        let row = |title: &str, q| (1, title.into(), "episode".into(), q, String::new());
        let first = row("Oak S01E01", 720);
        for other in [
            row("Oak S01E01", 720),
            row("Oak S02E02", 720),
            row("Pine S01E02", 720),
            row("Oak S01E02", 1080),
        ] {
            assert!(episode_numbers(&[first.clone(), other]).is_err());
        }
        Ok(())
    }
}
