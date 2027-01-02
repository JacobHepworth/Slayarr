use super::*;
use client::Outcome;
use std::{
    fs,
    path::{Path, PathBuf},
};
pub(crate) fn safe(p: &Path) -> Result<()> {
    let m = p.symlink_metadata()?;
    ensure!(!m.file_type().is_symlink(), "Links are excluded");
    Ok(())
}
/// The library itself, whose files a person may import as well. Everything else reads downloads.
fn shelved(base: &Path) -> bool {
    base == Path::new("media")
}
/// Whether a file is in the library or a download, and its path as that is kept.
fn placed(path: &Path) -> Result<(&'static Path, &str)> {
    let base = if path.starts_with("media") { Path::new("media") } else { files::downloads() };
    Ok((base, path.strip_prefix(base).unwrap_or(path).to_str().context("Unsupported filename")?))
}
/// How an import remembers where a file came from: by its path as a download.
pub fn source_name(base: &Path, path: &Path) -> Result<String> {
    if shelved(base) {
        return Ok(format!("../{}", path.to_str().context("Invalid path")?));
    }
    Ok(path.strip_prefix(base).unwrap_or(path).to_str().context("Invalid path")?.to_owned())
}
type Reader<'a> = (&'a Connection, resolve::Index);
fn candidates(reader: &Reader, base: &Path, folder: &Path, rows: &mut Vec<Value>) -> Result<()> {
    safe(folder)?;
    if folder.is_file() {
        return candidate(reader, base, folder, rows);
    }
    for e in fs::read_dir(folder)?.flatten() {
        let p = e.path();
        if safe(&p).is_err() {
            continue;
        }
        if p.is_dir() {
            // One folder that can't be read must not hold back the others.
            if (!shelved(base) || !files::system(&p)) && fs::read_dir(&p).is_ok() {
                candidates(reader, base, &p, rows)?;
            }
            continue;
        }
        candidate(reader, base, &p, rows)?;
    }
    Ok(())
}
fn candidate((db, index): &Reader, base: &Path, p: &Path, rows: &mut Vec<Value>) -> Result<()> {
    if !files::video(p) {
        return Ok(());
    }
    // The database can't hold a name that is not Unicode, and a file may go at any time.
    let (Some(name), Ok(facts)) = (p.strip_prefix(base).unwrap_or(p).to_str(), p.metadata()) else {
        return Ok(());
    };
    let stem = p.file_stem().unwrap().to_string_lossy();
    let mut done = false;
    let found = if shelved(base) {
        let path = p.to_str().context("Unsupported filename")?;
        let owners = db
            .prepare_cached("SELECT id,kind FROM media WHERE path=? ORDER BY id")?
            .query_map([path], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if let Some((_, kind)) = owners.first() {
            done = true;
            let kind = if kind == "movie" { "movie" } else { "episode" };
            Some((kind, owners.iter().map(|(mid, _)| library::label(db, *mid)).collect::<Result<_>>()?))
        } else {
            let home = index.home(db, path)?;
            if home.is_some_and(|(home, below)| folders::bonus(below, matches!(home, folders::Home::Series(_)))) {
                return Ok(());
            }
            // Files in the folder of a title carry the library's own numbers.
            index.file(db, path, home.is_none())?
        }
    } else {
        index.file(db, name, true)?
    };
    let (kind, titles) = match found {
        Some((kind, titles)) => (kind, titles),
        None => {
            let file = p.file_name().unwrap().to_string_lossy();
            if index.release(db, &file)?.same.is_empty() {
                // Listed so the person can name its episode, but never matched by itself.
                ("episode", vec![library::parse(&stem).1])
            } else {
                ("movie", vec![library::film(&file)])
            }
        }
    };
    let mut title = titles[0].clone();
    for ep in &titles[1..] {
        let (season, number) = ep.rsplit_once('E').context("Missing episode number")?;
        if !title.starts_with(season) {
            return Ok(());
        }
        title.push('E');
        title.push_str(number);
    }
    let q = grade::read(&p.file_name().unwrap().to_string_lossy(), kind == "episode").quality;
    rows.push(
            json!({"file":name,"kind":kind,"title":title,"quality":q,"episodes":titles.len(),"bytes":facts.len(),"done":done}),
        );
    Ok(())
}
/// The library titles that a downloaded file was matched to.
fn named(kind: &str, title: &str) -> Result<Vec<String>> {
    if kind == "movie" {
        return Ok(vec![title.to_owned()]);
    }
    library::episode_titles(title)
}
/// The videos of finished downloads that wait for their import. As upstream, nothing else is imported by itself.
fn arrivals(db: &Connection) -> Result<Vec<Value>> {
    let waiting = client::waiting(db)?;
    let mut rows = vec![];
    let mut seen = std::collections::HashSet::new();
    let reader = (db, resolve::Index::load(db)?);
    let base = files::downloads();
    for (host, location) in &waiting {
        if let Ok(name) = files::mapped(db, host, location) {
            let path = base.join(&name);
            if seen.insert(path.clone()) && path.exists() {
                candidates(&reader, base, &path, &mut rows)?;
            }
        } else if base.is_dir() && seen.insert(base.into()) {
            // Without a mapping, an old installation still finds a download by its name.
            candidates(&reader, base, base, &mut rows)?;
        }
    }
    let mut known = std::collections::HashSet::new();
    rows.retain(|row| {
        let Some(file) = row["file"].as_str() else { return false };
        known.insert(file.to_owned()) && waiting.iter().any(|(host, location)| client::inside(db, host, location, &base.join(file)))
    });
    settle(db, base, &mut rows)?;
    Ok(rows)
}
pub fn list(db: &Connection, base: &Path) -> Result<Vec<Value>> {
    folder_rows(db, base, base)
}
/// The videos of any folder.
/// Auto Import, which nobody checks file by file, only gets those in folders for titles.
pub fn listed(db: &Connection, folder: &str, auto: bool) -> Result<Vec<Value>> {
    let folder = files::located(folder)?;
    ensure!(folder.exists(), "This folder does not exist");
    let base = placed(&folder)?.0;
    let mut rows = folder_rows(db, base, &folder)?;
    if auto && shelved(base) {
        let shelves = roots::Shelves::load(db)?;
        rows.retain(|row| row["file"].as_str().is_some_and(|file| shelves.hold(&base.join(file))));
    }
    Ok(rows)
}
fn folder_rows(db: &Connection, base: &Path, folder: &Path) -> Result<Vec<Value>> {
    let mut rows = vec![];
    candidates(&(db, resolve::Index::load(db)?), base, folder, &mut rows)?;
    settle(db, base, &mut rows)?;
    Ok(rows)
}
fn settle(db: &Connection, base: &Path, rows: &mut [Value]) -> Result<()> {
    rows.sort_by(|a, b| a["file"].as_str().cmp(&b["file"].as_str()));
    if shelved(base) {
        return Ok(());
    }
    let mut exists = db.prepare_cached("SELECT EXISTS(SELECT 1 FROM imported WHERE source=?1 AND source NOT IN(SELECT source FROM moved_sources))")?;
    for row in rows {
        row["done"] = json!(exists.query_row([row["file"].as_str()], |r| r.get::<_, bool>(0))?);
    }
    Ok(())
}
/// The rows of some files only. A name that is not there, or not a video, has none.
fn file_rows(db: &Connection, base: &Path, names: &[&str]) -> Result<Vec<Value>> {
    if !shelved(base) && base != files::downloads() {
        return list(db, base);
    }
    let reader = (db, resolve::Index::load(db)?);
    let mut rows = vec![];
    for file in names {
        if let Ok(path) = files::located(base.join(file).to_str().context("Unsupported filename")?)
            && path.is_file()
        {
            candidate(&reader, base, &path, &mut rows)?;
        }
    }
    settle(db, base, &mut rows)?;
    Ok(rows)
}
/// What is known about a downloaded file: its own name first, then the release it was downloaded as,
/// then the folder it arrived in.
struct Origin {
    grade: grade::Grade,
    /// Release name, when Slayarr downloaded it.
    release: Option<String>,
    flags: u64,
    waiting: bool,
}
fn origin(db: &Connection, base: &Path, file: &str, tv: bool, mids: &[i64]) -> Result<Origin> {
    use rusqlite::OptionalExtension;
    let path = Path::new(file);
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("Unsupported filename")?;
    let mut out = Origin {
        grade: grade::read(name, tv),
        release: None,
        flags: 0,
        waiting: false,
    };
    // What is known about a file of the library goes before its name.
    if shelved(base)
        && let Some((quality, body)) = recorded(db, &base.join(file))?
    {
        out.grade = out.grade.recorded(quality, &body);
    }
    // No download puts its files there.
    for mid in mids.iter().filter(|_| !shelved(base)) {
        let job = db.prepare_cached("SELECT j.id,j.title,coalesce(f.body,''),m.key FROM job_media g JOIN jobs j ON j.id=g.job JOIN media m ON m.id=g.media_id LEFT JOIN release_flags f ON f.job=j.id WHERE g.media_id=? AND j.state='Awaiting import' ORDER BY j.id DESC LIMIT 1")?.query_row([mid],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?))).optional()?;
        if let Some((job, title, context, key)) = job
            && (base != files::downloads() || allowed_output(db, &key, &base.join(file))?)
        {
            let promised = upgrade::job_grade(db, job)?
                .unwrap_or_else(|| grade::read(title.as_deref().unwrap_or_default(), tv));
            out.grade = out.grade.complete(promised, tv);
            out.release = title;
            out.flags =
                profiles::flag_bits(context.split_once('|').map_or("", |(_, flags)| flags));
            out.waiting = true;
            break;
        }
    }
    if let Some(folder) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        out.grade = out.grade.complete(grade::read(folder, tv), tv);
    }
    if probe::enabled(db)?
        && let probe::Reading::Info(info) = probe::read(db, &base.join(file))?
    {
        out.grade = probe::regrade(&info, out.grade, tv);
    }
    Ok(out)
}
/// The quality and details stored for a file of the library.
fn recorded(db: &Connection, path: &Path) -> Result<Option<(Option<i64>, Value)>> {
    use rusqlite::OptionalExtension;
    db.prepare_cached("SELECT quality,body FROM file_attributes WHERE path=?")?
        .query_row([path.to_string_lossy()], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))
        .optional()?
        .map(|(quality, body)| Ok((quality, serde_json::from_str(&body)?)))
        .transpose()
}
#[cfg(test)]
pub fn link(db: &Connection, base: &Path, root: &Path, file: &str, custom: &str) -> Result<String> {
    manual(db, base, root, file, custom, "link", false)
}
pub fn manual(
    db: &Connection,
    base: &Path,
    root: &Path,
    file: &str,
    custom: &str,
    mode: &str,
    extras: bool,
) -> Result<String> {
    let row = file_rows(db, base, &[file])?
        .into_iter()
        .find(|v| v["file"] == file)
        .with_context(|| format!("File not in {}", base.display()))?;
    link_row(db, base, root, &row, custom, None, mode, extras)
}
/// Import the files that a person ticked, each for the title shown beside it. One that fails does not
/// stop the others. A file may be called an episode whatever its name suggests, as in the folder of a series.
pub fn several(db: &Connection, base: &Path, root: &Path, files: &[Value], mode: &str, extras: bool) -> Result<String> {
    let (done, mut notes) = each(db, base, root, files, mode, extras)?;
    notes.insert(0, format!("Imported {done} of {} files", files.len()));
    Ok(notes.join(". "))
}
/// How many were imported, and why the others were not.
pub fn each(db: &Connection, base: &Path, root: &Path, files: &[Value], mode: &str, extras: bool) -> Result<(usize, Vec<String>)> {
    ensure!(!files.is_empty() && files.len() <= 1000, "Choose up to 1000 files");
    let names: Vec<_> = files.iter().filter_map(|f| f["file"].as_str()).collect();
    let mut rows = file_rows(db, base, &names)?;
    let mut notes = vec![];
    for item in files {
        let file = item["file"].as_str().context("Provide a file")?;
        let title = item["title"].as_str().unwrap_or_default();
        let done = rows
            .iter_mut()
            .find(|r| r["file"] == file)
            .with_context(|| format!("File not in {}", base.display()))
            .and_then(|row| {
                if let Some(kind @ ("movie" | "episode")) = item["kind"].as_str() {
                    row["kind"] = json!(kind);
                    row["episodes"] = json!(named(kind, title)?.len());
                    row["title"] = json!(title);
                }
                link_row(db, base, root, row, title, None, mode, extras)
            });
        if let Err(e) = done {
            notes.push(format!("{file} was not imported. {e}"));
        }
    }
    Ok((files.len() - notes.len(), notes))
}
/// Whether another file already stands for this title, or for an episode of it.
pub fn held(db: &Connection, kind: &str, title: &str, src: &Path) -> Result<bool> {
    use rusqlite::OptionalExtension;
    for one in named(kind, title)? {
        let key = library::resolved_key(db, &one, kind)?;
        let path: Option<Option<String>> = db.prepare_cached("SELECT path FROM media WHERE key=?")?.query_row([key], |r| r.get(0)).optional()?;
        if path.flatten().is_some_and(|p| Path::new(&p) != src && Path::new(&p).is_file()) {
            return Ok(true);
        }
    }
    Ok(false)
}
const AMBIGUOUS: &str = "More than one movie has this title and year";
/// The film that a download was taken for, when several share the name in its file.
fn awaited(db: &Connection, same: &[i64], path: &Path) -> Result<Option<i64>> {
    let mut found = vec![];
    for mid in same {
        let key: String = db.query_row("SELECT key FROM media WHERE id=?", [mid], |r| r.get(0))?;
        if db
            .prepare_cached("SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=? AND j.state='Awaiting import'")?
            .exists([mid])?
            && !unexpected(db, *mid, path)?
            && allowed_output(db, &key, path)?
        {
            found.push(*mid);
        }
    }
    Ok(Some(found).filter(|f| f.len() == 1).map(|f| f[0]))
}
/// What a person says a file is, whatever its name.
struct Choice<'a> {
    mids: &'a [i64],
    grade: Option<grade::Grade>,
}
/// The library titles that a file's name, or the title typed for it, stands for.
fn destined(db: &Connection, row: &Value, kind: &str, custom: &str) -> Result<(String, Vec<String>, Vec<i64>)> {
    let title = if custom.is_empty() {
        row["title"].as_str().unwrap()
    } else {
        custom
    };
    let titles = named(kind, title)?;
    ensure!(
        titles.len() == row["episodes"].as_u64().unwrap_or(1) as usize,
        "Keep all episode numbers for this file"
    );
    if titles.len() > 1 {
        let original = named(kind, row["title"].as_str().unwrap())?;
        ensure!(
            original
                .iter()
                .zip(&titles)
                .all(|(a, b)| a.rsplit_once(" S").map(|x| x.1) == b.rsplit_once(" S").map(|x| x.1)),
            "Keep the original season and episode numbers"
        );
    }
    let tv = kind == "episode";
    let mut mids = vec![];
    for title in &titles {
        let key = library::resolved_key(db, title, kind)?;
        mids.extend(
            db.prepare_cached("SELECT id FROM media WHERE key=?")?
                .query_map([key], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        );
    }
    let mut title = title.to_owned();
    if !tv {
        ensure!(
            library::same_film(db, &title)?.len() < 2,
            "{AMBIGUOUS}. Add {{tmdb-ID}} to the title to choose one"
        );
        // The ID only tells films apart. It is not part of the name.
        if let Some(mid) = mids.first()
            && library::tagged(db, &title)?.is_some()
        {
            title = library::plain(&db.query_row(
                "SELECT title FROM media WHERE id=?",
                [mid],
                |r| r.get::<_, String>(0),
            )?)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        }
    }
    Ok((title, titles, mids))
}
fn link_row(
    db: &Connection,
    base: &Path,
    root: &Path,
    row: &Value,
    custom: &str,
    choice: Option<&Choice>,
    mode: &str,
    companions: bool,
) -> Result<String> {
    let _guard = library::FILE_CHANGES
        .lock()
        .map_err(|_| anyhow::anyhow!("Import interrupted"))?;
    ensure!(matches!(mode, "" | "link" | "copy" | "move"), "Invalid import mode");
    let file = row["file"].as_str().context("Missing file")?;
    ensure!(row["done"] == false || shelved(base), "Already imported");
    let src = base.join(file);
    safe(root)?;
    let kind = row["kind"].as_str().context("Missing media type")?;
    let tv = kind == "episode";
    let (title, titles, mids) = match choice {
        Some(choice) => {
            let titles = choice
                .mids
                .iter()
                .map(|mid| Ok(db.query_row("SELECT title FROM media WHERE id=?", [mid], |r| r.get::<_, String>(0))?))
                .collect::<Result<Vec<_>>>()?;
            let mut title = if tv { titles[0].clone() } else { library::plain(&titles[0]).split_whitespace().collect::<Vec<_>>().join(" ") };
            for more in titles.iter().skip(1) {
                title.push_str(&format!("E{}", more.rsplit_once('E').context("Missing episode number")?.1));
            }
            (title, titles, choice.mids.to_vec())
        }
        None => destined(db, row, kind, custom)?,
    };
    ensure!(
        !mids.is_empty() || !title.is_empty()
            && !title.contains(['\\', '/', ':', '?', '*', '<', '>', '"', '|'])
            && !title.chars().any(char::is_control)
            && !title.starts_with('.')
            && !title.ends_with([' ', '.']),
        "Invalid destination title"
    );
    ensure!(!shelved(base) || !mids.is_empty(), "{title} is not in the library. Add it first");
    let (folder, home) = folders::target(db, root, mids.first().copied(), kind, if tv { &titles[0] } else { &title })?;
    let above = folders::root_of(db, root, &home)?;
    ensure!(
        above.is_dir() || above.parent() == Some(root),
        "The media folder {} is missing",
        above.display()
    );
    let offline = library::offline(db, root)?;
    ensure!(
        !offline.iter().any(|lost| folder.starts_with(lost)),
        library::warning(&offline)
    );
    let mut from = origin(db, base, file, tv, &mids)?;
    if let Some(grade) = choice.and_then(|c| c.grade) {
        from.grade = grade;
    }
    let suffix = if from.grade.quality > 0 {
        format!(" {}", from.grade.label(tv))
    } else {
        String::new()
    };
    // As upstream, a file in the folder of its title stays there under its own name.
    let here = shelved(base) && src.starts_with(&home);
    let mut old = std::collections::BTreeSet::new();
    for mid in mids.iter().filter(|_| !here) {
        let path: Option<String> =
            db.query_row("SELECT path FROM media WHERE id=?", [mid], |r| r.get(0))?;
        if let Some(path) = path.filter(|p| Path::new(p).is_file() && Path::new(p) != src) {
            let mut shared = db.prepare_cached("SELECT id FROM media WHERE path=?")?;
            for other in shared.query_map([&path], |r| r.get::<_, i64>(0))? {
                ensure!(
                    mids.contains(&other?),
                    "Episode file on disk contains more episodes than this file contains"
                );
            }
            old.extend(extras::beside(db, &path)?);
            old.insert(path);
        }
    }
    let name = src.file_name().unwrap().to_string_lossy().into_owned();
    // A season pack's name describes no single file.
    let single = from
        .release
        .as_deref()
        .filter(|s| !tv || !episode::read(s).is_some_and(|i| i.full));
    let release = single.unwrap_or(&name);
    let mut body = json!({"revision":from.grade.json(tv)["revision"]});
    let own = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem);
    // Without a known release, a file named like one speaks for itself.
    let like_release = || {
        own.contains('.') && !own.contains(' ') && grade::release_group(own, tv).is_some() && grade::read(own, tv).quality > 0
    };
    if let Some(release) = single.or_else(|| Some(own).filter(|_| from.release.is_none() && like_release())) {
        body["sceneName"] = json!(release);
    }
    if tv && let Some(info) = episode::read(from.release.as_deref().unwrap_or(&name)) {
        body["releaseType"] = json!(info.kind().1);
    }
    if let Some(group) = grade::release_group(release, tv)
        .or_else(|| from.release.as_deref().and_then(|r| grade::release_group(r, tv)))
    {
        body["releaseGroup"] = json!(group);
    }
    if tv && let Some(hash) = episode::read(release).and_then(|i| i.hash) {
        body["releaseHash"] = json!(hash);
    }
    let edition = grade::edition(release);
    if !tv && !edition.is_empty() {
        body["edition"] = json!(edition);
    }
    if from.flags > 0 {
        body["indexerFlags"] = json!(from.flags);
    }
    if shelved(base)
        && let Some((_, Value::Object(old))) = recorded(db, &src)?
    {
        for (key, value) in old {
            if body[&key].is_null() {
                body[key] = value;
            }
        }
    }
    if here {
        adopt(db, kind, &mids, &home, &src, from.grade.quality, &body)?;
        logs::add(db, &format!("Matched {} in its folder", src.display()))?;
        return Ok(format!("Matched {} in its folder", src.display()));
    }
    let target = |video: &Path| -> Result<PathBuf> {
        let stem = if mids.is_empty() {
            // The library learns this title from the file's name, so the name has to give it.
            format!("{title}{suffix}")
        } else {
            let info = match probe::enabled(db)?.then(|| probe::read(db, video)).transpose()? {
                Some(probe::Reading::Info(info)) => Some(info),
                _ => None,
            };
            let subject = formats::Subject::release(release, tv, from.grade, video.metadata()?.len(), "").for_title(db, mids[0])?;
            naming::stem(
                db,
                &naming::Video {
                    mids: &mids,
                    tv,
                    grade: from.grade,
                    body: &body,
                    path: &src,
                    info,
                    formats: naming::format_labels(db, mids[0], &subject, release)?,
                    fresh: true,
                },
            )?
        };
        let name = format!("{stem}.{}", video.extension().context("Missing file extension")?.to_string_lossy());
        files::component(&name)?;
        Ok(folder.join(name))
    };
    let mut dest = target(&src)?;
    // Reports name the download this came from, and the files it replaces while they are still there.
    let job = client::awaited(db, &mids, &src)?.first().copied();
    let mut gone: Vec<_> = old.iter().map(|path| notices::before_removal(db, path)).collect();
    let mut replaces: Vec<String> = old.into_iter().collect();
    let moving = mode == "move";
    // Moving starts with a link as well, so that nothing is lost when a later step fails.
    let copy = !moving && (mode == "copy" || !preferences::flag(db, "hardlinks")?);
    let (mut made, mut bring, mut retired, mut new) = (None, true, vec![], vec![]);
    if !mids.is_empty() && script::wanted(db)? {
        safe(&src)?;
        let way = if moving { "Move" } else if copy { "Copy" } else { "HardLinkOrCopy" };
        let videos: Vec<_> = replaces.iter().filter(|p| files::video(Path::new(p))).cloned().collect();
        let plan = notices::Import { mids: &mids, job, source: &src, destination: &dest, replaced: &[] };
        let mut notice = notices::importing(db, &plan, from.grade, &body, release, &videos)?;
        new = folders::missing(&folder)?;
        folders::create(&new)?;
        // As upstream, the old files are out of the way before the script starts.
        let asked = retire(db, kind, &replaces).and_then(|gone| {
            retired = gone;
            for (row, path) in notice["replaced"].as_array_mut().into_iter().flatten().zip(&videos) {
                if let Some(old) = retired.iter().find(|r| r.path == Path::new(path)) {
                    row["recycleBinPath"] = json!(std::env::current_dir()?.join(&old.saved));
                }
            }
            let answer = script::run(db, &src, &dest, way, &notice)?;
            bring = answer.carry;
            if answer.decision == script::Decision::Defer {
                return Ok(());
            }
            let file = match &answer.file {
                Some(file) => script::inside(&home, file)?,
                None => dest.clone(),
            };
            ensure!(file.is_file(), "The import script finished, but there is no file at {}", file.display());
            let first = dest.clone();
            dest = if answer.decision == script::Decision::Rename { target(&file)? } else { file.clone() };
            ensure!(file == dest || !dest.try_exists()?, "Destination already exists");
            made = Some(file);
            for extra in &answer.extras {
                if let Err(e) = script::inside(&home, extra).and_then(|path| follow(&path, &first, &dest)) {
                    db.execute("INSERT INTO events(note) VALUES(?)", [format!("The import script named the extra file {extra}: {e}")])?;
                }
            }
            Ok(())
        });
        if let Err(e) = asked {
            reinstate(db, &retired)?;
            folders::discard(&new);
            return Err(e);
        }
        replaces.clear();
    }
    let mut entries = vec![(src.clone(), dest.clone())];
    if companions && bring {
        append_companions(&src, &dest, &mut entries)?;
    }
    let known = Known {
        kind,
        mids: &mids,
        quality: from.grade.quality,
        body: body.clone(),
        replaces,
        home: mids.first().map(|mid| (*mid, home.clone())),
        retired,
        made,
    };
    let (copied, mut recycled) = match write_entries(db, base, &entries, copy, &known) {
        Ok(done) => done,
        Err(e) => {
            reinstate(db, &known.retired)?;
            folders::discard(&new);
            return Err(e);
        }
    };
    attributes::permit(db, new.iter().map(PathBuf::as_path))?;
    recycled.extend(known.retired.iter().map(|r| (r.path.clone(), r.saved.clone())));
    let scripted = known.made.is_some();
    if !scripted {
        probe::carry(db, &src, &dest)?;
    } else if probe::enabled(db)? {
        probe::read(db, &dest)?;
    }
    let video = extras::Video {
        base,
        src: &src,
        dest: &dest,
        tv,
        mids: &mids,
    };
    let others = if bring { extras::carry(db, &video, copy, &entries)? } else { vec![] };
    client::imported(db, &mids, &src)?;
    if scripted && !src.try_exists()? {
        db.execute("INSERT OR IGNORE INTO moved_sources(source) VALUES(?)", [source_name(base, &src)?])?;
    }
    if moving {
        // The script decides what becomes of the video that it was given.
        for from in entries.iter().skip(usize::from(scripted)).map(|(from, _)| from).chain(&others) {
            let removed = fs::remove_file(from).map_err(anyhow::Error::from).and_then(|()| {
                db.execute("INSERT OR IGNORE INTO moved_sources(source) VALUES(?)", [source_name(base, from)?])?;
                Ok(())
            });
            if let Err(e) = removed {
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("{} was imported but not removed: {e}", from.display())])?;
            }
        }
    }
    for (path, _) in &recycled {
        logs::add(db, &format!("Recycled {}, which was replaced", path.display()))?;
    }
    logs::add(db, &format!("Imported {} to {}", src.display(), dest.display()))?;
    let replaced: Vec<_> = gone.drain(..).zip(recycled).filter_map(|(gone, (_, saved))| Some((gone?, saved))).collect();
    notices::imported(db, &notices::Import { mids: &mids, job, source: &src, destination: &dest, replaced: &replaced });
    Ok(format!(
        "{} {} files to {}",
        if scripted {
            "The script imported"
        } else if moving {
            "Moved"
        } else if copied { "Copied" } else { "Linked" },
        entries.len(),
        folder.display()
    ))
}
/// Take a file that is already in the folder of its title for that title. This is no new download, so as
/// upstream it has no history and nobody is told. Other files that could be meant stay, but come second.
fn adopt(db: &Connection, kind: &str, mids: &[i64], home: &Path, src: &Path, quality: i64, body: &Value) -> Result<()> {
    safe(src)?;
    let path = src.to_str().context("Unsupported filename")?;
    let mut rivals = vec![];
    let mut other = db.prepare_cached("SELECT 1 FROM media WHERE id=? AND path IS NOT NULL AND path<>?")?;
    let mut contested = false;
    for mid in mids {
        contested |= other.exists(params![mid, path])?;
    }
    if contested {
        let index = resolve::Index::load(db)?;
        let mut keys = std::collections::HashSet::new();
        for mid in mids {
            keys.insert(db.query_row("SELECT key FROM media WHERE id=?", [mid], |r| r.get::<_, String>(0))?);
        }
        let mut videos = vec![];
        files::media_files(home, home, &mut videos);
        for video in videos.iter().filter_map(|v| v["path"].as_str()).filter(|p| *p != path) {
            for title in index.file(db, video, false)?.map(|(_, titles)| titles).unwrap_or_default() {
                if keys.contains(&library::resolved_key(db, &title, kind)?) {
                    rivals.push(video.to_owned());
                    break;
                }
            }
        }
    }
    let tx = writing(db)?;
    folders::keep(&tx, mids[0], home)?;
    for mid in mids {
        let own: Option<String> = tx.query_row("SELECT path FROM media WHERE id=?", [mid], |r| r.get(0))?;
        rivals.extend(own.filter(|p| p != path));
    }
    for rival in rivals {
        tx.execute("INSERT OR IGNORE INTO passed_over(path) VALUES(?)", [rival])?;
    }
    tx.execute("DELETE FROM passed_over WHERE path=?", [path])?;
    tx.execute("DELETE FROM ignored_files WHERE path=?", [path])?;
    tx.execute("UPDATE media SET path=NULL,quality=-1 WHERE path=?1 AND id NOT IN (SELECT value FROM json_each(?2))", params![path, json!(mids).to_string()])?;
    for mid in mids {
        tx.execute("UPDATE media SET path=?,quality=? WHERE id=?", params![path, quality, mid])?;
    }
    tx.execute("INSERT OR REPLACE INTO file_attributes(path,quality,body) VALUES(?,?,?)", params![path, quality, body.to_string()])?;
    tx.commit()?;
    Ok(())
}
/// The same file is tried on every cycle, but its reason is only news once.
/// Whether this is news.
fn skip(db: &Connection, file: &str, reason: &str) -> Result<bool> {
    let new = db.execute(
        "INSERT INTO events(note) SELECT ?1 WHERE NOT EXISTS(SELECT 1 FROM events WHERE note=?1)",
        [format!("Skipped {file}: {reason}")],
    )?;
    Ok(new > 0)
}
pub fn automatic(db: &mut Connection) -> Result<usize> {
    process(db, files::downloads(), Path::new("media"))
}
pub fn process(db: &mut Connection, base: &Path, destination: &Path) -> Result<usize> {
    sweep(db, base, destination, None, "link").map(|done| done.len())
}
/// What an import that a person or script asked for does with the files. Only a client that still
/// needs them keeps them, unless told otherwise.
fn method(db: &Connection, mode: &str, download: Option<&str>) -> &'static str {
    match (mode, download) {
        ("move", _) => "move",
        ("copy", _) => "link",
        (_, Some(remote)) if !client::movable(db, remote).unwrap_or(false) => "link",
        _ => "move",
    }
}
/// Delete the folder of a finished download, unless a video or an archive is left in it.
fn clear(db: &Connection, folder: &Path, tv: bool, mids: &[i64]) -> Result<()> {
    if folder == files::downloads() || !folder.is_dir() {
        return Ok(());
    }
    files::located(folder.to_str().context("Unsupported filename")?)?;
    let mut left = vec![folder.to_owned()];
    while let Some(path) = left.pop() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                left.push(path);
                continue;
            }
            let archive = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rar")) && entry.metadata()?.len() > 10 << 20;
            if archive || files::video(&path) && !probe::objections(db, &path, tv, mids)?.iter().any(|o| o.0 == "sample") {
                return Ok(());
            }
        }
    }
    fs::remove_dir_all(folder)?;
    Ok(())
}
/// How a client wants its files imported. Copy means a hard link or a copy, as upstream.
pub fn mode(v: &Value) -> Result<&'static str> {
    Ok(match v {
        Value::Null => "auto",
        Value::Number(n) => ["auto", "move", "copy"][n.as_u64().filter(|n| *n < 3).context("Unknown import mode")? as usize],
        _ => ["auto", "move", "copy"]
            .into_iter()
            .find(|known| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(known)))
            .context("Unknown import mode")?,
    })
}
/// Import one finished folder or file, because a client said that it is there.
pub fn folder(db: &mut Connection, order: &Value, tv: bool) -> Result<(String, bool)> {
    let path = order["path"].as_str().context("A path must be provided")?;
    if !Path::new(path).exists() {
        return Ok((format!("{path} does not exist"), false));
    }
    let path = files::located(path)?;
    ensure!(!roots::Shelves::load(db)?.near(&path), "{} is a library folder", path.display());
    let download = order["downloadClientId"].as_str().map(|id| client::remote(db, id)).transpose()?.flatten();
    let method = method(db, order["mode"].as_str().unwrap_or("auto"), download.as_deref());
    let done = sweep(db, files::downloads(), Path::new("media"), Some((&path, tv)), method)?;
    let n = done.len();
    if method == "move" && n > 0 {
        // A folder is only that of a download when its name says what it holds.
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        let look = resolve::Index::load(db)?.release(db, name)?;
        if !look.mids.is_empty() || look.series.is_some() {
            if let Err(e) = clear(db, &path, tv, &done.concat()) {
                db.execute("INSERT INTO events(note) VALUES(?)", [format!("{} was not deleted after importing: {e}", path.display())])?;
            }
        }
    }
    Ok((if n > 0 { format!("Imported {n} files") } else { "Failed to import".into() }, n > 0))
}
/// Import files that a person identified. One that fails does not stop the others.
pub fn chosen(db: &mut Connection, order: &Value) -> Result<(String, bool)> {
    let tv = order["tv"] == true;
    let kind = if tv { "episode" } else { "movie" };
    let (mut done, mut notes, mut jobs) = (vec![], vec![], std::collections::BTreeMap::<String, usize>::new());
    let mut folders = std::collections::BTreeMap::<String, Vec<i64>>::new();
    let all = order["files"].as_array().context("Missing files")?;
    for item in all {
        let name = item["path"].as_str().unwrap_or("A file without a path");
        let download = item["downloadId"].as_str().map(|id| client::remote(db, id)).transpose()?.flatten();
        let method = method(db, order["mode"].as_str().unwrap_or("auto"), download.as_deref());
        match pick(db, item, tv, kind, method) {
            Ok(mids) => {
                if let Some(id) = download {
                    *jobs.entry(id.clone()).or_default() += mids.len();
                    folders.entry(id).or_default().extend(&mids);
                }
                done.push((mids[0], item));
            }
            Err(e) => notes.push(format!("{name} was not imported. {e}")),
        }
    }
    if !done.is_empty() {
        library::scan(db)?;
    }
    for (mid, item) in &done {
        let mut facts = json!({});
        for key in ["languages", "releaseGroup", "indexerFlags"] {
            // Nothing chosen keeps what the file's own name says.
            if item[key].as_array().is_some_and(|a| !a.is_empty()) || item[key].is_i64() || item[key].as_str().is_some_and(|s| !s.is_empty()) {
                facts[key] = item[key].clone();
            }
        }
        if let Err(e) = crate::file_editor::write(db, kind, "v3", &mid.to_string(), &facts) {
            notes.push(format!("The details of a file were not saved. {e}"));
        }
    }
    // The download is finished once as many titles came out of it as it was taken for.
    for (remote, count) in jobs {
        db.execute("INSERT INTO transfer_state(job,imported) SELECT t.job,1 FROM transfers t JOIN jobs j ON j.id=t.job WHERE t.remote=?1 AND j.state='Awaiting import' AND (SELECT count(*) FROM job_media WHERE job=j.id)<=?2 ON CONFLICT(job) DO UPDATE SET imported=1", params![remote, count as i64])?;
        db.execute("UPDATE jobs SET state='Completed' WHERE state='Awaiting import' AND id IN (SELECT job FROM transfers WHERE remote=?1) AND (SELECT count(*) FROM job_media WHERE job=jobs.id)<=?2", params![remote, count as i64])?;
    }
    for (id, mids) in folders {
        let result = (|| -> Result<()> {
            if client::movable(db, &id)? && let Some(path) = client::folder(db, &id)? {
                clear(db, &path, tv, &mids)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            db.execute("INSERT INTO events(note) VALUES(?)", [format!("The folder of a download was not deleted after importing: {e}")])?;
        }
    }
    let good = notes.is_empty();
    notes.insert(0, format!("Imported {} of {} files", done.len(), all.len()));
    Ok((notes.join(". "), good))
}
fn pick(db: &Connection, item: &Value, tv: bool, kind: &str, method: &str) -> Result<Vec<i64>> {
    let path = files::located(item["path"].as_str().context("Provide a path")?)?;
    ensure!(path.is_file() && files::video(&path), "It is not a video");
    let (base, file) = placed(&path)?;
    let ids: Vec<i64> = if tv {
        serde_json::from_value(item["episodeIds"].clone()).context("Choose its episodes")?
    } else {
        item["movieId"].as_i64().into_iter().collect()
    };
    ensure!(!ids.is_empty() && ids.len() <= 100, "Choose what it is");
    let mids = db
        .prepare_cached("SELECT m.id,coalesce(d.series,''),coalesce(d.season,0) FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE m.kind=?1 AND m.id IN (SELECT value FROM json_each(?2)) ORDER BY d.season,d.episode")?
        .query_map(params![kind, json!(ids).to_string()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(mids.len() == ids.len(), "Unknown title");
    ensure!(mids.iter().all(|m| (&m.1, m.2) == (&mids[0].1, mids[0].2)), "Choose episodes of one season");
    let grade = match item["quality"]["quality"]["id"].as_i64().filter(|n| *n > 0) {
        Some(id) => {
            let quality = grade::accept(id, tv).context("Unknown quality")?;
            Some(grade::Grade::of(quality).recorded(Some(quality), &json!({"revision":item["quality"]["revision"]})))
        }
        None => None,
    };
    let mids = mids.into_iter().map(|m| m.0).collect::<Vec<_>>();
    let done = !shelved(base) && db.prepare_cached("SELECT 1 FROM imported WHERE source=?1 AND source NOT IN(SELECT source FROM moved_sources)")?.exists([file])?;
    let row = json!({"file":file,"kind":kind,"done":done});
    link_row(db, base, Path::new("media"), &row, "", Some(&Choice { mids: &mids, grade }), method, false)?;
    Ok(mids)
}
const UNVERIFIED: &str = "TheXEM has not confirmed the number of this episode yet, so it needs manual import";
fn rejected(why: &str) -> Outcome {
    Outcome::Rejected(vec![why.to_owned()])
}
/// As in Radarr, a download was taken for a film, so its files are that film even when their names,
/// which are often scrambled on Usenet, say nothing. A name that means another title still counts.
fn adopt_names(db: &Connection, base: &Path, rows: &mut [Value]) -> Result<()> {
    for row in rows.iter_mut().filter(|r| r["done"] != true) {
        let file = row["file"].as_str().context("Missing file")?.to_owned();
        let Some(mid) = client::film_of(db, &base.join(&file))? else { continue };
        let (kind, title) = (row["kind"].as_str().unwrap_or_default(), row["title"].as_str().unwrap_or_default());
        let known = if kind == "movie" {
            !library::same_film(db, title)?.is_empty()
        } else {
            let mut any = false;
            for title in named(kind, title).unwrap_or_default() {
                let key = library::resolved_key(db, &title, kind)?;
                any |= db.prepare_cached("SELECT 1 FROM media WHERE key=?")?.exists([key])?;
            }
            any
        };
        if known {
            continue;
        }
        row["kind"] = json!("movie");
        row["title"] = json!(resolve::writable(library::label(db, mid)?));
        row["episodes"] = json!(1);
        row["quality"] = json!(origin(db, base, &file, false, &[mid])?.grade.quality);
    }
    Ok(())
}
/// Why the sound of a file keeps it from being imported by itself.
fn unheard(db: &Connection, audio: &audio::Rules, base: &Path, file: &str, tv: bool, mids: &[i64]) -> Result<Option<String>> {
    let Some(mid) = mids.first() else { return Ok(None) };
    let Some(wish) = audio.wish(db, *mid)?.filter(|w| w.force) else { return Ok(None) };
    Ok(wish.refusal(&sound(db, &wish, base, file, tv, mids)?))
}
fn sound(db: &Connection, wish: &audio::Wish, base: &Path, file: &str, tv: bool, mids: &[i64]) -> Result<audio::Sound> {
    let from = origin(db, base, file, tv, mids)?;
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    audio::of_file(db, wish, &base.join(file), from.release.as_deref().unwrap_or(name))
}
/// Whether a new file has the preferred sound, so that it goes before others of its quality.
/// One that may still be growing is not looked at.
fn pleasing(db: &Connection, audio: &audio::Rules, base: &Path, row: &Value, complete: bool) -> Result<bool> {
    let (kind, file) = (row["kind"].as_str().context("Missing kind")?, row["file"].as_str().context("Missing file")?);
    if row["done"] == true || !complete && base.join(file).metadata()?.modified()?.elapsed()?.as_secs() < 300 {
        return Ok(false);
    }
    let title = named(kind, row["title"].as_str().unwrap_or_default())?.into_iter().next().context("Missing title")?;
    let mid: i64 = db.prepare_cached("SELECT id FROM media WHERE key=?")?.query_row([library::resolved_key(db, &title, kind)?], |r| r.get(0))?;
    let Some(wish) = audio.wish(db, mid)? else { return Ok(false) };
    Ok(wish.fits(&sound(db, &wish, base, file, kind == "episode", &[mid])?))
}
/// `only` names one folder or file and the library it is for. A client vouches that it is complete.
fn sweep(db: &mut Connection, base: &Path, destination: &Path, only: Option<(&Path, bool)>, method: &str) -> Result<Vec<Vec<i64>>> {
    use rusqlite::OptionalExtension;
    let mut done = vec![];
    let mut rows = match only {
        Some((path, _)) => folder_rows(db, base, path)?,
        None if base == files::downloads() => arrivals(db)?,
        None => list(db, base)?,
    };
    if base == files::downloads() {
        adopt_names(db, base, &mut rows)?;
    }
    if let Some((_, tv)) = only {
        rows.retain(|r| (r["kind"] == "episode") == tv);
    }
    let audio = audio::Rules::load(db)?;
    rows.sort_by_cached_key(|r| {
        std::cmp::Reverse((
            r["quality"].as_i64().map_or(-1, grade::order),
            pleasing(db, &audio, base, r, only.is_some()).unwrap_or(false),
            r["bytes"].as_u64(),
        ))
    });
    let judge = quality::Judge::load(db)?;
    let formats = policy::Profiles::load(db)?;
    let mut imported = std::collections::HashSet::new();
    // Titles whose best file is still being looked at. A lesser one must not get ahead of it.
    let mut checking = std::collections::HashSet::new();
    // What the queue can say about each file that is not imported.
    let mut outcomes = std::collections::BTreeMap::new();
    for row in rows {
        let file = row["file"].as_str().unwrap();
        let mut outcome = |what: Outcome| drop(outcomes.insert(file.to_owned(), what));
        if row["done"] == true {
            outcome(rejected("Already imported"));
            continue;
        }
        if row["bytes"].as_u64().unwrap() == 0 || base.join(format!("{file}.aria2")).exists() {
            outcome(rejected("The file is not complete"));
            continue;
        }
        let Ok(changed) = base.join(file).metadata().and_then(|m| m.modified()) else {
            outcome(rejected("The file is gone"));
            continue;
        };
        let settled = changed.elapsed().is_ok_and(|age| age.as_secs() >= 300) || only.is_some();
        let mut keys = Vec::new();
        let mut mids = Vec::new();
        let mut eligible = true;
        let mut row = row.clone();
        if row["kind"] == "movie" {
            let same = library::same_film(db, row["title"].as_str().unwrap())?;
            if same.len() > 1
                && let Some(mid) = awaited(db, &same, &base.join(file))?
            {
                row["title"] = json!(library::label(db, mid)?);
            } else if same.len() > 1 {
                if settled {
                    skip(db, file, AMBIGUOUS)?;
                }
                outcome(rejected(AMBIGUOUS));
                continue;
            }
        }
        let Ok(titles) = named(
            row["kind"].as_str().unwrap(),
            row["title"].as_str().unwrap(),
        ) else {
            outcome(rejected("Unable to parse file"));
            continue;
        };
        let mut why = vec![];
        for title in titles {
            let key = library::resolved_key(db, &title, row["kind"].as_str().unwrap())?;
            let found=db.prepare_cached("SELECT m.id,m.target,m.tags FROM media m WHERE key=?1 AND (EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND j.state='Awaiting import') OR (?2 OR monitored=1) AND (kind='movie' OR (air='' AND NOT EXISTS (SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb')) OR date(air)<=date('now'))) AND NOT EXISTS(SELECT 1 FROM details d JOIN pending_links l ON l.series=d.series WHERE d.media_id=m.id) AND (NOT EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job JOIN transfers t ON t.job=j.id WHERE g.media_id=m.id AND j.state='Queued') OR EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job JOIN outputs o ON o.job=j.id WHERE g.media_id=m.id AND j.state='Awaiting import'))")?.query_row(params![key,only.is_some()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?))).optional()?;
            mids.extend(found.as_ref().map(|(mid, _, _)| *mid));
            let wanted = match found {
                Some((mid, _, _)) if base == files::downloads() && unexpected(db, mid, &base.join(file))? => {
                    why.push(format!("File parsed as {title}, which was not part of the grabbed release"));
                    false
                }
                Some((mid, _, _)) if base == files::downloads() && only.is_none() && foreign(db, mid, &base.join(file))? => {
                    why.push("The download was grabbed without a title".to_owned());
                    false
                }
                Some((mid, _, _)) if scene::of(db, mid)?.unverified => {
                    why.push(UNVERIFIED.to_owned());
                    false
                }
                Some((mid, profile, tags)) => {
                    let tv = row["kind"] == "episode";
                    let from = origin(db, base, file, tv, &[mid])?;
                    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
                    let title = from.release.as_deref().unwrap_or(name);
                    let subject = formats::Subject::release(
                        title,
                        tv,
                        from.grade,
                        row["bytes"].as_u64().unwrap_or(0),
                        "",
                    )
                    .for_title(db, mid)?;
                    let score = formats.score(profile, &tags::read(&tags), title, &subject).0;
                    let old = formats.existing(db, mid)?;
                    if from.waiting || only.is_some() {
                        let verdict = judge.import(profile, from.grade, score, old.as_ref());
                        why.extend(verdict.as_ref().err().map(ToString::to_string));
                        verdict
                    } else {
                        // Nobody asked for this file, so it must be one Slayarr would have chosen.
                        let new = quality::Candidate {
                            grade: from.grade,
                            score,
                            title,
                            tv,
                            feed: false,
                        };
                        let verdict = judge.grab(profile, &new, old.as_ref());
                        why.extend(verdict.as_ref().err().map(ToString::to_string));
                        verdict
                    }
                    .is_ok()
                }
                None => {
                    why.push(if row["kind"] == "movie" { "Unknown Movie" } else { "Invalid season or episode" }.to_owned());
                    false
                }
            };
            if wanted && (imported.contains(&key) || keys.contains(&key)) {
                why.push("Another file was already imported for it".to_owned());
            }
            if !wanted
                || imported.contains(&key)
                || keys.contains(&key)
                || (base == files::downloads() && only.is_none() && !allowed_output(db, &key, &base.join(file))?)
            {
                eligible = false;
                break;
            }
            keys.push(key);
        }
        if !eligible {
            // Files that wait for nobody are not explained, so they need no closer look.
            if !mids.is_empty() && !client::awaited(db, &mids, &base.join(file))?.is_empty() {
                why.extend(probe::objections(db, &base.join(file), row["kind"] == "episode", &mids)?.iter().map(|o| o.1.to_owned()));
            }
            outcome(Outcome::Rejected(why));
            continue;
        }
        if row["kind"] == "episode"
            && let Some(reason) = client::refused(db, &mids, &base.join(file))?
        {
            outcome(Outcome::Rejected(vec![reason]));
            continue;
        }
        // The client says when its download is finished. Other files must have settled first.
        if settled || !client::awaited(db, &mids, &base.join(file))?.is_empty() {
            let objections =
                probe::objections(db, &base.join(file), row["kind"] == "episode", &mids)?;
            if let Some((_, reason)) = objections.first() {
                skip(db, file, reason)?;
                outcome(Outcome::Rejected(objections.iter().map(|o| o.1.to_owned()).collect()));
                continue;
            }
            if keys.iter().any(|k| checking.contains(k)) {
                outcome(Outcome::Checking);
                continue;
            }
            let path = base.join(file);
            let verdict = match unheard(db, &audio, base, file, row["kind"] == "episode", &mids)? {
                Some(reason) => nudity::Verdict::Held(reason),
                None if only.is_some() => nudity::awaited(db, &path, &mids)?,
                None => nudity::verdict(db, &path, &mids)?,
            };
            match verdict {
                nudity::Verdict::Clear => (),
                nudity::Verdict::Waiting => {
                    checking.extend(keys);
                    outcome(Outcome::Checking);
                    continue;
                }
                nudity::Verdict::Held(reason) => {
                    let new = skip(db, file, &reason)?;
                    notices::held(db, new, &client::awaited(db, &mids, &path)?, &mids, &path, &reason);
                    outcome(Outcome::Held(reason));
                    continue;
                }
            }
            match link_row(db, base, destination, &row, "", None, method, false) {
                Ok(_) => {
                    imported.extend(keys);
                    done.push(mids);
                    outcome(Outcome::Imported);
                }
                Err(e) => {
                    skip(db, file, &e.to_string())?;
                    outcome(Outcome::Failed(e.to_string()));
                }
            }
        }
    }
    if !done.is_empty() {
        library::scan_dir(db, destination)?;
        if destination == Path::new("media") {
            crate::attributes::settle(db)?;
            probe::refresh(db)?;
        }
    }
    if base == files::downloads() && only.is_none() {
        client::explain(db, &outcomes)?;
    }
    Ok(done)
}

// The manual import API evaluates candidates. Only explicit import commands create a link.
pub fn preview(
    db: &Connection,
    tv: bool,
    version: &str,
    f: &Fields,
    requests: Option<&Value>,
) -> Result<Value> {
    use rusqlite::OptionalExtension;
    let by_download = ["downloadId", "downloadIds"].iter().any(|k| f.get(*k).is_some_and(|s| !s.is_empty()));
    if requests.is_none() && !by_download
        && let Some(id) = f.get(if tv { "seriesId" } else { "movieId" }).filter(|s| !s.is_empty())
    {
        let season = f.get("seasonNumber").filter(|s| !s.is_empty()).map(|s| s.parse()).transpose()?;
        return in_library(db, tv, version, id.parse()?, season);
    }
    let folder = f.get("folder").filter(|s| !s.is_empty()).map(|raw| files::located(raw)).transpose()?;
    ensure!(folder.as_ref().is_none_or(|folder| folder.is_dir()), "This folder does not exist");
    let outputs = download_paths(db, f)?;
    let numeric =
        |name: &str| -> Result<Option<i64>> { Ok(f.get(name).map(|v| v.parse()).transpose()?) };
    let scope = numeric(if tv { "seriesId" } else { "movieId" })?;
    let season = numeric("seasonNumber")?;
    let hide = f
        .get("filterExistingFiles")
        .is_some_and(|s| s == "true" || s == "1");
    let mut pending = HashMap::new();
    if let Some(v) = requests {
        for item in v
            .as_array()
            .filter(|a| a.len() <= 1000)
            .context("Expected up to 1000 items")?
        {
            let path = files::located(item["path"].as_str().context("Provide path")?)?;
            ensure!(
                path.is_file() && files::video(&path),
                "Invalid file"
            );
            ensure!(pending.insert(path, item).is_none(), "Duplicate path");
        }
        if pending.is_empty() {
            return Ok(json!([]));
        }
    }
    let mut out = vec![];
    let mut series = HashMap::new();
    let kind = if tv { "episode" } else { "movie" };
    let mut lookup = db.prepare_cached("SELECT id FROM media WHERE key=? AND kind=?")?;
    let mut candidates = std::collections::BTreeMap::new();
    if requests.is_some() {
        for base in [files::downloads(), Path::new("media")] {
            let own = pending.keys().filter_map(|p: &PathBuf| placed(p).ok()).filter(|(at, _)| *at == base);
            let names: Vec<_> = own.map(|(_, name)| name).collect();
            if !names.is_empty() {
                for row in file_rows(db, base, &names)? {
                    candidates.insert(base.join(row["file"].as_str().unwrap()), (row, None));
                }
            }
        }
    } else if outputs.is_empty() {
        let Some(folder) = &folder else { return Ok(json!([])) };
        let base = placed(folder)?.0;
        for row in folder_rows(db, base, folder)? {
            candidates.insert(base.join(row["file"].as_str().unwrap()), (row, None));
        }
    } else {
        let base = files::downloads();
        for (download, location) in &outputs {
            let root = location.as_path();
            let root = match &folder {
                Some(folder) if folder.starts_with(root) => folder,
                Some(folder) if !root.starts_with(folder) => continue,
                _ => root,
            };
            for row in folder_rows(db, base, root)? {
                let file = base.join(row["file"].as_str().unwrap());
                if !file.starts_with(location) {
                    continue;
                }
                ensure!(
                    candidates.insert(file, (row, Some(download))).is_none(),
                    "Ambiguous download path"
                );
            }
        }
    }
    let judge = quality::Judge::load(db)?;
    let formats = policy::Profiles::load(db)?;
    let audio = audio::Rules::load(db)?;
    let here = std::env::current_dir()?;
    for (path, (row, download)) in candidates {
        let (base, file) = placed(&path)?;
        let edit = pending.remove(&path);
        if requests.is_some() && edit.is_none() {
            continue;
        }
        // Every video of a download for this app counts, whatever its own name suggests.
        let ours = match download {
            Some(id) => db
                .prepare_cached("SELECT 1 FROM transfers t JOIN job_media g ON g.job=t.job JOIN media m ON m.id=g.media_id WHERE t.remote=? AND m.kind=?")?
                .exists(params![id, kind])?,
            None => false,
        };
        if edit.is_none() && (row["kind"] != kind && !ours || hide && row["done"] == true) {
            continue;
        }
        let stem = path.file_stem().unwrap().to_string_lossy();
        let spoken = match probe::read(db, &path)? {
            probe::Reading::Info(info) if probe::enabled(db)? => probe::languages(&info),
            _ => vec![],
        };
        let mut data = json!({"id":number(&here.join(&path)),"path":here.join(&path),"relativePath":folder.as_ref().and_then(|folder| path.strip_prefix(folder).ok()).unwrap_or(Path::new(file)),"name":stem,"folderName":path.parent().and_then(|p|p.file_name()).and_then(|s|s.to_str()).unwrap_or(""),"size":row["bytes"],"languages":languages::list(&spoken),"rejections":[]});
        if let Some(download) = download {
            data["downloadId"] = json!(download);
        }
        let found = row["title"].as_str().unwrap_or_default();
        let names = named(row["kind"].as_str().unwrap_or_default(), found)
            .unwrap_or_else(|_| vec![found.to_owned()]);
        let mut ids = vec![];
        if let Some(v) = edit {
            // An unknown language or quality is not a choice. The name decides then.
            let unknown = |l: &Value| l.as_array().is_none_or(|a| a.is_empty() || a.len() == 1 && a[0]["id"].as_i64().unwrap_or(0) == 0);
            for key in ["id", "languages"] {
                if let Some(value) = v.get(key).filter(|x| !x.is_null() && (key == "id" || !unknown(x))) {
                    data[key] = value.clone();
                }
            }
            if tv {
                if let Some(selected) = v["episodeIds"].as_array().filter(|a| !a.is_empty()) {
                    ensure!(selected.len() <= 100, "Too many episodes");
                    for id in selected {
                        let id = id.as_i64().context("Invalid episode ID")?;
                        ensure!(!ids.contains(&id), "Duplicate episode");
                        ids.push(id);
                    }
                }
            } else if let Some(id) = v["movieId"].as_i64().filter(|id| *id > 0) {
                ids.push(id)
            }
        }
        let mut missing = false;
        // A season without episodes stays as it was chosen.
        let undecided = edit.filter(|v| tv && ids.is_empty() && v["seasonNumber"].is_i64());
        let given = edit.and_then(|v| v["seriesId"].as_i64()).filter(|id| tv && *id > 0);
        if undecided.is_some() {
        } else if let (true, Some(sid)) = (ids.is_empty(), given) {
            let info = episode::read_path(&path.to_string_lossy()).unwrap_or_default();
            ids = db
                .prepare_cached("SELECT d.media_id FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series WHERE a.id=?1 AND d.season IN (SELECT value FROM json_each(?2)) AND d.episode IN (SELECT value FROM json_each(?3)) ORDER BY d.season,d.episode")?
                .query_map(params![sid, json!(info.seasons).to_string(), json!(info.episodes).to_string()], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        } else if ids.is_empty() {
            for title in names {
                if !tv && library::same_film(db, &title)?.len() > 1 {
                    missing = true;
                    continue;
                }
                let key = library::resolved_key(db, &title, kind)?;
                if let Some(id) = lookup
                    .query_row(params![key, kind], |r| r.get::<_, i64>(0))
                    .optional()?
                {
                    ids.push(id)
                } else {
                    missing = true
                }
            }
        }
        let mut objections = probe::objections(db, &path, tv, &ids)?;
        // As upstream, a file that is already in the folder of its title is not doubted.
        let here = shelved(base)
            && match ids.first() {
                Some(mid) => folders::home(db, *mid)?.0.is_some_and(|home| path.starts_with(home)),
                None => false,
            };
        if here {
            objections.retain(|(code, _)| matches!(*code, "multiPartMovie" | "noAudio"));
        }
        let known = ids.clone();
        let mut from = origin(db, base, file, tv, &ids)?;
        if let Some(chosen) = edit.map(|v| &v["quality"])
            && let Some(id) = chosen["quality"]["id"].as_i64().filter(|n| *n > 0)
        {
            from.grade = from.grade.recorded(Some(grade::accept(id, tv).context("Unknown quality")?), chosen);
        }
        data["quality"] = from.grade.json(tv);
        data["qualityWeight"] = json!(grade::weight(from.grade.quality, tv) + from.grade.real * 10 + from.grade.version);
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        // A season pack's name describes no single file.
        let release = from.release.as_deref().filter(|s| !tv || !episode::read(s).is_some_and(|i| i.full)).unwrap_or(name);
        let asked = |key: &str| edit.map(|v| &v[key]).filter(|v| !v.is_null());
        let group = asked("releaseGroup").and_then(|g| g.as_str().map(str::to_owned)).filter(|g| tv || !g.trim().is_empty());
        let group = group.or_else(|| grade::release_group(release, tv).or_else(|| from.release.as_deref().and_then(|r| grade::release_group(r, tv))));
        if let Some(group) = &group {
            data["releaseGroup"] = json!(group);
        }
        let flags = asked("indexerFlags").and_then(Value::as_u64).unwrap_or_else(|| profiles::flags_for_app(from.flags, tv));
        data["indexerFlags"] = json!(flags);
        if tv {
            let read = episode::read_path(&path.to_string_lossy()).map_or("unknown", |i| i.kind().1);
            data["releaseType"] = asked("releaseType").cloned().unwrap_or_else(|| json!(read));
        }
        if data["languages"].as_array().is_none_or(Vec::is_empty) {
            let mut subject = formats::Subject::release(release, tv, from.grade, 0, "");
            if let Some(mid) = known.first() {
                subject = subject.for_title(db, *mid)?;
            }
            data["languages"] = languages::list(subject.languages());
        }
        data["customFormats"] = json!([]);
        data["customFormatScore"] = json!(0);
        let mut worse = None;
        for mid in &known {
            let (profile, tags) = db
                .prepare_cached("SELECT target,tags FROM media WHERE id=?")?
                .query_row([mid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .context("Unknown title")?;
            let mut subject = formats::Subject::release(release, tv, from.grade, row["bytes"].as_u64().unwrap_or(0), "").for_title(db, *mid)?;
            subject.choose(group.as_deref(), &data["languages"], profiles::flags_from_app(flags, tv), data["releaseType"].as_str());
            let (score, matched) = formats.score(profile, &tags::read(&tags), release, &subject);
            if mid == &known[0] {
                data["customFormats"] = formats::named(db, &matched, tv)?;
                data["customFormatScore"] = json!(score);
            }
            let own = shelved(base) && db.prepare_cached("SELECT 1 FROM media WHERE id=? AND path=?")?.exists(params![mid, path.to_string_lossy()])?;
            if own {
                continue;
            }
            if let Err(e) = judge.import(profile, from.grade, score, formats.existing(db, *mid)?.as_ref()) {
                worse = Some(e.to_string());
            }
        }
        let matched = if tv {
            let mut episodes = vec![];
            let mut parent = None;
            for id in ids {
                let ep = compat::read(db, &format!("/sonarr/api/{version}/episode/{id}"))?;
                let sid = ep["seriesId"]
                    .as_i64()
                    .filter(|n| *n > 0)
                    .context("Episode has no series")?;
                ensure!(parent.is_none_or(|n| n == sid), "Choose one series");
                parent = Some(sid);
                data["seasonNumber"] = ep["seasonNumber"].clone();
                if ep["hasFile"] == true {
                    data["episodeFileId"] = ep["episodeFileId"].clone();
                }
                episodes.push(ep);
            }
            if let Some(sid) = parent {
                if let std::collections::hash_map::Entry::Vacant(entry) = series.entry(sid) {
                    entry.insert(compat::read(
                        db,
                        &format!("/sonarr/api/{version}/series/{sid}"),
                    )?);
                }
                data["series"] = series[&sid].clone();
            }
            if let Some(req) = edit {
                if let Some(n) = req["seriesId"].as_i64().filter(|n| *n > 0) {
                    ensure!(parent.is_none_or(|p| p == n), "Episode selection does not match series");
                }
                if let Some(n) = req["seasonNumber"].as_i64() {
                    ensure!(
                        episodes.iter().all(|ep| ep["seasonNumber"] == n),
                        "Episode selection does not match season"
                    );
                }
            }
            data["episodes"] = json!(episodes);
            if let Some(req) = undecided {
                data["seasonNumber"] = req["seasonNumber"].clone();
            }
            if parent.is_none() {
                parent = given;
                if let Some(sid) = given {
                    data["series"] = compat::read(db, &format!("/sonarr/api/{version}/series/{sid}"))?;
                }
            }
            parent
        } else {
            let movie = ids.first().copied();
            if let Some(mid) = movie {
                let m = compat::read(db, &format!("/radarr/api/v3/movie/{mid}"))?;
                data["movieFileId"] = m["movieFileId"].clone();
                data["movie"] = m;
            }
            movie
        };
        if scope.is_some() && scope != matched
            || season.is_some() && season != data["seasonNumber"].as_i64()
        {
            continue;
        }
        let mut reasons = vec![];
        let mut reject = |code: &str, reason: &str| {
            reasons.push(if version == "v5" {
                json!({"reason":code,"message":reason,"type":"permanent"})
            } else {
                json!({"reason":reason,"type":"permanent"})
            });
        };
        if undecided.is_some() {
            reject("noEpisodes", "Episodes not selected")
        } else if missing || matched.is_none() || known.is_empty() {
            reject("unableToParse", "No complete library match")
        }
        if let Some(reason) = &worse {
            reject("notQualityUpgrade", reason)
        }
        if row["done"] == true && !shelved(base) {
            reject("episodeAlreadyImported", "Already imported")
        }
        if row["bytes"] == 0 {
            reject("error", "Empty file")
        }
        if !here && data["episodes"].as_array().is_some_and(|all| all.iter().any(|ep| ep["unverifiedSceneNumbering"] == true)) {
            reject("unverifiedSceneMapping", UNVERIFIED)
        }
        for (code, reason) in objections {
            reject(code, reason)
        }
        if row["done"] != true && !shelved(base) {
            if let Some(why) = unheard(db, &audio, base, file, tv, &known)? {
                reject("audio", &why);
            }
            match nudity::verdict(db, &path, &known)? {
                nudity::Verdict::Clear => (),
                nudity::Verdict::Waiting => reject("imagesUnchecked", "Images are still being checked"),
                nudity::Verdict::Held(why) => reject("images", &why),
            }
        }
        data["rejections"] = json!(reasons);
        if edit.is_some() && version != "v5" {
            data[if tv { "seriesId" } else { "movieId" }] = json!(matched.unwrap_or(0));
            data.as_object_mut().unwrap().retain(|k, _| {
                !matches!(k.as_str(), "relativePath" | "folderName" | "name" | "size" | "series" | "movieFileId" | "episodeFileId" | "qualityWeight")
            });
        }
        titles::prune(&mut data);
        out.push(data);
    }
    ensure!(pending.is_empty(), "File no longer there");
    Ok(Value::Array(out))
}

/// A number that a path always has.
fn number(path: &Path) -> i64 {
    let hash = path.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    ((hash ^ hash >> 32) & 0x7fff_ffff) as i64
}
/// The files of one title, and other videos in its folder.
fn in_library(db: &Connection, tv: bool, version: &str, id: i64, season: Option<i64>) -> Result<Value> {
    let app = if tv { "sonarr" } else { "radarr" };
    let whole = compat::read(db, &format!("/{app}/api/{version}/{}/{id}", if tv { "series" } else { "movie" }))?;
    let home = whole["path"].as_str().context("This title has no folder")?;
    let folder = Path::new(home).file_name().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
    let list = if tv {
        compat::read(db, &format!("/{app}/api/{version}/episodefile?seriesId={id}"))?
    } else {
        compat::read(db, &format!("/{app}/api/{version}/moviefile?movieId={id}"))?
    };
    let episodes = if tv { compat::read(db, &format!("/{app}/api/{version}/episode?seriesId={id}"))? } else { Value::Null };
    let parent = if tv { "series" } else { "movie" };
    let mut out = vec![];
    let mut taken = std::collections::HashSet::new();
    for file in list.as_array().into_iter().flatten() {
        let path = Path::new(file["path"].as_str().context("Missing path")?);
        taken.insert(path.to_owned());
        if season.is_some() && file["seasonNumber"].as_i64() != season {
            continue;
        }
        let mut row = json!({"id":number(path),"path":path,"folderName":folder,"name":path.file_stem().and_then(|s| s.to_str()),"rejections":[]});
        for key in ["relativePath", "size", "releaseGroup", "quality", "languages", "indexerFlags", "customFormats", "customFormatScore"] {
            row[key] = file[key].clone();
        }
        let of = &file["quality"];
        let grade = of["quality"]["id"].as_i64().and_then(|id| grade::accept(id, tv)).unwrap_or(0);
        row["qualityWeight"] =
            json!(grade::weight(grade, tv) + of["revision"]["real"].as_i64().unwrap_or(0) * 10 + of["revision"]["version"].as_i64().unwrap_or(1));
        row[parent] = whole.clone();
        if tv {
            row["seasonNumber"] = file["seasonNumber"].clone();
            row["releaseType"] = file["releaseType"].clone();
            row["episodeFileId"] = file["id"].clone();
            row["episodes"] = episodes.as_array().into_iter().flatten().filter(|e| e["episodeFileId"] == file["id"]).cloned().collect();
        } else {
            row["movieFileId"] = file["id"].clone();
        }
        titles::prune(&mut row);
        out.push(row);
    }
    let mut stray = vec![];
    if season.is_none() {
        files::media_files(Path::new(home), Path::new(home), &mut stray);
    }
    for file in stray {
        let path = Path::new(file["path"].as_str().unwrap_or_default());
        if taken.contains(path) {
            continue;
        }
        let nothing = grade::Grade::of(0);
        let mut row = json!({"id":number(path),"path":path,"relativePath":file["relativePath"],"folderName":folder,"name":path.file_stem().and_then(|s| s.to_str()),"size":path.metadata()?.len(),"quality":nothing.json(tv),"qualityWeight":grade::weight(0, tv) + nothing.version,"languages":[languages::lang(0)],"customFormats":[],"customFormatScore":0,"indexerFlags":0,"rejections":[]});
        row[parent] = whole.clone();
        if tv {
            row["episodes"] = json!([]);
            row["releaseType"] = json!("unknown");
        }
        out.push(row);
    }
    Ok(Value::Array(out))
}

pub fn by_download(db: &Connection, f: &Fields) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for (id, location) in download_paths(db, f)? {
        for mut row in folder_rows(db, files::downloads(), &location)? {
            row["downloadId"] = json!(id);
            out.push(row);
        }
    }
    Ok(out)
}
fn download_paths(db: &Connection, f: &Fields) -> Result<Vec<(String, std::path::PathBuf)>> {
    let mut out = vec![];
    for name in ["downloadId", "downloadIds"] {
        let Some(value) = f.get(name) else { continue };
        for id in value.split(',').map(str::trim) {
            ensure!(
                !id.is_empty() && id.len() <= 512 && out.len() < 100,
                "Invalid download ID list"
            );
            if out.iter().any(|(k, _)| k == id) {
                continue;
            }
            let mut st=db.prepare_cached("SELECT o.host,o.location,o.job FROM transfers t JOIN outputs o ON o.job=t.job JOIN jobs j ON j.id=t.job WHERE t.remote=? AND t.status IN ('complete','Completed') AND j.state IN ('Awaiting import','Completed')")?;
            let rows = st
                .query_map([id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            ensure!(
                !rows.is_empty() && rows.iter().all(|row| row.2 == rows[0].2),
                "Unknown or ambiguous completed download"
            );
            for (host, location, _) in &rows {
                if rows.len() > 1 && !files::video(Path::new(location)) {
                    continue;
                }
                let relative = files::mapped(db, host, location)?;
                ensure!(
                    !relative.is_empty(),
                    "This download has no folder of its own"
                );
                out.push((id.to_string(), files::downloads().join(relative)));
            }
        }
    }
    Ok(out)
}
/// Whether a file belongs to a download that was taken for other titles only.
fn unexpected(db: &Connection, mid: i64, path: &Path) -> Result<bool> {
    // A client may name the folder that several downloads share.
    if !client::awaited(db, &[mid], path)?.is_empty() {
        return Ok(false);
    }
    let mut st=db.prepare_cached("SELECT o.host,o.location FROM outputs o JOIN jobs j ON j.id=o.job WHERE j.state='Awaiting import' AND NOT EXISTS(SELECT 1 FROM job_media g WHERE g.job=o.job AND g.media_id=?)")?;
    let mut rows = st.query([mid])?;
    while let Some(r) = rows.next()? {
        if client::inside(db, &r.get::<_, String>(0)?, &r.get::<_, String>(1)?, path) {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Whether a file belongs to a download that was taken for no title. A person may still import it.
fn foreign(db: &Connection, mid: i64, path: &Path) -> Result<bool> {
    if !client::awaited(db, &[mid], path)?.is_empty() {
        return Ok(false);
    }
    let mut st = db.prepare_cached("SELECT o.host,o.location FROM outputs o WHERE NOT EXISTS(SELECT 1 FROM job_media g WHERE g.job=o.job)")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        if client::inside(db, &r.get::<_, String>(0)?, &r.get::<_, String>(1)?, path) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn allowed_output(db: &Connection, key: &str, path: &Path) -> Result<bool> {
    let mut st=db.prepare_cached("SELECT o.host,o.location FROM media m JOIN job_media g ON g.media_id=m.id JOIN jobs j ON j.id=g.job JOIN outputs o ON o.job=j.id WHERE m.key=? AND j.state='Awaiting import'")?;
    let mut rows = st.query([key])?;
    let mut restricted = false;
    while let Some(r) = rows.next()? {
        restricted = true;
        if client::inside(db, &r.get::<_, String>(0)?, &r.get::<_, String>(1)?, path) {
            return Ok(true);
        }
    }
    Ok(!restricted)
}

type ImportPair = (std::path::PathBuf, std::path::PathBuf);
fn append_companions(src: &Path, dest: &Path, entries: &mut Vec<ImportPair>) -> Result<()> {
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Invalid video name")?;
    let target = dest
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Invalid destination")?;
    for item in fs::read_dir(src.parent().context("Missing folder")?)? {
        let entry = item?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(suffix) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(stem))
            .filter(|s| s.starts_with('.'))
        else {
            continue;
        };
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if files::extra_type(&ext.to_ascii_lowercase()).is_none() {
            continue;
        }
        if !suffix[1..].split('.').rev().skip(1).all(|part| {
            (matches!(part.len(), 2 | 3) && part.bytes().all(|c| c.is_ascii_alphabetic()))
                || matches!(
                    part.to_ascii_lowercase().as_str(),
                    "forced" | "default" | "poster" | "fanart" | "trailer" | "thumb" | "sdh" | "cc"
                )
        }) {
            continue;
        }
        ensure!(entries.len() <= 100, "Too many related files");
        let name = format!("{target}{suffix}");
        files::component(&name)?;
        entries.push((path, dest.with_file_name(name)));
    }
    Ok(())
}
/// Place `src` at `stage` as a hard link, or as a copy when a link is impossible.
/// Links fail between separate mounts, even when both are on the same disk. Returns true for a copy.
pub(crate) fn place(db: &Connection, src: &Path, stage: &Path, copy: bool) -> Result<bool> {
    // Only an interrupted import leaves this name behind, and FILE_CHANGES excludes a running one.
    if stage.symlink_metadata().is_ok() {
        fs::remove_file(stage)?;
    }
    if !copy && fs::hard_link(src, stage).is_ok() {
        return Ok(false);
    }
    let mut input = fs::File::open(src)?;
    let meta = input.metadata()?;
    preferences::space_for(
        db,
        stage.parent().context("Missing import destination")?,
        meta.len(),
    )?;
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(stage)?;
    ensure!(
        std::io::copy(&mut input, &mut out)? == meta.len(),
        "File size changed while copying"
    );
    if let Ok(time) = meta.modified() {
        let _ = out.set_modified(time);
    }
    out.sync_all()?;
    Ok(true)
}
/// What to remember about an imported video, and the files it takes the place of.
struct Known<'a> {
    kind: &'a str,
    /// The titles in the video. A scan takes their word for what the file is, whatever its name.
    mids: &'a [i64],
    quality: i64,
    body: Value,
    replaces: Vec<String>,
    /// The title's own folder, remembered with the import.
    home: Option<(i64, PathBuf)>,
    /// Files that already made way.
    retired: Vec<Retired>,
    /// Where an import script put the video, which is then never copied, linked or deleted here.
    made: Option<PathBuf>,
}
/// A file that made way for a new one before an import script ran.
struct Retired {
    facts: Option<history::FileFacts>,
    attributes: Option<(Option<i64>, Option<String>)>,
    path: PathBuf,
    saved: PathBuf,
}
fn retire(db: &Connection, kind: &str, old: &[String]) -> Result<Vec<Retired>> {
    let tx = writing(db)?;
    let mut out: Vec<Retired> = vec![];
    let done = (|| -> Result<()> {
        for path in old {
            let facts = history::facts(&tx, path)?;
            let attributes = tx
                .prepare_cached("SELECT quality,body FROM file_attributes WHERE path=?")?
                .query_map([path], |r| Ok((r.get(0)?, r.get(1)?)))?
                .next()
                .transpose()?;
            let (path, saved) = recycle::replace(&tx, kind, path)?;
            out.push(Retired { facts, attributes, path, saved });
        }
        Ok(())
    })()
    .and_then(|()| Ok(tx.commit()?));
    if let Err(e) = done {
        for one in out.iter().rev() {
            recycle::relocate(&one.saved, &one.path)?;
        }
        return Err(e);
    }
    Ok(out)
}
/// Put retired files back. One whose name the script has used meanwhile stays in the recycle bin.
fn reinstate(db: &Connection, retired: &[Retired]) -> Result<()> {
    for one in retired.iter().rev() {
        let path = one.path.to_string_lossy();
        if let Err(e) = recycle::relocate(&one.saved, &one.path) {
            db.execute("INSERT INTO events(note) VALUES(?)", [format!("{path} stays in the recycle bin after a failed import: {e}")])?;
            continue;
        }
        db.execute("DELETE FROM recycled_files WHERE id=(SELECT max(id) FROM recycled_files WHERE path=?)", [&path])?;
        if let Some((quality, body)) = &one.attributes {
            db.execute("INSERT OR REPLACE INTO file_attributes(path,quality,body) VALUES(?,?,?)", params![path, quality, body])?;
        }
    }
    Ok(())
}
/// Rename a file that is named after the video at `from`, now that the video is at `to`.
fn follow(path: &Path, from: &Path, to: &Path) -> Result<()> {
    ensure!(path.is_file(), "The file does not exist");
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some(rest) = name.strip_prefix(&stem(from)).filter(|rest| rest.starts_with('.')) else { return Ok(()) };
    let new = path.with_file_name(format!("{}{rest}", stem(to)));
    if new != path {
        ensure!(!new.try_exists()?, "Destination already exists");
        fs::rename(path, new)?;
    }
    Ok(())
}
/// Import every entry or none. Returns true when any file had to be copied.
fn write_entries(
    db: &Connection,
    base: &Path,
    entries: &[ImportPair],
    copy: bool,
    known: &Known,
) -> Result<(bool, Vec<ImportPair>)> {
    let replaced = |dst: &Path| known.replaces.iter().any(|p| Path::new(p) == dst);
    let mut required = 0u64;
    for (src, dst) in entries.iter().skip(usize::from(known.made.is_some())) {
        safe(src)?;
        ensure!(
            src.is_file() && (replaced(dst) || !dst.try_exists()?),
            "Invalid source or existing destination"
        );
        if base == files::downloads() || shelved(base) {
            files::located(src.to_str().context("Invalid path")?)?;
        }
        if copy {
            required = required
                .checked_add(src.metadata()?.len())
                .context("Import size overflow")?;
        }
    }
    let folder = entries
        .first()
        .and_then(|(_, dst)| dst.parent())
        .context("Missing import destination")?;
    let missing = folders::missing(folder)?;
    let volume = match missing.first() {
        Some(first) => first.parent().context("Missing import root")?,
        None => folder,
    };
    safe(volume)?;
    preferences::space_for(db, volume, required)?;
    folders::create(&missing)?;
    let mut staged = Vec::new();
    let mut written = Vec::new();
    let mut recycled = Vec::new();
    let mut copied = false;
    let result = (|| -> Result<()> {
        if base == files::downloads() || shelved(base) {
            files::scoped(folder.to_str().context("Invalid destination")?)?;
        }
        // Copying can take minutes. Finish it before taking the database write lock.
        for (index, (src, _)) in entries.iter().enumerate().skip(usize::from(known.made.is_some())) {
            let stage = folder.join(format!(".slayarr-{index}.partial"));
            staged.push(stage.clone());
            copied |= place(db, src, &stage, copy)?;
        }
        let tx = db.unchecked_transaction()?;
        for (src, dst) in entries {
            let file = &source_name(base, src)?;
            tx.execute("DELETE FROM imported WHERE source=?1 AND source IN(SELECT source FROM moved_sources)", [file])?;
            tx.execute("DELETE FROM moved_sources WHERE source=?", [file])?;
            tx.execute(
                "INSERT INTO imported(source,destination) VALUES(?,?)",
                params![file, dst.to_string_lossy()],
            )?;
        }
        if let Some((mid, home)) = &known.home {
            folders::keep(&tx, *mid, home)?;
        }
        for facts in known.retired.iter().filter_map(|r| r.facts.as_ref()) {
            facts.deleted(&tx, "Upgrade")?;
        }
        for path in &known.replaces {
            if let Some(facts) = history::facts(&tx, path)? {
                facts.deleted(&tx, "Upgrade")?;
            }
            recycled.push(recycle::replace(&tx, known.kind, path)?);
        }
        tx.execute(
            "INSERT OR REPLACE INTO file_attributes(path,quality,body) VALUES(?,?,?)",
            params![
                entries[0].1.to_string_lossy(),
                known.quality,
                known.body.to_string()
            ],
        )?;
        tx.execute("INSERT OR REPLACE INTO file_times VALUES(?,unixepoch())", [entries[0].1.to_string_lossy()])?;
        tx.execute("DELETE FROM passed_over WHERE path=?", [entries[0].1.to_string_lossy()])?;
        for mid in known.mids {
            tx.prepare_cached("UPDATE media SET path=?,quality=? WHERE id=?")?
                .execute(params![entries[0].1.to_string_lossy(), known.quality, mid])?;
        }
        if let Some(made) = known.made.as_ref().filter(|made| **made != entries[0].1) {
            ensure!(!entries[0].1.try_exists()?, "Destination already exists");
            fs::rename(made, &entries[0].1)?;
        }
        for ((_, dst), stage) in entries.iter().skip(usize::from(known.made.is_some())).zip(&staged) {
            ensure!(!dst.try_exists()?, "Destination already exists");
            fs::rename(stage, dst)?;
            written.push(dst);
        }
        if let Some(facts) = history::facts(&tx, &entries[0].1.to_string_lossy())? {
            facts.imported(&tx, &entries[0].0)?;
        }
        tx.commit()?;
        Ok(())
    })();
    if let Err(e) = result {
        let mut incomplete = false;
        if let Some(made) = known.made.as_ref().filter(|made| !made.exists()) {
            incomplete |= fs::rename(&entries[0].1, made).is_err();
        }
        for path in staged.iter().chain(written) {
            if path.symlink_metadata().is_ok() && fs::remove_file(path).is_err() {
                incomplete = true
            }
        }
        for (path, saved) in recycled.iter().rev() {
            if recycle::relocate(saved, path).is_err() {
                incomplete = true
            }
        }
        incomplete |= !folders::discard(&missing);
        ensure!(
            !incomplete,
            "Import rollback incomplete. Review the destination folder. {e}"
        );
        return Err(e);
    }
    let new = missing.iter().map(PathBuf::as_path).chain(entries.iter().map(|(_, dst)| dst.as_path()));
    attributes::permit(db, new)?;
    Ok((copied, recycled))
}
