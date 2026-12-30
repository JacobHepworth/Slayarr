//! The patterns that name files and folders, and the tokens in them.
use super::*;

struct Token {
    prefix: String,
    name: String,
    separator: String,
    format: String,
    suffix: String,
}
const NAME: &str = r"(?P<name>[a-z0-9]+(?:(?P<separator>[- ._]+)[a-z0-9]+)?)(?::(?P<format>[a-z0-9 ,|+-]*[a-z0-9,|+]))?";
fn token_regex(tv: bool) -> &'static regex::Regex {
    use std::sync::LazyLock;
    static FILM: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(&format!(r"(?i)(?P<tag>\{{(?:imdb(?:id)?|edition)-)?\{{(?P<prefix>[-{{ ._\[(]*){NAME}(?P<suffix>[-}} ._)\]]*)\}}")).unwrap()
    });
    // Sonarr writes a literal brace as two of them.
    static SERIES: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(&format!(r"(?i)(?P<brace>\{{\{{|\}}\}})|\{{(?P<prefix>[- ._\[(]*){NAME}(?P<suffix>[- ._)\]]*)\}}")).unwrap()
    });
    if tv { &SERIES } else { &FILM }
}
/// Names of all tokens, without case or separators.
pub fn tokens(pattern: &str, tv: bool) -> Vec<String> {
    token_regex(tv)
        .captures_iter(pattern)
        .filter_map(|c| Some(simple(c.name("name")?.as_str())))
        .collect()
}
pub fn simple(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}
/// What becomes of the characters that no file system accepts everywhere.
#[derive(Clone)]
pub struct Style {
    pub replace: bool,
    pub colon: i64,
    pub custom: String,
}
/// In the order of Sonarr's numbers. Radarr calls them by name and lacks the last one.
pub const COLONS: [&str; 6] = ["delete", "dash", "spaceDash", "spaceDashSpace", "smart", "custom"];
impl Default for Style {
    fn default() -> Self {
        Self { replace: true, colon: 4, custom: String::new() }
    }
}
const FORBIDDEN: [(&str, &str); 8] =
    [("\\", "+"), ("/", "+"), ("<", ""), (">", ""), ("?", "!"), ("*", "-"), ("|", ""), ("\"", "")];
