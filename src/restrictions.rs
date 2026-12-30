//! Release profiles: which words a release must or must not have, and when it may come.
use crate::{catalog::json_rows, *};
use regex::{Regex, RegexBuilder};
use rusqlite::OptionalExtension;

/// A word to look for, or an expression written as `/pattern/modifiers`.
struct Term {
    text: String,
    pattern: Option<Regex>,
}
/// The pattern and modifiers of a term that is an expression.
fn parts(text: &str) -> Option<(&str, &str)> {
    let (_, rest) = text.split_once('/')?;
    let (pattern, after) = rest.rsplit_once('/')?;
    let end = after.find(|c: char| !c.is_ascii_lowercase()).unwrap_or(after.len());
    Some((pattern, &after[..end]))
}
impl Term {
    fn read(text: &str) -> Result<Self> {
        let Some((pattern, modifiers)) = parts(text) else {
            return Ok(Self { text: text.into(), pattern: None });
        };
        ensure!(!pattern.is_empty() && pattern.len() <= 512, "Expressions must contain 1 to 512 bytes");
        let mut builder = RegexBuilder::new(pattern);
        builder.size_limit(1_000_000);
        for c in modifiers.chars() {
            match c {
                'm' => builder.multi_line(true),
                's' => builder.dot_matches_new_line(true),
                'i' => builder.case_insensitive(true),
                'x' => builder.ignore_whitespace(true),
                'n' => &mut builder,
                _ => bail!("Unknown or unsupported perl regex modifier: {c}"),
            };
        }
        Ok(Self { text: text.into(), pattern: Some(builder.build()?) })
    }
    fn found(&self, title: &str) -> bool {
        match &self.pattern {
            Some(p) => p.is_match(title),
            None => title.to_lowercase().contains(&self.text.to_lowercase()),
        }
    }
}
/// Splits at commas, but not at those inside an expression.
pub fn split(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let inside = if rest.starts_with('/') {
            // The expression ends at the first slash that only modifiers and a comma follow.
            rest.match_indices('/').skip(1).map(|(n, _)| n + 1).find(|n| {
                let after = rest[*n..].trim_start_matches(|c: char| c.is_ascii_lowercase()).trim_start();
                after.is_empty() || after.starts_with(',')
            })
        } else {
            None
        };
        let from = inside.unwrap_or(0);
        let end = rest[from..].find(',').map_or(rest.len(), |n| from + n);
        out.push(rest[..end].trim().to_owned());
        rest = rest.get(end + 1..).unwrap_or_default().trim_start();
    }
    out.retain(|t| !t.is_empty());
    out
}
pub struct Rule {
    tags: Vec<i64>,
    without: Vec<i64>,
    indexers: Vec<i64>,
    required: Vec<Term>,
    ignored: Vec<Term>,
    preferred: String,
    max: u64,
    /// Refuse what came before the episodes aired, by so many hours.
    aired: bool,
    grace: i64,
    /// Take a season before all of its episodes aired.
    early: bool,
}
pub struct Rules(Vec<Rule>);
impl Rules {
    pub fn load(db: &Connection) -> Result<Self> {
        let terms = |json: String| -> Result<Vec<Term>> {
            // An expression that this version cannot read is looked for as it is written.
            Ok(serde_json::from_str::<Vec<String>>(&json)?
                .into_iter()
                .map(|text| Term::read(&text).unwrap_or(Term { text, pattern: None }))
                .collect())
        };
        db.prepare_cached("SELECT tags,excluded_tags,indexers,required,excluded,preferred,limit_mb,aired,grace,early FROM rules r WHERE NOT EXISTS(SELECT 1 FROM rule_names n WHERE n.kind='releaseprofile' AND n.local_id=r.id AND n.enabled=0)")?
            .query_map([], |r| {
                let lists: [String; 5] = [r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?];
                Ok((lists, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?))
            })?
            .map(|row| {
                let ([tags, without, indexers, required, ignored], preferred, max, aired, grace, early) = row?;
                Ok(Rule {
                    tags: tags::read(&tags),
                    without: tags::read(&without),
                    indexers: tags::read(&indexers),
                    required: terms(required)?,
                    ignored: terms(ignored)?,
                    preferred,
                    max,
                    aired,
                    grace,
                    early,
                })
            })
            .collect::<Result<_>>()
            .map(Self)
    }
    /// The profiles for a title with these tags and a release of this indexer.
    pub fn applying(&self, db: &Connection, title: &[i64], source: &str) -> Result<Vec<&Rule>> {
        let indexer: Option<i64> = if self.0.iter().all(|r| r.indexers.is_empty()) {
            None
        } else {
            db.prepare_cached("SELECT id FROM api_ids WHERE domain='indexer' AND label=?")?
                .query_row([source], |r| r.get(0))
                .optional()?
        };
        Ok(self
            .0
            .iter()
            .filter(|r| tags::applies(&r.tags, title) && !tags::meet(&r.without, title))
            .filter(|r| r.indexers.is_empty() || indexer.is_some_and(|id| r.indexers.contains(&id)))
            .collect())
    }
}
/// Adds what is against the release, and counts the terms that speak for it.
pub fn check(rules: &[&Rule], title: &str, bytes: u64, why: &mut Vec<String>) -> i64 {
    let text = |terms: &mut dyn Iterator<Item = &Term>| terms.map(|t| t.text.as_str()).collect::<Vec<_>>().join(", ");
    let missing = rules.iter().find(|r| !r.required.is_empty() && !r.required.iter().any(|t| t.found(title)));
    let bad = rules.iter().find(|r| r.ignored.iter().any(|t| t.found(title)));
    if let Some(rule) = missing {
        why.push(format!("Does not contain one of the required terms: {}", text(&mut rule.required.iter())));
    } else if let Some(rule) = bad {
        why.push(format!("Contains these ignored terms: {}", text(&mut rule.ignored.iter().filter(|t| t.found(title)))));
    }
    if let Some(max) = rules.iter().map(|r| r.max).filter(|max| *max > 0).min()
        && (bytes == 0 || bytes > max.saturating_mul(1048576))
    {
        why.push(format!("Larger than the {max} MB that the release profile allows"));
    }
    let lower = title.to_lowercase();
    let wanted = rules.iter().flat_map(|r| r.preferred.split(',')).map(str::trim);
    wanted.filter(|x| !x.is_empty() && lower.contains(&x.to_lowercase())).count() as i64
}
/// Whether a season may be taken before all of it aired. The strictest profile counts.
pub fn early(rules: &[&Rule]) -> bool {
    !rules.is_empty() && rules.iter().all(|r| r.early)
}
/// Fails for a release from before its episodes aired, when a profile minds.
pub fn aired(db: &Connection, rules: &[&Rule], mids: &[i64], published: Option<i64>) -> Result<()> {
    let Some(grace) = rules.iter().filter(|r| r.aired).map(|r| r.grace).max() else {
        return Ok(());
    };
    for mid in mids {
        let (air, adjusted, released, early) = db
            .prepare_cached("SELECT datetime(nullif(air,'')),datetime(nullif(air,''),?2||' hours'),datetime(coalesce(?3,unixepoch()),'unixepoch'),coalesce(?3,unixepoch())<unixepoch(nullif(air,''))+?2*3600 FROM media WHERE id=?1")?
            .query_row(params![mid, grace, published], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<bool>>(3)?))
            })?;
        let (Some(air), Some(adjusted)) = (air, adjusted) else {
            bail!("No air date available");
        };
        ensure!(
            early != Some(true),
            "Release date {released} is before adjusted air date of {adjusted} (Air Date: {air}. Grace period {grace} hours)"
        );
    }
    Ok(())
}
pub fn list(db: &Connection, app: &str, version: &str) -> Result<Value> {
    let mut rows = json_rows(
        db,
        &format!("SELECT json_object('id',r.id,'name',coalesce(n.label,nullif({},''),'Default'),'enabled',json(iif(coalesce(n.enabled,1),'true','false')),'required',json(required),'ignored',json(excluded),'airDateRestriction',json(iif(aired,'true','false')),'airDateGracePeriod',grace,'allowSeasonPackWithoutAllEpisodesAired',json(iif(early,'true','false')),'indexerIds',json(indexers),'tags',json(r.tags),'excludedTags',json(r.excluded_tags)) FROM rules r LEFT JOIN rule_names n ON n.kind='releaseprofile' AND n.local_id=r.id ORDER BY r.id", tags::labels("r.tags")),
    )?;
    for row in rows.as_array_mut().into_iter().flatten() {
        if version != "v5" {
            row["indexerId"] = json!(row["indexerIds"][0].as_i64().unwrap_or(0));
            row.as_object_mut().unwrap().remove("indexerIds");
        }
        if app == "radarr" {
            for name in ["airDateRestriction", "airDateGracePeriod", "allowSeasonPackWithoutAllEpisodesAired", "excludedTags"] {
                row.as_object_mut().unwrap().remove(name);
            }
        }
    }
    Ok(rows)
}
/// Checks and stores a profile. What an application does not know keeps its value.
pub fn save(db: &Connection, app: &str, version: &str, id: Option<i64>, v: &Value) -> Result<i64> {
    let tv = app == "sonarr";
    let list = |name: &str| -> Result<Vec<String>> {
        Ok(match &v[name] {
            Value::Null => vec![],
            Value::String(text) if version != "v5" => text.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
            Value::Array(all) => all
                .iter()
                .map(|t| t.as_str().map(str::to_owned))
                .collect::<Option<_>>()
                .with_context(|| format!("Invalid field {name}, should be string or string array"))?,
            _ => bail!("Invalid field {name}, should be string or string array"),
        })
    };
    let (required, ignored) = (list("required")?, list("ignored")?);
    let (aired, early) = (v["airDateRestriction"] == true, v["allowSeasonPackWithoutAllEpisodesAired"] == true);
    ensure!(
        !required.is_empty() || !ignored.is_empty() || tv && (aired || early),
        "'Must contain' or 'Must not contain' is required"
    );
    for (terms, name) in [(&required, "Must contain"), (&ignored, "Must not contain")] {
        ensure!(terms.iter().all(|t| !t.trim().is_empty()), "'{name}' should not contain whitespaces or an empty string");
        for term in terms {
            Term::read(term)?;
        }
    }
    let enabled = v["enabled"] != false;
    let known: Vec<i64> = match id {
        Some(id) => db.query_row("SELECT indexers FROM rules WHERE id=?", [id], |r| r.get::<_, String>(0)).optional()?.map(|s| tags::read(&s)).unwrap_or_default(),
        None => vec![],
    };
    let one = v["indexerId"].as_i64().filter(|n| *n != 0);
    let indexers: Vec<i64> = if version != "v5" && one.is_some() && one == known.first().copied() {
        // These versions only see the first of several, so the others stay as well.
        known
    } else if version == "v5" {
        v["indexerIds"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect()
    } else {
        one.into_iter().collect()
    };
    for indexer in indexers.iter().filter(|_| enabled) {
        ensure!(
            db.prepare_cached("SELECT 1 FROM effective_sources WHERE id=?")?.exists([indexer])?,
            if version == "v5" { format!("Indexer does not exist: {indexer}") } else { "Indexer does not exist".to_owned() }
        );
    }
    let (tags, without) = (tags::chosen(db, &v["tags"])?, tags::chosen(db, &v["excludedTags"])?);
    let both: Option<String> = db
        .prepare_cached("SELECT group_concat(label,', ') FROM api_ids WHERE id IN (SELECT value FROM json_each(?1)) AND id IN (SELECT value FROM json_each(?2))")?
        .query_row([&tags, &without], |r| r.get(0))?;
    if let Some(both) = both {
        bail!("'{both}' cannot be in both 'Tags' and 'Excluded Tags'");
    }
    let id = match id {
        Some(id) => id,
        None => {
            db.execute("INSERT INTO rules(required,excluded,preferred,limit_mb) VALUES('[]','[]','',0)", [])?;
            db.last_insert_rowid()
        }
    };
    let done = db.execute(
        "UPDATE rules SET tags=?2,required=?3,excluded=?4,indexers=?5 WHERE id=?1",
        params![id, tags, json!(required).to_string(), json!(ignored).to_string(), tags::store(indexers)],
    )?;
    ensure!(done == 1, "Record not found");
    if tv {
        db.execute(
            "UPDATE rules SET excluded_tags=?2,aired=?3,grace=?4,early=?5 WHERE id=?1",
            params![id, without, aired, v["airDateGracePeriod"].as_i64().unwrap_or(0), early],
        )?;
    }
    let name = v["name"].as_str().unwrap_or_default().trim();
    db.execute("INSERT OR REPLACE INTO rule_names VALUES('releaseprofile',?,?,?)", params![id, name, enabled])?;
    Ok(id)
}
/// The profiles as the web page shows them.
pub fn page(db: &Connection) -> Result<Value> {
    let mut rows = json_rows(
        db,
        &format!("SELECT json_object('id',r.id,'title',coalesce(n.label,''),'enabled',coalesce(n.enabled,1),'tag',{},'without',{},'required',json(required),'excluded',json(excluded),'preferred',preferred,'limit_mb',limit_mb,'indexers',json(indexers),'aired',aired,'grace',grace,'early',early) FROM rules r LEFT JOIN rule_names n ON n.kind='releaseprofile' AND n.local_id=r.id ORDER BY r.id", tags::labels("r.tags"), tags::labels("r.excluded_tags")),
    )?;
    for row in rows.as_array_mut().into_iter().flatten() {
        for name in ["required", "excluded"] {
            let terms: Vec<_> = row[name].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            row[name] = json!(terms.join(", "));
        }
    }
    Ok(rows)
}
/// Stores a profile from the web page. Fields that are not sent keep their value.
pub fn edit(db: &Connection, f: &Fields) -> Result<()> {
    let get = |k: &str| f.get(k).map(|s| s.trim());
    let saved = match get("id").filter(|s| !s.is_empty()) {
        Some(id) => page(db)?.as_array().into_iter().flatten().find(|r| r["id"].to_string() == id).cloned().unwrap_or_default(),
        None => Value::Null,
    };
    let terms = |k: &str| -> Result<Option<String>> {
        // A term from an API may hold a comma. It stays whole as long as nobody edits the list.
        let Some(list) = get(k).filter(|text| saved[k] != **text).map(split) else { return Ok(None) };
        for term in &list {
            Term::read(term)?;
        }
        Ok(Some(json!(list).to_string()))
    };
    let tag = |k: &str| get(k).map(|t| tags::typed(db, t)).transpose();
    let number = |k: &str| -> Result<Option<i64>> { Ok(get(k).filter(|s| !s.is_empty()).map(|s| s.parse()).transpose()?) };
    let tx = db.unchecked_transaction()?;
    let id = match number("id")? {
        Some(id) => id,
        None => {
            tx.execute("INSERT INTO rules(required,excluded,preferred,limit_mb) VALUES('[]','[]','',0)", [])?;
            tx.last_insert_rowid()
        }
    };
    let indexers = match get("indexers") {
        Some(list) => Some(tags::store(list.split(',').filter(|s| !s.is_empty()).map(str::parse).collect::<std::result::Result<Vec<i64>, _>>()?)),
        None => None,
    };
    let done = tx.execute(
        "UPDATE rules SET tags=coalesce(?2,tags),excluded_tags=coalesce(?3,excluded_tags),required=coalesce(?4,required),excluded=coalesce(?5,excluded),preferred=coalesce(?6,preferred),limit_mb=coalesce(?7,limit_mb),indexers=coalesce(?8,indexers),aired=coalesce(?9,aired),grace=coalesce(?10,grace),early=coalesce(?11,early) WHERE id=?1",
        params![id, tag("tag")?, tag("without")?, terms("required")?, terms("excluded")?, get("preferred"), get("limit_mb").map(str::parse::<u32>).transpose()?, indexers, number("aired")?, number("grace")?, number("early")?],
    )?;
    ensure!(done == 1, "Release profile no longer exists");
    if let Some(title) = get("title") {
        tx.execute(
            "INSERT OR REPLACE INTO rule_names VALUES('releaseprofile',?,?,?)",
            params![id, title, number("enabled")? != Some(0)],
        )?;
    }
    tx.commit()?;
    Ok(())
}
#[test]
fn terms_and_expressions() -> Result<()> {
    assert_eq!(split("web, /a{1,2}/i , x/y,/b/"), ["web", "/a{1,2}/i", "x/y", "/b/"]);
    assert!(split(" , ").is_empty());
    let found = |term: &str, title: &str| -> Result<bool> { Ok(Term::read(term)?.found(title)) };
    assert!(found("WEB", "Sintel.web")? && !found("/WEB/", "Sintel.web")? && found("/WEB/i", "Sintel.web")?);
    assert!(found("/s i n/xi", "Sintel")?);
    assert!(Term::read("/a/q").is_err() && Term::read("/(/").is_err());
    Ok(())
}
