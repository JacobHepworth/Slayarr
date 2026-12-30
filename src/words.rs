//! The languages of the web page and the localization API. A phrase is its own key: the English text.
use super::*;
use std::sync::LazyLock;

/// Tag, own name, and the number of the language in Radarr and in Sonarr. Zero means it isn't there.
/// Those with a dictionary come first and can be chosen on the web page.
const LOCALES: [(&str, &str, i64, i64); 60] = [
    ("en", "English", 1, 1), ("fr", "Français", 2, 2), ("es", "Español", 3, 3), ("de", "Deutsch", 4, 4), ("ar", "العربية", 31, 26), ("bg", "Български", 29, 28),
    ("bn", "বাংলা", 34, 0), ("bs", "Bosanski", 41, 41), ("ca", "Català", 38, 38), ("cs", "Čeština", 25, 25), ("da", "Dansk", 6, 6), ("el", "Ελληνικά", 20, 20),
    ("es-MX", "Español (Latinoamérica)", 37, 34), ("et", "Eesti", 42, 42), ("fa", "فارسی", 33, 37), ("fi", "Suomi", 16, 16), ("he", "עברית", 23, 23), ("hi", "हिन्दी", 26, 27),
    ("hr", "Hrvatski", 39, 39), ("hu", "Magyar", 22, 22), ("id", "Bahasa Indonesia", 44, 44), ("is", "Íslenska", 9, 9), ("it", "Italiano", 5, 5), ("ja", "日本語", 8, 8),
    ("ko", "한국어", 21, 21), ("lt", "Lietuvių", 24, 24), ("lv", "Latviešu", 36, 36), ("nb", "Norsk bokmål", 15, 15), ("nl", "Nederlands", 7, 7), ("pl", "Polski", 12, 12),
    ("pt", "Português", 18, 18), ("pt-BR", "Português (Brasil)", 30, 33), ("ro", "Română", 27, 35), ("ru", "Русский", 11, 11), ("sk", "Slovenčina", 35, 31), ("sr", "Српски", 40, 40),
    ("sv", "Svenska", 14, 14), ("ta", "தமிழ்", 43, 43), ("th", "ไทย", 28, 32), ("tr", "Türkçe", 17, 17), ("uk", "Українська", 32, 30), ("vi", "Tiếng Việt", 13, 13),
    ("zh-CN", "简体中文", 10, 10),
    ("nl-BE", "Vlaams", 19, 19), ("te", "తెలుగు", 45, 0), ("mk", "Македонски", 46, 45), ("sl", "Slovenščina", 47, 46), ("ml", "മലയാളം", 48, 29), ("kn", "ಕನ್ನಡ", 49, 0),
    ("sq", "Shqip", 50, 0), ("af", "Afrikaans", 51, 0), ("mr", "मराठी", 52, 0), ("tl", "Tagalog", 53, 0), ("ur", "اردو", 54, 50), ("rm", "Rumantsch", 55, 51),
    ("mn", "Монгол", 56, 0), ("ka", "ქართული", 57, 52), ("ga", "Gaeilge", 58, 53), ("az", "Azərbaycanca", 0, 47), ("uz", "Oʻzbekcha", 0, 48),
];
const MALAY: (&str, &str, i64, i64) = ("ms", "Bahasa Melayu", 0, 49);
const SHOWN: usize = 43;
const FULL: [(&str, &str); 12] = [
    ("fr", include_str!("words/fr.json")),
    ("es", include_str!("words/es.json")),
    ("de", include_str!("words/de.json")),
    ("nl", include_str!("words/nl.json")),
    ("ru", include_str!("words/ru.json")),
    ("pl", include_str!("words/pl.json")),
    ("ko", include_str!("words/ko.json")),
    ("hu", include_str!("words/hu.json")),
    ("pt-BR", include_str!("words/pt-BR.json")),
    ("sk", include_str!("words/sk.json")),
    ("ca", include_str!("words/ca.json")),
    ("it", include_str!("words/it.json")),
];
type Words = serde_json::Map<String, Value>;
/// The common words of languages without a complete dictionary, by tag.
static COMMON: LazyLock<Words> = LazyLock::new(|| serde_json::from_str(include_str!("words/common.json")).unwrap_or_default());

fn all() -> impl Iterator<Item = &'static (&'static str, &'static str, i64, i64)> {
    LOCALES.iter().chain([&MALAY])
}
pub fn choices() -> Value {
    LOCALES[..SHOWN].iter().map(|l| json!({"name":l.1,"value":l.0})).collect()
}
pub fn locale(db: &Connection) -> Result<&'static str> {
    let key = catalog::option(db, "locale")?;
    Ok(all().find(|l| l.0 == key).map_or("en", |l| l.0))
}
/// The number that Radarr or Sonarr gives the chosen language, or English where it doesn't have it.
pub fn number(locale: &str, tv: bool) -> i64 {
    all().find(|l| l.0 == locale).map(|l| if tv { l.3 } else { l.2 }).filter(|n| *n > 0).unwrap_or(1)
}
/// The language meant by a tag, or by a number of one of the applications.
pub fn chosen(value: &Value, tv: bool) -> Option<&'static str> {
    all().find(|l| value == l.0 || value.as_i64().is_some_and(|n| n > 0 && n == if tv { l.3 } else { l.2 })).map(|l| l.0)
}
/// The language as upstream names it, with the country where its table has one.
pub fn identifier(locale: &str, tv: bool) -> &str {
    match locale {
        "fr" => "fr-FR",
        "de" => "de-DE",
        "pt" => "pt-PT",
        "nl-BE" => "nl",
        "th" if tv => "th-TH",
        "nb" => if tv { "nb-NO" } else { "no" },
        other => other,
    }
}
/// Only the phrases that differ from English.
pub fn dictionary(locale: &str) -> Words {
    let mut out = match locale.split_once('-') {
        Some((base, _)) if base != "zh" => dictionary(base),
        _ => Words::new(),
    };
    if let Some((_, text)) = FULL.iter().find(|f| f.0 == locale) {
        out.extend(serde_json::from_str::<Words>(text).unwrap_or_default());
    } else if let Some(Value::Object(words)) = COMMON.get(locale) {
        out.extend(words.clone());
    }
    out
}
/// Every phrase, in English where there is no translation.
pub fn strings(locale: &str) -> Words {
    let english: Vec<String> = serde_json::from_str(include_str!("words/en.json")).unwrap_or_default();
    let mut out: Words = english.into_iter().map(|k| (k.clone(), k.into())).collect();
    out.extend(dictionary(locale));
    out
}
