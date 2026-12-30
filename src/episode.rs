//! Reads season, episode, date and absolute numbers from release and file names.
//!
//! A name is first simplified: separators become spaces and anything that describes the video
//! (resolution, codec, audio) becomes a marker, so its digits can never be taken for an episode.
//! Each numbering style is then looked for in turn, from the most to the least certain.
use regex::{Captures, Regex};
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub title: String,
    pub seasons: Vec<i64>,
    pub episodes: Vec<i64>,
    /// Episode numbers exactly as written, when gaps between them matter.
    pub listed: Vec<i64>,
    pub absolute: Vec<i64>,
    pub specials: Vec<f64>,
    pub date: Option<String>,
    pub part: Option<i64>,
    pub full: bool,
    pub partial: bool,
    pub season_part: i64,
    pub extra: bool,
    pub split: bool,
    pub mini: bool,
    pub special: bool,
    /// Certain to be a series. Other styles also occur in film names.
    pub sure: bool,
    pub group: Option<String>,
    pub hash: Option<String>,
}
/// The parts of a series title: its year, and the other names it gives.
fn title_info(title: &str) -> serde_json::Value {
    let (plain, year) = match YEAR_IN_TITLE.captures(title) {
        Some(c) => (c[1].to_owned(), c[2].parse::<i64>().unwrap_or(0)),
        None => (title.to_owned(), 0),
    };
    let mut out = serde_json::json!({"title":title,"titleWithoutYear":plain,"year":year});
    let bracket = plain.strip_suffix(')').and_then(|p| p.split_once(" (")).map(|(a, b)| vec![a, b]);
    let names = bracket.or_else(|| {
        [" | ", " AKA ", " / "].iter().map(|by| plain.split(by).collect::<Vec<_>>()).find(|all| all.len() > 1)
    });
    if let Some(names) = names {
        out["allTitles"] = serde_json::json!(names);
    }
    out
}
/// What follows the season, the episode or the date in a release name. The whole name when nothing does.
pub fn tokens(name: &str) -> &str {
    let end = NUMBERED.find_iter(name).last().map_or(0, |m| m.end());
    if end < name.len() { &name[end..] } else { name }
}
static YEAR_IN_TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(.+?)[-_. ]+[\(\[]?(\d{4})[\]\)]?$").unwrap());
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bs\d{1,4}(?:[\W_]*(?:e|ep|-)\d{1,4})*\b|\b\d{1,2}x\d{2,3}\b|\bseason[\W_]*\d{1,4}\b|\b(?:19|20)\d{2}[-_. ]\d{2}[-_. ]\d{2}\b").unwrap()
});
impl Info {
    pub fn multi_season(&self) -> bool {
        self.seasons.len() > 1
    }
    /// The title as the library writes it, without brackets.
    pub fn library_title(&self) -> String {
        self.title
            .replace(['(', ')', '[', ']'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_matches([' ', '-'])
            .to_owned()
    }
    pub fn names(&self, episodes: &[i64]) -> Vec<String> {
        let (title, season) = (self.library_title(), self.seasons.first().unwrap_or(&1));
        episodes
            .iter()
            .map(|e| format!("{title} S{season:02}E{e:02}").trim().to_owned())
            .collect()
    }
    /// The fields Sonarr reports for a name it has read.
    pub fn json(&self, name: &str) -> serde_json::Value {
        // Upstream gives an absolute number without a season the season 0.
        let seasons = if self.seasons.is_empty() && !self.absolute.is_empty() {
            &[0][..]
        } else {
            &self.seasons
        };
        serde_json::json!({
            "releaseTitle": name,
            "seriesTitle": self.title,
            "seriesTitleInfo": title_info(&self.title),
            "releaseTokens": tokens(name),
            "seasonNumbers": seasons,
            "episodeNumbers": self.episodes,
            "absoluteEpisodeNumbers": self.absolute,
            "specialAbsoluteEpisodeNumbers": self.specials,
            "airDate": self.date,
            "dailyPart": self.part,
            "fullSeason": self.full || self.extra,
            "isPartialSeason": self.partial,
            "seasonPart": self.season_part,
            "isMultiSeason": self.multi_season(),
            "isSeasonExtra": self.extra,
            "isSplitEpisode": self.split,
            "isMiniSeries": self.mini,
            "special": self.special,
            "isDaily": self.date.is_some(),
            "isAbsoluteNumbering": !self.absolute.is_empty(),
            "isPossibleSpecialEpisode": self.possible_special(),
            "isPossibleSceneSeasonSpecial": self.special && self.full,
            "releaseType": self.kind().1,
            "releaseHash": self.hash.as_deref().unwrap_or(""),
        })
    }
    pub fn possible_special(&self) -> bool {
        self.date.is_none()
            && self.title.is_empty()
            && (self.episodes.is_empty() || self.seasons.first().is_none_or(|s| *s == 0))
            || !self.title.is_empty() && self.special
            || self.episodes == [0]
    }
    /// Unknown, one episode, several episodes, a season or several seasons, numbered like upstream.
    pub fn kind(&self) -> (i64, &'static str) {
        if self.full || self.extra {
            if self.multi_season() {
                (4, "multiSeasonPack")
            } else {
                (3, "seasonPack")
            }
        } else if self.episodes.len() > 1 || self.absolute.len() > 1 {
            (2, "multiEpisode")
        } else if self.episodes.len() == 1 || self.absolute.len() == 1 || self.date.is_some() {
            (1, "singleEpisode")
        } else {
            (0, "unknown")
        }
    }
}

macro_rules! re {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(&format!("(?i){}", $text)).unwrap());
    };
}
/// Marks where a description of the video was.
const MARK: char = '\u{1}';
re!(EXTENSION, r"\.(?:mkv|mp4|avi|m4v|mov|ts|m2ts|webm|wmv|mpg|mpeg|flv|ogm|divx|vob|iso|strm|nzb|torrent|srt|ass|sub)$");
re!(DECIMAL, r"(\d)\.(\d)([ \[\](_]|$)");
re!(REVERSED, r"(?:^|[-._ ])(?:p027|p0801|\d{2,3}E\d{2}S)(?:$|[-._ ])");
re!(SITE_FIRST, r"^(?:\[ ?(?:www\.)?[-a-z0-9]+(?:\.[a-z]{2,6})+ ?\]|www\.[-a-z0-9]+\.[a-z]{2,6})[ -]*");
re!(SITE_LAST, r"[\[(](?:www\.)?[-a-z0-9]+\.(?:com|net|org|eu|cc|to|re|tv)[\])]$");
re!(NOISE, r"\b(?:\d{3,4}[pi]\d{0,3}|(?:[3-9]\d\d|1[0-8]\d\d|192\d|2048|2[1-9]\d\d|[3-9]\d{3})[x*]\d{3,4}|[xh] ?26[456]|(?:8|10|12) ?-?bits?|(?:DD[P+]?|AAC|AC3|E-?AC3|DTS|FLAC|TrueHD|Atmos|MA|MPA|Opus)[ +]{0,2}[1-7][ ·][01]|[257][ ·]1(?:ch)?|\d+ ?(?:[MG]B|fps|kbps)|[248]K|WEB[- ]?(?:DL|Rip)|Blu-?Ray|BD(?:Rip|Remux)?|[HPS]DTV|DVD(?:Rip)?|DVD-?R)\b");
re!(HASH, r"[\[(]([0-9a-f]{8})[\])]");
re!(GROUP, r"^ ?\[([^\]]+)\](?: ?\[[^\]]+\])*[ -]*");
re!(EPISODE, r"S(\d{1,4})[ \-\[]{0,3}(?:Episode|EP|E) ?(\d{1,5})");
re!(MORE, r"^(?: ?-? ?(?:S(\d{1,4}) ?)?EP?|[-~]) ?(\d{1,5})");
re!(CROSS, r"\b(\d{1,4})x(\d{1,3})");
re!(CROSS_MORE, r"^(?: ?-? ?(?:(\d{1,4})x| ?x)|[- ])(\d{1,3})");
re!(WORDS, r"\b(?:Season|Saison|Temporada|Staffel|Stagione|Sezon|Se)s? ?(\d{1,4})[ ,\-(\[]{0,4}\b(?:Episodes?|Episodio|Ep|E|afl|Aflevering|Folge) ?(\d{1,5})");
re!(WORDS_MORE, r"^(?:-| ?- ?E| en | & )(\d{1,4})");
re!(SPACED, r"\bS(\d{1,2}) (\d{1,2})(?: ([^(])|$)");
re!(CAP, r"\bCap ?(\d{1,2})(\d{2})(?:[ -](\d{1,2})(\d{2}))?(?:\D|$)");
re!(YMD, r"\b((?:19|20)\d\d)[- ](\d{2})[- ](\d{2})\b");
re!(DMY, r"\b(\d{2})[- ](\d{2})[- ]((?:19|20)\d\d)\b");
re!(COMPACT, r"\b((?:19|20)\d\d)(\d{2})(\d{2})\b");
re!(SHORT, r"[ -]([1-9]\d)(\d{2})(\d{2})(?: |$)");
re!(NAMED, r"\b(\d{1,2})(?:st|nd|rd|th)? (Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]* ((?:19|20)\d\d)\b");
re!(PART, r"^[- ]*(?:Part|Pt) ?(\d{1,2})\b");
re!(SEASON, r"(?:\bS|\b(?:Seasons?|Saison|Stagione|Temporada|Staffel|Sezon) ?|\bS )(\d{1,4})");
re!(SERIES, r"\bSeries (\d{1,2})");
re!(COUNT_AFTER, r"^ (\d{3,4})(?: |$)");
re!(COMPLETE, r" Complete(?: Series)?$");
re!(HAN_FIRST, r"^\p{Han}+[ .]([a-z])");
re!(SHORT_FIRST, r"^\d{6} ");
re!(SHORT_AFTER, r"^ \d{6}(?: |$)");
re!(COUNT_BEFORE, r"(?: - (\d{2,4})| (\d{3}))(?:·(\d))?[- (\[]*$");
re!(COUNTS_AFTER, r"^[ -]+\(?(\d{3})((?:-\d{3})*)\)?(?:[ -]|$)");
re!(BOXED_COUNTS_AFTER, r"^[ -]+\((\d{3})((?:-\d{3})+)\)");
re!(HASH_LAST, r"\[[0-9a-f]{8}\]$");
re!(RECAP, r"( - \d{2,3}\.\d{1,2})\.\d( |$)");
re!(SLASHED, r"^(.+?)[ ._-]\((?:.*?\()?(\d{4})/(S\d[^/]*)/?");
re!(AIR_TIME, r"\(\d{4}\)[ -]+((?:19[4-9]|20\d)\d)-(\d{2})-(\d{2}) \d{2} \d{2} \d{2}\b");
re!(HYPHENATED, r"^([a-z0-9]+(?:-[a-z0-9]+)+?)(?:-[xh]26[45])?-([1-9])([1-9]\d|0[1-9])$");
re!(DISC, r"^(\d{1,2})-(\d{2,3}) .+\(.+\)$");
re!(UNDERSCORED, r"^(.+?)_E(\d{2,4})(?:_|$)");
re!(FRENCH, r"^(.+?)[ -]+(?:(?:Episode|EP) ?)?(\d{1,4}) VOSTFR\b");
re!(SHORT_RANGE, r"^(.+?) (\d{1,2})-(\d{1,2})(?: |$)");
re!(COUNTED_ON, r" - (?:Episode|EP) ?$");
re!(TWO_JOINED, r"[ -](\d{1,2})(\d{2})(\d{2})");
re!(TO_SEASON, r"^(?: ?- ?(?:S|Season )|-| S| & S?| to S?)(\d{1,4})");
re!(AND_SEASON, r"^ (0\d) \(");
re!(SEASON_PART, r"^[- )]*(?:Part|Vol|Volume|P) ?(\d{1,2})\b");
re!(EXTRAS, r"\b(?:EXTRAS|SUBPACK)\b");
re!(SPECIAL, r"\bSpecials?\b");
re!(ANIME_SPECIAL, r"\b(?:special|ova|ovd|ncop|nced)\b");
re!(DASHED, r"(?: - ?|-)#?(?:Episode |EP?)?(\d{1,4})(?:·(\d))?(?:v\d)?");
re!(NAMED_NUMBER, r"(?:\bEpisod(?:e|io) |\bEP ?|\bE|#|\{)(\d{1,4})(?:·(\d))?(?:v\d)?");
re!(TURKISH, r"\b(\d{1,4})[ .]*(?:BLM|B[oö]l[uü]m)\b");
re!(BARE, r"[ (](\d{2,4})(?:·(\d))?(?:v\d)?");
re!(BOXED, r"\[(\d{2,4})(?:v\d)?");
re!(TWO_DIGITS_LAST, r"\d\d$");
re!(ABSOLUTE_MORE, r"^ ?[-~] ?(\d{2,4})(?:v\d)?");
re!(MINI, r"\bE(\d{2})");
re!(PART_OF, r"\b(?:Part|Pt) ?(\d{1,2}|One|Two|Three|Four|Five|Six|Seven|Eight|Nine)\b");
re!(COUNTED, r"\b(\d{1,2}) ?of ?(\d{1,2})\b");
re!(OF_TOTAL, r"^ ?of ?(\d{1,3})\b");
re!(PLAIN, r"[ -](\d{1,2})(\d{2})");
re!(DATED_END, r"[- ]*(?:19|20)\d\d[- ]\d\d[- ]\d\d[- ]*$");

