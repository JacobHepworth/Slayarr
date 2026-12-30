//! The many ways trackers write dates. Everything becomes UTC seconds.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: i64 = 86400;
const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEK: [&str; 7] = ["thu", "fri", "sat", "sun", "mon", "tue", "wed"];

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
/// The form feeds use, which is how dates are stored everywhere else.
pub fn write(at: i64) -> String {
    httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(at.clamp(0, 250_000_000_000) as u64))
}
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year = y - era * 400;
    let day = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146097 + year * 365 + year / 4 - year / 100 + day - 719468
}
pub fn civil(at: i64) -> (i64, i64, i64) {
    let z = at.div_euclid(DAY) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mark {
    Year,
    ShortYear,
    Month,
    MonthName,
    Day,
    Hour,
    Minute,
    Second,
    Fraction,
    Half,
    Zone,
    ZoneName,
    Weekday,
    Is(char),
}
/// Definitions use the layouts of Go, or those of .NET.
fn marks(layout: &str) -> Vec<Mark> {
    let go = ["2006", "Jan", "15:04", "03:04", "3:04", "02/01", "01/02", "02-01", "01-02", "02.01"]
        .iter()
        .any(|s| layout.contains(s));
    let table: &[(&str, Mark)] = if go {
        &[
            ("2006", Mark::Year), ("January", Mark::MonthName), ("Jan", Mark::MonthName),
            ("Monday", Mark::Weekday), ("Mon", Mark::Weekday), ("MST", Mark::ZoneName),
            ("Z07:00", Mark::Zone), ("Z0700", Mark::Zone), ("-07:00", Mark::Zone), ("-0700", Mark::Zone), ("-07", Mark::Zone),
            (".000000", Mark::Fraction), (".000", Mark::Fraction), (".999", Mark::Fraction),
            ("01", Mark::Month), ("02", Mark::Day), ("_2", Mark::Day), ("03", Mark::Hour), ("04", Mark::Minute),
            ("05", Mark::Second), ("06", Mark::ShortYear), ("15", Mark::Hour), ("PM", Mark::Half), ("pm", Mark::Half),
            ("1", Mark::Month), ("2", Mark::Day), ("3", Mark::Hour), ("4", Mark::Minute), ("5", Mark::Second),
        ]
    } else {
        &[
            ("yyyy", Mark::Year), ("yy", Mark::ShortYear), ("MMMM", Mark::MonthName), ("MMM", Mark::MonthName),
            ("MM", Mark::Month), ("M", Mark::Month), ("dddd", Mark::Weekday), ("ddd", Mark::Weekday), ("dd", Mark::Day),
            ("d", Mark::Day), ("HH", Mark::Hour), ("H", Mark::Hour), ("hh", Mark::Hour), ("h", Mark::Hour),
            ("mm", Mark::Minute), ("m", Mark::Minute), ("ss", Mark::Second), ("s", Mark::Second), ("tt", Mark::Half),
            ("t", Mark::Half), ("zzz", Mark::Zone), ("zz", Mark::Zone), ("z", Mark::Zone), ("K", Mark::Zone),
            (".fffffff", Mark::Fraction), (".ffffff", Mark::Fraction), (".fff", Mark::Fraction), (".ff", Mark::Fraction), (".f", Mark::Fraction),
        ]
    };
    let mut out = vec![];
    let mut rest = layout;
    while let Some(c) = rest.chars().next() {
        if !go && matches!(c, '\'' | '"')
            && let Some(end) = rest[1..].find(c)
        {
            out.extend(rest[1..=end].chars().map(Mark::Is));
            rest = &rest[end + 2..];
            continue;
        }
        if !go && c == '\\' {
            rest = &rest[1..];
            if let Some(next) = rest.chars().next() {
                out.push(Mark::Is(next));
                rest = &rest[next.len_utf8()..];
            }
            continue;
        }
        if let Some((text, mark)) = table.iter().find(|(text, _)| rest.starts_with(text)) {
            out.push(*mark);
            rest = &rest[text.len()..];
        } else {
            out.push(Mark::Is(c));
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}
/// Takes up to `most` digits.
fn digits(s: &mut &str, most: usize) -> Option<i64> {
    let n = s.bytes().take(most).take_while(u8::is_ascii_digit).count();
    let v = s.get(..n)?.parse().ok()?;
    *s = &s[n..];
    Some(v)
}
fn letters<'a>(s: &mut &'a str) -> &'a str {
    let n = s.find(|c: char| !c.is_alphabetic()).unwrap_or(s.len());
    let (word, rest) = s.split_at(n);
    *s = rest;
    word
}
fn zone(s: &mut &str) -> Option<i64> {
    let sign = match s.chars().next()? {
        '+' => 1,
        '-' => -1,
        c if c.is_alphabetic() => {
            letters(s);
            return Some(0);
        }
        _ => return None,
    };
    *s = &s[1..];
    let hours = digits(s, 2)?;
    *s = s.strip_prefix(':').unwrap_or(s);
    Some(sign * (hours * 3600 + digits(s, 2).unwrap_or(0) * 60))
}
pub fn by_layout(value: &str, layout: &str) -> Option<i64> {
    let today = civil(now());
    let (mut year, mut month, mut day) = (None, None, None);
    let (mut clock, mut offset, mut half) = ([0; 3], 0, None);
    let mut s = value.trim();
    for mark in marks(layout.trim()) {
        if mark != Mark::Is(' ') {
            s = s.trim_start();
        }
        match mark {
            Mark::Year => year = Some(digits(&mut s, 4)?),
            Mark::ShortYear => year = Some(2000 + digits(&mut s, 2)?),
            Mark::Month => month = Some(digits(&mut s, 2)?),
            Mark::MonthName => {
                let word = letters(&mut s).to_lowercase();
                s = s.strip_prefix('.').unwrap_or(s);
                month = Some(MONTHS.iter().position(|m| word.starts_with(m))? as i64 + 1);
            }
            Mark::Day => day = Some(digits(&mut s, 2)?),
            Mark::Hour => clock[0] = digits(&mut s, 2)?,
            Mark::Minute => clock[1] = digits(&mut s, 2)?,
            Mark::Second => clock[2] = digits(&mut s, 2)?,
            Mark::Fraction => {
                if let Some(rest) = s.strip_prefix('.') {
                    s = rest.trim_start_matches(|c: char| c.is_ascii_digit());
                }
            }
            Mark::Half => half = Some(letters(&mut s).to_lowercase().starts_with('p')),
            Mark::Zone => offset = zone(&mut s)?,
            Mark::ZoneName | Mark::Weekday => {
                letters(&mut s);
            }
            Mark::Is(' ') => s = s.trim_start(),
            Mark::Is(c) => s = s.strip_prefix(c)?,
        }
    }
    match half {
        Some(true) if clock[0] < 12 => clock[0] += 12,
        Some(false) if clock[0] == 12 => clock[0] = 0,
        _ => (),
    }
    let dated = month.is_some() || day.is_some();
    let (m, d) = if dated || year.is_some() { (month.unwrap_or(1), day.unwrap_or(1)) } else { (today.1, today.2) };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || clock[0] > 24 || clock[1] > 59 || clock[2] > 60 {
        return None;
    }
    let at = |y| days(y, m, d) * DAY + clock[0] * 3600 + clock[1] * 60 + clock[2] - offset;
    Some(match year {
        Some(y) => at(y),
        // A date without a year is the most recent one.
        None if at(today.0) > now() + DAY => at(today.0 - 1),
        None => at(today.0),
    })
}
/// "2 hours 5 minutes ago"
fn ago(s: &str) -> Option<i64> {
    let s = s.to_lowercase();
    if s.contains("now") {
        return Some(now());
    }
    let mut total = 0.;
    let mut found = false;
    let unit = regex::Regex::new(r"(\d+(?:[.,]\d+)?|\ban?\b)\s*([a-z]+)").ok()?;
    for c in unit.captures_iter(&s) {
        let n = if c[1].starts_with('a') { 1. } else { c[1].replace(',', ".").parse::<f64>().ok()? };
        let seconds = match &c[2] {
            u if u.starts_with("mo") => 30.4368 * DAY as f64,
            u if u.starts_with("sec") || u == "s" => 1.,
            u if u.starts_with("min") || u == "m" => 60.,
            u if u.starts_with('h') => 3600.,
            u if u.starts_with('d') => DAY as f64,
            u if u.starts_with('w') => 7. * DAY as f64,
            u if u.starts_with('y') => 365. * DAY as f64,
            _ => continue,
        };
        found = true;
        total += n * seconds;
    }
    found.then(|| now() - total as i64)
}
pub fn time_ago(s: &str) -> Option<i64> {
    ago(s)
}
/// Time of day in "today at 14:05" or "yesterday, 2:05 pm".
fn hour(s: &str) -> i64 {
    let Ok(re) = regex::Regex::new(r"(?i)(\d{1,2}):(\d{2})(?::(\d{2}))?\s*(am|pm)?") else { return 0 };
    let Some(c) = re.captures(s) else { return 0 };
    let n = |i| c.get(i).and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
    let mut h = n(1);
    match c.get(4).map(|m| m.as_str().to_lowercase()).as_deref() {
        Some("pm") if h < 12 => h += 12,
        Some("am") if h == 12 => h = 0,
        _ => (),
    }
    h * 3600 + n(2) * 60 + n(3)
}
pub fn any(value: &str) -> Option<i64> {
    let s = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        return None;
    }
    if s.len() >= 9 && s.bytes().all(|b| b.is_ascii_digit()) {
        let n = s.parse::<i64>().ok()?;
        return Some(if n > 100_000_000_000 { n / 1000 } else { n });
    }
    let low = s.to_lowercase();
    let midnight = now().div_euclid(DAY) * DAY;
    if low == "now" || low.contains("just now") || low.contains("ago") {
        return ago(&low);
    }
    for (word, back) in [("today", 0), ("yesterday", 1), ("tomorrow", -1)] {
        if low.contains(word) {
            return Some(midnight - back * DAY + hour(&low));
        }
    }
    for layout in [
        "yyyy-MM-dd'T'HH:mm:ss.fffzzz", "yyyy-MM-dd'T'HH:mm:ss.fff", "yyyy-MM-dd'T'HH:mm:sszzz", "yyyy-MM-dd'T'HH:mm:ss",
        "yyyy-MM-dd HH:mm:ss zzz", "yyyy-MM-dd HH:mm:ss", "yyyy-MM-dd HH:mm", "yyyy-MM-dd", "yyyy/MM/dd HH:mm:ss",
        "yyyy/MM/dd HH:mm", "yyyy/MM/dd", "ddd, dd MMM yyyy HH:mm:ss zzz", "ddd, dd MMM yyyy HH:mm:ss", "ddd, dd MMM yyyy HH:mm zzz",
        "dd MMM yyyy HH:mm:ss", "dd MMM yyyy HH:mm", "dd MMM yyyy", "MMM dd yyyy, HH:mm", "MMM dd yyyy HH:mm:ss",
        "MMM dd yyyy HH:mm", "MMM dd, yyyy, h:mm tt", "MMM dd, yyyy HH:mm", "MMM dd, yyyy", "MMM dd yyyy", "dd.MM.yyyy HH:mm",
        "dd.MM.yyyy", "dd-MM-yyyy HH:mm", "dd-MM-yyyy", "MM/dd/yyyy HH:mm:ss", "MM/dd/yyyy HH:mm", "MM/dd/yyyy",
        "dd/MM/yyyy HH:mm", "dd/MM/yyyy", "MM-dd HH:mm", "MMM dd HH:mm", "MMM dd",
    ] {
        if let Some(at) = by_layout(&s, layout) {
            return Some(at);
        }
    }
    if let Some(day) = WEEK.iter().position(|d| low.starts_with(d)) {
        let back = (now().div_euclid(DAY).rem_euclid(7) - day as i64).rem_euclid(7);
        return Some(midnight - back * DAY + hour(&low));
    }
    ago(&low)
}