pub fn safe(text: &str, style: &Style) -> String {
    let mut out = match style.colon {
        _ if !style.replace => text.replace(':', ""),
        1 => text.replace(':', "-"),
        2 => text.replace(':', " -"),
        3 => text.replace(':', " - "),
        4 => text.replace(": ", " - ").replace(':', "-"),
        5 => text.replace(':', &style.custom),
        _ => text.replace(':', ""),
    };
    for (bad, good) in FORBIDDEN {
        out = out.replace(bad, if style.replace { good } else { "" });
    }
    out.trim_start_matches([' ', '.'])
        .trim_end_matches(' ')
        .to_owned()
}
/// One separator where a pattern left several in a row.
pub fn squeeze(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if !matches!(c, '-' | ' ' | '.' | '_') || !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}
pub fn plain_letter(c: char) -> Option<&'static str> {
    Some(match c {
        'À'..='Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "C",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ď' => "D",
        'ď' => "d",
        'È'..='Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => "E",
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "G",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ì'..='Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => "I",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' => "i",
        'Ķ' => "K",
        'ķ' => "k",
        'Ĺ' | 'Ļ' | 'Ľ' => "L",
        'ĺ' | 'ļ' | 'ľ' => "l",
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => "N",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'Ò'..='Ö' | 'Ō' | 'Ŏ' | 'Ő' => "O",
        'ò'..='ö' | 'ō' | 'ŏ' | 'ő' => "o",
        'Ŕ' | 'Ŗ' | 'Ř' => "R",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'Ș' => "S",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'Ţ' | 'Ť' | 'Ț' => "T",
        'ţ' | 'ť' | 'ț' => "t",
        'Ù'..='Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "U",
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'Ý' | 'Ÿ' | 'Ŷ' => "Y",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}
/// A title without punctuation or accents, as release names write it.
pub fn clean(title: &str) -> String {
    let title: Vec<char> = title.replace('&', "and").replace(['/', '\\'], " ").chars().collect();
    let mut out = String::new();
    for (i, &c) in title.iter().enumerate() {
        let rest = &title[i + 1..];
        let before = i > 0 && title[i - 1].is_whitespace();
        let after = rest.first().is_some_and(|c| c.is_whitespace());
        let word: String = rest
            .iter()
            .take_while(|c| !c.is_whitespace())
            .flat_map(|c| c.to_lowercase())
            .collect();
        let ends_word = word.is_empty()
            || rest.len() > word.chars().count()
                && matches!(word.as_str(), "s" | "m" | "t" | "ve" | "ll" | "d" | "re");
        if matches!(c, '(' | ')' | '[' | ']' | '{' | '}')
            || before && after && ",<>;:'\"|`’~!?@%*-_=".contains(c)
            || ends_word && "'`’:?,".contains(c)
        {
            continue;
        }
        match plain_letter(c) {
            Some(letter) => out.push_str(letter),
            None => out.push(c),
        }
    }
    out
}
/// "The Title (2010)" as its article, the rest, and anything in brackets at the end.
fn article(title: &str) -> Option<(&str, &str, &str)> {
    static ARTICLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(the|an|a) (.*?)((?: *\([^)]+\))*)$").unwrap()
    });
    let c = ARTICLE.captures(title)?;
    let part = |n: usize| c.get(n).map_or("", |m| m.as_str());
    Some((part(1), part(2), part(3)))
}
fn article_last(title: &str) -> String {
    match article(title) {
        Some((the, name, tail)) => format!("{name}, {the}{tail}"),
        None => title.to_owned(),
    }
}
fn clean_article_last(title: &str) -> String {
    match article(title) {
        Some((the, name, tail)) => format!("{}, {the}{}", clean(name).trim(), clean(tail)),
        None => clean(title),
    }
}
fn initial(title: &str) -> String {
    article_last(title)
        .chars()
        .take(2)
        .find(|c| c.is_alphanumeric())
        .map_or("_".to_owned(), |c| {
            c.to_uppercase()
                .next()
                .map(|c| plain_letter(c).map_or(c.to_string(), str::to_owned))
                .unwrap_or_default()
        })
}
fn without_year(title: &str) -> &str {
    title
        .rsplit_once('(')
        .filter(|(_, y)| {
            y.len() == 5 && y.ends_with(')') && y[..4].bytes().all(|b| b.is_ascii_digit())
        })
        .map_or(title, |(name, _)| name)
}
/// Stands for "..." until repeated dots have been cleaned up.
const ELLIPSIS: char = '\u{1}';
/// Cut a value to the length its token asks for. A negative length keeps the end.
fn cut(text: String, format: &str) -> String {
    let Ok(limit) = format.parse::<i64>() else {
        return text;
    };
    let size = limit.unsigned_abs() as usize;
    let chars: Vec<char> = text.chars().collect();
    if limit == 0 || chars.len() <= size {
        return text;
    }
    let keep = size.saturating_sub(3);
    if limit < 0 {
        let tail: String = chars[chars.len() - keep..].iter().collect();
        format!("{ELLIPSIS}{}", tail.trim_start_matches([' ', '.']))
    } else {
        let head: String = chars[..keep].iter().collect();
        format!("{}{ELLIPSIS}", head.trim_end_matches([' ', '.']))
    }
}
/// Everything a name can mention.
#[derive(Clone, Default)]
pub struct Facts {
    pub tv: bool,
    pub title: String,
    pub year: String,
    pub original: String,
    pub collection: String,
    pub certification: String,
    pub imdb: String,
    pub tmdb: String,
    pub season: Option<i64>,
    pub tvdb: String,
    /// A film's title in other languages, by two-letter code, or the titles of seasons by number.
    pub titles: serde_json::Map<String, Value>,
    pub style: Style,
    pub file: Option<File>,
}
impl Facts {
    fn value(&self, token: &Token) -> String {
        let title = &self.title;
        let cutting = |s: String| cut(s, &token.format);
        let dated = |s: &str| {
            if self.year.is_empty() || without_year(s) != s {
                s.to_owned()
            } else {
                format!("{s} ({})", self.year)
            }
        };
        let name = simple(&token.name);
        let shared = match name.as_str() {
            "tmdbid" => Some(self.tmdb.clone()),
            "imdbid" => Some(self.imdb.clone()),
            "tvdbid" if self.tv => Some(self.tvdb.clone()),
            _ => self.file.as_ref().and_then(|file| file.value(&name, token, self.tv)),
        };
        if let Some(value) = shared {
            return value;
        }
        if !self.tv {
            return match name.as_str() {
                "movietitle" => cutting(self.spoken(&token.format)),
                "moviecleantitle" => cutting(clean(&self.spoken(&token.format))),
                "movietitlethe" => cutting(article_last(title)),
                "moviecleantitlethe" => cutting(clean_article_last(title)),
                "movietitlefirstcharacter" => initial(&self.spoken(&token.format)),
                "movieoriginaltitle" => cutting(self.original.clone()),
                "moviecleanoriginaltitle" => cutting(clean(&self.original)),
                "moviecertification" => self.certification.clone(),
                "moviecollection" => cutting(self.collection.clone()),
                "moviecollectionthe" => cutting(article_last(&self.collection)),
                "moviecleancollectionthe" => cutting(clean_article_last(&self.collection)),
                "releaseyear" => self.year.clone(),
                _ => String::new(),
            };
        }
        match name.as_str() {
            "seriestitle" => cutting(title.clone()),
            "seriescleantitle" => cutting(clean(title)),
            "seriestitleyear" => cutting(dated(title)),
            "seriescleantitleyear" => cutting(clean(&dated(title))),
            "seriestitlewithoutyear" => cutting(without_year(title).to_owned()),
            "seriescleantitlewithoutyear" => cutting(clean(without_year(title))),
            "seriestitlethe" => cutting(article_last(title)),
            "seriescleantitlethe" => cutting(clean_article_last(title)),
            "seriestitletheyear" => cutting(dated(&article_last(title))),
            "seriescleantitletheyear" => {
                let full = dated(title);
                let base = without_year(&full).trim();
                let year = full[without_year(&full).len()..].trim_matches(['(', ')']);
                cutting(format!("{} {year}", clean_article_last(base)))
            }
            "seriestitlethewithoutyear" => cutting(without_year(&article_last(title)).to_owned()),
            "seriescleantitlethewithoutyear" => cutting(clean_article_last(without_year(title))),
            "seriestitlefirstcharacter" => initial(title),
            "seriesyear" => self.year.clone(),
            "seasontitle" => cutting(self.season_title()),
            "seasoncleantitle" => cutting(clean(&self.season_title())),
            "season" => {
                self.season.map(|n| padded(n, &token.format)).unwrap_or_default()
            }
            _ => String::new(),
        }
    }
    fn season_title(&self) -> String {
        let name = self.season.and_then(|n| self.titles.get(&n.to_string())?.as_str());
        name.unwrap_or_default().to_owned()
    }
    /// The film's title in the first language that a token such as "DE|FR" names.
    fn spoken(&self, codes: &str) -> String {
        codes
            .split('|')
            .map(short_language)
            .find(|c| LANGUAGES.split(' ').any(|row| row[..2].eq_ignore_ascii_case(c)))
            .and_then(|code| self.titles.get(&code.to_lowercase())?.as_str().map(str::to_owned))
            .unwrap_or_else(|| self.title.clone())
    }
    pub fn render(&self, pattern: &str) -> String {
        let fill = |c: &regex::Captures| -> String {
            let part = |name: &str| c.name(name).map_or("", |m| m.as_str()).to_owned();
            if self.tv && c.name("brace").is_some() {
                return part("brace")[1..].to_owned();
            }
            let token = Token {
                prefix: part("prefix"),
                name: part("name"),
                separator: part("separator"),
                format: part("format"),
                suffix: part("suffix"),
            };
            let mut text = self.value(&token).trim().to_owned();
            let letters = || token.name.chars().filter(|c| c.is_alphabetic());
            if letters().all(char::is_lowercase) {
                text = text.to_lowercase();
            } else if letters().all(char::is_uppercase) {
                text = text.to_uppercase();
            }
            if !token.separator.trim().is_empty() {
                text = text.replace(' ', &token.separator);
            }
            let text = safe(&text, &self.style);
            if text.trim().is_empty() {
                return String::new();
            }
            let tag = if self.tv { String::new() } else { part("tag") };
            format!("{tag}{}{text}{}", token.prefix, token.suffix)
        };
        token_regex(self.tv).replace_all(pattern, fill).into_owned()
    }
}
/// Windows keeps these names for devices, whatever follows the dot.
fn reserved(mut name: String) -> String {
    if let Some((first, _)) = name.split_once('.') {
        let base = first.to_ascii_lowercase();
        let port = base.len() == 4
            && (base.starts_with("com") || base.starts_with("lpt"))
            && matches!(base.as_bytes()[3], b'1'..=b'9');
        if port || matches!(base.as_str(), "aux" | "con" | "nul" | "prn") {
            name.replace_range(first.len()..=first.len(), "_");
        }
    }
    name
}
pub fn finish(text: &str) -> Result<String> {
    let name = squeeze(text);
    // Windows and network shares cannot open a name that ends in a dot.
    let name = name
        .trim_matches([' ', '.'])
        .replace(ELLIPSIS, "...")
        .trim_end_matches('.')
        .to_owned();
    let name = reserved(name);
    if !name.is_empty() {
        files::component(&name)?;
    }
    Ok(name)
}

