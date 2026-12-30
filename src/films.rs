//! Reads the title, year, edition and group from the name of a film's release or file.
use crate::grade;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film {
    /// The title as Radarr writes it, with the dots of its acronyms.
    pub title: String,
    /// 0 when the name has no year.
    pub year: i64,
    pub group: Option<String>,
    pub hash: Option<String>,
    pub edition: Option<String>,
    /// The title exactly as the name has it.
    raw: String,
}
macro_rules! re {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){}", $text)).unwrap());
    };
}
re!(EXTENSION, r"\.(?:mkv|mp4|avi|m4v|mov|ts|m2ts|webm|wmv|mpg|mpeg|flv|ogm|divx|vob|iso|img|strm|nzb|torrent|srt|ass|sub)$");
re!(SITE_FIRST, r"^(?:[\[(]\s*)?(?:www\.)?[-a-z0-9]{1,256}\.(?:[a-z]{2,6}\.[a-z]{2,6}|[a-z]{2,})(?:\s*[\])]|[ -]{2,})[ -]*");
re!(SITE_LAST, r"(?:\[\s*(?:www\.)?[-a-z0-9]{1,256}\.[a-z]{2,6}\s*\]|\[(?:ettv|rartv|rarbg|cttv|publichd)\])$");
// Digits that describe the picture or the sound and could be taken for a year.
re!(NOISE, r"(?:480|540|576|720|1080|2160)[ip]\b|[xh][\W_]?26[456]|\bdd\W?5\W1|[<>?*]|\b\d{3,4}x\d{3,4}|\b(?:8|10)-?b(?:it)?\b");
re!(GROUP, r"^\[([^\]]+)\][-_. ]?");
re!(HASH, r"\[(\w{8})\](?:$|\.)");
re!(VERSION, r"v\d{1,2}[-_. ]");
re!(TONGUE, r"[\W_](?:German|TrueFrench)");
re!(NAMED_TONGUE, r"(?:Good|The)[_ .-]$");
re!(ALSO, r" +(?:AKA|/) +");
re!(ALSO_DOTTED, r" +a\.k\.a\. +");
re!(ALSO_BOXED, r"^(.*) \( *AKA +(.*)\)");
static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:1[89]|20)\d\d").unwrap());
static YEAR_NEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\W+(?:1[89]|20)\d\d").unwrap());