fn number(c: &Captures, n: usize) -> Option<i64> {
    c.get(n)?.as_str().parse().ok()
}
/// Whether a number ended there, rather than running on into a word or another number.
fn ends(rest: &str) -> bool {
    !rest.starts_with(|c: char| c.is_alphanumeric())
}
fn apart(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with([' ', '-', '['])
}
fn range(first: i64, last: i64) -> Option<Vec<i64>> {
    (last >= first && last - first < 1000).then(|| (first..=last).collect())
}
fn prepare(input: &str) -> String {
    let mut s = input.trim().to_owned();
    if let Some(m) = EXTENSION.find(&s) {
        s.truncate(m.start());
    }
    if REVERSED.is_match(&s) {
        s = s.chars().rev().collect();
    }
    let s = s.replace('【', "[").replace('】', "]");
    // Digits of double width count like any other.
    let s: String = s.chars().map(|c| match c {
        '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
        c => c,
    }).collect();
    let s = bilingual(&s).unwrap_or(s);
    let s = SLASHED.replace(&s, "$1 ($2) - $3 ");
    let s = RECAP.replace(&s, "$1$2");
    let s = SITE_FIRST.replace(&s, "");
    let s = HAN_FIRST.replace(&s, "$1");
    let s = SITE_LAST.replace(&s, "");
    let s = DECIMAL.replace_all(&s, "${1}·${2}${3}");
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = if matches!(c, '.' | '_') || c.is_whitespace() {
            ' '
        } else {
            c
        };
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    NOISE
        .replace_all(out.trim(), MARK.to_string())
        .into_owned()
}
fn han(s: &str) -> bool {
    static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Han}").unwrap());
    HAN.is_match(s)
}
re!(TAGGED, r"^\[([^\]]+)\] ?(?:★[^\[ -]+ ?)?");
re!(CHAPTER, r"^第?(\d{1,4}(?:-\d{1,4})?)[话話集]?(?: ?END|完| ?Fin)?$");
re!(BATCH, r"^[第全]?(\d{1,4}(?:-\d{1,4})?)[话話集]?$");
re!(CHAPTER_LAST, r"^(.+?) [- ]*(\d{1,4}(?:-\d{1,4})?)(?:[话話]?(?:END|完)?) *(\(.*)?$");
re!(OWN_SEASON, r"^(.+?) S?0?(\d{1,2})$");
re!(RELEASE_SEASON, r"^[_. ](.+?S\d{1,2})([_. ].+)$");
re!(LATIN_FIRST, r"^([a-z0-9][^\p{Han}]*?) \p{Han}.*$");
re!(LATIN_LAST, r"^[^a-z0-9]+([a-z][^\p{Han}]*)$");
/// One title out of several written after each other. A Chinese one gives way to the next.
fn one_title(text: &str) -> &str {
    let mut name = text.trim();
    while let Some((at, sep)) = name.char_indices().find(|(n, c)| *n > 0 && matches!(c, '/' | '_' | '·' | '|')) {
        let (first, rest) = (name[..at].trim(), name[at + sep.len_utf8()..].trim());
        if han(first) && !rest.is_empty() {
            name = rest;
        } else if matches!(sep, '/' | '|') && !han(first) && han(rest) {
            return first;
        } else {
            break;
        }
    }
    name
}
/// Chinese groups put every part of a name in brackets, with the title in two languages:
/// `[Group][Chinese/English][07][1080p]`. This gives the usual `[Group] English - 07`.
fn bilingual(s: &str) -> Option<String> {
    let tag = TAGGED.captures(s)?;
    let (mut group, mut rest) = (tag[1].to_owned(), &s[tag[0].len()..]);
    // Each part, whether it is in brackets, and what follows it.
    let mut parts: Vec<(&str, bool, &str)> = vec![];
    while !rest.is_empty() {
        let boxed = rest.strip_prefix('[').and_then(|r| r.split_once(']'));
        let (part, after) = match boxed {
            Some(found) => found,
            None => {
                let next = rest.char_indices().skip(1).find(|(_, c)| *c == '[').map_or(rest.len(), |(n, _)| n);
                rest.split_at(next)
            }
        };
        if !part.trim().is_empty() {
            parts.push((part, boxed.is_some(), after));
        }
        rest = after;
    }
    // A pack of a season continues with the name of its release.
    if let Some(at) = parts.iter().position(|(p, boxed, _)| *boxed && BATCH.is_match(p))
        && let Some(c) = parts[at..].iter().filter(|p| !p.1).find_map(|p| RELEASE_SEASON.captures(p.0))
    {
        let numbers = BATCH.captures(parts[at].0)?[1].to_owned();
        let numbers = if numbers.contains('-') { format!("E{numbers}") } else { String::new() };
        return Some(format!("{}{numbers}{}", &c[1], &c[2]));
    }
    let year = |p: &str| p.len() == 4 && (p.starts_with("19") || p.starts_with("20")) && p.parse::<i64>().is_ok();
    let chapter = parts.iter().enumerate().position(|(n, (p, boxed, _))| {
        let doubtful = year(p) && parts.get(n + 1).is_some_and(|next| next.1 && CHAPTER.is_match(next.0));
        n > 0 && *boxed && CHAPTER.is_match(p) && !doubtful
    });
    if chapter.is_some_and(|at| at > 1 && !han(s)) && !parts.iter().any(|p| year(p.0)) {
        return None;
    }
    let (names, number, after) = match chapter {
        Some(at) => {
            let names = parts[..at].iter().filter(|p| !year(p.0)).map(|p| (p.0, p.1)).collect::<Vec<_>>();
            (names, CHAPTER.captures(parts[at].0)?[1].to_owned(), parts[at].2)
        }
        None => {
            let (part, boxed, after) = parts.first()?;
            if !han(s) && !BRACKET_TEAMS.is_match(&group) {
                return None;
            }
            let c = CHAPTER_LAST.captures(part).filter(|_| !boxed)?;
            let remark = c.get(3).map_or("", |m| m.as_str());
            return Some(tidied(&group, one_title(&c[1]), false, &c[2], &format!("{remark}{after}")));
        }
    };
    let found = names.iter().map(|(n, boxed)| (one_title(n), *boxed)).collect::<Vec<_>>();
    let (name, boxed) = *found.iter().find(|n| !han(n.0)).or(found.last())?;
    if LATIN_FIRST.is_match(name) {
        let latin = group.trim_end_matches(|c: char| han(&c.to_string()));
        if !latin.is_empty() {
            group = latin.to_owned();
        }
    }
    Some(tidied(&group, name, boxed, &number, after))
}
re!(BRACKET_TEAMS, r"LoliHouse|ZERO|Lilith-Raws|Skymoon-Raws|orion origin");
fn tidied(group: &str, name: &str, boxed: bool, number: &str, after: &str) -> String {
    let mut name = name.to_owned();
    if let Some(c) = LATIN_FIRST.captures(&name) {
        name = c[1].to_owned();
    } else if boxed && let Some(c) = LATIN_LAST.captures(&name).filter(|_| han(&name)) {
        name = c[1].to_owned();
    }
    if let Some(c) = OWN_SEASON.captures(&name) {
        name = format!("{} S{}", &c[1], &c[2]);
    }
    format!("[{group}] {name} - {number} {after}")
}
fn title(prefix: &str) -> String {
    let mut s = GROUP.replace(prefix, "").into_owned();
    if s.trim_matches([' ', '-', '(', '[']).is_empty() && !prefix.trim().ends_with(']') {
        s = prefix.to_owned();
    }
    s.truncate(s.trim_end_matches([' ', '/', '(', '[']).len());
    if let Some(n) = s.rfind(" / ") {
        s = s[n + 3..].to_owned();
    }
    let mut s = s
        .replace([MARK, '·'], " ")
        .replace(['?', '<', '>'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_start_matches([' ', '-'])
        .trim_end_matches([' ', '-', '(', '[', '{', '/'])
        .to_owned();
    if s.matches('(').count() > s.matches(')').count() {
        s.push(')');
    }
    COMPLETE.replace(&s, "").into_owned()
}
/// Days since 1970 for a calendar date, or nothing when the date does not exist.
fn days(y: i64, m: i64, d: i64) -> Option<i64> {
    let leap = y % 4 == 0 && y % 100 != 0 || y % 400 == 0;
    let last = match m {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=last).contains(&d) {
        return None;
    }
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    Some(y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719468)
}
fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64 / 86400)
}
/// A release cannot be older than the epoch upstream accepts or much newer than today.
fn date(y: i64, mut m: i64, mut d: i64) -> Option<String> {
    if m > 12 {
        (m, d) = (d, m);
    }
    let day = days(y, m, d)?;
    (day >= 0 && day <= today() + 14).then(|| format!("{y:04}-{m:02}-{d:02}"))
}
/// The numbers after a first episode: `E02E03`, `-E03`, `-03`, `x04`.
fn more(rest: &mut &str, season: i64, first: i64, style: &Regex) -> Option<Vec<i64>> {
    let mut all = vec![first];
    while let Some(c) = style.captures(rest) {
        let after = &rest[c[0].len()..];
        let same = number(&c, 1).is_none_or(|s| s == season);
        let next = after.chars().next();
        if !same || next.is_some_and(|c| c.is_alphanumeric() && !matches!(c, 'e' | 'E' | 'x' | 'X'))
        {
            break;
        }
        let n = number(&c, 2)?;
        // Without a letter the next number can also start the episode's own title.
        if !c[0].contains(['e', 'E', 'x', 'X']) {
            let last = *all.last().unwrap();
            if n <= last || c[0].starts_with(' ') && (n != last + 1 || c[2].len() != 2) {
                break;
            }
        }
        all.push(n);
        *rest = after;
    }
    Some(all)
}
/// `None` when nothing was found, `Some(None)` when what was found is impossible.
type Found = Option<Option<Info>>;

