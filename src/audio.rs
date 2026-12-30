//! Which sound a person wants: a dub, the original, both or several languages. Anime has a choice of its own, and
//! the home language says what counts as a dub. A choice only puts releases and files in order when it is preferred,
//! and refuses the others when it is forced. Upstream has nothing like it.
use super::*;
use languages::{ORIGINAL, UNKNOWN};
use regex::Regex;
use rusqlite::OptionalExtension;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    /// The home language.
    Dub,
    /// The language in which a title was made.
    Sub,
    /// Both of these.
    Dual,
    /// Both, and at least one more.
    Multi,
}
fn choice(text: &str) -> Result<Option<Choice>> {
    Ok(Some(match text {
        "" => return Ok(None),
        "dub" => Choice::Dub,
        "sub" => Choice::Sub,
        "dual" => Choice::Dual,
        "multi" => Choice::Multi,
        _ => bail!("Choose dub, sub, dual or multi"),
    }))
}
/// Whether a setting may have this value.
pub fn check(key: &str, value: &str) -> Result<()> {
    match key {
        "home_language" => {
            let id: i64 = value.parse()?;
            ensure!(languages::names().iter().any(|l| l.0 == id), "Unknown language");
        }
        "audio_anime" | "audio_other" => drop(choice(value)?),
        _ => ensure!(matches!(value, "prefer" | "force"), "Choose prefer or force"),
    }
    Ok(())
}
fn home(db: &Connection) -> Result<i64> {
    Ok(catalog::option(db, "home_language")?.parse().unwrap_or(languages::ENGLISH))
}
/// Adds the settings to those that the web page shows.
pub fn describe(db: &Connection, all: &mut Value) -> Result<()> {
    all["home_language"] = json!(home(db)?);
    for part in ["audio_anime", "audio_other"] {
        all[part] = json!(catalog::option(db, part)?);
        let rule = catalog::option(db, &format!("{part}_rule"))?;
        all[format!("{part}_rule")] = json!(if rule.is_empty() { "prefer" } else { &rule });
    }
    Ok(())
}

