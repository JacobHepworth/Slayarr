//! Exact qualities (source plus resolution) and revisions, read from release and file names.
//! Slayarr stores Radarr's quality numbers. Sonarr numbers and names a few of them differently
//! and has no film-only sources, so its view is translated at the API.
use crate::films;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

pub const UNKNOWN: i64 = 0;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Unknown,
    Cam,
    Telesync,
    Telecine,
    Workprint,
    Dvd,
    Tv,
    WebDl,
    WebRip,
    Bluray,
}
use Source::*;
const SOURCES: [&str; 10] = [
    "unknown",
    "cam",
    "telesync",
    "telecine",
    "workprint",
    "dvd",
    "tv",
    "webdl",
    "webrip",
    "bluray",
];
const TV_SOURCES: [&str; 8] = [
    "unknown",
    "television",
    "televisionRaw",
    "web",
    "webRip",
    "dvd",
    "bluray",
    "blurayRaw",
];
const MODIFIERS: [&str; 6] = ["none", "regional", "screener", "rawhd", "brdisk", "remux"];
pub struct Quality {
    pub id: i64,
    pub name: &'static str,
    pub source: Source,
    pub resolution: i64,
    pub modifier: usize,
    /// Qualities sharing a group rank equally in the default profiles.
    pub group: &'static str,
}
const fn quality(
    id: i64,
    name: &'static str,
    source: Source,
    resolution: i64,
    modifier: usize,
    group: &'static str,
) -> Quality {
    Quality {
        id,
        name,
        source,
        resolution,
        modifier,
        group,
    }
}
/// Worst to best, in the order a new profile lists them.
pub const ALL: [Quality; 30] = [
    quality(0, "Unknown", Unknown, 0, 0, ""),
    quality(24, "WORKPRINT", Workprint, 0, 0, ""),
    quality(25, "CAM", Cam, 0, 0, ""),
    quality(26, "TELESYNC", Telesync, 0, 0, ""),
    quality(27, "TELECINE", Telecine, 0, 0, ""),
    quality(29, "REGIONAL", Dvd, 480, 1, ""),
    quality(28, "DVDSCR", Dvd, 480, 2, ""),
    quality(1, "SDTV", Tv, 480, 0, ""),
    quality(2, "DVD", Dvd, 0, 0, ""),
    quality(23, "DVD-R", Dvd, 480, 5, ""),
    quality(8, "WEBDL-480p", WebDl, 480, 0, "WEB 480p"),
    quality(12, "WEBRip-480p", WebRip, 480, 0, "WEB 480p"),
    quality(20, "Bluray-480p", Bluray, 480, 0, ""),
    quality(21, "Bluray-576p", Bluray, 576, 0, ""),
    quality(4, "HDTV-720p", Tv, 720, 0, ""),
    quality(5, "WEBDL-720p", WebDl, 720, 0, "WEB 720p"),
    quality(14, "WEBRip-720p", WebRip, 720, 0, "WEB 720p"),
    quality(6, "Bluray-720p", Bluray, 720, 0, ""),
    quality(9, "HDTV-1080p", Tv, 1080, 0, ""),
    quality(3, "WEBDL-1080p", WebDl, 1080, 0, "WEB 1080p"),
    quality(15, "WEBRip-1080p", WebRip, 1080, 0, "WEB 1080p"),
    quality(7, "Bluray-1080p", Bluray, 1080, 0, ""),
    quality(30, "Remux-1080p", Bluray, 1080, 5, ""),
    quality(16, "HDTV-2160p", Tv, 2160, 0, ""),
    quality(18, "WEBDL-2160p", WebDl, 2160, 0, "WEB 2160p"),
    quality(17, "WEBRip-2160p", WebRip, 2160, 0, "WEB 2160p"),
    quality(19, "Bluray-2160p", Bluray, 2160, 0, ""),
    quality(31, "Remux-2160p", Bluray, 2160, 5, ""),
    quality(22, "BR-DISK", Bluray, 1080, 4, ""),
    quality(10, "Raw-HD", Tv, 1080, 3, ""),
];
pub fn get(id: i64) -> Option<&'static Quality> {
    ALL.iter().find(|q| q.id == id)
}
/// Position in the default order, used only when no profile applies.
pub fn order(id: i64) -> i64 {
    ALL.iter().position(|q| q.id == id).map_or(-1, |n| n as i64)
}
/// Sonarr's number for a quality, or nothing when only films use it.
pub fn tv_id(id: i64) -> Option<i64> {
    match id {
        20 => Some(13),
        21 => Some(22),
        30 => Some(20),
        31 => Some(21),
        22..=29 => None,
        _ => get(id).map(|q| q.id),
    }
}
pub fn from_tv(id: i64) -> Option<i64> {
    ALL.iter().map(|q| q.id).find(|q| tv_id(*q) == Some(id))
}
/// Translate a number received from a client into the stored one.
pub fn accept(id: i64, tv: bool) -> Option<i64> {
    if tv {
        from_tv(id)
    } else {
        get(id).map(|q| q.id)
    }
}
pub fn name(id: i64, tv: bool) -> &'static str {
    match id {
        30 if tv => "Bluray-1080p Remux",
        31 if tv => "Bluray-2160p Remux",
        _ => get(id).map_or("Unknown", |q| q.name),
    }
}
/// Upstream's order of qualities, which both apps give their own. Qualities of one group weigh the same.
pub fn weight(id: i64, tv: bool) -> i64 {
    const FILMS: [&str; 26] = [
        "Unknown", "WORKPRINT", "CAM", "TELESYNC", "TELECINE", "REGIONAL", "DVDSCR", "SDTV", "DVD", "DVD-R", "480p", "Bluray-480p", "Bluray-576p",
        "HDTV-720p", "720p", "Bluray-720p", "HDTV-1080p", "1080p", "Bluray-1080p", "Remux-1080p", "HDTV-2160p", "2160p", "Bluray-2160p",
        "Remux-2160p", "BR-DISK", "Raw-HD",
    ];
    const SERIES: [&str; 18] = [
        "Unknown", "SDTV", "480p", "DVD", "Bluray-480p", "Bluray-576p", "HDTV-720p", "HDTV-1080p", "Raw-HD", "720p", "Bluray-720p", "1080p",
        "Bluray-1080p", "Bluray-1080p Remux", "HDTV-2160p", "2160p", "Bluray-2160p", "Bluray-2160p Remux",
    ];
    let name = name(id, tv);
    let name = name.strip_prefix("WEBDL-").or(name.strip_prefix("WEBRip-")).unwrap_or(name);
    let order: &[&str] = if tv { &SERIES } else { &FILMS };
    order.iter().position(|n| *n == name).map_or(1, |n| n as i64 + 1)
}
/// Sonarr counts television, raw television, web and so on. Its raw variants are separate sources.
pub fn source_number(id: i64, tv: bool) -> i64 {
    let Some(q) = get(id) else { return 0 };
    if !tv {
        return q.source as i64;
    }
    match (q.source, q.modifier) {
        (Tv, 3) => 2,
        (Tv, _) => 1,
        (WebDl, _) => 3,
        (WebRip, _) => 4,
        (Dvd, _) => 5,
        (Bluray, 5) => 7,
        (Bluray, _) => 6,
        _ => 0,
    }
}
pub fn resolution(id: i64, tv: bool) -> i64 {
    if tv && id == 2 {
        480
    } else {
        get(id).map_or(0, |q| q.resolution)
    }
}
pub fn model(id: i64, tv: bool) -> Value {
    let source = source_number(id, tv) as usize;
    if tv {
        json!({"id":tv_id(id).unwrap_or(0),"name":name(id,tv),"source":TV_SOURCES[source],"resolution":resolution(id,tv)})
    } else {
        json!({"id":id.max(0),"name":name(id,tv),"source":SOURCES[source],"resolution":resolution(id,tv),"modifier":MODIFIERS[get(id).map_or(0,|q|q.modifier)]})
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Grade {
    pub quality: i64,
    pub version: i64,
    pub real: i64,
    pub repack: bool,
    /// Whether the name itself stated the source and resolution, rather than its file extension.
    pub source_named: bool,
    pub resolution_named: bool,
}
impl Grade {
    pub fn of(quality: i64) -> Self {
        Self {
            quality,
            version: 1,
            real: 0,
            repack: false,
            source_named: true,
            resolution_named: true,
        }
    }
    /// Apply what the person or an import recorded about a file over what its name says.
    pub fn recorded(mut self, quality: Option<i64>, body: &Value) -> Self {
        self.quality = quality.unwrap_or(self.quality);
        let r = &body["revision"];
        if let Some(version) = r["version"].as_i64() {
            self.version = version;
            self.real = r["real"].as_i64().unwrap_or(0);
            self.repack = r["isRepack"] == true;
        }
        self
    }
    pub fn revision(&self) -> (i64, i64) {
        (self.real, self.version)
    }
    pub fn json(&self, tv: bool) -> Value {
        json!({"quality":model(self.quality,tv),"revision":{"version":self.version,"real":self.real,"isRepack":self.repack}})
    }
    /// The quality as it appears in file names, for example "WEBDL-1080p Proper".
    pub fn label(&self, tv: bool) -> String {
        let mut out = name(self.quality, tv).to_owned();
        if self.version > 1 {
            out.push_str(" Proper");
        }
        if self.real > 0 {
            out.push_str(" REAL");
        }
        out
    }
    /// A downloaded file often says less than the release it came from. Fill in what it leaves out.
    pub fn complete(self, release: Grade, tv: bool) -> Grade {
        let mut out = self;
        let known = get(release.quality).filter(|q| q.id != UNKNOWN);
        if let Some(from) = known.filter(|_| !(self.source_named && self.resolution_named)) {
            let own = resolution(self.quality, tv);
            if self.quality == UNKNOWN || (!self.source_named && !self.resolution_named) {
                out.quality = from.id;
            } else if !self.source_named {
                if own == from.resolution {
                    out.quality = from.id;
                } else if release.source_named {
                    out.quality = find(from.source, own, from.modifier == 5, tv);
                }
            } else if get(self.quality).is_some_and(|q| q.source == from.source) {
                out.quality = from.id;
            }
        }
        if release.revision() > self.revision() {
            out.version = release.version;
            out.real = release.real;
            out.repack = release.repack;
        }
        out
    }
    /// Trust the picture's own resolution over the name's, and a source stated in the file's title.
    pub fn measured(self, resolution: i64, title: &str, tv: bool) -> Grade {
        let Some(old) = get(self.quality).filter(|_| resolution > 0) else {
            return self;
        };
        let titled = Some(read(title, tv))
            .filter(|t| t.source_named)
            .and_then(|t| get(t.quality))
            .filter(|q| q.source != Unknown);
        let like = titled.unwrap_or(old);
        Grade {
            quality: nearest(like.source, like.modifier, resolution, tv),
            ..self
        }
    }
}
/// The quality for a source and a measured resolution. When there is none, the next better source
/// with that resolution counts.
fn nearest(source: Source, modifier: usize, resolution: i64, tv: bool) -> i64 {
    if !tv {
        let mut same = ALL.iter().filter(|q| q.modifier == modifier);
        if let Some(q) = same
            .clone()
            .find(|q| q.source == source && q.resolution == resolution)
            .or_else(|| {
                same.clone()
                    .find(|q| q.id != UNKNOWN && q.source == source && q.resolution == 0)
            })
        {
            return q.id;
        }
        return same
            .by_ref()
            .filter(|q| q.resolution == resolution && q.source as u8 >= source as u8)
            .min_by_key(|q| q.source as u8)
            .map_or(UNKNOWN, |q| q.id);
    }
    // Sonarr treats untouched broadcasts and discs as sources of their own.
    let rank = |source: Source, modifier: usize| match (source, modifier) {
        (Tv, 3) => 2,
        (Tv, _) => 1,
        (WebDl, _) => 3,
        (WebRip, _) => 4,
        (Dvd, _) => 5,
        (Bluray, 5) => 7,
        (Bluray, _) => 6,
        _ => 0,
    };
    let own = rank(source, modifier);
    let listed = || ALL.iter().filter(|q| q.id != UNKNOWN && tv_id(q.id).is_some());
    let fits = |q: &&Quality| self::resolution(q.id, true) == resolution;
    if let Some(q) = listed()
        .filter(fits)
        .find(|q| rank(q.source, q.modifier) == own)
    {
        return q.id;
    }
    match own {
        1 if resolution < 720 => 1,
        3 if resolution < 720 => 8,
        4 if resolution < 720 => 12,
        _ => listed()
            .filter(fits)
            .filter(|q| rank(q.source, q.modifier) >= own)
            .min_by_key(|q| rank(q.source, q.modifier))
            .map_or(UNKNOWN, |q| q.id),
    }
}

/// The closest listed quality for a source and resolution.
pub fn find(source: Source, resolution: i64, remux: bool, tv: bool) -> i64 {
    if remux {
        return match resolution {
            1080 => 30,
            2160 => 31,
            _ => UNKNOWN,
        };
    }
    if source == Dvd {
        return match resolution {
            720 if tv => 6,
            1080 if tv => 7,
            2160 if tv => 19,
            _ => 2,
        };
    }
    let resolution = if resolution == 576 && source != Bluray {
        480
    } else {
        resolution
    };
    ALL.iter()
        .find(|q| q.source == source && q.resolution == resolution && q.modifier == 0)
        .map_or(UNKNOWN, |q| q.id)
}
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("fixed pattern")
}
macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| re($text));
    };
}
/// Named alternatives for every source, joined into one search so that words are never counted twice.
fn source_search(tv: bool) -> Regex {
    let codec = if tv {
        r"[xh][ .]?26[456]|avc|hevc|eac3|ddp?[ .]?5[. ]1"
    } else {
        r"[xh][ .]?26[456]|avc|hevc|ddp?5[. ]1"
    };
    let (size, hybrid, stores) = if tv {
        ("(?:720|1080|2160)p", "", "amzn|atvp|dp|nf")
    } else {
        (r"\d{3,4}0p", "(?:hybrid[-_. ]?)?", "amzn|nf|dp")
    };
    let web = format!(
        r"web[-_. ]dl(?:mux)?|webdl(?:mux)?|(?:amazon|itunes|maxdome|web|hbomax|disney)hd|amazonsd|netflixu?hd|[. ]web[. ](?:{codec})|[. ](?-i:WEB)$|{size}[-. ]{hybrid}web[-. ]|[-. ]web[-. ]{size}|\b\s/\sweb\s/\s\b|(?:{stores})[. -]web[. -]"
    );
    let mut parts = vec![
        (
            "bluray",
            if tv {
                "blu-?ray|hd-?dvd|bdmux|bd"
            } else {
                r"m?blu[-_. ]?ray|hd[-_. ]?dvd|uhd2?bd|bdiso|bdmux|bd25|bd50|br[-_. ]?disk|bd"
            }
            .to_owned(),
        ),
        ("webdl", web),
        ("webrip", "web-?rip|webmux".into()),
        ("hdtv", "hdtv".into()),
        (
            "bdrip",
            if tv {
                "bdrip|bdlight"
            } else {
                "(?:uhd)?bdrip|bdlight|hd[-_. ]?dvdrip"
            }
            .into(),
        ),
        ("brrip", "brrip".into()),
    ];
    if tv {
        parts.push(("dvd", "dvd|dvdrip|ntsc|pal|xvidvd".into()));
    } else {
        parts.push(("dvdr", r"\d?x?m?dvd-?[r59]".into()));
        parts.push(("dvd", "dvd|dvdrip|xvidvd".into()));
    }
    parts.push(("dsr", "(?:ws[-_. ])?dsr".into()));
    if !tv {
        for (name, words) in [
            ("regional", "r[0-9]|regional"),
            ("scr", "(?:dvd)?scr(?:eener)?"),
            ("ts", "ts[-_. ]|telesynch?|hd-?ts|pdvd|(?:hd)?tsrip"),
            ("tc", "tc|telecine|hd-?tc"),
            ("cam", "camrip|(?:new|hq)?cam|hd-?cam(?:rip)?"),
            ("wp", "workprint|wp"),
        ] {
            parts.push((name, words.into()));
        }
    }
    for name in ["pdtv", "sdtv", "tvrip"] {
        parts.push((name, name.into()));
    }
    let body = parts
        .iter()
        .map(|(name, words)| format!("(?P<{name}>{words})"))
        .collect::<Vec<_>>()
        .join("|");
    re(&format!(r"(?i)\b(?:{body})(?:\b|$|[ .])"))
}
static FILM_SOURCE: LazyLock<Regex> = LazyLock::new(|| source_search(false));
static TV_SOURCE: LazyLock<Regex> = LazyLock::new(|| source_search(true));
/// The last source named in a release title is the one that counts.
fn last_source(name: &str, tv: bool) -> Option<(&'static str, String)> {
    let search: &Regex = if tv { &TV_SOURCE } else { &FILM_SOURCE };
    let mut found = None;
    let mut at = 0;
    while let Some(c) = search.captures_at(name, at) {
        let whole = c.get(0).unwrap();
        let (group, hit) = search
            .capture_names()
            .flatten()
            .find_map(|n| c.name(n).map(|m| (n, m)))
            .unwrap();
        let rest = name[hit.end()..].to_ascii_lowercase();
        let word = hit.as_str().to_ascii_lowercase();
        // A trailing "BD" is a release group, and "DVD-Rxx" or "AMZN WEB Rip" name something else.
        let refused = word == "bd" && rest.is_empty()
            || word == "dvd" && !tv && rest.starts_with("-r")
            || group == "webdl"
                && rest.starts_with("rip")
                && ["amzn", "nf", "dp", "atvp"]
                    .iter()
                    .any(|s| word.starts_with(s));
        if refused {
            at = hit.start()
                + name[hit.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
            continue;
        }
        found = Some((group, hit.as_str().to_owned()));
        at = whole.end().max(hit.start() + 1);
    }
    // The names come from the fixed table above, so give them back with a static lifetime.
    found.map(|(group, hit)| {
        let group = [
            "bluray", "webdl", "webrip", "hdtv", "bdrip", "brrip", "dvdr", "dvd", "dsr",
            "regional", "scr", "ts", "tc", "cam", "wp", "pdtv", "sdtv", "tvrip",
        ]
        .into_iter()
        .find(|n| *n == group)
        .unwrap();
        (group, hit)
    })
}
pattern!(
    RESOLUTION,
    r"(?i)\b(?:(360p)|(480p|480i|640x480|848x480)|(540p)|(576p)|(720p|1280x720|960p)|(1080p|1920x1080|1440p|fhd|1080i|4kto1080p)|(2160p|3840x2160|4k[-_. ](?:uhd|hevc|bd|h\.?26[56])|(?:uhd|hevc|bd|h\.?26[56])[-_. ]4k))\b"
);
pattern!(ULTRA, r"(?i)\buhd\b|\[4k\]");
fn stated_resolution(name: &str) -> i64 {
    if let Some(c) = RESOLUTION.captures(name) {
        let n = (1..=7).find(|n| c.get(*n).is_some()).unwrap();
        return [360, 480, 540, 576, 720, 1080, 2160][n - 1];
    }
    if ULTRA.is_match(name) { 2160 } else { 0 }
}
pattern!(RAW, r"(?i)\braw[-_. ]?hd\b");
pattern!(MPEG2, r"\bMPEG[-_. ]?2\b");
pattern!(CODEC, r"(?i)\b(x264|h264|xvidhd|x-?vid|divx)\b");
pattern!(
    REMUX,
    r"(?i)(?:[_. \[]|\d{4}p-|\bhybrid-)(?:(?:bd|uhd)[-_. ]?)?remux\b|(?:(?:bd|uhd)[-_. ]?)?remux[_. ]\d{4}p"
);
pattern!(
    DISC_CODEC,
    r"(?i)\b(?:avc|hevc|vc[-_. ]?1|mvc|mpeg[-_. ]?2)\b"
);
pattern!(GERMAN, r"(?i)\d{4}.*?german");
pattern!(BLURAY_WORD, r"(?i)blu-?ray");
pattern!(
    DISC_REFUSED,
    r"(?i)\b(?:bdrip|720p|mkv|xvid|wmv|d3g|(?:bd)?remux|[xh][-_. ]?26[456]|german.*[dm]l)\b"
);
pattern!(DVD_WORD, r"(?i)(hd[._ -]?)?\b?dvd\b");
pattern!(DISC_SOURCE, r"(?i)\b(?:blu[-_. ]?ray|bd|hd[-_. ]?dvd)\b");
pattern!(
    DISC_FORMAT,
    r"(?i)\b(?:avc|hevc|vc[-_. ]?1|mvc|mpeg[-_. ]?2|bdmv|iso)\b"
);
pattern!(DISC_WORD, r"(?i)\b(?:(?:.*_)?complete|dis[ck]\b)");
pattern!(DISC_ANY, r"(?i)blu[-_. ]?ray|hd[-_. ]?dvd");
pattern!(
    DISC_NAME,
    r"(?i)\b(?:3d[-_. ]?bd|br[-_. ]?disk|full[-_. ]?blu[-_. ]?ray)\b|(?:bd|uhd)[-_. ]?(?:25|50|66|100|iso)"
);
fn german_disc(name: &str) -> Option<&str> {
    GERMAN.find(name).map(|m| &name[m.end()..])
}
/// An untouched disc image, which no ordinary player opens.
fn full_disc(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let plain_dvd = DVD_WORD
        .captures_iter(name)
        .any(|c| c.get(1).is_none() && word_start(name, c.get(0).unwrap().start()));
    if plain_dvd
        || DISC_REFUSED.is_match(name)
        || lower.contains("1080p") && lower.contains("hevc")
        || german_disc(name).is_some_and(|rest| DISC_CODEC.is_match(rest))
    {
        return false;
    }
    DISC_SOURCE.is_match(name) && DISC_FORMAT.is_match(name)
        || DISC_WORD.is_match(name) && DISC_ANY.is_match(name)
        || DISC_NAME.is_match(name)
}
fn word_start(name: &str, at: usize) -> bool {
    !name[..at]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_')
}
fn is_remux(name: &str, tv: bool) -> bool {
    REMUX.is_match(name)
        || !tv
            && german_disc(name)
                .is_some_and(|rest| DISC_CODEC.is_match(rest) && BLURAY_WORD.is_match(rest))
}
pattern!(
    ANIME_BLURAY,
    r"(?i)bd(?:720|1080|2160)|[-_. (\[]bd[-_. )\]]"
);
pattern!(ANIME_WEB, r"(?i)\[web\]|[\[(]web[ .]");
pattern!(WIDE_PDTV, r"(?i)hr[-_. ]ws");
pattern!(HD_TV, r"(?i)hd[-_. ]tv");
pattern!(SD_TV, r"(?i)sd[-_. ]tv");
/// What a bare file extension suggests when the name says nothing.
fn extension(name: &str, tv: bool) -> i64 {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return UNKNOWN;
    };
    if stem.is_empty() {
        return UNKNOWN;
    }
    match ext.to_ascii_lowercase().as_str() {
        "mkv" | "mk3d" if !tv => 5,
        "mkv" | "ts" | "wtv" if tv => 4,
        "ts" | "wtv" | "m4v" | "3gp" | "nsv" | "ty" | "strm" | "rm" | "rmvb" | "m3u" | "ifo"
        | "mov" | "qt" | "divx" | "xvid" | "bivx" | "nrg" | "pva" | "wmv" | "asf" | "asx"
        | "ogm" | "ogv" | "m2v" | "avi" | "bin" | "dat" | "dvr-ms" | "mpg" | "mpeg" | "mp4"
        | "avc" | "vp3" | "svq3" | "nuv" | "viv" | "dv" | "fli" | "flv" | "wpl" => 1,
        "img" | "iso" | "vob" => 2,
        "m2ts" => 6,
        _ => UNKNOWN,
    }
}
/// Quality of a name, with whether the source and the resolution were actually written in it.
fn classify(raw: &str, name: &str, tv: bool) -> (i64, bool, bool) {
    let disc = !tv && full_disc(name);
    if RAW.is_match(name) && !disc {
        return (10, true, true);
    }
    let lower = name.to_ascii_lowercase();
    let res = stated_resolution(name);
    let named = res > 0;
    let remux = is_remux(name, tv);
    let codec = CODEC
        .captures(name)
        .map(|c| c[1].to_ascii_lowercase())
        .unwrap_or_default();
    if let Some((source, _)) = last_source(name, tv) {
        let pick = |kind, fallback: i64| match res {
            720 | 1080 | 2160 => find(kind, res, false, tv),
            _ => fallback,
        };
        let id = match source {
            "bluray" => {
                if disc {
                    22
                } else if matches!(codec.as_str(), "xvid" | "x-vid" | "divx") {
                    20
                } else {
                    match res {
                        1080 | 2160 => find(Bluray, res, remux, tv),
                        720 => 6,
                        576 => 21,
                        1..=575 => 20,
                        _ if remux => 30,
                        _ => 6,
                    }
                }
            }
            "webdl" => pick(WebDl, if lower.contains("[webdl]") { 5 } else { 8 }),
            "webrip" => pick(WebRip, 12),
            "scr" => 28,
            "cam" => 25,
            "ts" => 26,
            "tc" => 27,
            "wp" => 24,
            "regional" => 29,
            "hdtv" if MPEG2.is_match(name) => 10,
            "hdtv" => pick(Tv, if lower.contains("[hdtv]") { 4 } else { 1 }),
            "bdrip" | "brrip" => match res {
                576 if !tv => 21,
                _ => pick(Bluray, 20),
            },
            "dvdr" => 23,
            "dvd" => 2,
            _ => {
                if res == 1080 {
                    9
                } else if res == 720 || WIDE_PDTV.is_match(name) {
                    4
                } else {
                    1
                }
            }
        };
        return (id, true, named);
    }
    if remux && matches!(res, 480 | 720 | 1080 | 2160) {
        let id = match res {
            480 => 20,
            720 => 6,
            _ => find(Bluray, res, true, tv),
        };
        return (id, true, true);
    }
    if ANIME_BLURAY.is_match(name) {
        let id = match res {
            1..=576 => 2,
            1080 | 2160 => find(Bluray, res, remux, tv),
            _ if remux && res != 720 => 30,
            _ => 6,
        };
        return (id, true, named);
    }
    if ANIME_WEB.is_match(name) {
        let id = match res {
            1..=576 => 8,
            1080 | 2160 => find(WebDl, res, false, tv),
            _ => 5,
        };
        return (id, true, named);
    }
    if named {
        if remux {
            return (UNKNOWN, true, true);
        }
        let hint = extension(raw, tv);
        let source = get(hint).map_or(Unknown, |q| q.source);
        let res = if res < 720 { 480 } else { res };
        let source = if source == Unknown { Tv } else { source };
        return (find(source, res, false, tv), false, true);
    }
    if codec == "x264" {
        return (1, true, false);
    }
    for (word, id) in [("bluray720p", 6), ("bluray1080p", 7), ("bluray2160p", 19)] {
        if lower.contains(word) {
            return (id, true, true);
        }
    }
    if HD_TV.is_match(name) {
        return (4, true, false);
    }
    if SD_TV.is_match(name) {
        return (1, true, false);
    }
    (extension(raw, tv), false, false)
}
pattern!(
    VERSION,
    r"(?i)\d[-._ ]?v(\d)[-._ ]|\[v(\d)\]|repack(\d)|rerip(\d)"
);
pattern!(
    TV_VERSION,
    r"(?i)\d[-._ ]?v(\d)[-._ ]|\[v(\d)\]|repack(\d)|rerip(\d)|(?:480|576|720|1080|2160)p[._ ]v(\d)"
);
pattern!(PROPER, r"(?i)\bproper\b");
pattern!(REPACK, r"(?i)\b(?:repack|rerip)\d?\b");
pattern!(REAL, r"\bREAL\b");
/// Read a release title or a file name, including its extension.
pub fn read(raw: &str, tv: bool) -> Grade {
    let clean = raw.replace('_', " ");
    let name = clean.trim();
    let (quality, source_named, resolution_named) = classify(raw.trim(), name, tv);
    let search: &Regex = if tv { &TV_VERSION } else { &VERSION };
    let stated = search
        .captures(name)
        .and_then(|c| c.iter().skip(1).flatten().next())
        .and_then(|m| m.as_str().parse::<i64>().ok());
    let repack = REPACK.is_match(name);
    let version = if repack || PROPER.is_match(name) {
        stated.map_or(2, |n| n + 1)
    } else {
        stated.unwrap_or(1)
    };
    Grade {
        quality,
        version,
        real: REAL.find_iter(raw).count() as i64,
        repack,
        source_named,
        resolution_named,
    }
}

