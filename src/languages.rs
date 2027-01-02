//! Languages: their numbers in Radarr, in Sonarr and in the database, their codes, and which of them a
//! release name mentions. Everything inside Slayarr uses its own numbers. Those of the two applications
//! exist only in their APIs, where `outward` and `inward` translate them.
use super::*;
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

pub const UNKNOWN: i64 = 0;
pub const ENGLISH: i64 = 1;
const GERMAN: i64 = 4;
/// What releases that only say "multi" were given before. Language profiles still have it.
const MULTI: i64 = 31;
pub const ANY: i64 = -1;
/// The language in which a title was made.
pub const ORIGINAL: i64 = -2;

struct Language {
    name: &'static str,
    /// The numbers in Radarr and in Sonarr.
    film: Option<i64>,
    series: Option<i64>,
    /// Two letters, the three of ISO 639-3, and other codes that mean the same.
    codes: &'static str,
}
const fn row(name: &'static str, film: i64, series: i64, codes: &'static str) -> Language {
    Language { name, film: if film < 0 { None } else { Some(film) }, series: if series < 0 { None } else { Some(series) }, codes }
}
/// The position is the number that the database stores, so new ones go at the end.
const ALL: &[Language] = &[
    row("Unknown", 0, 0, ""),
    row("English", 1, 1, "en eng"),
    row("French", 2, 2, "fr fra fre"),
    row("Spanish", 3, 3, "es spa"),
    row("German", 4, 4, "de deu ger"),
    row("Italian", 5, 5, "it ita"),
    row("Danish", 6, 6, "da dan"),
    row("Dutch", 7, 7, "nl nld dut"),
    row("Japanese", 8, 8, "ja jpn"),
    row("Korean", 21, 21, "ko kor"),
    row("Russian", 11, 11, "ru rus"),
    row("Swedish", 14, 14, "sv swe"),
    row("Portuguese", 18, 18, "pt por"),
    row("Chinese", 10, 10, "zh zho chi cn"),
    row("Norwegian", 15, 15, "no nor nb nob nn nno"),
    row("Finnish", 16, 16, "fi fin"),
    row("Polish", 12, 12, "pl pol"),
    row("Turkish", 17, 17, "tr tur"),
    row("Hindi", 26, 27, "hi hin"),
    row("Arabic", 31, 26, "ar ara"),
    row("Czech", 25, 25, "cs ces cze"),
    row("Hungarian", 22, 22, "hu hun"),
    row("Thai", 28, 32, "th tha"),
    row("Ukrainian", 32, 30, "uk ukr"),
    row("Tamil", 43, 43, "ta tam"),
    row("Telugu", 45, -1, "te tel"),
    row("Vietnamese", 13, 13, "vi vie"),
    row("Hebrew", 23, 23, "he heb"),
    row("Greek", 20, 20, "el ell gre"),
    row("Romanian", 27, 35, "ro ron rum mo"),
    row("Indonesian", 44, 44, "id ind"),
    row("Multi", -1, -1, ""),
    row("Icelandic", 9, 9, "is isl ice"),
    row("Flemish", 19, 19, ""),
    row("Lithuanian", 24, 24, "lt lit"),
    row("Bulgarian", 29, 28, "bg bul"),
    row("Portuguese (Brazil)", 30, 33, "pt-br"),
    row("Persian", 33, 37, "fa fas per"),
    row("Bengali", 34, -1, "bn ben"),
    row("Slovak", 35, 31, "sk slk slo"),
    row("Latvian", 36, 36, "lv lav"),
    row("Spanish (Latino)", 37, 34, "es-mx"),
    row("Catalan", 38, 38, "ca cat"),
    row("Croatian", 39, 39, "hr hrv"),
    row("Serbian", 40, 40, "sr srp"),
    row("Bosnian", 41, 41, "bs bos"),
    row("Estonian", 42, 42, "et est"),
    row("Macedonian", 46, 45, "mk mkd mac"),
    row("Slovenian", 47, 46, "sl slv"),
    row("Malayalam", 48, 29, "ml mal"),
    row("Kannada", 49, -1, "kn kan"),
    row("Albanian", 50, -1, "sq sqi alb"),
    row("Afrikaans", 51, -1, "af afr"),
    row("Marathi", 52, -1, "mr mar"),
    row("Tagalog", 53, -1, "tl tgl"),
    row("Urdu", 54, 50, "ur urd"),
    row("Romansh", 55, 51, "rm roh"),
    row("Mongolian", 56, -1, "mn mon"),
    row("Georgian", 57, 52, "ka kat geo"),
    row("Irish", 58, 53, "ga gle"),
    row("Azerbaijani", -1, 47, "az aze"),
    row("Uzbek", -1, 48, "uz uzb"),
    row("Malay", -1, 49, "ms msa may"),
];