pub struct Rules {
    home: i64,
    anime: Option<(Choice, bool)>,
    other: Option<(Choice, bool)>,
}
impl Rules {
    pub fn load(db: &Connection) -> Result<Self> {
        let of = |part: &str| -> Result<_> {
            let force = catalog::option(db, &format!("{part}_rule"))? == "force";
            Ok(choice(&catalog::option(db, part)?)?.map(|c| (c, force)))
        };
        Ok(Self { home: home(db)?, anime: of("audio_anime")?, other: of("audio_other")? })
    }
    /// What is wanted for a title. Nothing when there is no choice, or when nobody knows what it was made in.
    pub fn wish(&self, db: &Connection, mid: i64) -> Result<Option<Wish>> {
        if self.anime.is_none() && self.other.is_none() {
            return Ok(None);
        }
        // Films have no type, so an animated one from Japan is anime. The name of a genre follows the language of the details.
        let row = db
            .prepare_cached("SELECT m.kind='episode',coalesce(k.type,'')='anime',json_extract(t.body,'$.language'),EXISTS(SELECT 1 FROM json_each(t.body,'$.genres') WHERE value LIKE 'anima%' OR value LIKE 'アニメ%') FROM media m LEFT JOIN details d ON d.media_id=m.id LEFT JOIN shows s ON s.series=d.series LEFT JOIN series_types k ON k.series=d.series LEFT JOIN metadata t ON t.kind=iif(m.kind='movie','movie','series') AND t.tmdb=coalesce(s.tmdb,iif(d.provider='tmdb',d.external_id,NULL)) WHERE m.id=?")?
            .query_row([mid], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, bool>(3)?)))
            .optional()?;
        let Some((tv, typed, language, animated)) = row else { return Ok(None) };
        let anime = if tv { typed } else { animated && language.as_deref() == Some("ja") };
        let Some((choice, force)) = (if anime { self.anime } else { self.other }) else { return Ok(None) };
        let made = language.as_deref().and_then(languages::of_code).or_else(|| if anime { languages::of_code("ja") } else { None });
        Ok(made.map(|original| Wish { choice, force, home: self.home, original, tv }))
    }
}
/// The languages of a release or file.
pub struct Sound {
    found: Vec<i64>,
    /// It says that it has several, without naming all.
    more: bool,
}
pub struct Wish {
    choice: Choice,
    pub force: bool,
    home: i64,
    original: i64,
    tv: bool,
}
/// Varieties of one language count as the same, because most files don't tell them apart.
fn same(a: i64, b: i64) -> bool {
    a == b || !languages::three_letters(a).is_empty() && languages::three_letters(a) == languages::three_letters(b)
}
/// Takes out what a name says about subtitles.
fn unsubtitled(name: &str) -> String {
    const SPOKEN: &str = "eng(?:lish)?|ger(?:man)?|fr(?:e(?:nch)?|a)?|ita(?:lian)?|spa(?:nish)?|esp|por(?:tuguese)?|pt-br|rus(?:sian)?|ara(?:bic)?|jpn?|japanese|chinese|ch[ist]";
    static AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\b(?:soft|hard)?sub(?:s|titles?)?[-_. ]+(?:{SPOKEN})\b")).unwrap());
    static BEFORE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?i)\b(?:(?:{SPOKEN}|multi(?:ple)?|dual)[-_. ]*)?(?:soft|hard)?sub(?:bed|s|title[sd]?)?\b")).unwrap());
    BEFORE.replace_all(&AFTER.replace_all(name, " "), " ").into_owned()
}
/// What follows the title in a name. The whole name when that can't be told.
fn after_title(name: &str, tv: bool) -> &str {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\b|_)(?:19|20)\d{2}(?:\b|_)").unwrap());
    if tv {
        return episode::tokens(name);
    }
    match YEAR.find_iter(name).last() {
        Some(m) if m.end() < name.len() => &name[m.end()..],
        _ => name,
    }
}
impl Wish {
    /// What a release says about itself. `usual` are the languages that its indexer means by "multi".
    pub fn named(&self, release: &str, usual: &[i64]) -> Sound {
        static DUAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:\b|_)dual[-_. ]*(?:audio|lang(?:uage)?)(?:\b|_)").unwrap());
        static MULTI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:\b|_)multi(?:ple)?[-_. ]*(?:audio|lang(?:uages?)?)(?:\b|_)").unwrap());
        // Alone, these words could belong to a title.
        static DUAL_ALONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[-_. \[(])DUAL(?:$|[-_. \])])").unwrap());
        static MULTI_ALONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:^|[-_. \[(])multi(?:$|[-_. \])])").unwrap());
        static DUB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:\b|_)dub(?:bed|s)?(?:\b|_)").unwrap());
        let name = unsubtitled(release);
        let rest = after_title(&name, self.tv);
        let more = MULTI.is_match(&name) || MULTI_ALONE.is_match(rest);
        let several = more || DUAL.is_match(&name) || DUAL_ALONE.is_match(rest);
        let mut found: Vec<i64> = vec![];
        let mut add = |id: i64| {
            if !found.iter().any(|f| same(*f, id)) {
                found.push(id);
            }
        };
        if several {
            add(self.original);
        }
        for id in languages::read(if self.tv { &name } else { rest }, self.tv).into_iter().chain(usual.iter().copied().filter(|_| more)) {
            match id {
                UNKNOWN => (),
                ORIGINAL => add(self.original),
                id => add(id),
            }
        }
        // Nobody names the home language when it is the only other one.
        if several && found.len() == 1 || found.is_empty() && DUB.is_match(rest) {
            found.push(self.home);
        }
        if found.is_empty() {
            found.push(self.original);
        }
        Sound { found, more }
    }
    /// What the tracks of a file are. Its name only counts for tracks that don't say.
    pub fn heard(&self, info: &Value, release: &str) -> Sound {
        let mut found = vec![];
        let mut unsure = false;
        for id in probe::spoken(info) {
            match id {
                Some(id) if id != UNKNOWN => found.push(id),
                _ => unsure = true,
            }
        }
        let mut more = false;
        if unsure || found.is_empty() {
            let named = self.named(release, &[]);
            more = named.more;
            found.extend(named.found);
        }
        let mut sound = Sound { found: vec![], more };
        for id in found {
            if !sound.has(id) {
                sound.found.push(id);
            }
        }
        sound
    }
    pub fn fits(&self, sound: &Sound) -> bool {
        let (home, original) = (sound.has(self.home), sound.has(self.original));
        // What was made in the home language needs no other.
        if same(self.home, self.original) {
            return original;
        }
        match self.choice {
            Choice::Dub => home,
            Choice::Sub => original,
            Choice::Dual => home && original,
            Choice::Multi => home && original && (sound.more || sound.found.len() > 2),
        }
    }
    /// Why it is refused, if it is.
    pub fn refusal(&self, sound: &Sound) -> Option<String> {
        if !self.force || self.fits(sound) {
            return None;
        }
        let (home, original) = (languages::name(self.home), languages::name(self.original));
        let wanted = match self.choice {
            _ if same(self.home, self.original) => format!("{original} audio is wanted"),
            Choice::Dub => format!("A dub is wanted ({home})"),
            Choice::Sub => format!("The original audio is wanted ({original})"),
            Choice::Dual => format!("Dual audio is wanted ({original} and {home})"),
            Choice::Multi => format!("Multi audio is wanted ({original}, {home} and another)"),
        };
        let found: Vec<_> = sound.found.iter().map(|id| languages::name(*id)).collect();
        Some(format!("{wanted}, but found {}", found.join(", ")))
    }
}
impl Sound {
    fn has(&self, id: i64) -> bool {
        self.found.iter().any(|f| same(*f, id))
    }
}
/// The sound of a video that could be imported, from its tracks or else from its name.
pub fn of_file(db: &Connection, wish: &Wish, path: &std::path::Path, release: &str) -> Result<Sound> {
    if probe::enabled(db)?
        && let probe::Reading::Info(info) = probe::read(db, path)?
    {
        return Ok(wish.heard(&info, release));
    }
    Ok(wish.named(release, &[]))
}