fn padded(n: i64, format: &str) -> String {
    let width = if format.bytes().all(|b| b == b'0') { format.len() } else { 0 };
    format!("{n:0width$}")
}
/// What a file's name can mention besides its title.
#[derive(Clone, Default)]
pub struct File {
    /// The name of the release it came as.
    pub scene: String,
    /// The name it has now, without its extension.
    pub current: String,
    /// Not in the library yet.
    pub fresh: bool,
    pub group: String,
    pub hash: String,
    pub edition: String,
    /// Title, Proper and Real.
    pub quality: [String; 3],
    pub media: Option<Media>,
    pub formats: Vec<String>,
    pub air: String,
    pub anime: bool,
    pub episodes: Vec<Part>,
    /// Bytes left for the titles of the episodes.
    pub room: usize,
    pub numbers: Vec<String>,
    /// Whether the pattern may fall back on the name the file has now.
    pub fallback: bool,
}
/// One of the episodes in a file.
#[derive(Clone, Default)]
pub struct Part {
    pub number: i64,
    pub absolute: Option<i64>,
    pub title: String,
}
/// What the video says about itself, in words fit for a name.
#[derive(Clone, Default)]
pub struct Media {
    pub video: String,
    pub audio: String,
    pub channels: f64,
    pub depth: i64,
    pub range: String,
    pub three: bool,
    pub spoken: Vec<String>,
    pub subtitles: Vec<String>,
}
impl File {
    fn value(&self, name: &str, token: &Token, tv: bool) -> Option<String> {
        let plain = |s: &str| safe(s, &Style::default());
        let current = || if self.fallback { self.current.clone() } else { String::new() };
        let [title, proper, real] = &self.quality;
        Some(match name {
            "originaltitle" if self.scene.trim().is_empty() => plain(&current()),
            "originaltitle" => plain(&self.scene),
            "originalfilename" => current(),
            "releasegroup" if !self.group.trim().is_empty() => cut(self.group.clone(), &token.format),
            // A name of nothing but this token still needs a value.
            "releasegroup" if token.prefix.is_empty() && token.suffix.is_empty() => {
                if tv { "Sonarr" } else { "Radarr" }.to_owned()
            }
            "releasehash" if tv => self.hash.clone(),
            "editiontags" if !tv => cut(edition(&self.edition), &token.format),
            "qualityfull" => format!("{title} {proper} {real}"),
            "qualitytitle" => title.clone(),
            "qualityproper" => proper.clone(),
            "qualityreal" => real.clone(),
            "customformats" => chosen(&self.formats, &token.format).join(" "),
            "customformat" => self.formats.iter().find(|f| **f == token.format).cloned().unwrap_or_default(),
            "airdate" if tv && self.air.is_empty() => "Unknown".to_owned(),
            "airdate" if tv => self.air.replace('-', " "),
            "episode" if tv => {
                let (first, last) = (self.episodes.first()?, self.episodes.last()?);
                let shown = |e: &Part| padded(e.number, &token.format);
                if self.episodes.len() > 1 { format!("{}-{}", shown(first), shown(last)) } else { shown(first) }
            }
            "episodetitle" if tv => self.titles("+", &token.format, str::to_owned),
            "episodecleantitle" if tv => self.titles("and", &token.format, clean),
            _ if name.starts_with("mediainfo") => self.media.as_ref()?.value(&name[9..], &token.format, tv)?,
            _ => {
                let index: usize = name.strip_prefix(NUMBERS).filter(|_| tv)?.parse().ok()?;
                self.numbers.get(index)?.clone()
            }
        })
    }
    fn titles(&self, between: &str, format: &str, shape: impl Fn(&str) -> String) -> String {
        static PARTS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"(?i)(?::?\s?(?:\(\d+\)|(?:Part|Pt\.?)\s?\d+))$").unwrap()
        });
        let own = || self.episodes.iter().map(|e| e.title.trim_end_matches([' ', '.', '?']).to_owned());
        let mut all: Vec<String> = own().collect();
        if all.len() > 1 {
            // Two halves of a story share its title.
            all = own().map(|t| PARTS.replace(&t, "").trim().to_owned()).collect();
            if all.iter().all(String::is_empty) {
                all = own().collect();
            }
            let mut seen = std::collections::HashSet::new();
            all.retain(|t| seen.insert(t.clone()));
        }
        let all: Vec<String> = all.iter().map(|t| shape(t)).collect();
        let (Some(first), Some(last)) = (all.first(), all.last()) else {
            return String::new();
        };
        let asked = format.parse::<usize>().ok().filter(|n| *n > 0);
        let room = asked.map_or(self.room, |n| n.min(self.room));
        let joined = all.join(&format!(" {between} "));
        let short = first.trim_end_matches([' ', '.']);
        if joined.len() <= room {
            joined
        } else if all.len() > 1 && first.len() + last.len() + 3 <= room {
            format!("{short}{ELLIPSIS}{last}")
        } else if all.len() > 1 && first.len() + 3 <= room {
            format!("{short}{ELLIPSIS}")
        } else {
            let mut end = room.saturating_sub(3).min(first.len());
            while !first.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{ELLIPSIS}", first[..end].trim_end_matches([' ', '.']))
        }
    }
}
impl Media {
    fn value(&self, name: &str, format: &str, tv: bool) -> Option<String> {
        let spoken = |quiet| languages(&self.spoken, format, quiet);
        let subtitles = || languages(&self.subtitles, format, false);
        Some(match name {
            "video" | "videocodec" => self.video.clone(),
            "videobitdepth" => if self.depth > 0 { self.depth } else { 8 }.to_string(),
            "audio" | "audiocodec" => self.audio.clone(),
            "audiochannels" if self.channels > 0. => format!("{:.1}", self.channels),
            "audiochannels" => String::new(),
            "audiolanguages" => spoken(true),
            "audiolanguagesall" => spoken(false),
            "subtitlelanguages" | "subtitlelanguagesall" => subtitles(),
            "3d" if !tv && self.three => "3D".to_owned(),
            "simple" => format!("{} {}", self.video, self.audio),
            "full" => format!("{} {}{} {}", self.video, self.audio, spoken(true), subtitles()),
            "videodynamicrange" if !self.range.is_empty() => "HDR".to_owned(),
            "videodynamicrangetype" => self.range.clone(),
            _ => return None,
        })
    }
}
/// "ultimate extended edition" as a title, with ordinals small and abbreviations in capitals.
fn edition(text: &str) -> String {
    text.split_inclusive(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|part| {
            let word = part.trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            let tail = &part[word.len().min(part.len())..];
            let digits = word.bytes().take_while(u8::is_ascii_digit).count();
            let shown = if matches!(word.as_str(), "imax" | "3d" | "sdr" | "hdr" | "dv") {
                word.to_uppercase()
            } else if (1..=3).contains(&digits) && matches!(&word[digits..], "st" | "th" | "rd" | "nd" | "mm") {
                word
            } else {
                let mut out = String::new();
                for c in word.chars() {
                    if out.chars().any(char::is_alphabetic) { out.push(c) } else { out.extend(c.to_uppercase()) }
                }
                out
            };
            shown + tail
        })
        .collect()
}
/// Those a token names, or all but those after a minus.
fn chosen<'a>(names: &'a [String], filter: &str) -> Vec<&'a str> {
    let (without, list) = match filter.strip_prefix('-') {
        Some(list) => (true, list),
        None => (false, filter),
    };
    names
        .iter()
        .map(String::as_str)
        .filter(|name| filter.is_empty() || list.split(',').any(|n| n == *name) != without)
        .collect()
}
/// Languages in brackets, as "[EN+DE]". A quiet token leaves out English on its own.
fn languages(codes: &[String], filter: &str, quiet: bool) -> String {
    let mut all: Vec<String> = vec![];
    for code in codes.iter().map(|c| c.trim()).filter(|c| !c.is_empty() && *c != "und") {
        let code = short_language(code);
        if !all.contains(&code) {
            all.push(code);
        }
    }
    let mut shown: Vec<&str> = if filter.is_empty() {
        all.iter().map(String::as_str).collect()
    } else if filter.starts_with('-') {
        all.iter().map(String::as_str).filter(|c| !filter.split('-').any(|f| f == *c)).collect()
    } else {
        filter.split('+').filter(|f| all.iter().any(|c| c == f)).collect()
    };
    if filter.ends_with('+') && shown.len() != all.len() {
        shown.push("--");
    }
    if shown.is_empty() || quiet && shown == ["EN"] {
        return String::new();
    }
    format!("[{}]", shown.join("+"))
}
/// ISO 639-1 codes with their three-letter codes, of which a few have two.
const LANGUAGES: &str = "aa:aar ab:abk ae:ave af:afr ak:aka am:amh an:arg ar:ara as:asm av:ava ay:aym az:aze ba:bak be:bel bg:bul bi:bis bm:bam bn:ben bo:bod:tib br:bre bs:bos ca:cat ce:che ch:cha co:cos cr:cre cs:ces:cze cu:chu cv:chv cy:cym:wel da:dan de:deu:ger:gsw dv:div dz:dzo ee:ewe el:ell:gre en:eng eo:epo es:spa et:est eu:eus:baq fa:fas:per ff:ful fi:fin fj:fij fo:fao fr:fra:fre fy:fry ga:gle gd:gla gl:glg gn:grn gu:guj gv:glv ha:hau he:heb hi:hin ho:hmo hr:hrv ht:hat hu:hun hy:hye:arm hz:her ia:ina id:ind ie:ile ig:ibo ii:iii ik:ipk io:ido is:isl:ice it:ita iu:iku ja:jpn jv:jav ka:kat:geo kg:kon ki:kik kj:kua kk:kaz kl:kal km:khm kn:kan ko:kor kr:kau ks:kas ku:kur kv:kom kw:cor ky:kir la:lat lb:ltz lg:lug li:lim ln:lin lo:lao lt:lit lu:lub lv:lav mg:mlg mh:mah mi:mri:mao mk:mkd:mac ml:mal mn:mon:khk:mvf mr:mar ms:msa:may mt:mlt my:mya:bur na:nau nb:nob nd:nde ne:nep ng:ndo nl:nld:dut nn:nno no:nor nr:nbl nv:nav ny:nya oc:oci oj:oji om:orm or:ori os:oss pa:pan pi:pli pl:pol ps:pus pt:por qu:que rm:roh rn:run ro:ron:rum:mol ru:rus rw:kin sa:san sc:srd sd:snd se:sme sg:sag si:sin sk:slk:slo sl:slv sm:smo sn:sna so:som sq:sqi:alb sr:srp ss:ssw st:sot su:sun sv:swe sw:swa ta:tam te:tel tg:tgk th:tha ti:tir tk:tuk tl:tgl tn:tsn to:ton tr:tur ts:tso tt:tat tw:twi ty:tah ug:uig uk:ukr ur:urd uz:uzb ve:ven vi:vie vo:vol wa:wln wo:wol xh:xho yi:yid yo:yor za:zha zh:zho:chi zu:zul";
fn short_language(code: &str) -> String {
    let lower = code.to_ascii_lowercase();
    let base = lower.split(['-', '_']).next().unwrap_or_default();
    LANGUAGES
        .split(' ')
        .find(|row| row.split(':').any(|c| c == base))
        .map_or(base, |row| &row[..2])
        .to_ascii_uppercase()
}
/// The token that stands for numbers that have already been written out, "{WrittenNumbers0}".
const NUMBERS: &str = "writtennumbers";
struct Codes {
    pair: regex::Regex,
    season: regex::Regex,
    episode: regex::Regex,
    absolute: regex::Regex,
    date: regex::Regex,
}
fn codes() -> &'static Codes {
    static CODES: std::sync::LazyLock<Codes> = std::sync::LazyLock::new(|| {
        let make = |s: &str| regex::Regex::new(s).unwrap();
        Codes {
            pair: make(r"(?i)s?\{season(?::0+)?\}([- ._]?[ex])(\{episode(?::0+)?\})"),
            season: make(r"(?i)\{season(?::(0+))?\}"),
            episode: make(r"(?i)\{episode(?::(0+))?\}"),
            absolute: make(r"(?i)\{absolute(?::(0+))?\}"),
            date: make(r"(?i)\{Air[\s\W_]Date\}"),
        }
    });
    &CODES
}
/// Whether a pattern has the season and episode, together or apart.
pub fn numbered(pattern: &str) -> bool {
    let codes = codes();
    codes.pair.is_match(pattern) || codes.season.is_match(pattern) && codes.episode.is_match(pattern)
}
pub fn dated(pattern: &str) -> bool {
    codes().date.is_match(pattern)
}
pub fn absolute(pattern: &str) -> bool {
    codes().absolute.is_match(pattern)
}
/// What separates this part of a pattern from the token after it, or else from the one before.
fn separator(pattern: &str, part: std::ops::Range<usize>) -> &str {
    let is = |c: char| matches!(c, '-' | ' ' | '.' | '_');
    let after = &pattern[part.end..];
    let run = after.len() - after.trim_start_matches(is).len();
    if run > 0 && after[run..].starts_with('{') {
        return &after[..run];
    }
    let before = &pattern[..part.start];
    let rest = before.trim_end_matches(is);
    if rest.ends_with('}') { &before[rest.len()..] } else { "" }
}
/// Write out the numbers of all episodes in a file, in the way that was chosen for files with several.
fn spell(pattern: &str, season: i64, file: &mut File, style: i64) -> String {
    let codes = codes();
    let put = |re: &regex::Regex, text: &str, n: i64| {
        re.replace_all(text, |c: &regex::Captures| padded(n, c.get(1).map_or("", |m| m.as_str()))).into_owned()
    };
    let all = file.episodes.clone();
    let ends: Vec<Part> = match all.as_slice() {
        [first, .., last] => vec![first.clone(), last.clone()],
        _ => all.clone(),
    };
    let list = if style >= 4 { &ends } else { &all };
    let mut out = pattern.to_owned();
    while let Some(c) = codes.pair.captures(&out) {
        let (whole, code) = (c.get(0).unwrap(), c.get(2).unwrap().as_str());
        let joint = &c[1];
        let more = match style {
            1 => format!("{}{}", separator(&out, whole.range()), whole.as_str()),
            2 => format!("{joint}{code}"),
            3 | 5 => format!("-{joint}{code}"),
            _ => format!("-{code}"),
        };
        let mut text = String::new();
        for (i, e) in list.iter().enumerate() {
            text += &put(&codes.episode, if i == 0 { whole.as_str() } else { &more }, e.number);
        }
        let whole = whole.as_str().to_owned();
        out = out.replace(&whole, &format!("{{WrittenNumbers{}}}", file.numbers.len()));
        file.numbers.push(put(&codes.season, &text, season));
    }
    while let Some(whole) = codes.absolute.find(&out) {
        let (range, whole) = (whole.range(), whole.as_str().to_owned());
        if !file.anime || all.iter().any(|e| e.absolute.is_none()) {
            out = out.replace(&whole, "");
            continue;
        }
        let between = separator(&out, range);
        let between = if between.trim().is_empty() { "-" } else { between };
        let more = match style {
            1 => format!("{between}{whole}"),
            2 => format!("{}{whole}", between.trim()),
            _ => format!("-{whole}"),
        };
        let mut text = String::new();
        for (i, e) in list.iter().enumerate() {
            text += &put(&codes.absolute, if i == 0 { &whole } else { &more }, e.absolute.unwrap_or_default());
        }
        out = out.replace(&whole, &format!("{{WrittenNumbers{}}}", file.numbers.len()));
        file.numbers.push(text);
    }
    out
}
/// The name of a file, without its extension. A pattern may put it inside further folders.
pub fn file_name(pattern: &str, facts: &Facts, style: i64, extension: usize) -> Result<String> {
    let parts: Vec<&str> = pattern.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let several = token_regex(facts.tv).find_iter(pattern).count() > 1;
    let mut out = vec![];
    for (i, part) in parts.iter().enumerate() {
        let mut facts = facts.clone();
        let season = facts.season.unwrap_or_default();
        let file = facts.file.as_mut().context("Missing file details")?;
        let mut part = (*part).to_owned();
        if facts.tv {
            file.fallback = file.fresh || !(codes().pair.is_match(&part) || absolute(&part) || dated(&part));
            part = spell(&part, season, file, style).replace("...", &ELLIPSIS.to_string());
            // An ellipsis stands for three dots.
            let long = |s: &str| s.len() + 2 * s.matches(ELLIPSIS).count();
            let episodes = file.episodes.clone();
            file.episodes.iter_mut().for_each(|e| e.title.clear());
            let used = long(facts.render(&part).trim());
            let file = facts.file.as_mut().context("Missing file details")?;
            file.episodes = episodes;
            file.room = (255 - if i + 1 == parts.len() { extension } else { 0 }).saturating_sub(used);
        } else {
            file.fallback = !several;
        }
        let name = squeeze(facts.render(&part).trim());
        let name = name.trim_end_matches(['-', ' ', '.', '_']).replace(ELLIPSIS, "...");
        if !name.trim().is_empty() {
            let name = reserved(name);
            files::component(&name)?;
            out.push(name);
        }
    }
    ensure!(!out.is_empty(), "The file name format gives no name");
    Ok(out.join("/"))
}