fn get(id: i64) -> Option<&'static Language> {
    ALL.get(usize::try_from(id).ok()?)
}
pub fn known(id: i64) -> bool {
    get(id).is_some()
}
pub fn name(id: i64) -> &'static str {
    match id {
        ANY => "Any",
        ORIGINAL => "Original",
        _ => get(id).map_or("Unknown", |l| l.name),
    }
}
pub fn lang(id: i64) -> Value {
    json!({"id":id,"name":name(id)})
}
/// A list of languages as resources have it.
pub fn list(ids: &[i64]) -> Value {
    ids.iter().map(|id| lang(*id)).collect()
}
fn choice(id: i64) -> Value {
    json!({"id":id,"name":name(id),"nameLower":name(id).to_lowercase()})
}
/// Every language a file or a rule can have, by Slayarr's own numbers.
pub fn choices() -> Value {
    std::iter::once(UNKNOWN).chain(names().into_iter().map(|l| l.0)).map(choice).collect()
}
/// The same for language profiles, which can also ask for releases that say they have several.
pub fn profile_choices() -> Vec<i64> {
    [UNKNOWN, MULTI].into_iter().chain(names().into_iter().map(|l| l.0)).collect()
}
/// Numbers and names by name, without those that are no language.
pub fn names() -> Vec<(i64, String)> {
    let mut out: Vec<_> = (1..ALL.len() as i64).filter(|id| *id != MULTI).map(|id| (id, name(id).to_owned())).collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}
/// The languages of one application, by its own numbers.
pub fn resources(tv: bool) -> Value {
    let special: &[i64] = if tv { &[ORIGINAL, UNKNOWN] } else { &[ANY, ORIGINAL, UNKNOWN] };
    let mut out: Vec<_> = special.iter().map(|id| choice(*id)).collect();
    for (id, name) in names() {
        if let Some(id) = to_app(id, tv) {
            out.push(json!({"id":id,"name":name,"nameLower":name.to_lowercase()}));
        }
    }
    Value::Array(out)
}

/// The number that an application has for a language, if it knows it.
pub fn to_app(id: i64, tv: bool) -> Option<i64> {
    if id == ORIGINAL || id == ANY {
        return Some(id);
    }
    get(id).and_then(|l| if tv { l.series } else { l.film })
}
pub fn from_app(id: i64, tv: bool) -> Option<i64> {
    if id == ORIGINAL || id == ANY {
        return Some(id);
    }
    ALL.iter().position(|l| (if tv { l.series } else { l.film }) == Some(id)).map(|n| n as i64)
}

