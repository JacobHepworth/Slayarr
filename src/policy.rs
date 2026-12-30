use super::*;
use catalog::json_rows;
use formats::Subject;
use regex::{Regex, RegexBuilder};
struct Format {
    id: i64,
    weights: HashMap<i64, i64>,
    tags: Vec<i64>,
    /// Only for formats made before conditions existed.
    pattern: Option<Regex>,
    conditions: Vec<formats::Condition>,
    score: i64,
    mode: String,
}
/// A delay profile, with the limits Slayarr adds to it.
pub struct Condition {
    tags: Vec<i64>,
    usenet: bool,
    torrent: bool,
    preferred: String,
    usenet_delay: i64,
    torrent_delay: i64,
    skip_best: bool,
    skip_score: Option<i64>,
    min: u64,
    seeds: u64,
    score: i64,
}
impl Condition {
    pub fn prefers(&self, protocol: &str) -> bool {
        self.preferred == protocol
    }
    /// Minutes that a release has to exist before it is taken.
    pub fn delay(&self, protocol: &str) -> i64 {
        if protocol == "torrent" { self.torrent_delay } else { self.usenet_delay }
    }
    pub fn allows(&self, protocol: &str) -> bool {
        if protocol == "torrent" { self.torrent } else { self.usenet }
    }
    /// Whether a release of the preferred protocol is good enough to be taken at once.
    pub fn bypassed(&self, best: bool, score: i64) -> bool {
        self.skip_best && best || self.skip_score.is_some_and(|enough| score >= enough)
    }
}
pub struct Profiles {
    formats: Vec<Format>,
    /// In order. The one without tags applies to titles that no other matches.
    limits: Vec<Condition>,
}
pub(crate) fn compile(expr: &str) -> Result<Regex> {
    ensure!(
        !expr.is_empty() && expr.len() <= 512,
        "Expressions must contain 1 to 512 bytes"
    );
    Ok(RegexBuilder::new(expr)
        .case_insensitive(true)
        .size_limit(1_000_000)
        .build()?)
}
impl Format {
    fn matches(&self, title: &str, subject: &Subject) -> bool {
        self.pattern
            .as_ref()
            .map_or_else(|| formats::matches(&self.conditions, subject), |p| p.is_match(title))
    }
    fn weight(&self, profile: i64) -> i64 {
        self.weights.get(&profile).copied().unwrap_or(self.score)
    }
}
impl Profiles {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut formats = vec![];
        let mut overrides = HashMap::<String, HashMap<i64, i64>>::new();
        let mut scores =
            db.prepare_cached("SELECT format_name,profile,score FROM profile_format_scores")?;
        let mut values = scores.query([])?;
        while let Some(v) = values.next()? {
            overrides
                .entry(v.get(0)?)
                .or_default()
                .insert(v.get(1)?, v.get(2)?);
        }
        let mut st =
            db.prepare("SELECT tags,expression,score,mode,name,rowid FROM formats ORDER BY rowid")?;
        let mut rows = st.query([])?;
        while let Some(row) = rows.next()? {
            let conditions = formats::conditions(db, &row.get::<_, String>(4)?)?;
            formats.push(Format {
                id: row.get(5)?,
                weights: overrides
                    .remove(&row.get::<_, String>(4)?)
                    .unwrap_or_default(),
                tags: tags::read(&row.get::<_, String>(0)?),
                pattern: if conditions.is_empty() {
                    Some(compile(&row.get::<_, String>(1)?)?)
                } else {
                    None
                },
                conditions,
                score: row.get(2)?,
                mode: row.get(3)?,
            });
        }
        let limits = db
            .prepare("SELECT tags,usenet,torrent,preferred,usenet_delay,torrent_delay,skip_best,CASE WHEN skip_score THEN enough_score END,minimum,seeders,score FROM restrictions ORDER BY tags='[]',position,id")?
            .query_map([], |r| {
                Ok(Condition {
                    tags: tags::read(&r.get::<_, String>(0)?),
                    usenet: r.get(1)?,
                    torrent: r.get(2)?,
                    preferred: r.get(3)?,
                    usenet_delay: r.get(4)?,
                    torrent_delay: r.get(5)?,
                    skip_best: r.get(6)?,
                    skip_score: r.get(7)?,
                    min: r.get(8)?,
                    seeds: r.get(9)?,
                    score: r.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self { formats, limits })
    }
    /// The delay profile of a title with these tags.
    pub fn waiting(&self, tags: &[i64]) -> Result<&Condition> {
        self.limits.iter().find(|l| tags::applies(&l.tags, tags)).context("The default delay profile is missing")
    }
    pub fn evaluate(
        &self,
        profile: i64,
        tags: &[i64],
        title: &str,
        subject: &Subject,
        seeds: Option<u64>,
        why: &mut Vec<String>,
    ) -> (i64, Vec<i64>) {
        let bytes = subject.bytes;
        let mut matched = Vec::new();
        let mut score: i64 = 0;
        for fmt in &self.formats {
            if !tags::applies(&fmt.tags, tags) {
                continue;
            }
            let hit = fmt.matches(title, subject);
            if fmt.mode == "reject" && hit {
                why.push("Matches a custom format that rejects releases".into());
            }
            if fmt.mode == "require" && !hit {
                why.push("Does not match a required custom format".into());
            }
            if hit {
                score = score.saturating_add(fmt.weight(profile));
                matched.push(fmt.id);
            }
        }
        if let Ok(rule) = self.waiting(tags) {
            if bytes < rule.min.saturating_mul(1048576) {
                why.push(format!("Smaller than the minimum of {} MB", rule.min));
            }
            if seeds.unwrap_or(0) < rule.seeds {
                why.push(format!("Not enough seeders: {}. Minimum seeders: {}", seeds.unwrap_or(0), rule.seeds));
            }
            if score < rule.score {
                why.push(format!("Custom format score {score} is below the minimum {}", rule.score));
            }
        }
        (score.clamp(i32::MIN as i64, i32::MAX as i64), matched)
    }
}
impl Profiles {
    /// Formats and score of something already chosen, without the limits that apply to new releases.
    pub fn score(&self, profile: i64, tags: &[i64], title: &str, subject: &Subject) -> (i64, Vec<i64>) {
        let hits = self
            .formats
            .iter()
            .filter(|f| tags::applies(&f.tags, tags) && f.matches(title, subject));
        let mut score = 0;
        let mut ids = vec![];
        for f in hits {
            score += f.weight(profile);
            ids.push(f.id);
        }
        (score.clamp(i32::MIN as i64, i32::MAX as i64), ids)
    }
    /// Formats that describe a file in its name. Older "reject" formats name what a file is not.
    pub fn labels(&self, tags: &[i64], title: &str, subject: &Subject) -> Vec<i64> {
        self.formats
            .iter()
            .filter(|f| {
                tags::applies(&f.tags, tags)
                    && f.matches(title, subject) != (f.mode == "reject")
            })
            .map(|f| f.id)
            .collect()
    }
    /// The file a title already has, ready to be compared with a release.
    pub fn existing(&self, db: &Connection, mid: i64) -> Result<Option<quality::Existing>> {
        use rusqlite::OptionalExtension;
        let Some((path, quality, kind, profile, tags)) = db
            .prepare_cached("SELECT coalesce(path,''),quality,kind,target,tags FROM media WHERE id=? AND quality>=0")?
            .query_row([mid], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .optional()?
        else {
            return Ok(None);
        };
        let subject = Subject::file(db, mid, &path, quality, kind == "episode")?;
        let name = quality::release_name(db, &path)?;
        let added: Option<i64> = db.prepare_cached("SELECT unixepoch()-unixepoch(max(stamp)) FROM imported WHERE destination=?")?.query_row([&path],|r|r.get(0))?;
        let age = added.or_else(|| {
            Some(
                std::fs::metadata(&path)
                    .ok()?
                    .modified()
                    .ok()?
                    .elapsed()
                    .ok()?
                    .as_secs() as i64,
            )
        });
        Ok(Some(quality::Existing {
            grade: subject.grade,
            score: self.score(profile, &tags::read(&tags), &name, &subject).0,
            group: subject.group().map(str::to_owned),
            age: age.unwrap_or(0) / 86400,
        }))
    }
}
/// Adds a custom format, or changes the one with this ID. Its scores, conditions and place in names follow a new name.
fn put_format(db: &Connection, id: &str, name: &str, tags: &str, expression: &str, score: i64, mode: &str) -> Result<()> {
    let id: Option<i64> = if id.is_empty() { None } else { Some(id.parse()?) };
    ensure!(
        !db.prepare_cached("SELECT 1 FROM formats WHERE name=? AND rowid<>?")?.exists(params![name, id.unwrap_or(0)])?,
        "Must be unique."
    );
    let done = match id {
        Some(id) => db.execute(
            "UPDATE formats SET name=?,tags=?,expression=?,score=?,mode=? WHERE rowid=?",
            params![name, tags, expression, score, mode, id],
        )?,
        None => db.execute("INSERT INTO formats(name,tags,expression,score,mode) VALUES(?,?,?,?,?)", params![name, tags, expression, score, mode])?,
    };
    ensure!(done == 1, "Custom format no longer exists");
    Ok(())
}
/// The row of a rule table that has exactly these tags.
pub fn holder(db: &Connection, table: &str, tags: &str) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    Ok(db
        .prepare_cached(&format!("SELECT id FROM {table} WHERE tags=? ORDER BY id LIMIT 1"))?
        .query_row([tags], |r| r.get(0))
        .optional()?)
}
pub fn tag_removal(db: &Connection, id: i64, enabled: bool) -> Result<()> {
    if enabled {
        db.execute(
            "INSERT OR IGNORE INTO removable_rules(rule) VALUES(?)",
            [id],
        )?;
    } else {
        db.execute("DELETE FROM removable_rules WHERE rule=?", [id])?;
    }
    Ok(())
}
pub fn api(db: &Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(|s| s.trim()).unwrap_or("");
    let tag = get("tag");
    let number = |k: &str| -> Result<i64> { Ok(get(k).parse::<i32>()? as i64) };
    let msg = match path {
        "filters" => {
            return json_rows(
                db,
                &format!("SELECT json_object('id',id,'title',name,'query',query,'kind',kind,'tag',{},'view',view) FROM filters ORDER BY name",tags::labels("filters.tags")),
            );
        }
        "save-filter" => {
            ensure!(
                !get("title").is_empty()
                    && matches!(get("kind"), "" | "movie" | "episode")
                    && matches!(
                        get("view"),
                        "" | "wanted"
                            | "missing"
                            | "cutoff"
                            | "monitored"
                            | "unmonitored"
                            | "available"
                    ),
                "Invalid filter"
            );
            let tag = match f.get("tags") {
                Some(ids) => tags::chosen(db, &serde_json::from_str(ids)?)?,
                None => tags::typed(db, tag)?,
            };
            if !get("id").is_empty() {
                ensure!(
                    db.execute(
                        "UPDATE filters SET name=?,kind=?,query=?,tags=?,view=? WHERE id=?",
                        params![
                            get("title"),
                            get("kind"),
                            get("query"),
                            tag,
                            get("view"),
                            number("id")?
                        ]
                    )? == 1,
                    "Unknown filter"
                );
            } else {
                db.execute(
                    "INSERT INTO filters(name,kind,query,tags,view) VALUES(?,?,?,?,?)",
                    [get("title"), get("kind"), get("query"), &tag, get("view")],
                )?;
            }
            "Saved filter".into()
        }
        "delete-filter" => {
            db.execute("DELETE FROM filters WHERE id=?", [number("id")?])?;
            "Deleted saved filter".into()
        }
        "filtered" => {
            let (kind, prefix, tag, view) = db.query_row(
                "SELECT kind,query,tags,view FROM filters WHERE id=?",
                [number("id")?],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?.to_lowercase(),
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )?;
            let cond = match view.as_str() {
                "wanted" => "monitored=1 AND unmet=1",
                "missing" => "monitored=1 AND quality=-1",
                "cutoff" => "monitored=1 AND quality>=0 AND unmet=1",
                "monitored" => "monitored=1",
                "unmonitored" => "monitored=0",
                "available" => "quality>=0",
                _ => "1",
            };
            let mut stmt=db.prepare_cached(&format!("SELECT json_object('id',id,'title',title,'kind',kind,'quality',quality,'target',target,'path',path,'monitor',monitored,'air',air,'tag',{},'key',key,'unmet',unmet) FROM media WHERE {cond} AND key>?1 AND key>=?2 AND key<?3 AND (?4='' OR kind=?4) AND (?5='[]' OR {}) ORDER BY key LIMIT 51",tags::labels("media.tags"),tags::shared("media.tags","?5")))?;
            let rows = stmt
                .query_map(
                    params![
                        get("after"),
                        prefix,
                        format!("{prefix}\u{10ffff}"),
                        kind,
                        tag
                    ],
                    |r| r.get::<_, String>(0),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(serde_json::from_str(&format!("[{}]", rows.join(",")))?);
        }
        "formats" => {
            let mut rows = json_rows(
                db,
                &format!("SELECT json_object('id',rowid,'title',name,'tag',{},'expression',expression,'score',score,'mode',mode) FROM formats ORDER BY name",tags::labels("formats.tags")),
            )?;
            let models = formats::list(db, formats::View::Page)?;
            for row in rows.as_array_mut().unwrap() {
                if row["expression"] == "" {
                    let model = models.as_array().unwrap().iter().find(|m| m["id"] == row["id"]);
                    row["specifications"] = model.map_or(json!([]), |m| m["specifications"].clone());
                }
                let named = models.as_array().unwrap().iter().any(|m| m["id"] == row["id"] && m["includeCustomFormatWhenRenaming"] == true);
                row["naming"] = json!(named);
            }
            return Ok(rows);
        }
        "format-export" => return formats::export(db, number("id")?, get("app") == "sonarr"),
        "format-import" => return formats::import(get("body"), get("app") == "sonarr"),
        "format-schema" => return Ok(formats::schema(formats::View::Page)),
        "format-conditions" => {
            let name = get("title");
            ensure!(!name.is_empty(), "'Name' must not be empty.");
            let tx = writing(db)?;
            put_format(&tx, get("id"), name, &tags::typed(&tx, tag)?, "", number("score")?, "prefer")?;
            formats::save(&tx, name, &serde_json::from_str(get("body"))?, formats::View::Page)?;
            if let Some(on) = f.get("naming") {
                let id = tx.query_row("SELECT rowid FROM formats WHERE name=?", [name], |r| r.get(0))?;
                resources::naming_flag(&tx, id, &json!(on == "1"))?;
            }
            tx.commit()?;
            "Saved format".into()
        }
        "format" => {
            ensure!(
                !get("title").is_empty() && matches!(get("mode"), "require" | "reject" | "prefer"),
                "Invalid format"
            );
            compile(get("expression"))?;
            let tx = writing(db)?;
            put_format(&tx, get("id"), get("title"), &tags::typed(&tx, tag)?, get("expression"), number("score")?, get("mode"))?;
            tx.execute("DELETE FROM format_conditions WHERE format=?", [get("title")])?;
            tx.commit()?;
            "Saved format".into()
        }
        "remove-format" => {
            db.execute("DELETE FROM formats WHERE name=?", [get("title")])?;
            "Removed format".into()
        }
        "restrictions" => {
            return json_rows(
                db,
                &format!("SELECT json_object('id',id,'tag',{},'usenet_delay',usenet_delay,'torrent_delay',torrent_delay,'preferred',preferred,'protocols',CASE WHEN usenet AND torrent THEN 'both' WHEN usenet THEN 'usenet' ELSE 'torrent' END,'skip_best',skip_best,'skip_score',skip_score,'enough_score',enough_score,'minimum',minimum,'seeders',seeders,'score',score) FROM restrictions ORDER BY tags='[]',position,id",tags::labels("restrictions.tags")),
            );
        }
        "restriction" => {
            let whole = |key: &str| if get(key).is_empty() { Ok(0) } else { number(key) };
            let (usenet, torrent, min, seeds) = (whole("usenet_delay")?, whole("torrent_delay")?, whole("minimum")?, whole("seeders")?);
            ensure!(usenet >= 0 && torrent >= 0 && min >= 0 && seeds >= 0, "Delays and minimums must not be negative");
            let preferred = if get("preferred").is_empty() { "usenet" } else { get("preferred") };
            ensure!(matches!(preferred, "usenet" | "torrent" | "unknown") && matches!(get("protocols"), "" | "both" | "usenet" | "torrent"), "Choose Usenet or torrents");
            let tag = tags::typed(db, tag)?;
            // Without an ID, the tags say which limits are meant.
            let id = match get("id") {
                "" => holder(db, "restrictions", &tag)?,
                id => Some(id.parse()?),
            };
            ensure!((id == Some(1)) == (tag == "[]"), if id == Some(1) { "The default applies to all titles and has no tags" } else { "Choose at least one tag" });
            resources::free_tags(db, id, &tag)?;
            db.execute(
                "INSERT INTO restrictions(id,tags,position,usenet_delay,torrent_delay,preferred,usenet,torrent,skip_best,skip_score,enough_score,minimum,seeders,score) VALUES(?,?,(SELECT count(*) FROM restrictions),?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET tags=excluded.tags,usenet_delay=excluded.usenet_delay,torrent_delay=excluded.torrent_delay,preferred=excluded.preferred,usenet=excluded.usenet,torrent=excluded.torrent,skip_best=excluded.skip_best,skip_score=excluded.skip_score,enough_score=excluded.enough_score,minimum=excluded.minimum,seeders=excluded.seeders,score=excluded.score",
                params![id, tag, usenet, torrent, preferred, get("protocols") != "torrent", get("protocols") != "usenet", get("skip_best") == "1", get("skip_score") == "1", whole("enough_score")?, min, seeds, whole("score")?],
            )?;
            "Saved limits and delay".into()
        }
        "remove-restriction" => {
            let id = number("id")?;
            ensure!(id != 1, "The default cannot be removed");
            db.execute("DELETE FROM restrictions WHERE id=?", [id])?;
            resources::number_delays(db)?;
            "Removed restriction".into()
        }
        "tag-rules" => return autotag::page(db),
        "tag-schema" => return Ok(autotag::schema(get("kind") == "episode")),
        "tag-rule" => {
            let term = get("term");
            let specifications = if term.is_empty() {
                serde_json::from_str(get("body"))?
            } else {
                json!([{"name":"Title","implementation":"TitleSpecification","fields":[{"name":"value","value":term}]}])
            };
            ensure!(matches!(get("kind"), "" | "episode" | "movie"), "Choose films, series or both");
            let tx = writing(db)?;
            let chosen: Value = serde_json::from_str(&tags::typed(&tx, tag)?)?;
            let name = if term.is_empty() { get("title") } else { term };
            let rule = json!({"name":name,"tags":chosen,"removeTagsAutomatically":get("remove")=="1","specifications":specifications});
            autotag::save(&tx, get("id").parse().ok(), get("kind"), &rule)?;
            tx.commit()?;
            "Saved auto-tag rule".into()
        }
        "delete-tag-rule" => {
            db.execute("DELETE FROM tag_rules WHERE id=?", [number("id")?])?;
            "Removed auto-tag rule".into()
        }
        "apply-tags" => {
            format!("Updated the tags of {} titles", autotag::apply(db, None)?)
        }
        "delayed" => {
            return json_rows(
                db,
                "SELECT json_object('id',h.id,'title',json_extract(body,'$.title'),'score',score,'source',source,'ready',datetime(ready,'unixepoch')) FROM deferred d JOIN deferred_handles h ON h.url=d.url ORDER BY ready LIMIT 500",
            );
        }
        "cancel-delay" => {
            ensure!(
                db.execute(
                    "DELETE FROM deferred WHERE url=(SELECT url FROM deferred_handles WHERE id=?)",
                    [number("id")?]
                )? == 1,
                "Delayed item no longer exists"
            );
            "Removed delayed item".into()
        }
        _ => bail!("Unknown command"),
    };
    db.execute("INSERT INTO events(note) VALUES(?)", [&msg])?;
    Ok(json!({"message":msg}))
}
