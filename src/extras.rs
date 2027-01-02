//! Subtitles and other chosen files that come with a download, imported beside its video.
use super::*;
use crate::catalog::option;
use regex::Regex;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

// ISO 639-1, ISO 639-2 (both forms) and the name. The first of several codes is the one written.
const LANGUAGES: &[(&str, &str)] = &[
    ("en eng", "English"),
    ("fr fra fre", "French"),
    ("es spa", "Spanish"),
    ("de deu ger", "German"),
    ("it ita", "Italian"),
    ("da dan", "Danish"),
    ("nl nld dut", "Dutch"),
    ("ja jpn", "Japanese"),
    ("is isl ice", "Icelandic"),
    ("zh zho chi cn", "Chinese"),
    ("ru rus", "Russian"),
    ("pl pol", "Polish"),
    ("vi vie", "Vietnamese"),
    ("sv swe", "Swedish"),
    ("no nor nb nob nn nno", "Norwegian"),
    ("fi fin", "Finnish"),
    ("tr tur", "Turkish"),
    ("pt por", "Portuguese"),
    ("el ell gre", "Greek"),
    ("ko kor", "Korean"),
    ("hu hun", "Hungarian"),
    ("he heb", "Hebrew"),
    ("cs ces cze", "Czech"),
    ("hi hin", "Hindi"),
    ("th tha", "Thai"),
    ("bg bul", "Bulgarian"),
    ("ro ron rum mo", "Romanian"),
    ("ar ara", "Arabic"),
    ("uk ukr", "Ukrainian"),
    ("fa fas per", "Persian"),
    ("bn ben", "Bengali"),
    ("lt lit", "Lithuanian"),
    ("sk slk slo", "Slovak"),
    ("lv lav", "Latvian"),
    ("ca cat", "Catalan"),
    ("hr hrv", "Croatian"),
    ("sr srp", "Serbian"),
    ("bs bos", "Bosnian"),
    ("et est", "Estonian"),
    ("ta tam", "Tamil"),
    ("id ind", "Indonesian"),
    ("te tel", "Telugu"),
    ("mk mkd mac", "Macedonian"),
    ("sl slv", "Slovenian"),
    ("ml mal", "Malayalam"),
    ("kn kan", "Kannada"),
    ("sq sqi alb", "Albanian"),
    ("af afr", "Afrikaans"),
    ("mr mar", "Marathi"),
    ("tl tgl", "Tagalog"),
    ("ur urd", "Urdu"),
    ("rm roh", "Romansh"),
    ("mn mon", "Mongolian"),
    ("ka kat geo", "Georgian"),
    ("ga gle", "Irish"),
];
/// A language code after a separator, with markers such as "forced" on either side.
static CODE: LazyLock<Regex> = LazyLock::new(|| {
    let mark = "(?:[-_. ](?:forced|foreign|default|cc|psdh|sdh))*";
    Regex::new(&format!("(?i)^.+?({mark})[-_. ]([a-z]{{2,3}})({mark})$")).unwrap()
});
/// The part of a subtitle's name that says which language it is in, such as ".en.forced".
fn spoken(stem: &str) -> String {
    let (code, marks) = match CODE.captures(stem) {
        Some(found) => {
            let code = found[2].to_ascii_lowercase();
            (
                LANGUAGES
                    .iter()
                    .find(|(codes, _)| codes.split(' ').any(|c| c == code)),
                format!("{}{}", &found[1], &found[3]).to_ascii_lowercase(),
            )
        }
        None => {
            let lower = stem.to_lowercase();
            (
                LANGUAGES
                    .iter()
                    .find(|(_, name)| lower.ends_with(&name.to_lowercase())),
                String::new(),
            )
        }
    };
    code.map(|(codes, _)| codes.split(' ').next().unwrap())
        .into_iter()
        .chain(marks.split(['-', '_', '.', ' ']).filter(|m| !m.is_empty()))
        .map(|part| format!(".{part}"))
        .collect()
}
/// The extensions the person chose, or none when the choice is off.
fn wanted(db: &Connection) -> Result<Vec<String>> {
    if option(db, "import_extras")? != "1" {
        return Ok(vec![]);
    }
    Ok(extensions(db)?
        .split(',')
        .map(|e| e.trim_matches([' ', '.']).to_owned())
        .filter(|e| !e.is_empty())
        .collect())
}
pub fn extensions(db: &Connection) -> Result<String> {
    let chosen = option(db, "extra_extensions")?;
    Ok(if chosen.trim().is_empty() {
        "srt".into()
    } else {
        chosen
    })
}
/// What a name is about: a film with its year, or season and episode numbers. The numbers are empty
/// for a whole season.
fn subject(text: &str, tv: bool) -> Option<String> {
    if tv {
        return episode::read(text)
            .filter(|info| info.sure)
            .map(|info| match info.episodes.is_empty() {
                true => String::new(),
                false => format!("{:?} {:?}", info.seasons, info.episodes),
            });
    }
    let title = library::film(text);
    title
        .rsplit_once(' ')
        .is_some_and(|(_, year)| year.len() == 4 && year.parse::<u32>().is_ok())
        .then_some(title)
}
/// The same for a file, which may only be named by its folder.
fn about(path: &Path, tv: bool) -> Option<String> {
    let name = path.file_stem()?.to_str()?;
    let folder = path.parent()?.file_name().and_then(|s| s.to_str()).unwrap_or("");
    [name, &format!("{folder} {name}"), folder]
        .iter()
        .find_map(|text| subject(text, tv))
        .filter(|s| !s.is_empty())
}
fn walk(folder: &Path, deep: bool, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut found = fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
    found.sort_by_key(|e| e.file_name());
    for entry in found {
        let kind = entry.file_type()?;
        if kind.is_file() {
            out.push(entry.path());
        } else if kind.is_dir() && deep {
            walk(&entry.path(), deep, out)?;
        }
    }
    Ok(())
}
/// A video that was just imported.
pub struct Video<'a> {
    pub base: &'a Path,
    pub src: &'a Path,
    pub dest: &'a Path,
    pub tv: bool,
    pub mids: &'a [i64],
}
/// The files to import with a video, and the name each gets.
fn select(db: &Connection, video: &Video) -> Result<Vec<(PathBuf, PathBuf)>> {
    let Video { base, src, dest, tv, mids } = *video;
    let wanted = wanted(db)?;
    if wanted.is_empty() {
        return Ok(vec![]);
    }
    let folder = src.parent().context("Missing folder")?;
    // Subfolders are only searched in the folder of a release.
    let release = folder
        .strip_prefix(base)
        .unwrap_or(folder)
        .iter()
        .any(|part| subject(&part.to_string_lossy(), tv).is_some());
    let mut files = vec![];
    walk(folder, release, &mut files)?;
    files.retain(|p| {
        p != src
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| wanted.iter().any(|w| w == e))
    });
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let own = stem(src).to_lowercase();
    let subject = about(src, tv);
    let belongs = |p: &Path| {
        stem(p).to_lowercase().starts_with(&own) || subject.is_some() && about(p, tv) == subject
    };
    let (subtitles, others): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| files::subtitle(p));
    let mut chosen: Vec<_> = subtitles.iter().filter(|p| belongs(p)).cloned().collect();
    if chosen.is_empty() && !subtitles.is_empty() {
        // With a single video there is nothing else they could belong to.
        let mut videos = vec![];
        walk(folder, true, &mut videos)?;
        videos.retain(|p| files::video(p));
        if videos.len() <= 2 {
            let mut real = 0;
            for video in &videos {
                real += usize::from(
                    !probe::objections(db, video, tv, mids)?
                        .iter()
                        .any(|(code, _)| *code == "sample"),
                );
            }
            if real == 1 {
                chosen = subtitles;
                logs::add(db, &format!("Imported any available subtitle file for {}, because none says what it is for", src.display()))?;
            }
        }
    }
    let target = stem(dest);
    let ending = |p: &Path| p.extension().unwrap_or_default().to_string_lossy().into_owned();
    let keys: Vec<_> = chosen
        .iter()
        .map(|p| (spoken(&stem(p)), ending(p)))
        .collect();
    let mut out = vec![];
    for (n, (path, key)) in chosen.into_iter().zip(&keys).enumerate() {
        let copy = if keys.iter().filter(|k| *k == key).count() > 1 {
            format!(".{}", keys[..=n].iter().filter(|k| *k == key).count())
        } else {
            String::new()
        };
        out.push((path, format!("{target}{copy}{}.{}", key.0, key.1)));
    }
    let mut described = false;
    for path in others {
        if ending(&path).eq_ignore_ascii_case("nfo") && std::mem::replace(&mut described, true) {
            continue;
        }
        if belongs(&path) {
            let name = format!("{target}.{}", ending(&path));
            out.push((path, name));
        }
    }
    Ok(out
        .into_iter()
        .map(|(path, name)| (path, dest.with_file_name(name)))
        .filter(|(_, to)| to != dest)
        .collect())
}
/// Import the files that go with a video that was just imported. A problem with one is only noted.
pub fn carry(
    db: &Connection,
    video: &Video,
    copy: bool,
    done: &[(PathBuf, PathBuf)],
) -> Result<Vec<PathBuf>> {
    let mut brought = vec![];
    let files = match select(db, video) {
        Ok(files) => files,
        Err(e) => {
            logs::add(db, &format!("Failed to look for extra files of {}: {e}", video.src.display()))?;
            return Ok(brought);
        }
    };
    for (from, to) in files {
        if done.iter().any(|(_, taken)| *taken == to) {
            continue;
        }
        let stage = to.with_file_name(".slayarr-extra.partial");
        let result = (|| -> Result<()> {
            import::safe(&from)?;
            files::component(to.file_name().and_then(|s| s.to_str()).context("Invalid filename")?)?;
            import::place(db, &from, &stage, copy)?;
            fs::rename(&stage, &to)?;
            Ok(())
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&stage);
            note(db, &from, &e)?;
        } else {
            logs::add(db, &format!("Imported the {} file {} to {}", sort(&from), from.display(), to.display()))?;
            brought.push(from);
        }
    }
    Ok(brought)
}
fn sort(file: &Path) -> &'static str {
    if files::subtitle(file) { "subtitle" } else { "extra" }
}
fn note(db: &Connection, file: &Path, error: &anyhow::Error) -> Result<()> {
    logs::add(db, &format!("Failed to import {} file {}: {error}", sort(file), file.display()))
}
/// Registered files that go with a library video and leave with it.
pub fn beside(db: &Connection, video: &str) -> Result<Vec<String>> {
    Ok(db
        .prepare_cached("SELECT DISTINCT x.path FROM media m JOIN extras x ON x.media_id=m.id WHERE m.path=? ORDER BY x.path")?
        .query_map([video], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|p| Path::new(p).is_file())
        .collect())
}
#[cfg(test)]
#[test]
fn languages_in_subtitle_names() {
    for (name, part) in [
        ("Sintel - 2010", ""),
        ("Sintel.2010.en", ".en"),
        ("Sintel.2010.english", ".en"),
        ("Sintel 2010_en_sdh_forced", ".en.sdh.forced"),
        ("Sintel.2010.forced.GER", ".de.forced"),
        ("Sintel.2010.nob", ".no"),
        ("Sintel.2010.xx", ""),
        ("2_cn", ".zh"),
        ("sub", ""),
    ] {
        assert_eq!(spoken(name), part, "{name}");
    }
}