/// The two-letter code of a language, with the country for a regional variety.
pub fn iso(id: i64) -> Option<&'static str> {
    match name(id) {
        "Portuguese (Brazil)" => Some("pt-BR"),
        "Spanish (Latino)" => Some("es-MX"),
        "Flemish" => Some("nl"),
        _ => get(id)?.codes.split(' ').next().filter(|c| c.len() == 2),
    }
}
/// "fra" for French, as ISO 639-3 has it.
pub fn three_letters(id: i64) -> &'static str {
    match name(id) {
        "Portuguese (Brazil)" => "por",
        "Spanish (Latino)" => "spa",
        "Flemish" => "nld",
        _ => get(id).and_then(|l| l.codes.split(' ').nth(1)).unwrap_or_default(),
    }
}
/// The language of a code with two or three letters, which may be followed by a country.
pub fn of_code(code: &str) -> Option<i64> {
    let code = code.to_ascii_lowercase().replace('_', "-");
    let find = |code: &str| ALL.iter().position(|l| !code.is_empty() && l.codes.split(' ').any(|c| c == code)).map(|n| n as i64);
    find(&code).or_else(|| find(code.split('-').next()?))
}

/// How the words of a language stand in a release name.
enum Look {
    /// Anywhere, even inside a word.
    Part,
    /// As whole words.
    Word,
    /// As whole words, where an underscore also ends a word.
    Loose,
    /// An expression of its own.
    Pattern,
}
use Look::{Loose, Part, Pattern, Word};
const FILMS: u8 = 1;
const SERIES: u8 = 2;
const BOTH: u8 = 3;
/// Names that count wherever they stand, in the order in which they are reported.
const NAMES: &[(u8, &str, &str)] = &[
    (FILMS, "English", "english"),
    (BOTH, "Spanish", "spanish"),
    (BOTH, "Danish", "danish"),
    (BOTH, "Dutch", "dutch"),
    (BOTH, "Japanese", "japanese"),
    (BOTH, "Icelandic", "icelandic"),
    (BOTH, "Chinese", "mandarin cantonese chinese"),
    (BOTH, "Korean", "korean"),
    (BOTH, "Russian", "russian"),
    (FILMS, "Romanian", "romanian"),
    (BOTH, "Hindi", "hindi"),
    (BOTH, "Arabic", "arabic"),
    (FILMS, "Thai", "thai"),
    (BOTH, "Bulgarian", "bulgarian"),
    (BOTH, "Polish", "polish"),
    (BOTH, "Vietnamese", "vietnamese"),
    (BOTH, "Swedish", "swedish"),
    (BOTH, "Norwegian", "norwegian"),
    (BOTH, "Finnish", "finnish"),
    (BOTH, "Turkish", "turkish"),
    (BOTH, "Portuguese", "portuguese"),
    (FILMS, "Portuguese (Brazil)", "brazilian"),
    (SERIES, "Portuguese (Brazil)", "brazilian dublado"),
    (BOTH, "Hungarian", "hungarian"),
    (BOTH, "Hebrew", "hebrew"),
    (BOTH, "Ukrainian", "ukrainian"),
    (FILMS, "Persian", "persian"),
    (FILMS, "Bengali", "bengali"),
    (BOTH, "Slovak", "slovak"),
    (BOTH, "Latvian", "latvian"),
    (BOTH, "Spanish (Latino)", "latino"),
    (FILMS, "Tamil", "tamil"),
    (FILMS, "Telugu", "telugu"),
    (BOTH, "Malayalam", "malayalam"),
    (FILMS, "Kannada", "kannada"),
    (FILMS, "Albanian", "albanian"),
    (FILMS, "Afrikaans", "afrikaans"),
    (FILMS, "Marathi", "marathi"),
    (FILMS, "Tagalog", "tagalog"),
    (SERIES, "Azerbaijani", "azerbaijan"),
    (SERIES, "Uzbek", "uzbek"),
];
/// Shorter marks, whatever their case. The first that fits at a place counts.
const MARKS: &[(u8, &str, Look, &str)] = &[
    (FILMS, "English", Word, "eng"),
    (SERIES, "English", Word, "eng ing"),
    (BOTH, "Italian", Word, "ita italian"),
    (BOTH, "German", Pattern, r"german\b|videomann|ger[. ]dub|\bger\b"),
    (BOTH, "Flemish", Part, "flemish"),
    (FILMS, "Bulgarian", Part, "bgaudio"),
    (SERIES, "Bulgarian", Word, "bgaudio"),
    (FILMS, "Romanian", Part, "rodubbed"),
    (SERIES, "Romanian", Word, "rodubbed romanian"),
    (FILMS, "Portuguese (Brazil)", Word, "dublado pt-br"),
    (BOTH, "Greek", Part, "greek"),
    (FILMS, "French", Word, "truefrench french fre fra fr vo vff vfq vfi vf2 vf"),
    (SERIES, "French", Loose, "truefrench french fre fra fr vff vfq vfi vf2 vf"),
    (BOTH, "Russian", Word, "rus ru"),
    (BOTH, "Hungarian", Word, "hundub hun"),
    (FILMS, "Hebrew", Word, "hebdubbed hebdub"),
    (SERIES, "Hebrew", Word, "hebdub"),
    (BOTH, "Polish", Pattern, r"\b(?:(?:dub|lek)\W?pl|pl\W?(?:dub|lek))\b"),
    (FILMS, "Chinese", Pattern, r"\[(?:big5|gb|ch[st])\]|简|繁|字幕"),
    (SERIES, "Chinese", Pattern, r"\[(?:big5|gb|ch[st])\]|简|繁|字幕|国语音轨[.+]"),
    (FILMS, "Ukrainian", Part, "ukr"),
    (SERIES, "Ukrainian", Pattern, r"\b(?:\dx?)?ukr"),
    (FILMS, "Spanish", Word, "español castellano"),
    (SERIES, "Spanish", Word, "español castellano esp spa"),
    (SERIES, "Thai", Word, "thai"),
    (FILMS, "Catalan", Word, "català catala catalan catalán"),
    (SERIES, "Catalan", Pattern, r"[-,. ]cat[. ](?:dd|subs)|\bcatal[aá]n\b"),
    (BOTH, "Latvian", Word, "lat lav lv"),
    (FILMS, "Telugu", Word, "tel"),
    (FILMS, "Vietnamese", Word, "vie"),
    (FILMS, "Japanese", Word, "jap"),
    (SERIES, "Japanese", Pattern, r"\(ja\)|jap|jpn"),
    (FILMS, "Korean", Word, "kor"),
    (SERIES, "Turkish", Word, "tur"),
    (BOTH, "Urdu", Word, "urdu"),
    (BOTH, "Romansh", Word, "romansh rumantsch romansch"),
    (FILMS, "Mongolian", Word, "mongolian khalkha"),
    (BOTH, "Georgian", Word, "georgian geo kat ka"),
    (BOTH, "Irish", Word, "irish gaeilge"),
    (SERIES, "Portuguese", Pattern, r"[_. ]por[_. ]"),
    (BOTH, "Original", Word, "original orig"),
];
/// Two capital letters that name the sound, unless they stand beside SUB.
const CAPITALS: &[(u8, &str, &str)] = &[
    (FILMS, "English", "EN"),
    (BOTH, "Lithuanian", "LT"),
    (BOTH, "Czech", "CZ"),
    (BOTH, "Polish", "PL"),
    (BOTH, "Bulgarian", "BG"),
    (BOTH, "Slovak", "SK"),
    (BOTH, "German", "DE"),
    (FILMS, "Spanish", "ES"),
];
fn by_name(wanted: &str) -> i64 {
    if wanted == "Original" { ORIGINAL } else { ALL.iter().position(|l| l.name == wanted).expect("a known language") as i64 }
}
/// The expressions for the release names of one application.
struct Marks {
    any: Regex,
    ids: Vec<i64>,
    capitals: Regex,
    /// A mark right after another one, when what follows are only subtitles.
    subtitles: Regex,
}
impl Marks {
    fn new(app: u8) -> Self {
        let rows: Vec<_> = MARKS.iter().filter(|m| m.0 & app != 0).collect();
        let text = |look: &Look, words: &str| {
            let either = words.replace(' ', "|");
            match look {
                Part => either,
                Word => format!(r"\b(?:{either})\b"),
                Loose => format!(r"(?:_|\b)(?:{either})(?:_|\b)"),
                Pattern => words.to_owned(),
            }
        };
        let all: Vec<_> = rows.iter().map(|m| text(&m.2, m.3)).collect();
        let short: Vec<_> = CAPITALS.iter().filter(|c| c.0 & app != 0).map(|c| c.2).collect();
        Self {
            any: Regex::new(&format!("(?i)({})", all.join(")|("))).unwrap(),
            ids: rows.iter().map(|m| by_name(m.1)).collect(),
            capitals: Regex::new(&format!(r"\b(?:{})\b", short.join("|"))).unwrap(),
            subtitles: Regex::new(&format!("(?i)(?:[-_. ](?:{}))*[-_. ]subs?", all.join("|"))).unwrap(),
        }
    }
}
static FILM_MARKS: LazyLock<Marks> = LazyLock::new(|| Marks::new(FILMS));
static SERIES_MARKS: LazyLock<Marks> = LazyLock::new(|| Marks::new(SERIES));

