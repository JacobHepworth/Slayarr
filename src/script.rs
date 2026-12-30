//! The person's own script that brings an imported video into the library, in place of Slayarr.
//! It is told what Radarr and Sonarr tell theirs, and answers with the same lines.
use super::*;
use local::{capital, joined, moment, plain};
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    /// Slayarr moves the file itself after all.
    Defer,
    Done,
    /// The file is in the library, and Slayarr gives it its name.
    Rename,
}
#[derive(Debug)]
pub struct Answer {
    pub decision: Decision,
    /// The video that the script made, when it isn't at the destination it was given.
    pub file: Option<String>,
    pub extras: Vec<String>,
    /// Whether the extra files of the download are imported as usual.
    pub carry: bool,
}
fn understand(output: &str) -> Result<Answer> {
    let mut out = Answer { decision: Decision::Done, file: None, extras: vec![], carry: true };
    for line in output.lines() {
        let said = |tag: &str| line.strip_prefix(tag).map(|rest| rest.strip_prefix(char::is_whitespace).unwrap_or(rest)).filter(|rest| !rest.is_empty());
        if let Some(file) = said("[MediaFile]") {
            ensure!(out.file.is_none(), "The import script named more than one media file");
            ensure!(files::video(Path::new(file)), "The import script named a media file of an unknown type: {file}");
            ensure!(Path::new(file).is_file(), "The import script named a media file that doesn't exist: {file}");
            out.file = Some(file.to_owned());
        } else if let Some(file) = said("[ExtraFile]") {
            out.extras.push(file.to_owned());
        } else if line == "[PreventExtraImport]" {
            out.carry = false;
        } else if let Some(status) = said("[MoveStatus]") {
            out.decision = match status {
                "DeferMove" => Decision::Defer,
                "MoveComplete" => Decision::Done,
                "RenameRequested" => Decision::Rename,
                _ => out.decision,
            };
        }
    }
    Ok(out)
}
pub fn wanted(db: &Connection) -> Result<bool> {
    preferences::flag(db, "script_import")
}
/// The path only matters while the script is in use.
pub fn check(db: &Connection) -> Result<()> {
    let path = preferences::text(db, "script_import_path")?;
    ensure!(
        !wanted(db)? || path.starts_with('/') && !path.chars().any(char::is_control),
        "'Script Import Path' must be the full path of the script inside the container"
    );
    if wanted(db)? {
        local::script_allowed()?;
        local::script_path(&path)?;
    }
    Ok(())
}
/// `mode` is Move, Copy or HardLinkOrCopy. `n` comes from `notices::importing`.
pub fn run(db: &Connection, from: &Path, to: &Path, mode: &str, n: &Value) -> Result<Answer> {
    local::script_allowed()?;
    let path = preferences::text(db, "script_import_path")?;
    let here = std::env::current_dir()?;
    let (from, to) = (here.join(from), here.join(to));
    let mut all = variables(n);
    let app = if n["tv"] == true { "Sonarr" } else { "Radarr" };
    for (name, value) in [
        ("SourcePath", from.to_string_lossy().into_owned()),
        ("DestinationPath", to.to_string_lossy().into_owned()),
        ("InstanceName", preferences::text(db, "instance_name")?),
        ("ApplicationUrl", preferences::text(db, "application_url")?),
        ("TransferMode", mode.to_owned()),
    ] {
        all.push((format!("{app}_{name}"), value));
    }
    let done = process(&path)
        .args([&from, &to])
        .envs(all.into_iter().map(|(k, v)| (k, v.replace('\0', ""))))
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("The import script {path} can't be started. Check that it is executable"))?;
    ensure!(done.status.success(), "The import script exited with code {}", done.status.code().unwrap_or(-1));
    let mut answer = understand(&String::from_utf8_lossy(&done.stdout))?;
    let more = understand(&String::from_utf8_lossy(&done.stderr))?;
    ensure!(answer.file.is_none() || more.file.is_none(), "The import script named more than one media file");
    answer.file = answer.file.or(more.file);
    answer.extras.extend(more.extras);
    answer.carry &= more.carry;
    if more.decision != Decision::Done {
        answer.decision = more.decision;
    }
    Ok(answer)
}
/// A path from the script, as the library writes it. It has to be in the folder of the title.
pub fn inside(home: &Path, path: &str) -> Result<PathBuf> {
    let path = files::scoped(path)?;
    ensure!(path.starts_with(home), "{} is not in the folder {}", path.display(), home.display());
    Ok(path)
}
fn variables(n: &Value) -> Vec<(String, String)> {
    let (tv, media, f, episodes) = (n["tv"] == true, &n["media"], &n["file"], &n["episodes"]);
    let (app, title, file) = if tv { ("Sonarr", "Series", "EpisodeFile") } else { ("Radarr", "Movie", "MovieFile") };
    let mut out = vec![];
    let mut put = |name: &str, value: String| out.push((format!("{app}_{name}"), value));
    for (name, key) in [("Id", "id"), ("Title", "title"), ("Path", "path"), ("ImdbId", "imdbId"), ("TmdbId", "tmdbId")] {
        put(&format!("{title}_{name}"), plain(&media[key]));
    }
    put(&format!("{title}_OriginalLanguage"), media["language"]["id"].as_i64().map_or("", languages::three_letters).into());
    put(&format!("{title}_Genres"), joined(&media["genres"], "|", plain));
    put(&format!("{title}_Tags"), joined(&media["tags"], "|", plain));
    if tv {
        put("Series_TitleSlug", services::slug(media["title"].as_str().unwrap_or_default()));
        put("Series_TvdbId", plain(&media["tvdbId"]));
        put("Series_TvMazeId", "0".into());
        put("Series_Type", capital(&media["type"]));
        let all = |key: &str, by: &str| joined(episodes, by, |e| plain(&e[key]));
        put("EpisodeFile_EpisodeCount", episodes.as_array().map_or(0, Vec::len).to_string());
        put("EpisodeFile_SeasonNumber", plain(&episodes[0]["seasonNumber"]));
        for (name, key, by) in [("EpisodeIds", "id", ","), ("EpisodeNumbers", "episodeNumber", ","), ("EpisodeAirDates", "airDate", ","), ("EpisodeTitles", "title", "|"), ("EpisodeOverviews", "overview", "|")] {
            put(&format!("EpisodeFile_{name}"), all(key, by));
        }
        put("EpisodeFile_EpisodeAirDatesUtc", joined(episodes, ",", |e| moment(&e["airDateUtc"])));
    } else {
        put("Movie_Year", plain(&media["year"]));
        put("Movie_Overview", plain(&media["overview"]));
        put("Movie_In_Cinemas_Date", moment(&media["inCinemas"]));
        put("Movie_Physical_Release_Date", moment(&media["physicalRelease"]));
        // The file has no number until it is in the library.
        put("MovieFile_Id", "0".into());
        put("MovieFile_RelativePath", plain(&f["relativePath"]));
        put("MovieFile_Path", plain(&f["path"]));
    }
    for (name, key) in [("Quality", "quality"), ("QualityVersion", "qualityVersion"), ("ReleaseGroup", "releaseGroup"), ("SceneName", "sceneName")] {
        put(&format!("{file}_{name}"), plain(&f[key]));
    }
    for (name, key) in [("Download_Client", "client"), ("Download_Client_Type", "clientType"), ("Download_Id", "downloadId")] {
        put(name, plain(&n[key]));
    }
    let info = &f["mediaInfo"];
    if !info.is_null() {
        for (name, key) in [("AudioChannels", "audioChannels"), ("AudioCodec", "audioCodec"), ("Height", "height"), ("Width", "width"), ("VideoCodec", "videoCodec"), ("VideoDynamicRangeType", "videoDynamicRangeType")] {
            put(&format!("{file}_MediaInfo_{name}"), plain(&info[key]));
        }
        for (name, key) in [("AudioLanguages", "audioLanguages"), ("Languages", "audioTracks"), ("Subtitles", "subtitles")] {
            put(&format!("{file}_MediaInfo_{name}"), joined(&info[key], " / ", plain));
        }
    }
    put(&format!("{file}_CustomFormat"), joined(&n["formats"]["customFormats"], "|", |f| plain(&f["name"])));
    put(&format!("{file}_CustomFormatScore"), plain(&n["formats"]["customFormatScore"]));
    let old = &n["replaced"];
    if old.as_array().is_some_and(|a| !a.is_empty()) {
        put("DeletedRelativePaths", joined(old, "|", |f| plain(&f["relativePath"])));
        put("DeletedPaths", joined(old, "|", |f| plain(&f["path"])));
        put("DeletedDateAdded", joined(old, "|", |f| moment(&f["dateAdded"])));
        if tv {
            put("DeletedRecycleBinPaths", joined(old, "|", |f| plain(&f["recycleBinPath"])));
        }
    }
    out
}
#[test]
fn answers_of_an_import_script() {
    let a = understand("working\n[MoveStatus]RenameRequested\n[ExtraFile] /x/a.srt\n[PreventExtraImport]\n[MoveStatus] Other\n").unwrap();
    assert_eq!((a.decision, a.file, a.extras, a.carry), (Decision::Rename, None, vec!["/x/a.srt".to_owned()], false));
    let a = understand("").unwrap();
    assert_eq!((a.decision, a.carry), (Decision::Done, true));
    assert_eq!(understand("[MoveStatus] DeferMove").unwrap().decision, Decision::Defer);
    for wrong in ["[MediaFile] /x/a.txt", "[MediaFile] /x/missing.mkv"] {
        assert!(understand(wrong).is_err());
    }
}
