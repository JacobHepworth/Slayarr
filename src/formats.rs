//! Custom format conditions. Conditions of one type are alternatives, every type must be met, and a
//! required condition must always be met. This is the same rule for releases, files and history.
use super::*;
use grade::Grade;
use regex::Regex;
use rusqlite::OptionalExtension;

/// Whose conditions and numbers are meant: those of one app, or all of them for the web page.
#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Radarr,
    Sonarr,
    Page,
}
impl From<bool> for View {
    fn from(tv: bool) -> Self {
        if tv { Self::Sonarr } else { Self::Radarr }
    }
}
/// What a condition can look at.
pub struct Subject {
    pub tv: bool,
    /// The release name. For films the title itself is hidden, so that a pattern cannot match it.
    title: String,
    file: Option<String>,
    pub grade: Grade,
    pub bytes: u64,
    languages: Vec<i64>,
    /// The whole name this was read from.
    release: String,
    /// Language the title was made in, when TMDB has supplied it.
    original: Option<i64>,
    flags: u64,
    group: Option<String>,
    edition: String,
    year: i64,
    release_type: i64,
    /// Whether its indexer named the languages, which then have nothing to do with its name.
    stated: bool,
}
fn year(title: &str) -> i64 {
    title
        .rsplit(' ')
        .next()
        .filter(|y| y.len() == 4)
        .and_then(|y| y.parse().ok())
        .filter(|y| (1850..2100).contains(y))
        .unwrap_or(0)
}
pub fn simplified(name: &str, tv: bool) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | '?' | '*' | '|'))
        .collect();
    if tv {
        return clean;
    }
    static TITLE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^(.+?)[-_. (\[]+(?:18|19|20)\d{2}(?:[-_. )\]]|$)").unwrap()
    });
    match TITLE.captures(&clean).and_then(|c| c.get(1)) {
        Some(m) => {
            let hidden = if m.as_str().contains('.') {
                "A.Movie"
            } else {
                "A Movie"
            };
            format!("{hidden}{}", &clean[m.end()..])
        }
        None => clean,
    }
}
fn release_type(name: &str, tv: bool) -> i64 {
    if !tv {
        return 0;
    }
    // Unknown, single episode, several episodes, one season or several seasons.
    episode::read(name).map_or(0, |info| info.kind().0)
}
impl Subject {
    /// For the database, and back again.
    pub fn pack(&self) -> Value {
        let g = &self.grade;
        json!([self.tv, self.title, self.file, [g.quality, g.version, g.real, g.repack, g.source_named, g.resolution_named], self.bytes,
            self.languages, self.release, self.original, self.flags, self.group, self.edition, self.year, self.release_type])
    }
    pub fn unpack(v: &Value) -> Option<Self> {
        let v = v.as_array().filter(|v| v.len() == 13)?;
        let g = v[3].as_array().filter(|g| g.len() == 6)?;
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let perhaps = |v: &Value| if v.is_null() { Some(None) } else { v.as_str().map(|s| Some(s.to_owned())) };
        Some(Self {
            tv: v[0].as_bool()?,
            title: text(&v[1])?,
            file: perhaps(&v[2])?,
            grade: Grade { quality: g[0].as_i64()?, version: g[1].as_i64()?, real: g[2].as_i64()?, repack: g[3].as_bool()?, source_named: g[4].as_bool()?, resolution_named: g[5].as_bool()? },
            bytes: v[4].as_u64()?,
            languages: v[5].as_array()?.iter().map(Value::as_i64).collect::<Option<_>>()?,
            release: text(&v[6])?,
            original: v[7].as_i64(),
            flags: v[8].as_u64()?,
            group: perhaps(&v[9])?,
            edition: text(&v[10])?,
            year: v[11].as_i64()?,
            release_type: v[12].as_i64()?,
            stated: false,
        })
    }
    /// The name it was read from.
    pub fn name(&self) -> &str {
        &self.release
    }
    pub fn release(title: &str, tv: bool, grade: Grade, bytes: u64, flags: &str) -> Self {
        let parsed = library::parse(title).1;
        Self {
            tv,
            title: simplified(title, tv),
            file: None,
            grade,
            bytes,
            languages: languages::read(title, tv),
            release: title.to_owned(),
            original: None,
            flags: profiles::flag_bits(flags),
            group: grade::release_group(title, tv),
            edition: grade::edition(title),
            year: year(&parsed),
            release_type: release_type(title, tv),
            stated: false,
        }
    }
    /// The languages of an indexer's answer.
    pub fn speaking(mut self, item: &Value) -> Self {
        self.languages = languages::heard(item, self.tv);
        self.stated = item["stated"].as_array().is_some_and(|l| !l.is_empty());
        self
    }
    /// Fill in what the library knows about the title.
    pub fn for_title(mut self, db: &Connection, mid: i64) -> Result<Self> {
        let row = db.prepare_cached("SELECT m.title,json_extract(t.body,'$.language') FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' LEFT JOIN shows s ON s.series=d.series LEFT JOIN metadata t ON t.tmdb=coalesce(s.tmdb,d.external_id) AND t.kind=iif(d.series IS NULL,'movie','series') WHERE m.id=?")?.query_row([mid],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?))).optional()?;
        if let Some((title, language)) = row {
            if self.year == 0 {
                self.year = year(&title);
            }
            self.original = language.and_then(|code| languages::of_code(&code));
        }
        let mut names = vec![];
        if self.tv && !self.stated && self.languages != [languages::UNKNOWN] {
            let info = episode::read(&self.release).unwrap_or_default();
            names = db
                .prepare_cached("SELECT o.subtitle FROM details d JOIN details o ON o.series=d.series AND o.season=d.season AND (o.media_id=d.media_id OR o.episode IN (SELECT value FROM json_each(?2))) WHERE d.media_id=?1 AND o.subtitle<>''")?
                .query_map(params![mid, json!(info.episodes).to_string()], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
        }
        self.languages = languages::settled(std::mem::take(&mut self.languages), self.original, &self.release, &names);
        Ok(self)
    }
    /// What a person said about a release when they grabbed it outranks its name.
    pub fn as_grabbed(mut self, db: &Connection, job: i64) -> Result<Self> {
        let said: Option<String> = db.prepare_cached("SELECT body FROM job_languages WHERE job=?")?.query_row([job], |r| r.get(0)).optional()?;
        if let Some(said) = said {
            self.languages = serde_json::from_str(&said)?;
        }
        Ok(self)
    }
    /// What a person says about a file outranks its name.
    pub fn choose(&mut self, group: Option<&str>, languages: &Value, flags: u64, release_type: Option<&str>) {
        self.group = group.map(str::to_owned);
        self.languages = languages.as_array().into_iter().flatten().filter_map(|l| l["id"].as_i64()).collect();
        self.flags = flags;
        if self.tv {
            const TYPES: [&str; 5] = ["unknown", "singleEpisode", "multiEpisode", "seasonPack", "multiSeasonPack"];
            self.release_type = TYPES.iter().position(|t| Some(*t) == release_type).unwrap_or(0) as i64;
        }
    }
    pub fn languages(&self) -> &[i64] {
        &self.languages
    }
    /// What the title was made in. As upstream, English is assumed until that is known.
    pub fn original(&self) -> i64 {
        self.original.unwrap_or(languages::ENGLISH)
    }
    pub fn group(&self) -> Option<&str> {
        self.group.as_deref()
    }
    /// A file already in the library, judged by the release name it came from when that is known.
    pub fn file(db: &Connection, mid: i64, path: &str, quality: i64, tv: bool) -> Result<Self> {
        let name = quality::release_name(db, path)?;
        let grade = quality::file_grade(db, path, quality, tv)?;
        let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
        let mut out = Self::release(&name, tv, grade, bytes, "").for_title(db, mid)?;
        // Upstream compares a stored file by its whole name, without hiding the title.
        out.title = name;
        out.file = path.rsplit(['/', '\\']).next().map(str::to_owned);
        if let Some(info) = probe::known(db, path)? {
            let spoken = probe::languages(&info);
            if !spoken.is_empty() {
                out.languages = spoken;
            }
        }
        if let Some(v) = quality::attributes(db, path)? {
            if let Some(list) = v["languages"].as_array() {
                out.languages = list.iter().filter_map(|l| l["id"].as_i64()).collect();
            }
            if let Some(group) = v["releaseGroup"].as_str() {
                out.group = Some(group.to_owned());
            }
            if let Some(edition) = v["edition"].as_str() {
                out.edition = edition.to_owned();
            }
            out.flags = v["indexerFlags"].as_u64().unwrap_or(0);
        }
        Ok(out)
    }
}
enum Test {
    Title(Regex),
    Edition(Regex),
    Group(Regex),
    Language { id: i64, except: bool },
    Flag(u64),
    Source(i64),
    Resolution(i64),
    Modifier(i64),
    Size(f64, f64),
    Year(i64, i64),
    ReleaseType(i64),
}
pub struct Condition {
    test: Test,
    negate: bool,
    required: bool,
}
impl Condition {
    fn met(&self, s: &Subject) -> bool {
        let hit = match &self.test {
            Test::Title(r) => {
                r.is_match(&s.title) || s.file.as_deref().is_some_and(|f| r.is_match(f))
            }
            Test::Edition(r) => !s.edition.is_empty() && r.is_match(&s.edition),
            Test::Group(r) => s.group.as_deref().is_some_and(|g| r.is_match(g)),
            Test::Language { id, except } => {
                let wanted = if *id == ORIGINAL {
                    s.original.unwrap_or(ORIGINAL)
                } else {
                    *id
                };
                if *except {
                    s.languages.iter().any(|l| *l != wanted)
                } else {
                    s.languages.contains(&wanted)
                }
            }
            Test::Flag(n) => s.flags & n == *n,
            Test::Source(n) => grade::source_number(s.grade.quality, s.tv) == *n,
            Test::Resolution(n) => grade::resolution(s.grade.quality, s.tv) == *n,
            Test::Modifier(n) => {
                grade::get(s.grade.quality).map_or(0, |q| q.modifier as i64) == *n
            }
            Test::Size(min, max) => {
                let gb = s.bytes as f64 / 1073741824.;
                gb > *min && gb <= *max
            }
            Test::Year(min, max) => (*min..=*max).contains(&s.year),
            Test::ReleaseType(n) => s.release_type == *n,
        };
        hit != self.negate
    }
}
pub fn matches(conditions: &[Condition], subject: &Subject) -> bool {
    let kind = |c: &Condition| std::mem::discriminant(&c.test);
    conditions.iter().all(|c| {
        let mut any = false;
        for other in conditions.iter().filter(|o| kind(o) == kind(c)) {
            let met = other.met(subject);
            if other.required && !met {
                return false;
            }
            any |= met;
        }
        any
    })
}