fn capitals(text: &str, marks: &Marks) -> Vec<i64> {
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)sub[\W_]$").unwrap());
    static AFTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[\W_]sub").unwrap());
    static SOUND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"DTS[-_. ]$").unwrap());
    let mut out = vec![];
    for m in marks.capitals.find_iter(text) {
        let (before, after) = (&text[..m.start()], &text[m.end()..]);
        if BEFORE.is_match(before) || AFTER.is_match(after) || m.as_str() == "ES" && SOUND.is_match(before) {
            continue;
        }
        out.extend(CAPITALS.iter().find(|c| c.2 == m.as_str()).map(|c| by_name(c.1)));
    }
    out
}
/// The languages that a piece of a release name mentions, or Unknown alone.
fn mentioned(text: &str, tv: bool) -> Vec<i64> {
    let (app, marks) = if tv { (SERIES, &*SERIES_MARKS) } else { (FILMS, &*FILM_MARKS) };
    let lower = text.to_lowercase();
    let mut out: Vec<i64> = NAMES.iter().filter(|n| n.0 & app != 0 && n.2.split(' ').any(|w| lower.contains(w))).map(|n| by_name(n.1)).collect();
    // Of the capitals in the name of a series only the first pair counts.
    let short = capitals(text, marks);
    out.extend(short.iter().take(if tv { 1 } else { usize::MAX }));
    let mut at = 0;
    while let Some(found) = marks.any.captures_at(text, at) {
        let whole = found.get(0).unwrap();
        let id = (1..found.len()).find(|n| found.get(*n).is_some()).map(|n| marks.ids[n - 1]);
        at = whole.end().max(at + 1);
        if tv {
            // What is said about subtitles is not about the sound, and "SPA (Latino)" is not Spain's.
            let subtitles = marks.subtitles.find_at(text, whole.end()).is_some_and(|m| m.start() == whole.end());
            let latino = whole.as_str().eq_ignore_ascii_case("spa") && lower_starts(&text[whole.end()..], "(latino)");
            if subtitles || latino {
                continue;
            }
        }
        out.extend(id);
        if at >= text.len() {
            break;
        }
    }
    if tv && lower.contains("english") {
        out.push(ENGLISH);
    }
    let mut seen = BTreeSet::new();
    out.retain(|id| seen.insert(*id));
    // Germans mark releases with two or more tracks in ways of their own.
    if out == [GERMAN] {
        static TRACKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(DL|ML)\b").unwrap());
        static WEB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)web[-_. ]?$").unwrap());
        let mut kinds: Vec<_> = TRACKS.find_iter(text).filter(|m| !(m.as_str().eq_ignore_ascii_case("dl") && WEB.is_match(&text[..m.start()]))).map(|m| m.as_str().to_uppercase()).collect();
        kinds.sort();
        match kinds.first().map(String::as_str) {
            Some("DL") => out.push(ORIGINAL),
            Some(_) => out.extend([ORIGINAL, ENGLISH]),
            None => {}
        }
    }
    if out.is_empty() {
        out.push(UNKNOWN);
    }
    out
}
fn lower_starts(text: &str, with: &str) -> bool {
    text.get(..with.len()).is_some_and(|t| t.eq_ignore_ascii_case(with))
}
/// The part of a release name that may say something about its languages.
fn telling(release: &str, tv: bool) -> String {
    if tv {
        static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[_. ](s\d{2}(?:e\d{2,4})*[_. ].*)").unwrap());
        let rest = episode::tokens(release);
        return NUMBERED.captures(rest).map_or(rest, |c| c.get(1).unwrap().as_str()).to_owned();
    }
    let title = formats::simplified(release, false);
    match grade::release_group(&title, false).filter(|g| !g.is_empty()) {
        Some(group) => title.replace(&group, "RlsGrp"),
        None => title,
    }
}
/// The languages that a release name mentions. Original stands for the one its title was made in.
pub fn read(release: &str, tv: bool) -> Vec<i64> {
    mentioned(&telling(release, tv), tv)
}
pub fn several(release: &str, tv: bool) -> bool {
    static FILM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[_. ]multi[_. ]").unwrap());
    static SHOW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[-_. \[]multi(?:lang(?:uage)?)?[-_. \]]").unwrap());
    if tv { SHOW.is_match(release) } else { FILM.is_match(release) }
}
/// The languages that an indexer names for a release, in English and perhaps several in one text.
pub fn stated<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<i64> {
    let mut out = vec![];
    for name in texts.into_iter().flat_map(|text| text.split(',')).map(str::trim) {
        let plain: String = name.chars().map(|c| tokens::plain_letter(c).map_or(c.to_string(), str::to_owned)).collect();
        let id = match plain.to_lowercase().as_str() {
            "brazilian portuguese" => Some(by_name("Portuguese (Brazil)")),
            "norwegian bokmal" | "norwegian nynorsk" => Some(by_name("Norwegian")),
            _ => names().into_iter().find(|(_, known)| known.eq_ignore_ascii_case(name)).map(|(id, _)| id),
        };
        if let Some(id) = id
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}
/// The same for an indexer's answer. What the indexer says outranks the name, and a release that says it has
/// several also has those its indexer usually means.
pub fn heard(item: &Value, tv: bool) -> Vec<i64> {
    let mut found: Vec<_> = item["stated"].as_array().into_iter().flatten().filter_map(Value::as_i64).filter(|n| known(*n)).collect();
    if found.is_empty() {
        found = read(item["title"].as_str().unwrap_or_default(), tv);
    }
    let usual: Vec<_> = item["multi"].as_array().into_iter().flatten().filter_map(Value::as_i64).filter(|n| known(*n)).collect();
    if !usual.is_empty() {
        if found == [UNKNOWN] {
            found.clear();
        }
        found.extend(usual.into_iter().filter(|n| !found.contains(n)).collect::<Vec<_>>());
    }
    found
}
/// What language profiles compare: only what the release says about itself.
pub fn claimed(release: &str, mut found: Vec<i64>, tv: bool) -> Vec<i64> {
    found.retain(|n| *n != ORIGINAL && *n != UNKNOWN);
    if several(release, tv) {
        found.push(MULTI);
    }
    if found.is_empty() {
        found.push(UNKNOWN);
    }
    found
}
/// The languages of a release of a known title: `original` is what the title was made in, and `episodes`
/// are the names of its episodes, which may contain the name of a language themselves.
pub fn settled(mut found: Vec<i64>, original: Option<i64>, release: &str, episodes: &[String]) -> Vec<i64> {
    for name in episodes {
        let own = mentioned(name, true);
        if own == [UNKNOWN] {
            continue;
        }
        let plain = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        let (rest, name) = (plain(&telling(release, true)), plain(name));
        if let Some(at) = rest.find(&name) {
            let left = mentioned(&format!("{}{}", &rest[..at], &rest[at + name.len()..]), true);
            found.retain(|id| !own.contains(id) || left.contains(id));
        }
    }
    if found.is_empty() || found == [UNKNOWN] {
        return vec![original.unwrap_or(UNKNOWN)];
    }
    if let (Some(own), Some(at)) = (original, found.iter().position(|id| *id == ORIGINAL)) {
        found.remove(at);
        // Upstream notes a second track in the same language as an unknown one.
        found.push(if found.contains(&own) { UNKNOWN } else { own });
    }
    found
}

/// Rewrites the numbers of languages wherever a resource has them. `change` gives the new number.
fn translate(v: &mut Value, change: &dyn Fn(i64) -> Result<Option<i64>>) -> Result<()> {
    // A language that the other side does not have is Unknown there.
    let one = |v: &mut Value| -> Result<()> {
        if let Some(id) = v["id"].as_i64() {
            match change(id)? {
                Some(id) => v["id"] = json!(id),
                None => {
                    v["id"] = json!(UNKNOWN);
                    v["name"] = json!("Unknown");
                }
            }
        }
        Ok(())
    };
    let number = |v: &mut Value| -> Result<()> {
        if let Some(id) = v.as_i64() {
            *v = json!(change(id)?.unwrap_or(UNKNOWN));
        }
        Ok(())
    };
    let options = |field: &mut Value| -> Result<()> {
        if let Some(all) = field["selectOptions"].as_array_mut() {
            let mut kept = vec![];
            for mut option in std::mem::take(all) {
                if let Some(id) = option["value"].as_i64()
                    && let Some(id) = change(id)?
                {
                    option["value"] = json!(id);
                    kept.push(option);
                }
            }
            *all = kept;
        }
        Ok(())
    };
    match v {
        Value::Array(all) => {
            for item in all {
                translate(item, change)?;
            }
        }
        Value::Object(all) => {
            let rule = matches!(all.get("implementation").and_then(Value::as_str), Some("LanguageSpecification" | "OriginalLanguageSpecification"));
            let profile = all.get("languages").is_some_and(Value::is_array) && all.contains_key("cutoff");
            let several = all.get("name").is_some_and(|n| n == "multiLanguages");
            if several {
                if let Some(ids) = all.get_mut("value").and_then(Value::as_array_mut) {
                    let mut kept = vec![];
                    for id in ids.iter().filter_map(Value::as_i64) {
                        kept.extend(change(id)?.map(|id| json!(id)));
                    }
                    *ids = kept;
                }
            }
            for (key, value) in all.iter_mut() {
                match key.as_str() {
                    "language" | "originalLanguage" if value.is_object() => one(value)?,
                    "cutoff" if profile => one(value)?,
                    "movieInfoLanguage" | "preferredMetadataLanguage" => number(value)?,
                    "languages" if value.is_array() => {
                        for item in value.as_array_mut().unwrap() {
                            one(item)?;
                            if item["language"].is_object() {
                                one(&mut item["language"])?;
                            }
                        }
                    }
                    "fields" if rule && value["value"].is_i64() => number(&mut value["value"])?,
                    "fields" if rule => {
                        for field in value.as_array_mut().into_iter().flatten().filter(|f| f["name"] == "value") {
                            number(&mut field["value"])?;
                            options(field)?;
                        }
                    }
                    _ => translate(value, change)?,
                }
            }
            if several {
                options(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}
/// An answer of the API of one application, with its own numbers.
pub fn outward(mut v: Value, tv: bool) -> Value {
    let _ = translate(&mut v, &|id| Ok(to_app(id, tv)));
    v
}
/// What a client sent to that API, with Slayarr's numbers.
pub fn inward(v: &mut Value, tv: bool) -> Result<()> {
    translate(v, &|id| from_app(id, tv).map(Some).context("Unknown language"))
}