pattern!(
    REPOST,
    r"(?i)(?:-(?:rp|1|nzbgeek|\[n-z-b\]|obfuscat(?:ed|ion)|scrambled|sample|pre|postbot|xpost|rakuv[a-z0-9]*|whiterev|buymore|asrequested|alternativetorequested|gerov|z0ids3n|chamele0n|4p|4planet|altezachen|repackpost))+$"
);
pattern!(WEBSITE, r"(?i)^(?:\[\s*)?(?:www\.)?[-a-z0-9]{1,256}\.(?:com|net|org|info|to|me|tv|cc|ws|lol)(?:\s*\]|[ -]{2,})[ -]*");
pattern!(TORRENT_SITE, r"(?i)\[(?:ettv|rartv|rarbg|cttv|publichd|eztv(?:\.\w+)?)\]$");
pattern!(LEADING_GROUP, r"^\[([^\s\]](?:[^\]]*[^\s\]])?)\]");
pattern!(ODD_GROUP, r"(?i)\b(KRaLiMaRKo|E\.N\.D|D-Z0N3|Koten_Gars|BluDragon|ZØNEHD|HQMUX|VARYG|YIFY|YTS(?:\.(?:MX|LT|AG))?|TMd|Eml HDTeam|LMain|DarQ|BEN THE MEN|TAoE|QxR|126811)\b");
pattern!(ODD_SHOW_GROUP, r"(?i)(Fight-BB|VARYG|E\.N\.D|KRaLiMaRKo|BluDragon|DarQ|KCRT|BEN[_. ]THE[_. ]MEN|TAoE|QxR|Vialle)\b");
pattern!(CLOSING_GROUP, r"(?i)[._ \[](Silence|afm72|Panda|Ghost|MONOLITH|Tigole|Joy|ImE|UTR|t3nzin|Anime Time|Project Angel|Hakata Ramen|HONE|GiLG|Vyndros|SEV|Garshasp|Kappa|Natty|RCVR|SAMPA|YOGI|r00t|EDGE2020|RZeroX|FreetheFish|Anna|Bandi|Qman|theincognito|HDO|DusIctv|DHD|CtrlHD|-ZR-|ADC|XZVN|RH|Kametsu|Celdra)[\])]");
pattern!(CLOSING_SHOW_GROUP, r"(?i)[._ \[](Joy|ImE|UTR|t3nzin|Anime Time|Project Angel|Hakata Ramen|HONE|Vyndros|SEV|Garshasp|Kappa|Natty|RCVR|SAMPA|YOGI|r00t|EDGE2020|Celdra)[\])]");
pattern!(DASHED, r"(?i)-([a-z0-9]+(?:-[a-z0-9]+)?)");
pattern!(DASHED_SHOW, r"(?i)-([a-z0-9À-ÖØ-öø-ÿ]+(?:-[a-z0-9À-ÖØ-öø-ÿ]+)?)");
pattern!(BRACKETED, r"(?i)[-._ ]\[([a-z0-9À-ÖØ-öø-ÿ]+)\]$");
pattern!(LATER_RESOLUTION, r"(?i).(?:480p|576p|720p|1080p|2160p)");
pattern!(LATER_SOURCE, r"(?i).(?:[hs]dtv|480p|576p|720p|1080p|2160p)");
pattern!(
    NOT_GROUP,
    r"(?i)(?:web-(?:dl|rip)|blu-ray|480p|576p|720p|1080p|2160p|dts-(?:hd|x|ma|es)|-(?:es|en|cat|eng|jap|ger|fra|fre|ita|hdrip)|\b\d{1,2}-bit|[ ._]\d{4}-\d{2}|-\d{2}|tmdb(?:id)?-\d+|tt\d{7,8})$"
);
pattern!(
    NOT_SHOW_GROUP,
    r"(?i)(?:[hs]dtv|web-dl|blu-ray|480p|576p|720p|1080p|2160p|dts-(?:hd|x|ma|es)|-(?:es|en|cat|ger|fra|fre|ita)|\b\d{1,2}-bit|[ ._]\d{4}-\d{2}|-\d{2})$"
);
pattern!(BAD_GROUP, r"(?i)^(?:[se]?\d+|[0-9a-f]{8})$");
pattern!(TO_EPISODE, r"(?i)^.*?[-._ ]S\d+E\d+[-._ ]");
/// The team that made a release, normally the last word after a dash. Radarr and Sonarr each know
/// other teams that write their name differently.
pub fn release_group(title: &str, tv: bool) -> Option<String> {
    let mut title = title.trim();
    if let Some((stem, ext)) = title.rsplit_once('.')
        && (extension(title, false) != UNKNOWN || matches!(ext, "webm" | "nzb" | "torrent"))
    {
        title = stem;
    }
    let film = if tv { None } else { films::read(title, false) };
    if let Some(group) = film.as_ref().and_then(|f| f.group.clone()) {
        return Some(group);
    }
    let title = WEBSITE.replace(title, "");
    let title = TORRENT_SITE.replace(&title, "").trim().to_owned();
    if let Some(c) = LEADING_GROUP.captures(&title) {
        return Some(c[1].to_owned());
    }
    let title = match &film {
        Some(film) => film.untitled(&title),
        None => title,
    };
    let title = REPOST.replace(&title, "");
    let title = if tv { TO_EPISODE.replace(&title, "") } else { title };
    let known: [&Regex; 2] = if tv { [&CLOSING_SHOW_GROUP, &ODD_SHOW_GROUP] } else { [&ODD_GROUP, &CLOSING_GROUP] };
    for search in known {
        if let Some(c) = search.captures_iter(&title).last() {
            return Some(c[1].to_owned());
        }
    }
    let (dashed, later, not): (&Regex, &Regex, &Regex) =
        if tv { (&DASHED_SHOW, &LATER_SOURCE, &NOT_SHOW_GROUP) } else { (&DASHED, &LATER_RESOLUTION, &NOT_GROUP) };
    let mut group = None;
    let mut at = 0;
    while let Some(c) = dashed.captures_at(&title, at) {
        let hit = c.get(1).unwrap();
        at = hit.end();
        // Prefer both halves of "Two-Words", then only the first.
        let first = hit.start() + hit.as_str().split('-').next().unwrap().len();
        for end in [hit.end(), first] {
            let rest = &title[end..];
            let ends_word = !rest.starts_with(|c: char| c.is_alphanumeric());
            if ends_word && !later.is_match(rest) && !not.is_match(&title[..end]) && !not.is_match(&title[..first]) {
                group = Some(title[hit.start()..end].to_owned());
                at = end;
                break;
            }
            at = first;
        }
    }
    if let Some(c) = BRACKETED.captures(&title) {
        group = Some(c[1].to_owned());
    }
    group.filter(|g| !BAD_GROUP.is_match(g))
}
/// A release name without its title, as Radarr uses it, and the IMDb and TMDB numbers in it.
pub fn film_words(title: &str) -> (String, String, i64) {
    let mut short: String = title.chars().filter(|c| !matches!(c, '<' | '>' | '?' | '*' | '|')).collect();
    if let Some(film) = films::read(title, false) {
        short = film.untitled(&short);
    }
    let imdb = IMDB.find(&short).map(|m| m.as_str().to_owned()).unwrap_or_default();
    let tmdb = TMDB.captures(&short).and_then(|c| c[1].parse().ok()).unwrap_or(0);
    (short, imdb, tmdb)
}
pattern!(IMDB, r"(?i)tt\d{7,8}");
pattern!(TMDB, r"(?i)tmdb(?:id)?-(\d+)");
/// Subtitles that are part of the picture, as the name gives them.
pub fn hardcoded(title: &str) -> Option<&str> {
    title
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter_map(|word| {
            let upper = word.to_ascii_uppercase();
            if matches!(upper.as_str(), "HC" | "SUBBED") {
                return Some("Generic Hardcoded Subs");
            }
            let kind = upper.strip_suffix("SUBS").or(upper.strip_suffix("SUB"))?;
            let soft = ["SOFT", "MULTI", "HORRIBLE"].iter().any(|s| kind.ends_with(s));
            (!kind.is_empty() && !soft).then_some(word)
        })
        .next_back()
}
pattern!(
    EDITION,
    r"(?i)^.+?\b((?:(?:recut|extended|ultimate).)?(?:(?:director.?s|collector.?s|theatrical|ultimate|extended|despecialized|\d{2,3}(?:th)?.anniversary)(?:.(?:cut|edition|version))?|(?:special|rouge|final|assembly|imperial|diamond|signature|hunter|rekall).(?:cut|edition|version))(?:.(?:extended|uncensored|remastered|unrated|uncut|open.?matte|imax|fan.?edit))?|uncensored|remastered|unrated|uncut|open.?matte|imax|fan.?edit|restored|encore|redux|[234]in1)\b"
);
pattern!(
    EDITION_LAST,
    r"(?i)\b((?:(?:recut|extended|ultimate).)?(?:(?:director.?s|collector.?s|theatrical|ultimate|extended|despecialized|\d{2,3}(?:th)?.anniversary)(?:.(?:cut|edition|version))?|(?:special|rouge|final|assembly|imperial|diamond|signature|hunter|rekall).(?:cut|edition|version))(?:.(?:extended|uncensored|remastered|unrated|uncut|open.?matte|imax|fan.?edit))?|uncensored|remastered|unrated|uncut|open.?matte|imax|fan.?edit|restored|encore|redux|[234]in1)\b.{1,3}$"
);
/// The title before an edition that ends a text, and that edition.
pub fn edition_last(text: &str) -> Option<(&str, String)> {
    let c = EDITION_LAST.captures(text)?;
    Some((&text[..c.get(0)?.start()], c[1].replace('.', " ")))
}
pub fn edition(title: &str) -> String {
    let film = films::read(title, false);
    if let Some(edition) = film.as_ref().and_then(|f| f.edition.clone()) {
        return edition;
    }
    let short = film.map(|f| f.untitled(title));
    let title = short.as_deref().unwrap_or(title);
    EDITION
        .captures(title)
        .map(|c| c[1].replace('.', " "))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_map_to_exact_qualities() {
        for (title, quality) in [
            ("Sintel 2010 1080p HDCAM x264", "CAM"),
            ("Sintel.2010.TS.x264-GRP", "TELESYNC"),
            ("Sintel.2010.HDTC.1080p-GRP", "TELECINE"),
            ("Sintel 2010 R5 XviD", "REGIONAL"),
            ("Sintel.2010.DVD9.NTSC", "DVD-R"),
            ("Sintel.2010.WORKPRINT", "WORKPRINT"),
            ("Sintel.2010.1080p.AMZN.WEB-DL.DDP5.1.H.264-GRP", "WEBDL-1080p"),
            ("Sintel.2010.2160p.WEB.x265-GRP", "WEBDL-2160p"),
            ("Sintel.2010.720p.WEBRip.x264-GRP", "WEBRip-720p"),
            ("Sintel.2010.WEB-DL.x264-GRP", "WEBDL-480p"),
            ("Sintel.2010.COMPLETE.BLURAY-GRP", "BR-DISK"),
            ("Sintel.2010.1080p.BluRay.AVC.DTS-HD.MA-GRP", "BR-DISK"),
            ("Sintel.2010.1080p.BluRay.x264-GRP", "Bluray-1080p"),
            ("Sintel.2010.UHD.BluRay.2160p.HEVC.REMUX-GRP", "Remux-2160p"),
            ("Sintel.2010.4K.UHD.BluRay.x265-GRP", "Bluray-2160p"),
            ("Sintel.2010.UHD.BluRay.x265-GRP", "Bluray-2160p"),
            ("Sintel.2010.576p.BluRay.x264-GRP", "Bluray-576p"),
            ("Sintel.2010.480p.BluRay.x264-GRP", "Bluray-480p"),
            ("Sintel.2010.DVDRip.XviD-GRP", "DVD"),
            ("Sintel.2010.HDTV.1080p.MPEG2-GRP", "Raw-HD"),
            ("Sintel.2010.1080p.mkv", "WEBDL-1080p"),
            ("Sintel.2010.mkv", "WEBDL-720p"),
            ("Sintel 2010 Remux-1080p.mkv", "Remux-1080p"),
            ("Sintel 2010 1080p", "HDTV-1080p"),
            ("Sintel 2010", "Unknown"),
            ("Sintel 2010 1080p BD", "HDTV-1080p"),
        ] {
            assert_eq!(name(read(title, false).quality, false), quality, "{title}");
        }
        for (title, quality) in [
            ("Caminandes.S01E01.1080p.HDTV.x264-GRP", "HDTV-1080p"),
            ("Caminandes.S01E01.720p.mkv", "HDTV-720p"),
            ("Caminandes.S01E01.480p.mkv", "SDTV"),
            ("Caminandes.S01E01.WS.PDTV.XviD-GRP", "SDTV"),
            ("Caminandes.S01E01.PAL.DVDRip", "DVD"),
            (
                "Caminandes S01E01 Bluray-1080p Remux.mkv",
                "Bluray-1080p Remux",
            ),
            ("[GRP] Caminandes S01E01 (BD 1080p)", "Bluray-1080p"),
            ("Caminandes.S01E01.x264-GRP", "SDTV"),
        ] {
            assert_eq!(name(read(title, true).quality, true), quality, "{title}");
        }
    }
    #[test]
    fn quality_labels_read_back() {
        for tv in [false, true] {
            for q in ALL
                .iter()
                .filter(|q| q.id != 0 && (!tv || tv_id(q.id).is_some()))
            {
                for version in [1, 2] {
                    let grade = Grade {
                        version,
                        ..Grade::of(q.id)
                    };
                    let title = if tv { "Agent S01E01" } else { "Sintel 2010" };
                    let read = read(&format!("{title} {}", grade.label(tv)), tv);
                    assert_eq!(
                        (read.quality, read.version),
                        (q.id, version),
                        "{} {tv}",
                        q.name
                    );
                }
                assert_eq!(tv_id(q.id).and_then(from_tv).unwrap_or(q.id), q.id);
            }
        }
    }
    #[test]
    fn revisions_and_groups() {
        let revision = |s: &str| {
            let g = read(s, false);
            (g.version, g.real, g.repack)
        };
        assert_eq!(revision("Sintel 2010 1080p WEB-DL"), (1, 0, false));
        assert_eq!(revision("Sintel 2010 PROPER 1080p"), (2, 0, false));
        assert_eq!(revision("Sintel 2010 REPACK2 1080p"), (3, 0, true));
        assert_eq!(revision("Sintel 2010 REAL PROPER 1080p"), (2, 1, false));
        assert_eq!(revision("[GRP] Sintel - 01 v2 [1080p]"), (2, 0, false));
        for (title, group) in [
            ("Sintel.2010.1080p.WEB-DL.x264-GRP", Some("GRP")),
            ("Sintel.2010.1080p.WEB-DL.x264-GRP.mkv", Some("GRP")),
            ("Sintel.2010.1080p.WEB-DL.x264-GRP-Obfuscated", Some("GRP")),
            ("[Sub] Sintel - 01 [1080p]", Some("Sub")),
            ("Sintel 2010 1080p WEB-DL", None),
            ("Sintel 2010 WEBDL-1080p.mkv", None),
            ("Sintel 2010 Bluray-1080p Proper", None),
            ("Sintel.2010.1080p.BluRay.DTS-HD", None),
            ("Sintel.2010.1080p.x264-1234", None),
        ] {
            assert_eq!(release_group(title, false).as_deref(), group, "{title}");
        }
        assert_eq!(edition("Sintel.2010.Directors.Cut.1080p"), "Directors Cut");
        assert_eq!(edition("Sintel 2010 1080p"), "");
    }
    #[test]
    fn the_picture_decides_the_resolution() {
        for (name, tv, seen, title, expected) in [
            ("Film.2010.1080p.WEB-DL", false, 720, "", "WEBDL-720p"),
            ("Film.2010.1080p.BluRay.REMUX", false, 2160, "", "Remux-2160p"),
            ("Film.2010.1080p", false, 1080, "Film BluRay", "Bluray-1080p"),
            ("Film.2010", false, 1080, "", "HDTV-1080p"),
            ("Film.2010.DVDRip", false, 480, "", "DVD"),
            ("Film.2010.CAM", false, 1080, "", "CAM"),
            ("Film.2010.1080p.WEB-DL", false, 0, "", "WEBDL-1080p"),
            ("Show.S01E01.720p.WEB-DL", true, 576, "", "WEBDL-480p"),
            ("Show.S01E01.1080p.WEB-DL", true, 2160, "", "WEBDL-2160p"),
            ("Show.S01E01", true, 480, "", "SDTV"),
        ] {
            let found = read(name, tv).measured(seen, title, tv);
            assert_eq!(super::name(found.quality, tv), expected, "{name} {seen}");
        }
    }
    #[test]
    fn a_file_takes_missing_details_from_its_release() {
        let file = |s: &str, release: &str| {
            name(
                read(s, false).complete(read(release, false), false).quality,
                false,
            )
        };
        assert_eq!(
            file("Sintel 2010 1080p.mkv", "Sintel 2010 1080p BluRay"),
            "Bluray-1080p"
        );
        assert_eq!(
            file("abc123.mkv", "Sintel 2010 1080p WEBRip"),
            "WEBRip-1080p"
        );
        assert_eq!(
            file("Sintel 2010 720p.mkv", "Sintel 2010 1080p BluRay"),
            "Bluray-720p"
        );
        assert_eq!(
            file("Sintel 2010 1080p WEB-DL.mkv", "Sintel 2010 1080p BluRay"),
            "WEBDL-1080p"
        );
    }
}