/// Every place in a name that can be a year, with what follows it.
fn years(s: &str) -> impl Iterator<Item = (usize, i64, &str)> {
    YEAR.find_iter(s).filter_map(|m| {
        let rest = &s[m.end()..];
        let joined = s[..m.start()].ends_with(|c: char| c.is_ascii_digit()) || rest.starts_with(char::is_alphanumeric);
        (!joined).then(|| (m.start(), m.as_str().parse().unwrap_or(0), rest))
    })
}
/// Whether another number comes directly after, which makes a year doubtful.
fn numbered(rest: &str) -> bool {
    let mut next = rest.chars();
    next.next().is_some() && next.next().is_some_and(|c| c.is_ascii_digit())
}
fn trim(s: &str) -> &str {
    s.trim_end_matches(|c: char| !c.is_alphanumeric() && !matches!(c, ')' | '!' | '(' | '['))
        .trim_end_matches(['(', '['])
        .trim_end_matches([' ', '-', '_'])
}
/// A title in its written form: dots become spaces, except in an acronym such as `A.B.C.`.
fn written(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('.').collect();
    let mut out = String::new();
    let mut acronym = false;
    for (n, part) in parts.iter().enumerate() {
        let next = parts.get(n + 1).copied().unwrap_or_default();
        let one = |s: &str| s.chars().count() == 1;
        let digit = |s: &str| s.parse::<i64>().is_ok();
        let lower = part.to_lowercase();
        let short = match lower.as_str() {
            "a" => acronym || one(next),
            "dr" => true,
            _ => one(part) && !digit(part) && (acronym || n + 1 < parts.len() && !(one(next) && digit(next))),
        };
        if short {
            out += part;
            out.push('.');
        } else {
            if acronym {
                out.push(' ');
            }
            out += part;
            out.push(' ');
        }
        acronym = short;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn make(raw: &str, year: i64) -> Option<Film> {
    let raw = trim(raw);
    // Information asked for by a site can stand in brackets before the title.
    let mut rest = raw.trim_start_matches([' ', '-', '_', '.']);
    while let Some(m) = GROUP.find(rest).filter(|m| m.end() < rest.len()) {
        rest = &rest[m.end()..];
    }
    let title = written(&ALSO_DOTTED.replace(&rest.replace('_', " "), " AKA "));
    title.contains(char::is_alphanumeric).then(|| Film { title, year, raw: rest.to_owned(), ..Film::default() })
}
/// `[Group] Title`, with a year or a checksum.
fn grouped(s: &str) -> Option<Film> {
    let c = GROUP.captures(s)?;
    let body = &s[c[0].len()..];
    if body.starts_with(['(', '[']) {
        return None;
    }
    let boxed = years(body).find(|(at, _, rest)| body[..*at].ends_with('(') && rest.starts_with(')'));
    let year = boxed.or_else(|| years(body).find(|(_, _, rest)| !rest.starts_with(']') && !numbered(rest)));
    let hash = HASH.captures_iter(body).last();
    let mut film = if let Some((at, year, _)) = year.filter(|y| y.0 > 0) {
        make(&body[..at], year)?
    } else {
        let end = hash.as_ref()?.get(0)?.start();
        let zone = &body[..end];
        let at = VERSION
            .find(zone)
            .map(|m| m.start())
            .or_else(|| zone.find('['))
            .or_else(|| zone.rfind('('))?;
        make(&zone[..at], 0)?
    };
    film.group = Some(c[1].to_owned());
    film.hash = hash.map(|c| c[1].to_owned()).filter(|h| h != "1280x720");
    Some(film)
}
/// German and French releases that put the language directly after the title.
fn translated(s: &str) -> Option<Film> {
    let tongue = TONGUE
        .find_iter(s)
        .find(|m| m.start() > 0 && m.end() < s.len() && !NAMED_TONGUE.is_match(&s[..=m.start()]))?;
    let before = &s[..tongue.start()];
    if YEAR.is_match(before) || before.starts_with(['(', '[']) {
        return None;
    }
    let after = &s[tongue.end()..];
    let year = years(after).find(|(at, _, rest)| *at > 0 && !rest.starts_with(']') && !numbered(rest)).map_or(0, |y| y.1);
    let (title, edition) = grade::edition_last(&s[..=tongue.start()]).unwrap_or((before, String::new()));
    let mut film = make(title, year)?;
    film.edition = Some(edition).filter(|e| !e.is_empty());
    Some(film)
}
/// What a name says about a film. A folder may also give the year first.
pub fn read(name: &str, folder: bool) -> Option<Film> {
    let name = EXTENSION.replace(name.trim(), "");
    let s = name.trim_matches(['-', '_']).replace('【', "[").replace('】', "]");
    let s = NOISE.replace_all(&s, "");
    let s = SITE_FIRST.replace(&s, "");
    let s = SITE_LAST.replace(&s, "");
    let s = s.trim();
    if let Some(film) = grouped(s).or_else(|| translated(s)) {
        return Some(film);
    }
    for (at, year, rest) in years(s) {
        if !rest.starts_with(']')
            && !numbered(rest)
            && let Some((title, edition)) = grade::edition_last(&s[..at])
            && let Some(mut film) = make(title, year)
        {
            film.edition = Some(edition);
            return Some(film);
        }
    }
    let plain = years(s)
        .filter(|(_, _, rest)| !rest.starts_with(']') && !YEAR_NEXT.is_match(rest))
        .find_map(|(at, year, _)| make(&s[..at], year));
    plain
        .or_else(|| years(s).find_map(|(at, year, _)| make(&s[..at], year)))
        .or_else(|| {
            let (at, year, rest) = years(s).next().filter(|_| folder)?;
            let first = !s[..at].contains(char::is_alphanumeric);
            first.then(|| make(rest.trim_start_matches(|c: char| !c.is_alphanumeric()), year))?
        })
}
impl Film {
    /// The title followed by each of the titles it combines, as in `One AKA Other`.
    pub fn titles(&self) -> Vec<String> {
        let title = self.title.clone();
        let open = ALSO_BOXED.replace(&title, "$1 AKA $2").into_owned();
        let mut all = vec![title];
        for name in ALSO.split(&open).map(str::trim).filter(|n| !n.is_empty()) {
            if !all.iter().any(|t| t == name) {
                all.push(name.to_owned());
            }
        }
        all
    }
    /// The release name with a neutral title, so that words of the title say nothing about the release.
    pub fn untitled(&self, name: &str) -> String {
        let other = if self.raw.contains('.') { "A.Movie" } else { "A Movie" };
        name.replacen(&self.raw, other, 1)
    }
}
/// The parts of a title as the library writes them, with its year.
pub fn joined(title: &str, year: i64) -> String {
    let words = title.replace(['.', '_', '(', ')', '[', ']'], " ");
    let year = if year > 0 { year.to_string() } else { String::new() };
    words.split_whitespace().chain(Some(year.as_str()).filter(|y| !y.is_empty())).collect::<Vec<_>>().join(" ")
}