/// A name that quotes the full title after a broken one, as in `(Title s03 e - "Title Season 3`.
fn unquoted(before: &str) -> &str {
    match before.rsplit_once('"') {
        Some((first, last)) if !first.contains('"') && !last.trim().is_empty() => last,
        _ => before,
    }
}
fn numbered(w: &str) -> Found {
    for (first, next) in [(&EPISODE, &MORE), (&CROSS, &CROSS_MORE), (&WORDS, &WORDS_MORE)] {
        for c in first.captures_iter(w) {
            let whole = c.get(0).unwrap();
            let before = w[..whole.start()].chars().next_back();
            // `zoos01e11` hides a season inside a word. Only accept that with two digits each.
            if before.is_some_and(char::is_alphanumeric)
                && !(whole.len() >= 6 && before.is_some_and(char::is_alphabetic))
            {
                continue;
            }
            let (Some(season), Some(episode)) = (number(&c, 1), number(&c, 2)) else {
                continue;
            };
            // `Title S2 - Episode 04` counts on across seasons.
            if std::ptr::eq(first, &EPISODE)
                && COUNTED_ON.is_match(&w[whole.start()..c.get(2).unwrap().start()])
            {
                let name = w[..c.get(1).unwrap().end()].to_owned();
                return Some(Some(Info { title: title(&name), absolute: vec![episode], ..Info::default() }));
            }
            // Bilingual names repeat the number after each title. The last title counts.
            if w[whole.end()..]
                .split_once(" / ")
                .is_some_and(|(_, next)| next.contains(whole.as_str()))
            {
                continue;
            }
            let mut rest = &w[whole.end()..];
            let mut split = false;
            if let Some(letter) = rest.chars().next().filter(|c| c.is_alphanumeric()) {
                let after = &rest[letter.len_utf8()..];
                split = matches!(letter.to_ascii_lowercase(), 'a'..='d') && ends(after);
                let version = matches!(letter, 'v' | 'V')
                    && after.starts_with(|c: char| c.is_ascii_digit());
                if !split && !version && !matches!(letter, 'e' | 'E' | 'x' | 'X') {
                    continue;
                }
            }
            let listed = if std::ptr::eq(next, &WORDS_MORE) {
                let mut all = vec![episode];
                while let Some(c) = WORDS_MORE.captures(rest) {
                    let after = &rest[c[0].len()..];
                    let Some(n) = number(&c, 1).filter(|_| ends(after)) else {
                        break;
                    };
                    all.push(n);
                    rest = after;
                }
                all
            } else {
                match more(&mut rest, season, episode, next) {
                    // Only numbers written side by side, as in `E01E03`, can leave gaps.
                    Some(all) => {
                        let used = &w[whole.end()..w.len() - rest.len()];
                        match range(episode, *all.last().unwrap()) {
                            Some(every) if used.contains('-') => every,
                            _ => all,
                        }
                    }
                    None => return Some(None),
                }
            };
            let Some(episodes) = range(episode, *listed.last().unwrap()) else {
                return Some(None);
            };
            let mut info = Info {
                title: title(&DATED_END.replace(unquoted(&w[..whole.start()]), "")),
                seasons: vec![season],
                episodes,
                listed,
                split,
                sure: true,
                ..Info::default()
            };
            // `S01E1-8 of 8` holds the entire season.
            if info.episodes.len() > 1
                && episode == 1
                && let Some(c) = OF_TOTAL.captures(rest)
                && number(&c, 1) == info.episodes.last().copied()
            {
                info.full = true;
                info.episodes.clear();
                info.listed.clear();
            }
            // `[Group] Title - 12 (S01E12)` also gives the absolute number, before or after.
            let grouped = GROUP.is_match(w);
            if grouped && let Some(c) = COUNT_BEFORE.captures(&w[..whole.start()]) {
                let count = number(&c, 1).or(number(&c, 2)).unwrap_or(0);
                info.title = title(&w[..c.get(0).unwrap().start()]);
                match c.get(3) {
                    Some(tenth) => {
                        info.specials.extend(format!("{count}.{}", tenth.as_str()).parse::<f64>());
                        info.special = true;
                    }
                    None => info.absolute = vec![count],
                }
            } else if let Some(c) = if grouped { COUNTS_AFTER.captures(rest) } else { BOXED_COUNTS_AFTER.captures(rest) }
                && let Some(count) = number(&c, 1)
            {
                let last = c[2].rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(count);
                info.absolute = range(count, last).unwrap_or_default();
            }
            return Some(Some(info));
        }
    }
    if let Some(c) = CAP.captures(w) {
        let (season, first) = (number(&c, 1)?, number(&c, 2)?);
        let last = number(&c, 4).unwrap_or(first);
        let end = [w.find('['), SEASON.find(w).map(|m| m.start())]
            .into_iter()
            .flatten()
            .filter(|n| *n > 0)
            .min()
            .unwrap_or(c.get(0).unwrap().start());
        let Some(episodes) = range(first, last) else {
            return Some(None);
        };
        return Some(Some(Info {
            title: title(&w[..end]),
            seasons: vec![season],
            listed: episodes.clone(),
            episodes,
            sure: true,
            ..Info::default()
        }));
    }
    None
}
/// Where a date starts and ends, with the date itself when it is possible.
fn dated(w: &str) -> Option<(usize, usize, Option<String>, bool)> {
    let place = |c: &Captures| (c.get(0).unwrap().start(), c.get(0).unwrap().end());
    // Recorders add the time to the date, also for programmes from long ago.
    if let Some(c) = AIR_TIME.captures(w) {
        let (y, m, d) = (number(&c, 1)?, number(&c, 2)?, number(&c, 3)?);
        let day = days(y, m, d).filter(|n| *n <= today() + 14).map(|_| format!("{y:04}-{m:02}-{d:02}"));
        return Some((c.get(1).unwrap().start(), c.get(0).unwrap().end(), day, true));
    }
    if let Some(c) = YMD.captures(w) {
        let (a, b) = place(&c);
        return Some((a, b, date(number(&c, 1)?, number(&c, 2)?, number(&c, 3)?), true));
    }
    if let Some(c) = DMY.captures(w) {
        let (a, b) = place(&c);
        let (x, y) = (number(&c, 1)?, number(&c, 2)?);
        let found = if x <= 12 && y <= 12 && x != y {
            None
        } else if x > 12 {
            date(number(&c, 3)?, y, x)
        } else {
            date(number(&c, 3)?, x, y)
        };
        return Some((a, b, found, true));
    }
    if let Some(c) = NAMED.captures(w) {
        let (a, b) = place(&c);
        let names = "janfebmaraprmayjunjulaugsepoctnovdec";
        let month = names.find(&c[2].to_ascii_lowercase())? as i64 / 3 + 1;
        return Some((a, b, date(number(&c, 3)?, month, number(&c, 1)?), true));
    }
    if let Some(c) = COMPACT.captures(w)
        && let Some(day) = date(number(&c, 1)?, number(&c, 2)?, number(&c, 3)?)
    {
        let (a, b) = place(&c);
        return Some((a, b, Some(day), true));
    }
    let c = SHORT.captures(w)?;
    let day = date(2000 + number(&c, 1)?, number(&c, 2)?, number(&c, 3)?)?;
    let (a, _) = place(&c);
    (a > 0).then_some((a, c.get(3).unwrap().end(), Some(day), false))
}
fn season(w: &str, raw: &str) -> Found {
    let all = SEASON.captures_iter(w).map(|c| (c, true));
    // "Series 7" can be part of a film's own name.
    for (c, sure) in all.chain(SERIES.captures_iter(w).map(|c| (c, false))) {
        let whole = c.get(0).unwrap();
        let mut rest = &w[whole.end()..];
        if !ends(rest) {
            continue;
        }
        // "S 01" is a season, but the end of "Ocean's 8" is not.
        if whole.as_str().contains("S ")
            && (!c[1].starts_with('0') || w[..whole.start()].ends_with(['\'', '’']))
            || whole.as_str().starts_with("s ")
        {
            continue;
        }
        let first = number(&c, 1)?;
        let mut seasons = vec![first];
        // `Title S21 1045` keeps counting across seasons.
        if let Some(c) = COUNT_AFTER.captures(rest)
            && !(1900..2100).contains(&number(&c, 1)?)
        {
            return Some(Some(Info {
                title: title(&w[..whole.end()]),
                absolute: vec![number(&c, 1)?],
                ..Info::default()
            }));
        }
        while let Some(c) = TO_SEASON.captures(rest).or_else(|| AND_SEASON.captures(rest)) {
            let digits = c.get(1).unwrap();
            let after = &rest[digits.end()..];
            if !ends(after) || digits.len() == 4 && c[0].starts_with('-') {
                break;
            }
            seasons.push(number(&c, 1)?);
            rest = after;
        }
        seasons.dedup();
        if seasons.len() == 2 {
            seasons = match range(seasons[0], seasons[1]) {
                Some(all) => all,
                None => return Some(None),
            };
        }
        let prefix = &w[..whole.start()];
        let name = title(prefix);
        let mut info = Info {
            title: name,
            seasons,
            sure,
            ..Info::default()
        };
        if let Some(c) = SEASON_PART.captures(rest) {
            info.partial = true;
            info.season_part = number(&c, 1)?;
        } else if EXTRAS.is_match(raw) && EXTRAS.is_match(&w[whole.end()..]) {
            info.extra = true;
        } else if SPECIAL.is_match(&w[whole.end()..]) {
            info.special = true;
        } else {
            info.full = true;
        }
        return Some(Some(info));
    }
    None
}
/// Absolute numbers, as used for anime: `[Group] Title - 03`, `Title Episode 03`, `Title #03`.
fn absolute(w: &str, group: bool) -> Option<Info> {
    let start = GROUP.find(w).map_or(0, |m| m.end());
    // Nothing after the first bracket or description of the video belongs to the name.
    let body = &w[start..];
    let end = body
        .char_indices()
        .find(|(n, c)| {
            // A bracket directly before a number, as in `Title [Anime] - 01`, still names it.
            *c == MARK
                || *c == '['
                    && !body[*n..]
                        .split_once(']')
                        .is_some_and(|(_, s)| DASHED.find(s).is_some_and(|m| m.start() == 0))
        })
        .map_or(body.len(), |(n, _)| n);
    let zone = body[..end].trim_end_matches([' ', '(', '-']);
    let take = |c: &Captures, base: usize, text: &str| -> Option<Info> {
        let whole = c.get(0).unwrap();
        let mut rest = &text[whole.end()..];
        if !ends(rest) {
            return None;
        }
        let mut name = title(&text[..whole.start()]);
        if name.is_empty() {
            return None;
        }
        let first = number(c, 1)?;
        let written = c.get(1)?.as_str();
        let mut info = Info::default();
        if let Some(tenth) = c.get(2) {
            info.specials = vec![format!("{first}.{}", tenth.as_str()).parse().ok()?];
        } else {
            let mut last = first;
            while let Some(c) = ABSOLUTE_MORE.captures(rest) {
                let after = &rest[c[0].len()..];
                let next = number(&c, 1)?;
                // `11 - 511 Name` is an episode whose own title starts with a number.
                if !ends(after)
                    || next <= last
                    || c[0].starts_with(" -")
                        && !(written.starts_with('0')
                            && after.trim_matches([' ', '(', ')']).is_empty())
                {
                    break;
                }
                last = next;
                rest = after;
            }
            info.absolute = range(first, last)?;
        }
        info.special = ANIME_SPECIAL.is_match(&w[start + base + whole.end()..]);
        // `(Season 2) - 33` names the season separately. `S2 - 33` stays part of the title.
        if let Some(m) = SEASON.captures_iter(&text[..whole.start()]).last()
            && text[m.get(0).unwrap().end()..whole.start()].trim() == ")"
        {
            info.seasons = vec![number(&m, 1)?];
            name = title(&text[..m.get(0).unwrap().start()]);
        }
        info.title = name;
        Some(info)
    };
    let year = |c: &Captures| c.get(1).unwrap().len() == 4 && (1900..2100).contains(&number(c, 1).unwrap_or(0));
    let dashed = |spaced: bool| {
        let all: Vec<Captures> = DASHED
            .captures_iter(zone)
            .filter(|c| c[0].starts_with(' ') == spaced && !year(c))
            .filter(|c| c[1].len() > 1 || c[0].to_ascii_lowercase().contains('e'))
            .filter(|c| !TWO_DIGITS_LAST.is_match(&zone[..c.get(0).unwrap().start()]))
            .collect();
        // `Title - 100 Years - 01`: the number standing alone is the episode.
        let alone = |c: &&Captures| {
            let rest = &zone[c.get(0).unwrap().end()..];
            rest.is_empty() || rest.starts_with([' ', '-', '~']) && rest.trim_start().starts_with(['-', '(', '~'])
        };
        all.iter()
            .filter(alone)
            .chain(all.iter())
            .find_map(|c| take(c, 0, zone))
    };
    if let Some(info) = dashed(true) {
        return Some(info);
    }
    if let Some(info) = NAMED_NUMBER.captures_iter(zone).find_map(|c| {
        // `E02` alone counts the parts of a short series.
        let short = c[0].len() == 3 && c[0].to_ascii_uppercase().starts_with('E');
        if short {
            return None;
        }
        let mut info = take(&c, 0, zone)?;
        // Korean and Japanese broadcasts add a six-digit date and count within season one.
        if SHORT_FIRST.is_match(w) || SHORT_AFTER.is_match(&zone[c.get(0).unwrap().end()..]) {
            info.mini = true;
            info.seasons = vec![1];
            info.episodes = std::mem::take(&mut info.absolute);
            info.listed = info.episodes.clone();
        }
        Some(info)
    }) {
        return Some(info);
    }
    // Outside anime groups a loose number only counts as a range or as the last two digits.
    let last = |c: &Captures| c[1].len() == 2 && c.get(0).unwrap().end() == zone.len();
    if let Some(info) = BARE
        .captures_iter(zone)
        .filter(|c| !year(c))
        .filter(|c| !PART_OF.is_match(&zone[..c.get(1).unwrap().end()]))
        .filter_map(|c| take(&c, 0, zone).filter(|i| group || i.absolute.len() > 1 || last(&c)))
        .max_by_key(|i| i.absolute.len() > 1)
    {
        return Some(info);
    }
    if let Some(info) = BOXED
        .captures_iter(body)
        .filter(|c| !year(c))
        .filter(|c| {
            let rest = &body[c.get(0).unwrap().end()..];
            rest.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | '~'))
                .starts_with(']')
        })
        .find_map(|c| take(&c, 0, body))
    {
        return Some(info);
    }
    if group {
        if let Some(info) = dashed(false) {
            return Some(info);
        }
        if ANIME_SPECIAL.is_match(body) {
            let end = ANIME_SPECIAL.find(body)?.start();
            let name = title(&body[..end]);
            return (!name.is_empty()).then(|| Info {
                title: name,
                special: true,
                ..Info::default()
            });
        }
    }
    None
}
/// Short series counted without seasons: `E02`, `Part 2`, `3of6`.
fn mini(w: &str) -> Found {
    let end = w.find(MARK).unwrap_or(w.len());
    let zone = &w[..end];
    let make = |start: usize, episodes: Vec<i64>| {
        let name = title(&zone[..start]);
        (!name.is_empty() || start == 0).then(|| {
            Some(Info {
                title: name,
                seasons: vec![1],
                listed: episodes.clone(),
                episodes,
                mini: true,
                ..Info::default()
            })
        })
    };
    if let Some(c) = MINI.captures(zone) {
        let whole = c.get(0).unwrap();
        let mut rest = &zone[whole.end()..];
        if ends(rest) || rest.starts_with(['e', 'E']) {
            let first = number(&c, 1)?;
            let all = more(&mut rest, 1, first, &MORE)?;
            return make(whole.start(), range(first, *all.last().unwrap())?);
        }
    }
    if let Some(c) = PART_OF.captures(zone)
        && !(zone[..c.get(0).unwrap().start()].ends_with('(') && c[1].parse::<i64>().is_ok())
    {
        let words = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
        let n = number(&c, 1).or_else(|| {
            let word = c[1].to_ascii_lowercase();
            words.iter().position(|w| *w == word).map(|n| n as i64 + 1)
        })?;
        return make(c.get(0).unwrap().start(), vec![n]);
    }
    let c = COUNTED.captures(zone)?;
    make(c.get(0).unwrap().start(), vec![number(&c, 1)?])
}
/// `103` for season 1 episode 3, `103 104` for two of them.
fn plain(w: &str) -> Option<Info> {
    let zone = &w[..w.find(MARK).unwrap_or(w.len())];
    let year = |c: &Captures| {
        let n = number(c, 1).unwrap_or(0) * 100 + number(c, 2).unwrap_or(0);
        (1900..2100).contains(&n) || !apart(&zone[c.get(0).unwrap().end()..])
    };
    if let Some(c) = TWO_JOINED.captures(zone)
        && apart(&zone[c.get(0).unwrap().end()..])
        && number(&c, 3)? == number(&c, 2)? + 1
    {
        let episodes = vec![number(&c, 2)?, number(&c, 3)?];
        return Some(Info {
            title: title(&zone[..c.get(0).unwrap().start()]),
            seasons: vec![number(&c, 1)?],
            listed: episodes.clone(),
            episodes,
            ..Info::default()
        });
    }
    let c = PLAIN
        .captures_iter(zone)
        .find(|c| !year(c) && number(c, 1) != Some(0) && number(c, 2) != Some(0))?;
    let start = c.get(0).unwrap().start();
    let name = title(&zone[..start]);
    if name.is_empty() {
        return None;
    }
    let (season, first) = (number(&c, 1)?, number(&c, 2)?);
    let mut last = first;
    let mut rest = &zone[c.get(2).unwrap().end()..];
    while let Some(c) = PLAIN.captures(rest) {
        let next = number(&c, 2)?;
        if c.get(0).unwrap().start() != 0 || number(&c, 1) != Some(season) || next != last + 1 {
            break;
        }
        last = next;
        rest = &rest[c.get(2).unwrap().end()..];
    }
    let episodes = range(first, last)?;
    Some(Info {
        title: name,
        seasons: vec![season],
        listed: episodes.clone(),
        episodes,
        ..Info::default()
    })
}
fn find(w: &str, raw: &str) -> Found {
    let group = GROUP.is_match(w);
    if let Some(c) = HYPHENATED.captures(raw) {
        let episodes = vec![number(&c, 3)?];
        return Some(Some(Info {
            title: c[1].to_owned(),
            seasons: vec![number(&c, 2)?],
            listed: episodes.clone(),
            episodes,
            ..Info::default()
        }));
    }
    let numbered = numbered(w);
    // Turkish names give the episode first and its broadcast date after it.
    if numbered.is_none()
        && let Some(c) = TURKISH.captures(w)
    {
        return Some(Some(Info {
            title: title(&w[..c.get(0).unwrap().start()]),
            absolute: vec![number(&c, 1)?],
            ..Info::default()
        }));
    }
    if let Some((from, to, day, sure)) = dated(w) {
        // A date only wins over an episode number that comes later, with other words between.
        let later = numbered.as_ref().is_none_or(|_| {
            let place = [&EPISODE, &CROSS].into_iter().filter_map(|r| r.find(w)).map(|m| m.start()).min();
            place.is_none_or(|n| {
                n > to && w[to..n].contains(|c: char| c.is_alphanumeric() || c == MARK)
            })
        });
        if later && (sure || numbered.is_none() && !MINI.is_match(&w[..from])) {
            let mut name = title(&w[..from]);
            let Some(day) = day else {
                return Some(None);
            };
            if let Some(c) = NAMED_NUMBER.captures(&name) {
                name = name[..c.get(0).unwrap().start()].trim_matches([' ', '-']).to_owned();
            }
            return Some(Some(Info {
                title: name,
                date: Some(day),
                part: PART.captures(&w[to..]).and_then(|c| number(&c, 1)),
                sure,
                ..Info::default()
            }));
        }
    }
    if numbered.is_some() {
        return numbered;
    }
    if !group
        && let Some(c) = SPACED.captures(w)
    {
        let n = vec![number(&c, 2)?];
        return Some(Some(Info {
            title: title(&w[..c.get(0).unwrap().start()]),
            seasons: vec![number(&c, 1)?],
            episodes: n.clone(),
            listed: n,
            sure: true,
            ..Info::default()
        }));
    }
    let counted = FRENCH.captures(w).map(|c| (title(&c[1]), number(&c, 2)));
    let counted = counted.or_else(|| UNDERSCORED.captures(raw).map(|c| (title(&c[1].replace('_', " ")), number(&c, 2))));
    if let Some((name, Some(n))) = counted.filter(|(name, _)| !name.is_empty()) {
        return Some(Some(Info { title: name, absolute: vec![n], ..Info::default() }));
    }
    let season = season(w, raw);
    let counted = absolute(w, group || HASH_LAST.is_match(w));
    // `Title S2 - 05` keeps the season in the title, as upstream does.
    let titled = counted.as_ref().is_some_and(|i| {
        i.seasons.is_empty() && SEASON.find_iter(&i.title).last().is_some_and(|m| m.end() == i.title.len())
    });
    if (group || titled) && let Some(info) = &counted
        && !info.absolute.is_empty()
        && season
            .as_ref()
            .is_none_or(|s| s.as_ref().is_none_or(|s| !s.partial && !s.multi_season()))
        && (DASHED.is_match(w) || BOXED.is_match(w))
    {
        return Some(counted);
    }
    if season.is_some() {
        return season;
    }
    if let Some(info) = counted {
        return Some(Some(info));
    }
    mini(w).or_else(|| plain(w).map(Some)).or_else(|| {
        // Anything else that a number between a title and a remark can mean.
        let (name, absolute) = if let Some(c) = SHORT_RANGE.captures(w) {
            (title(&c[1]), range(number(&c, 2)?, number(&c, 3)?)?)
        } else {
            let c = DISC.captures(w)?;
            let episodes = vec![number(&c, 2)?];
            return Some(Some(Info {
                seasons: vec![number(&c, 1)?],
                listed: episodes.clone(),
                episodes,
                ..Info::default()
            }));
        };
        (!name.is_empty()).then(|| Some(Info { title: name, absolute, ..Info::default() }))
    })
}
re!(BRACKETED, r"\[[^\[\]]+\]|\([^()]+\)|\{[^{}]+\}");