const ORIGINAL: i64 = -2;
const RESOLUTIONS: [i64; 8] = [0, 360, 480, 540, 576, 720, 1080, 2160];
const FILM_SOURCES: [&str; 10] = [
    "UNKNOWN",
    "CAM",
    "TELESYNC",
    "TELECINE",
    "WORKPRINT",
    "DVD",
    "TV",
    "WEBDL",
    "WEBRIP",
    "BLURAY",
];
const SERIES_SOURCES: [&str; 8] = [
    "Unknown",
    "Television",
    "TelevisionRaw",
    "Web",
    "WebRip",
    "DVD",
    "Bluray",
    "BlurayRaw",
];
const MODIFIERS: [&str; 6] = ["NONE", "REGIONAL", "SCREENER", "RAWHD", "BRDISK", "REMUX"];
const RELEASE_TYPES: [&str; 5] = [
    "Unknown",
    "SingleEpisode",
    "MultiEpisode",
    "SeasonPack",
    "MultiSeasonPack",
];
/// Implementation, name shown to people, and whether Radarr and Sonarr offer it.
const KINDS: [(&str, &str, bool, bool); 11] = [
    ("ReleaseTitleSpecification", "Release Title", true, true),
    ("EditionSpecification", "Edition", true, false),
    ("LanguageSpecification", "Language", true, true),
    ("IndexerFlagSpecification", "Indexer Flag", true, true),
    ("SourceSpecification", "Source", true, true),
    ("ResolutionSpecification", "Resolution", true, true),
    (
        "QualityModifierSpecification",
        "Quality Modifier",
        true,
        false,
    ),
    ("SizeSpecification", "Size", true, true),
    ("ReleaseGroupSpecification", "Release Group", true, true),
    ("YearSpecification", "Year", true, false),
    ("ReleaseTypeSpecification", "Release Type", false, true),
];
fn choices(kind: &str, view: View) -> Vec<(i64, String)> {
    let numbered = |names: &[&str]| {
        names
            .iter()
            .enumerate()
            .map(|(n, s)| (n as i64, (*s).to_owned()))
            .collect::<Vec<_>>()
    };
    match kind {
        "LanguageSpecification" => {
            let mut out = vec![(ORIGINAL, "Original".to_owned())];
            out.push((languages::UNKNOWN, "Unknown".to_owned()));
            out.extend(languages::names());
            out
        }
        "IndexerFlagSpecification" if view == View::Page => profiles::page_flags(),
        "IndexerFlagSpecification" => profiles::app_flags(view == View::Sonarr)
            .into_iter()
            .map(|(id, name)| (id as i64, name.replace('_', " ")))
            .collect(),
        "SourceSpecification" if view == View::Sonarr => numbered(&SERIES_SOURCES),
        // One number means different sources in the two apps, and the condition counts in both.
        "SourceSpecification" if view == View::Page => numbered(&FILM_SOURCES)
            .into_iter()
            .map(|(n, film)| match SERIES_SOURCES.get(n as usize) {
                _ if n == 0 => (n, "Unknown".to_owned()),
                Some(series) => (n, format!("{film} for movies, {series} for series")),
                None => (n, format!("{film} (movies)")),
            })
            .collect(),
        "SourceSpecification" => numbered(&FILM_SOURCES),
        "ResolutionSpecification" => RESOLUTIONS
            .iter()
            .map(|n| {
                (
                    *n,
                    if *n == 0 {
                        "Unknown".to_owned()
                    } else {
                        format!("R{n}p")
                    },
                )
            })
            .collect(),
        "QualityModifierSpecification" => numbered(&MODIFIERS),
        "ReleaseTypeSpecification" => numbered(&RELEASE_TYPES),
        _ => vec![],
    }
}
/// The form fields of a condition, filled with `values`.
fn fields(kind: &str, view: View, values: &Value) -> Vec<Value> {
    let field = |order: i64, name: &str, label: &str, form: &str, default: Value| {
        let value = values.get(name).filter(|v| !v.is_null()).cloned();
        json!({"order":order,"name":name,"label":label,"value":value.unwrap_or(default),"type":form,"advanced":false,"privacy":"normal","isFloat":false})
    };
    match kind {
        "SizeSpecification" => ["min", "max"]
            .into_iter()
            .enumerate()
            .map(|(n, name)| {
                let label = if n == 0 {
                    "Minimum Size"
                } else {
                    "Maximum Size"
                };
                let mut f = field(n as i64, name, label, "number", json!(0));
                f["unit"] = json!("GB");
                f["isFloat"] = json!(true);
                f
            })
            .collect(),
        "YearSpecification" => vec![
            field(0, "min", "Minimum Year", "number", json!(0)),
            field(1, "max", "Maximum Year", "number", json!(0)),
        ],
        "ReleaseTitleSpecification" | "EditionSpecification" | "ReleaseGroupSpecification" => {
            vec![field(
                0,
                "value",
                "Regular Expression",
                "textbox",
                Value::Null,
            )]
        }
        _ => {
            let label = KINDS
                .iter()
                .find(|k| k.0 == kind)
                .map_or("Value", |k| match k.0 {
                    "IndexerFlagSpecification" => "Flag",
                    _ => k.1,
                });
            let mut select = field(0, "value", label, "select", json!(0));
            select["selectOptions"] = choices(kind, view)
                .into_iter()
                .enumerate()
                .map(|(n, (value, name))| json!({"value":value,"name":name,"order":n,"hint":"","dividerAfter":false}))
                .collect();
            let mut out = vec![select];
            if kind == "LanguageSpecification" {
                out.push(field(
                    1,
                    "exceptLanguage",
                    "Except Language",
                    "checkbox",
                    json!(false),
                ));
            }
            out
        }
    }
}
fn show(body: &Value, view: View) -> Value {
    let kind = body["implementation"].as_str().unwrap_or_default();
    let mut values = body["values"].clone();
    if let Some(stored) = values["value"].as_u64().filter(|_| kind == "IndexerFlagSpecification" && view != View::Page) {
        values["value"] = json!(profiles::flags_for_app(stored, view == View::Sonarr));
    }
    let label = KINDS.iter().find(|k| k.0 == kind).map_or(kind.to_owned(), |k| match (k.2, k.3) {
        (true, false) if view == View::Page => format!("{} (movies)", k.1),
        (false, true) if view == View::Page => format!("{} (series)", k.1),
        _ => k.1.to_owned(),
    });
    json!({"name":body["name"],"implementation":kind,"implementationName":label,"infoLink":"","negate":body["negate"]==true,"required":body["required"]==true,"fields":fields(kind,view,&values)})
}
pub fn schema(view: impl Into<View>) -> Value {
    let view = view.into();
    KINDS
        .iter()
        .filter(|k| view == View::Page || if view == View::Sonarr { k.3 } else { k.2 })
        .map(|k| {
            let mut v = show(
                &json!({"implementation":k.0,"name":"","values":{}}),
                view,
            );
            v["presets"] = json!([]);
            v
        })
        .collect()
}
/// Check a submitted condition and reduce it to what is stored.
fn read(v: &Value, view: View) -> Result<Value> {
    let kind = v["implementation"].as_str().unwrap_or_default();
    ensure!(
        KINDS.iter().any(|k| k.0 == kind),
        "Unknown condition {kind}"
    );
    let name = v["name"].as_str().unwrap_or_default().trim();
    ensure!(
        !name.is_empty(),
        "Condition name(s) cannot be empty or consist of only spaces"
    );
    let mut values = serde_json::Map::new();
    let list = v["fields"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    for f in list {
        if let Some(name) = f["name"]
            .as_str()
            .filter(|n| matches!(*n, "value" | "exceptLanguage" | "min" | "max"))
        {
            values.insert(name.to_owned(), f["value"].clone());
        }
    }
    // Radarr and Sonarr number their flags differently.
    if kind == "IndexerFlagSpecification" {
        let n = number(&values["value"]);
        ensure!(choices(kind, view).iter().any(|c| c.0 == n), "Invalid indexer flag condition value: {n}");
        values.insert("value".into(), json!(if view == View::Page { n as u64 } else { profiles::flags_from_app(n as u64, view == View::Sonarr) }));
    }
    let body = json!({"name":name,"implementation":kind,"negate":v["negate"]==true,"required":v["required"]==true,"values":values});
    condition(&body)?;
    Ok(body)
}
fn number(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0)
}
pub fn condition(body: &Value) -> Result<Condition> {
    let kind = body["implementation"].as_str().unwrap_or_default();
    let values = &body["values"];
    let pattern = || -> Result<Regex> {
        let text = values["value"].as_str().unwrap_or_default();
        ensure!(!text.trim().is_empty(), "Regex Pattern must not be empty");
        policy::compile(text)
    };
    // Sonarr has no modifiers and other source numbers, but a list of allowed numbers covers both.
    let chosen = |what: &str| -> Result<i64> {
        let n = number(&values["value"]);
        ensure!(
            choices(kind, View::Radarr).iter().any(|c| c.0 == n),
            "Invalid {what} condition value: {n}"
        );
        Ok(n)
    };
    let test = match kind {
        "ReleaseTitleSpecification" => Test::Title(pattern()?),
        "EditionSpecification" => Test::Edition(pattern()?),
        "ReleaseGroupSpecification" => Test::Group(pattern()?),
        "LanguageSpecification" => Test::Language {
            id: chosen("Language")?,
            except: values["exceptLanguage"] == true,
        },
        "IndexerFlagSpecification" => Test::Flag(number(&values["value"]) as u64),
        "SourceSpecification" => Test::Source(chosen("source")?),
        "ResolutionSpecification" => Test::Resolution(chosen("resolution")?),
        "QualityModifierSpecification" => Test::Modifier(chosen("quality modifier")?),
        "ReleaseTypeSpecification" => Test::ReleaseType(chosen("release type")?),
        "SizeSpecification" => {
            let (min, max) = (
                values["min"].as_f64().unwrap_or(0.),
                values["max"].as_f64().unwrap_or(0.),
            );
            ensure!(min >= 0., "'Min' must be greater than or equal to '0'.");
            ensure!(max > min, "'Max' must be greater than '{min}'.");
            Test::Size(min, max)
        }
        "YearSpecification" => {
            let (min, max) = (
                values["min"].as_i64().unwrap_or(0),
                values["max"].as_i64().unwrap_or(0),
            );
            ensure!(min > 0, "'Min' must be greater than '0'.");
            ensure!(
                max >= min,
                "'Max' must be greater than or equal to '{min}'."
            );
            Test::Year(min, max)
        }
        _ => bail!("Unknown condition {kind}"),
    };
    Ok(Condition {
        test,
        negate: body["negate"] == true,
        required: body["required"] == true,
    })
}
/// A format as the export of an application has it, and the conditions it does not know or cannot say.
pub fn export(db: &Connection, id: i64, tv: bool) -> Result<Value> {
    let view = View::from(tv);
    let all = list(db, View::Page)?;
    let own = all.as_array().into_iter().flatten().find(|f| f["id"] == id).context("Custom format no longer exists")?;
    let mut foreign = vec![];
    let mut specs = vec![];
    for spec in own["specifications"].as_array().into_iter().flatten() {
        let kind = spec["implementation"].as_str().unwrap_or_default();
        let mut values = serde_json::Map::new();
        for f in spec["fields"].as_array().into_iter().flatten() {
            values.insert(f["name"].as_str().unwrap_or_default().to_owned(), f["value"].clone());
        }
        let mut known = KINDS.iter().any(|k| k.0 == kind && if tv { k.3 } else { k.2 });
        let n = number(&values.get("value").cloned().unwrap_or_default());
        match kind {
            "IndexerFlagSpecification" => {
                let flags = profiles::flags_for_app(n as u64, tv);
                known &= flags != 0;
                values.insert("value".into(), json!(flags));
            }
            "LanguageSpecification" => {
                let language = languages::to_app(n, tv);
                known &= language.is_some();
                values.insert("value".into(), json!(language));
            }
            "SourceSpecification" => known &= choices(kind, view).iter().any(|c| c.0 == n),
            _ => {}
        }
        if !known {
            foreign.push(spec["name"].clone());
            continue;
        }
        specs.push(json!({"name":spec["name"],"implementation":kind,"negate":spec["negate"],"required":spec["required"],"fields":values}));
    }
    Ok(json!({"foreign":foreign,"format":{"name":own["name"],"includeCustomFormatWhenRenaming":own["includeCustomFormatWhenRenaming"],"specifications":specs}}))
}
/// Reads the export of an application, for the page to show before it is saved.
pub fn import(text: &str, tv: bool) -> Result<Value> {
    let v: Value = serde_json::from_str(text).context("This is not the JSON of a custom format")?;
    let specs = v["specifications"].as_array().context("This is not the JSON of a custom format")?;
    let view = View::from(tv);
    let mut out = vec![];
    for spec in specs {
        let kind = spec["implementation"].as_str().unwrap_or_default();
        ensure!(KINDS.iter().any(|k| k.0 == kind && if tv { k.3 } else { k.2 }), "Unknown condition '{kind}'");
        let known: Vec<_> = fields(kind, view, &json!({})).iter().filter_map(|f| f["name"].as_str().map(str::to_owned)).collect();
        // An export has the fields by name. The API has a list of them.
        let given: Vec<(String, Value)> = match &spec["fields"] {
            Value::Object(all) => all.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Value::Array(all) => all.iter().map(|f| (f["name"].as_str().unwrap_or_default().to_owned(), f["value"].clone())).collect(),
            _ => vec![],
        };
        for (key, _) in &given {
            ensure!(known.contains(key), "Unknown option '{key}' for condition '{kind}'");
        }
        let mut one = spec.clone();
        one["fields"] = given.into_iter().map(|(name, value)| json!({"name":name,"value":value})).collect();
        languages::inward(&mut one, tv)?;
        out.push(show(&read(&one, view)?, View::Page));
    }
    Ok(json!({"title":v["name"].as_str().unwrap_or_default(),"naming":v["includeCustomFormatWhenRenaming"]==true,"specifications":out}))
}
/// Replace the conditions of a format. The caller supplies the transaction.
pub fn save(db: &Connection, format: &str, specs: &Value, view: impl Into<View>) -> Result<()> {
    let view = view.into();
    let specs = specs
        .as_array()
        .filter(|a| !a.is_empty())
        .context("Must contain at least one Condition")?;
    ensure!(specs.len() <= 200, "Too many conditions");
    let bodies = specs.iter().map(|s| read(s, view)).collect::<Result<Vec<_>>>()?;
    db.execute("DELETE FROM format_conditions WHERE format=?", [format])?;
    let mut add = db.prepare_cached("INSERT INTO format_conditions VALUES(?,?,?)")?;
    for (n, body) in bodies.iter().enumerate() {
        add.execute(params![format, n as i64, body.to_string()])?;
    }
    Ok(())
}
fn bodies(db: &Connection, format: &str) -> Result<Vec<Value>> {
    db.prepare_cached("SELECT body FROM format_conditions WHERE format=? ORDER BY position")?
        .query_map([format], |r| r.get::<_, String>(0))?
        .map(|s| Ok(serde_json::from_str(&s?)?))
        .collect()
}
pub fn conditions(db: &Connection, format: &str) -> Result<Vec<Condition>> {
    bodies(db, format)?.iter().map(condition).collect()
}
pub fn list(db: &Connection, view: impl Into<View>) -> Result<Value> {
    let view = view.into();
    let rows = db.prepare_cached("SELECT rowid,name,expression,mode,EXISTS(SELECT 1 FROM naming_formats n WHERE n.name=formats.name) FROM formats ORDER BY rowid")?.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,bool>(4)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = vec![];
    for (id, name, expression, mode, naming) in rows {
        let mut specs = bodies(db, &name)?;
        if specs.is_empty() {
            specs.push(json!({"name":name,"implementation":"ReleaseTitleSpecification","negate":mode=="reject","required":mode=="require","values":{"value":expression}}));
        }
        out.push(json!({"id":id,"name":name,"includeCustomFormatWhenRenaming":naming,"specifications":specs.iter().map(|s|show(s,view)).collect::<Vec<_>>()}));
    }
    Ok(Value::Array(out))
}
/// Matched formats as the APIs show them inside releases and files.
pub fn named(db: &Connection, ids: &[i64], tv: bool) -> Result<Value> {
    if ids.is_empty() {
        return Ok(json!([]));
    }
    Ok(list(db, tv)?
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["id"].as_i64().is_some_and(|id| ids.contains(&id)))
        .cloned()
        .collect())
}
