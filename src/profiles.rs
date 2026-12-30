use super::*;
#[cfg(test)]
use rusqlite::OptionalExtension;
use std::collections::BTreeSet;

/// Name, word used in rules and stored releases, and what Radarr and Sonarr call it with their numbers.
/// The position is the number that Slayarr stores, so new flags go at the end.
type Flag = (&'static str, &'static str, Option<(u64, &'static str)>, Option<(u64, &'static str)>);
const FLAGS: &[Flag] = &[
    ("Freeleech", "freeleech", Some((1, "G_Freeleech")), Some((1, "Freeleech"))),
    ("Halfleech", "halfleech", Some((2, "G_Halfleech")), Some((2, "Halfleech"))),
    ("Double Upload", "doubleupload", Some((4, "G_DoubleUpload")), Some((4, "DoubleUpload"))),
    ("Internal", "internal", Some((32, "G_Internal")), Some((8, "Internal"))),
    ("Scene", "scene", Some((128, "G_Scene")), Some((16, "Scene"))),
    ("Golden", "golden", Some((8, "PTP_Golden")), None),
    ("VIP", "vip", None, None),
    ("Nuked", "nuked", Some((2048, "Nuked")), Some((128, "Nuked"))),
    ("Approved", "approved", Some((16, "PTP_Approved")), None),
    ("Trusted", "trusted", None, None),
    ("Freeleech 75%", "freeleech75", Some((256, "G_Freeleech75")), Some((32, "Freeleech75"))),
    ("Freeleech 25%", "freeleech25", Some((512, "G_Freeleech25")), Some((64, "Freeleech25"))),
    ("Subtitles", "subtitles", None, Some((256, "Subtitles"))),
];
fn numbered(flag: &Flag, tv: bool) -> Option<(u64, &'static str)> {
    if tv { flag.3 } else { flag.2 }
}
/// The flags as Slayarr's own page shows them.
fn flags() -> Value {
    FLAGS
        .iter()
        .filter(|f| f.2.is_some() || f.3.is_some())
        .map(|f| json!({"name":f.0,"nameLower":f.1}))
        .collect()
}
/// The flags of one app, by its own numbers and names.
pub fn app_flags(tv: bool) -> Vec<(u64, &'static str)> {
    let mut out: Vec<_> = FLAGS.iter().filter_map(|f| numbered(f, tv)).collect();
    out.sort_unstable();
    out
}
/// Every flag under the number that Slayarr stores, for the web page. It says which app knows no such flag.
pub fn page_flags() -> Vec<(i64, String)> {
    let shown = |f: &Flag| match (f.2, f.3) {
        (Some(_), Some(_)) => Some(f.0.to_owned()),
        (Some(_), None) => Some(format!("{} (movies)", f.0)),
        (None, Some(_)) => Some(format!("{} (series)", f.0)),
        (None, None) => None,
    };
    FLAGS.iter().enumerate().filter_map(|(i, f)| Some((1 << i, shown(f)?))).collect()
}
pub fn flag_list(tv: bool) -> Value {
    app_flags(tv)
        .into_iter()
        .map(|(id, name)| json!({"id":id,"name":name,"nameLower":name.to_ascii_lowercase()}))
        .collect()
}
/// Stored numbers of comma-separated flags.
pub fn flag_bits(tokens: &str) -> u64 {
    FLAGS
        .iter()
        .enumerate()
        .filter(|(_, f)| tokens.split(',').any(|t| t.trim() == f.1))
        .map(|(i, _)| 1 << i)
        .sum()
}
/// How much flags count when they are preferred.
pub fn flag_worth(tokens: &str) -> i64 {
    tokens
        .split(',')
        .map(|t| match t.trim() {
            "freeleech" | "doubleupload" | "golden" | "approved" | "internal" => 2,
            "halfleech" => 1,
            _ => 0,
        })
        .sum()
}
/// The names behind an app's own number, as they stand in its history.
pub fn flag_names(value: u64, tv: bool) -> String {
    let names: Vec<_> = app_flags(tv).into_iter().filter(|(n, _)| value & n != 0).map(|(_, name)| name).collect();
    if names.is_empty() { "0".into() } else { names.join(", ") }
}
pub fn flag_words(stored: u64) -> String {
    let words: Vec<_> = FLAGS.iter().enumerate().filter(|(i, _)| stored >> i & 1 == 1).map(|(_, f)| f.1).collect();
    words.join(",")
}
/// Between the numbers of an app and the stored ones. Flags that the other side does not have are left out.
pub fn flags_from_app(value: u64, tv: bool) -> u64 {
    let known = |f: &Flag| numbered(f, tv).is_some_and(|(n, _)| value & n != 0);
    FLAGS.iter().enumerate().filter(|(_, f)| known(f)).map(|(i, _)| 1 << i).sum()
}
pub fn flags_for_app(stored: u64, tv: bool) -> u64 {
    FLAGS
        .iter()
        .enumerate()
        .filter(|(i, _)| stored >> i & 1 == 1)
        .filter_map(|(_, f)| numbered(f, tv).map(|(n, _)| n))
        .sum()
}
fn language_model(id: i64, name: &str, allowed: &[i64], preferred: i64) -> Value {
    let choices = languages::profile_choices()
        .into_iter()
        .map(|n| json!({"id":n,"language":languages::lang(n),"allowed":allowed.contains(&n)}))
        .collect::<Vec<_>>();
    json!({"id":id,"name":name,"upgradeAllowed":false,"cutoff":languages::lang(preferred),"languages":choices})
}
pub fn language_schema() -> Value {
    language_model(0, "", &[1], 1)
}
pub fn language_rows(db: &Connection) -> Result<Value> {
    let mut st =
        db.prepare("SELECT id,name,allowed,preferred FROM language_profiles ORDER BY name")?;
    let mut rows = st.query([])?;
    let mut out = vec![];
    while let Some(row) = rows.next()? {
        let ids: Vec<i64> = serde_json::from_str(&row.get::<_, String>(2)?)?;
        let preferred: i64 = row.get(3)?;
        ensure!(languages::known(preferred), "Unknown preferred language");
        out.push(language_model(
            row.get(0)?,
            &row.get::<_, String>(1)?,
            &ids,
            preferred,
        ));
    }
    Ok(Value::Array(out))
}
pub fn sync_rows(db: &Connection) -> Result<Value> {
    catalog::json_rows(
        db,
        "SELECT json_object('id',id,'name',name,'enableRss',json(iif(rss,'true','false')),'enableAutomaticSearch',json(iif(automatic,'true','false')),'enableInteractiveSearch',json(iif(interactive,'true','false')),'minimumSeeders',seeders) FROM sync_profiles ORDER BY name",
    )
}
pub fn sync_schema() -> Value {
    json!({"id":0,"name":"","enableRss":true,"enableAutomaticSearch":true,"enableInteractiveSearch":true,"minimumSeeders":0})
}
pub fn save(db: &Connection, resource: &str, id: Option<i64>, v: &Value) -> Result<Value> {
    let title = v["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 150)
        .context("Enter a profile name")?;
    let id = if resource == "appprofile" {
        let enabled = |k: &str| -> Result<bool> {
            match v.get(k) {
                None => Ok(true),
                Some(b) => b.as_bool().context("Expected a boolean"),
            }
        };
        let (rss, auto, manual) = (
            enabled("enableRss")?,
            enabled("enableAutomaticSearch")?,
            enabled("enableInteractiveSearch")?,
        );
        let seeds = v
            .get("minimumSeeders")
            .map(|n| {
                n.as_u64()
                    .filter(|v| *v <= 1000000)
                    .context("Invalid seeder count")
            })
            .transpose()?
            .unwrap_or(0);
        if let Some(id) = id {
            ensure!(db.execute("UPDATE sync_profiles SET name=?,rss=?,automatic=?,interactive=?,seeders=? WHERE id=?",params![title,rss,auto,manual,seeds,id])?==1,"Profile not found");
            id
        } else {
            db.execute("INSERT INTO sync_profiles(name,rss,automatic,interactive,seeders) VALUES(?,?,?,?,?)",params![title,rss,auto,manual,seeds])?;
            db.last_insert_rowid()
        }
    } else {
        ensure!(resource == "languageprofile", "Unknown profile type");
        ensure!(
            v["upgradeAllowed"] != true,
            "Language upgrades are unsupported"
        );
        let allowed = v["languages"]
            .as_array()
            .context("Choose languages")?
            .iter()
            .filter(|item| item["allowed"] == true)
            .map(|item| {
                item["language"]["id"]
                    .as_i64()
                    .filter(|n| languages::known(*n))
                    .context("Unknown language")
            })
            .collect::<Result<BTreeSet<_>>>()?;
        let preferred = v["cutoff"]["id"]
            .as_i64()
            .or_else(|| allowed.first().copied())
            .context("Choose a preferred language")?;
        ensure!(
            allowed.contains(&preferred),
            "Preferred language must also be allowed"
        );
        let encoded = json!(allowed).to_string();
        if let Some(id) = id {
            ensure!(
                db.execute(
                    "UPDATE language_profiles SET name=?,allowed=?,preferred=? WHERE id=?",
                    params![title, encoded, preferred, id]
                )? == 1,
                "Unknown language profile"
            );
            id
        } else {
            db.execute(
                "INSERT INTO language_profiles(name,allowed,preferred) VALUES(?,?,?)",
                params![title, encoded, preferred],
            )?;
            db.last_insert_rowid()
        }
    };
    let rows = if resource == "appprofile" {
        sync_rows(db)?
    } else {
        language_rows(db)?
    };
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .cloned()
        .context("Profile not found")
}
pub fn delete(db: &Connection, kind: &str, id: i64) -> Result<()> {
    let sql = match kind {
        "appprofile" => {
            "DELETE FROM sync_profiles WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM sync_assignment WHERE profile=?1)"
        }
        "languageprofile" => {
            "DELETE FROM language_profiles WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM language_assignment WHERE profile=?1)"
        }
        _ => bail!("Unknown profile type"),
    };
    ensure!(
        db.execute(sql, [id])? == 1,
        "Unknown profile or profile in use"
    );
    Ok(())
}
pub fn api(db: &Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
    match path {
        "sync-profiles" => return sync_rows(db),
        "language-profiles" => {
            return Ok(
                json!({"profiles":language_rows(db)?,"languages":languages::profile_choices().into_iter().map(languages::lang).collect::<Vec<_>>(),"assignments":catalog::json_rows(db,&format!("SELECT json_object('tag',{},'profile',profile,'name',name) FROM language_assignment JOIN language_profiles ON id=profile ORDER BY 1",tags::labels("language_assignment.tags")))?}),
            );
        }
        "save-profile" => {
            let id = if get("id").is_empty() {
                None
            } else {
                Some(get("id").parse()?)
            };
            save(db, get("kind"), id, &serde_json::from_str(get("body"))?)?;
        }
        "delete-profile" => delete(db, get("kind"), get("id").parse()?)?,
        "assign-language" => {
            let id = get("profile").parse::<i64>()?;
            let tag = tags::typed(db, get("tag"))?;
            if id == 0 {
                db.execute("DELETE FROM language_assignment WHERE tags=?", [tag])?;
            } else {
                ensure!(db.execute("INSERT OR REPLACE INTO language_assignment SELECT ?,id FROM language_profiles WHERE id=?",params![tag,id])?==1,"Missing profile");
            }
        }
        "flag-filters" => {
            return Ok(
                json!({"flags":flags(),"rules":catalog::json_rows(db,&format!("SELECT json_object('tag',{},'required',required,'excluded',excluded) FROM feed_filters ORDER BY 1",tags::labels("feed_filters.tags")))?}),
            );
        }
        "save-flags" => {
            let tag = tags::typed(db, get("tag"))?;
            let check = |v: &str| -> Result<String> {
                let terms = v
                    .split(',')
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect::<BTreeSet<_>>();
                ensure!(
                    terms.iter().all(|v| FLAGS.iter().any(|f| v == f.1)),
                    "Unknown indexer flag"
                );
                Ok(terms.into_iter().collect::<Vec<_>>().join(","))
            };
            let (yes, no) = (check(get("required"))?, check(get("excluded"))?);
            if yes.is_empty() && no.is_empty() {
                db.execute("DELETE FROM feed_filters WHERE tags=?", [tag])?;
            } else {
                ensure!(
                    !yes.split(',')
                        .any(|a| !a.is_empty() && no.split(',').any(|b| b == a)),
                    "A flag cannot be both required and excluded"
                );
                db.execute(
                    "INSERT OR REPLACE INTO feed_filters VALUES(?,?,?)",
                    [&tag, &yes, &no],
                )?;
            }
        }
        _ => bail!("Unknown profile action"),
    }
    Ok(json!({"message":"Profile settings updated"}))
}
#[derive(Default)]
pub struct Constraints {
    languages: Vec<(Vec<i64>, Vec<i64>, i64)>,
    flags: Vec<(Vec<i64>, String, String)>,
    /// Tags of an indexer, by its name and whether it is for series.
    reserved: HashMap<(String, bool), Vec<i64>>,
    sources: HashMap<String, (u64, [u8; 2])>,
    settings: HashMap<String, trackers::Settings>,
}
impl Constraints {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut data = Self::default();
        let mut st=db.prepare("SELECT tags,allowed,preferred FROM language_assignment JOIN language_profiles ON profile=id ORDER BY tags='[]',language_assignment.rowid")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            data.languages.push((
                tags::read(&r.get::<_, String>(0)?),
                serde_json::from_str(&r.get::<_, String>(1)?)?,
                r.get(2)?,
            ));
        }
        data.flags = db
            .prepare("SELECT tags,required,excluded FROM feed_filters")?
            .query_map([], |r| Ok((tags::read(&r.get::<_, String>(0)?), r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        data.reserved = db
            .prepare("SELECT source,target,tags FROM source_tags WHERE tags<>'[]'")?
            .query_map([], |r| {
                Ok(((r.get(0)?, r.get::<_, i64>(1)? == 1), tags::read(&r.get::<_, String>(2)?)))
            })?
            .collect::<rusqlite::Result<_>>()?;
        data.sources = db
            .prepare("SELECT name,seeders FROM effective_sources")?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, [0; 2]))))?
            .collect::<rusqlite::Result<_>>()?;
        data.settings = trackers::all(db)?;
        let mut masks = db.prepare(
            "SELECT name,target,rss+2*automatic+4*interactive FROM target_sources WHERE enabled=1",
        )?;
        let mut rows = masks.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(entry) = data.sources.get_mut(&r.get::<_, String>(0)?) {
                entry.1[r.get::<_, usize>(1)? - 1] = r.get(2)?;
            }
        }
        Ok(data)
    }
    /// What the settings of the release's own indexer ask for.
    pub fn wanted(&self, item: &Value) -> Result<()> {
        let Some(s) = item["source"].as_str().and_then(|n| self.settings.get(n)).filter(|s| !s.kind.usenet) else {
            return Ok(());
        };
        if let (Some(seeds), Some(least)) = (item["seeders"].as_i64(), s.whole("minimumSeeders")) {
            ensure!(seeds >= least, "Not enough seeders: {seeds}. Minimum seeders: {least}");
        }
        let required = s.list("requiredFlags");
        if !required.is_empty() {
            let has = flags_for_app(flag_bits(item["flags"].as_str().unwrap_or_default()), s.tv);
            let names = |wanted: &dyn Fn(u64) -> bool| app_flags(s.tv).into_iter().filter(|(n, _)| wanted(*n)).map(|(_, name)| name).collect::<Vec<_>>().join(", ");
            ensure!(
                required.iter().any(|n| has & *n as u64 != 0),
                "None of the required indexer flags {} were found. Found flags: {}",
                names(&|n| required.contains(&(n as i64))),
                names(&|n| has & n != 0)
            );
        }
        Ok(())
    }
    /// An indexer with tags only serves titles with one of them.
    pub fn serves(&self, source: &str, tv: bool, title: &[i64]) -> Result<()> {
        if let Some(tags) = self.reserved.get(&(source.to_owned(), tv)) {
            ensure!(
                tags::meet(tags, title),
                "{} tags do not match any of the indexer tags",
                if tv { "Series" } else { "Movie" }
            );
        }
        Ok(())
    }
    pub fn score(
        &self,
        tags: &[i64],
        tv: bool,
        heard: &[i64],
        source: &str,
        seeds: Option<u64>,
        flags: &str,
        mode: &str,
        why: &mut Vec<String>,
    ) -> i64 {
        if let Some((minimum, modes)) = self.sources.get(source) {
            let allowed = modes[usize::from(!tv)];
            let mask = match mode {
                "rss" => 1,
                "automatic" => 2,
                "interactive" => 4,
                _ => 3,
            };
            if seeds.unwrap_or(0) < *minimum {
                why.push(format!("Not enough seeders: {}. Minimum seeders: {minimum}", seeds.unwrap_or(0)));
            }
            if allowed & mask == 0 {
                why.push("The indexer is not used for this kind of search".into());
            }
        }
        for (_, required, excluded) in self.flags.iter().filter(|f| tags::applies(&f.0, tags)) {
            let any = |s: &str| {
                s.split(',')
                    .any(|v| !v.is_empty() && flags.split(',').any(|x| x == v))
            };
            if !required.is_empty() && !any(required) {
                why.push(format!("None of the required indexer flags {required} were found. Found flags: {flags}"));
            }
            if any(excluded) {
                why.push(format!("Has an excluded indexer flag: {flags}"));
            }
        }
        if let Some((_, allowed, preferred)) = self.languages.iter().find(|l| tags::applies(&l.0, tags)) {
            let found = heard;
            if !found.iter().any(|n| allowed.contains(n)) {
                let names = |all: &[i64]| all.iter().map(|n| languages::name(*n)).collect::<Vec<_>>().join(", ");
                why.push(format!("{} is wanted, but found {}", names(allowed), names(found)));
            }
            return i64::from(found.contains(preferred));
        }
        0
    }
}
#[cfg(test)]
pub fn job_ok(
    db: &Connection,
    criteria: &Constraints,
    job: i64,
    tags: &[i64],
    title: &str,
    seeds: Option<u64>,
) -> Result<bool> {
    let context=db.query_row("SELECT source,coalesce(body,'') FROM automation_jobs a LEFT JOIN release_flags f ON a.job=f.job WHERE a.job=?",[job],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
    let Some((source, body)) = context else {
        return Ok(false);
    };
    let (mode, flags) = body.split_once('|').unwrap_or(("", ""));
    let mut why = vec![];
    let tv = library::parse(title).0 == "episode";
    criteria.score(tags, tv, &languages::claimed(title, languages::read(title, tv), tv), &source, seeds, flags, mode, &mut why);
    Ok(why.is_empty())
}