/// A season released under its own title, with no number at all. Only a known name can tell which
/// season that is.
pub fn season_title(input: &str) -> Option<Info> {
    let name = EXTENSION.replace(input.trim(), "");
    if ANIME_SPECIAL.is_match(&name) {
        return None;
    }
    let title = BRACKETED.replace_all(&name, " ");
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty() && !title.contains(['[', ']', '(', ')', '{', '}'])).then(|| Info {
        title,
        full: true,
        ..Info::default()
    })
}
/// Has an episode number that cannot be right, such as `S02E09-E01`.
pub fn impossible(input: &str) -> bool {
    matches!(numbered(&prepare(input)), Some(None))
}
/// Everything a release or file name says about the episodes inside.
pub fn read(input: &str) -> Option<Info> {
    let input = input.trim();
    if input.starts_with("password") && input.to_ascii_lowercase().contains("yenc") {
        return None;
    }
    let w = prepare(input);
    let mut info = find(&w, input)??;
    if SHORT_FIRST.is_match(&info.title) {
        info.title.drain(..7);
    }
    if let Some(c) = GROUP.captures(&w) {
        info.group = Some(c[1].trim().to_owned()).filter(|s| !s.is_empty() && !s.contains(MARK));
    }
    // Its name as written, with any dots.
    if let Some(group) = &mut info.group
        && let Some(c) = TAGGED.captures(input)
        && c[1].replace(['.', '_'], " ") == *group
    {
        *group = c[1].to_owned();
    }
    info.hash = hash(input);
    Some(info)
}
/// The checksum in brackets that some groups end their names with.
pub fn hash(input: &str) -> Option<String> {
    HASH.captures_iter(input).map(|c| c[1].to_owned()).filter(|h| h.chars().any(|c| c.is_ascii_digit())).last()
}
re!(FOLDER, r"^(?:S|Season|Saison|Staffel|Stagione|Temporada|Series|Sezon)[ ._]?(\d{1,4})\b");
re!(IN_FOLDER, r"^E?(\d{1,3})(?:-E?(\d{1,3}))?(?:[-_. ]|$)");

pub fn season_folder(name: &str) -> Option<i64> {
    if name.eq_ignore_ascii_case("specials") {
        return Some(0);
    }
    number(&FOLDER.captures(name)?, 1)
}
/// The same for a file, using its folders when the file name says too little.
pub fn read_path(path: &str) -> Option<Info> {
    let mut parts = path.rsplit(['/', '\\']);
    let file = parts.next().unwrap_or(path);
    // The library's own folders say nothing about a title.
    let folders: Vec<&str> = parts
        .take_while(|f| !matches!(*f, "" | "." | "Series" | "Movies" | "media" | "inbox"))
        .take(2)
        .collect();
    let stem = EXTENSION.replace(file, "");
    let mut found = read(file);
    let unsure = found
        .as_ref()
        .is_none_or(|i| i.mini || !i.absolute.is_empty() || !i.sure);
    if unsure
        && let Some(season) = folders.first().and_then(|f| season_folder(f))
        && let Some(c) = IN_FOLDER.captures(&stem)
    {
        let first = number(&c, 1)?;
        let episodes = range(first, number(&c, 2).unwrap_or(first))?;
        found = Some(Info {
            seasons: vec![season],
            listed: episodes.clone(),
            episodes,
            sure: true,
            ..Info::default()
        });
    }
    let mut info = match found {
        Some(info) => info,
        None => {
            let folder = read(folders.first()?)?;
            if let Ok(n) = stem.parse::<i64>() {
                // A bare number picks its own episode out of what the folder promises.
                if folder.absolute.contains(&n) {
                    Info { absolute: vec![n], ..folder }
                } else if folder.episodes.contains(&n) {
                    Info { episodes: vec![n], listed: vec![n], ..folder }
                } else {
                    return None;
                }
            } else if folder.episodes.is_empty() && folder.absolute.is_empty() && folder.date.is_none() {
                return None;
            } else {
                folder
            }
        }
    };
    if info.title.is_empty() {
        info.title = folders
            .iter()
            .filter(|f| season_folder(f).is_none())
            .find_map(|f| match read(f) {
                Some(i) if !i.title.is_empty() => Some(i.title),
                Some(_) => None,
                None => Some(title(&prepare(f))).filter(|t| !t.is_empty()),
            })
            .unwrap_or_default();
    }
    Some(info)
}
/// A title reduced to what must agree: no case, accents, punctuation or minor words.
pub fn clean(title: &str) -> String {
    if title.parse::<i64>().is_ok() {
        return title.to_owned();
    }
    let lower = title.replace('%', " percent").to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words
        .iter()
        .enumerate()
        .filter(|(n, w)| {
            *n == 0
                || *n + 1 == words.len()
                || !matches!(**w, "a" | "à" | "an" | "the" | "and" | "or" | "of")
        })
        .flat_map(|(_, w)| w.chars().map(unaccented))
        .collect()
}
pub fn unaccented(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => 'i',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ț' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        c => c,
    }
}
