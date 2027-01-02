use super::*;
use catalog::option;
use rusqlite::OptionalExtension;
use std::sync::Mutex;
static CYCLE: Mutex<()> = Mutex::new(());
static POLL: Mutex<()> = Mutex::new(());
fn event(db: &Connection, note: &str) -> Result<()> {
    db.execute("INSERT INTO events(note) VALUES(?)", [note])?;
    Ok(())
}
fn state(db: &Connection, key: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO task_state VALUES(?,?)",
        [key, value],
    )?;
    Ok(())
}
#[cfg(test)]
pub fn match_items(db: &mut Connection, items: &[Value]) -> Result<usize> {
    queue_matches(db, items, &Scope::Any, How::Review)
}

/// Best release first: quality and revision, preferred audio, format score, protocol, season packs and episode count,
/// earlier episodes, indexer priority, indexer flags, swarm or age, then size. Each only matters when everything
/// before it is equal.
pub type Order = (
    (i64, i64, i64),
    bool,
    i64,
    bool,
    (bool, i64, i64),
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
);
/// Some indexers only answer a search for a season with season packs, once it is over for long enough.
fn whole_season(db: &Connection, mid: i64, ids: &[i64], source: &str) -> Result<Option<String>> {
    let days: Option<i64> = db
        .prepare_cached("SELECT o.days FROM season_only o JOIN api_ids a ON a.id=o.source WHERE a.domain='indexer' AND a.label=? AND o.days>0")?
        .query_row([source], |r| r.get(0))
        .optional()?;
    let Some(days) = days else { return Ok(None) };
    let old = db
        .prepare_cached("SELECT max(m.air)<date('now','-'||?3||' days') FROM media m JOIN details d ON d.media_id=m.id JOIN details o ON o.media_id=?1 AND o.season=d.season AND o.series=d.series COLLATE NOCASE WHERE m.id IN (SELECT value FROM json_each(?2)) AND m.air<>'' AND NOT EXISTS(SELECT 1 FROM series_types t WHERE t.series=o.series COLLATE NOCASE AND t.type<>'standard')")?
        .query_row(params![mid, json!(ids).to_string(), days], |r| r.get::<_, Option<bool>>(0))?;
    Ok((old == Some(true)).then(|| format!("Last episode in this season aired more than {days} days ago, season pack required.")))
}
/// Which titles a search was for.
#[derive(Clone, Debug)]
pub enum Scope {
    Any,
    /// Exactly this title. A season pack is not an answer to a search for one episode.
    Title(i64),
    /// Anything with at least one of these titles.
    Some(Vec<i64>),
}
/// Who asked for a release, and so whether it may be sent and whether a delay applies.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    /// The scheduled cycle.
    Schedule,
    /// A search the person started. Delay rules don't hold it back.
    Search,
    /// Only add matches to the review queue.
    Review,
}
pub struct Decision {
    /// Every title the release contains, in order.
    pub mids: Vec<i64>,
    pub order: Order,
    pub score: i64,
    pub format_score: i64,
    pub matched_formats: Vec<i64>,
    /// Minutes it has to exist, or none when it may be taken now.
    pub delay: i64,
    pub grade: grade::Grade,
    pub bytes: u64,
    /// The name from TheXEM that led to the series.
    pub name: Option<scene::Name>,
    /// Everything against it. A person may still take it.
    pub reasons: Vec<String>,
    /// Whether it has what the search was for.
    pub requested: bool,
}
impl Decision {
    /// Fails with everything that is against the release.
    fn accepted(self) -> Result<Self> {
        ensure!(self.reasons.is_empty(), "{}", self.reasons.join(". "));
        Ok(self)
    }
}
/// Remember an objection and go on. Only trouble with the database ends the decision.
fn object(why: &mut Vec<String>, result: Result<()>) -> Result<()> {
    match result {
        Err(e) if e.is::<rusqlite::Error>() => Err(e),
        Err(e) => {
            let e = e.to_string();
            if !why.contains(&e) {
                why.push(e);
            }
            Ok(())
        }
        Ok(()) => Ok(()),
    }
}
struct Target<'a> {
    mids: &'a [i64],
    /// How full, how many and how early its episodes are.
    span: (bool, i64, i64),
    tags: &'a [i64],
    profile: i64,
    tv: bool,
}
pub struct Matching {
    /// Whether indexer flags count when films are compared.
    flags: bool,
    /// The kinds of subtitles in the picture that are accepted, or none when all are.
    subtitles: Option<Vec<String>>,
    /// How much of a season pack must be better than the files that are there.
    packs: (String, f64),
    limits: preferences::ReleaseLimits,
    profiles: restrictions::Rules,
    formats: policy::Profiles,
    criteria: profiles::Constraints,
    judge: quality::Judge,
    audio: audio::Rules,
    pub index: resolve::Index,
}
impl Matching {
    pub fn load(db: &Connection) -> Result<Self> {
        autotag::settle(db)?;
        Ok(Self {
            flags: preferences::flag(db, "prefer_flags")?,
            subtitles: if preferences::flag(db, "hardcoded_subs")? {
                None
            } else {
                let allowed = preferences::text(db, "hardcoded_allowed")?.to_lowercase();
                Some(allowed.split(',').filter(|s| !s.trim().is_empty()).map(str::to_owned).collect())
            },
            packs: (preferences::text(db, "pack_upgrade")?, preferences::percent(db, "pack_threshold")?),
            limits: preferences::ReleaseLimits::load(db)?,
            profiles: restrictions::Rules::load(db)?,
            formats: policy::Profiles::load(db)?,
            criteria: profiles::Constraints::load(db)?,
            judge: quality::Judge::load(db)?,
            audio: audio::Rules::load(db)?,
            index: resolve::Index::load(db)?,
        })
    }
    /// Rules shared by choosing a release and by checking it again just before it is sent.
    /// Starts from what is already against the release. As upstream, what needs the history is only
    /// looked at when nothing else is against it, and the drive comes last.
    fn judge(&self, db: &Connection, to: &Target, item: &Value, mut why: Vec<String>) -> Result<Decision> {
        let mut later = vec![];
        let first = *to.mids.first().context("No matching library title")?;
        let title = item["title"].as_str().context("Missing release title")?;
        let bytes = item["bytes"].as_u64().unwrap_or(0).min(i64::MAX as u64);
        let date = item["date"].as_str().unwrap_or_default();
        object(&mut why, self.limits.check(db, date, bytes))?;
        object(&mut why, self.criteria.wanted(item))?;
        if !to.tv
            && let Some(allowed) = &self.subtitles
            && let Some(found) = grade::hardcoded(title)
        {
            let lower = found.to_lowercase();
            if !allowed.iter().any(|a| lower.contains(a)) {
                why.push(format!("Hardcode subs found: {found}"));
            }
        }
        let source = item["source"].as_str().unwrap_or("");
        let rules = self.profiles.applying(db, to.tags, source)?;
        let preferred = restrictions::check(&rules, title, bytes, &mut why);
        let seeds = item["seeders"].as_u64();
        let flags = item["flags"].as_str().unwrap_or("");
        let mode = item["mode"].as_str().unwrap_or("");
        let grade = grade::read(title, to.tv);
        let subject =
            formats::Subject::release(title, to.tv, grade, bytes, flags)
                .speaking(item)
                .for_title(db, first)?;
        let protocol = releases::protocol(item);
        let waiting = self.formats.waiting(to.tags)?;
        if !waiting.allows(protocol) {
            why.push(format!("{} is not enabled for this {}", if protocol == "torrent" { "Torrent" } else { "Usenet" }, if to.tv { "series" } else { "movie" }));
        }
        let (custom, matched_formats) = self
            .formats
            .evaluate(to.profile, to.tags, title, &subject, seeds, &mut why);
        let wished = if to.tv { languages::ANY } else { quality::language(db, to.profile)? };
        if wished != languages::ANY {
            let language = if wished == languages::ORIGINAL { subject.original() } else { wished };
            let found = subject.languages();
            // Without details of the film, a release that names no language has the one that is assumed.
            let assumed = found == [languages::UNKNOWN] && language == subject.original();
            if !found.contains(&language) && !assumed {
                let names = found.iter().map(|n| languages::name(*n)).collect::<Vec<_>>().join(", ");
                let original = if wished == languages::ORIGINAL { "The original language " } else { "" };
                why.push(format!("{original}{} is wanted, but found {names}", languages::name(language)));
            }
        }
        let mut pleasing = true;
        if let Some(wish) = self.audio.wish(db, first)? {
            let usual: Vec<_> = item["multi"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
            let sound = wish.named(title, &usual);
            pleasing = wish.fits(&sound);
            why.extend(wish.refusal(&sound));
        }
        let bonus = self
            .criteria
            .score(to.tags, to.tv, &languages::claimed(title, languages::heard(item, to.tv), to.tv), source, seeds, flags, mode, &mut why);
        object(&mut why, self.criteria.serves(source, to.tv, to.tags))?;
        let candidate = quality::Candidate {
            grade,
            score: custom,
            title,
            tv: to.tv,
            feed: mode == "rss",
        };
        let mut files = std::collections::HashSet::new();
        let mut better = 0;
        let mut corrects = false;
        for mid in to.mids {
            let path: Option<String> = db
                .prepare_cached("SELECT path FROM media WHERE id=? AND quality>=0")?
                .query_row([mid], |r| r.get(0))
                .optional()?
                .flatten();
            // Every episode of a pack counts, also those that share a file.
            if path.is_some() && !files.insert(path.clone()) && !to.span.0 {
                continue;
            }
            if let Some(path) = path {
                let mut shared = db.prepare_cached("SELECT id FROM media WHERE path=?")?;
                for other in shared.query_map([&path], |r| r.get::<_, i64>(0))? {
                    if !to.mids.contains(&other?) {
                        object(&mut why, Err(anyhow::anyhow!("Episode file on disk contains more episodes than this release contains")))?;
                    }
                }
            }
            let existing = self.formats.existing(db, *mid)?;
            corrects |= existing.as_ref().is_some_and(|old| self.judge.corrects(grade, old.grade, to.tv));
            better += self.judge.objections(to.profile, &candidate, existing.as_ref(), to.span.0, &mut why, &mut later)? as usize;
            if let Some(old) = existing.filter(|_| to.tv && self.index.is_anime(db, *mid)) {
                object(&mut later, self.judge.same_group(&old, grade, subject.group()))?;
            }
        }
        if to.span.0 {
            object(&mut why, self.worth(better, to.mids.len()))?;
        }
        object(&mut why, quality::check_size(db, to.mids, to.tv, to.profile, grade.quality, bytes))?;
        let place = place(db, first)?;
        let base = std::path::Path::new("media");
        let home = if to.tv { folders::series(db, base, &place.series)? } else { folders::film(db, base, Some(first), &place.title)? };
        if why.is_empty() {
            if queue::blocklisted(db, to.mids, item)? {
                later.push("Release is blocklisted".into());
            }
            if to.tv {
                object(&mut later, restrictions::aired(db, &rules, to.mids, preferences::published(db, date)?))?;
            }
            why = later;
        }
        if why.is_empty() {
            object(&mut why, preferences::room_for(db, &home, to.tv, bytes))?;
        }
        let mut delay = waiting.delay(protocol);
        if waiting.prefers(protocol) && (corrects || waiting.bypassed(self.judge.is_best(to.profile, grade.quality), custom)) {
            delay = 0;
        }
        if delay > 0 && ready(db, to.mids, date, delay)? <= now(db)? {
            delay = 0;
        }
        let usenet = protocol == "usenet";
        let priority: i64 = db
            .prepare_cached(
                "SELECT s.priority FROM target_sources s JOIN effective_sources e ON e.id=s.source WHERE e.name=? AND s.target=?",
            )?
            .query_row(params![source, if to.tv { 1 } else { 2 }], |r| r.get(0))
            .optional()?
            .unwrap_or(25);
        let log = |n: Option<u64>| match n.unwrap_or(0) {
            0 => 0,
            n => (n as f64).log10().round_ties_even() as i64,
        };
        let age = match preferences::published(db, date)?.filter(|_| usenet) {
            None => 0,
            Some(time) => {
                let now: i64 = db
                    .prepare_cached("SELECT unixepoch()")?
                    .query_row([], |r| r.get(0))?;
                match (now - time).max(0) as f64 / 3600. {
                    h if h < 1. => 1000,
                    h if h <= 24. => 100,
                    h if h <= 168. => 10,
                    h => -((h / 24.).log10().round_ties_even() as i64),
                }
            }
        };
        let score = custom + preferred + bonus;
        Ok(Decision {
            mids: to.mids.to_vec(),
            order: (
                self.judge.standing(to.profile, grade),
                pleasing,
                score,
                waiting.prefers(protocol),
                to.span,
                -priority,
                if !to.tv && self.flags { profiles::flag_worth(flags) } else { 0 },
                if usenet { 0 } else { log(seeds) },
                if usenet { 0 } else { log(item["peers"].as_u64()) },
                age,
                quality::size_order(db, to.mids, to.tv, to.profile, grade.quality, bytes)?,
            ),
            score,
            format_score: custom,
            matched_formats,
            delay,
            grade,
            bytes,
            name: None,
            reasons: why,
            requested: true,
        })
    }
    /// Whether enough episodes of a season pack are better than the files that are there.
    fn worth(&self, better: usize, all: usize) -> Result<()> {
        let share = better as f64 / all as f64 * 100.;
        let (mode, threshold) = &self.packs;
        let enough = match mode.as_str() {
            "any" => better > 0,
            "threshold" => share >= *threshold,
            _ => better == all,
        };
        let share = (share * 100.).round() / 100.;
        ensure!(enough, "Season pack does not meet the upgrade criteria. Upgradable: {better}/{all} ({share}%), Mode: {mode}, Threshold: {threshold}%");
        Ok(())
    }
    /// A feed may not bring back what was sent within twelve hours, unless it is an upgrade. Without
    /// completed download handling nobody knows how that download ended, so then time is no limit.
    fn recent(&self, db: &Connection, to: &Target, mid: i64, new: &Decision, name: &str) -> Result<()> {
        let sent = db
            .prepare_cached("SELECT j.id,j.title,coalesce(a.bytes,0),coalesce(f.body,''),h.stamp>datetime('now','-12 hours') FROM job_history h JOIN jobs j ON j.id=h.job LEFT JOIN automation_jobs a ON a.job=j.id LEFT JOIN release_flags f ON f.job=j.id LEFT JOIN transfer_state s ON s.job=j.id WHERE h.id=(SELECT max(x.id) FROM job_history x JOIN job_media g ON g.job=x.job WHERE g.media_id=? AND x.state IN ('Sent','Blocked','Completed')) AND h.state='Sent' AND coalesce(s.ignored,0)=0")?
            .query_row([mid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, u64>(2)?, r.get::<_, String>(3)?, r.get::<_, bool>(4)?))
            })
            .optional()?;
        let Some((job, title, bytes, context, fresh)) = sent else {
            return Ok(());
        };
        if !fresh && option(db, "auto")? == "1" {
            return Ok(());
        }
        let grade = upgrade::job_grade(db, job)?.unwrap_or_else(|| grade::read(&title, to.tv));
        let flags = context.split_once('|').map_or("", |(_, flags)| flags);
        let subject = formats::Subject::release(&title, to.tv, grade, bytes, flags).for_title(db, mid)?.as_grabbed(db, job)?;
        let old = quality::Existing {
            grade,
            score: self.formats.score(to.profile, to.tags, &title, &subject).0,
            group: None,
            age: 0,
        };
        let new = quality::Candidate { grade: new.grade, score: new.format_score, title: name, tv: to.tv, feed: true };
        self.judge
            .regrab(to.profile, &new, &old)
            .context("A release of equal or better quality was sent recently")
    }
    /// Whole seasons first, then fewer episodes, or more of them for anime, then the earliest.
    fn span(&self, db: &Connection, mids: &[i64], full: bool) -> Result<(bool, i64, i64)> {
        let Some(first) = db
            .prepare_cached("SELECT season*100000+episode FROM details WHERE media_id=? AND series IS NOT NULL")?
            .query_row([mids[0]], |r| r.get::<_, i64>(0))
            .optional()?
        else {
            return Ok((false, 0, 0));
        };
        let count = mids.len() as i64;
        let count = if self.index.is_anime(db, mids[0]) { count } else { -count };
        Ok((full, count, -first))
    }
    /// A release that may be taken without asking anybody.
    pub fn decide(&self, db: &Connection, item: &Value, scope: &Scope) -> Result<Decision> {
        self.weigh(db, item, scope)?.accepted()
    }
    /// What a release is and everything against it. Fails when it is for nothing in the library.
    pub fn weigh(&self, db: &Connection, item: &Value, scope: &Scope) -> Result<Decision> {
        let mut why: Vec<String> = vec![];
        let title = item["title"].as_str().context("Missing release title")?;
        let url = item["url"].as_str().context("Missing release link")?;
        ensure!(valid(url), "Invalid release link");
        let known: Option<String> = db.prepare_cached("SELECT state FROM jobs WHERE url=?")?.query_row([url], |r| r.get(0)).optional()?;
        match known.as_deref() {
            Some("Blocked") | None => (),
            Some(_) => why.push("Already queued, completed or blocked".into()),
        }
        let look = self.index.identify(db, title, item)?;
        let tv = look.info.is_some();
        if let Some(info) = &look.info {
            if let Some(id) = look.other {
                bail!("{} matches an alias for series with TVDB ID: {id}", info.title);
            }
            ensure!(look.series.is_some(), "Unknown Series");
            if info.split {
                why.push("Split episode releases are not supported".into());
            }
            if info.multi_season() {
                why.push("Multi-season release, not grabbed automatically. Grab it from interactive search to import all seasons".into());
            }
            if look.mids.is_empty() {
                let other = why.into_iter().find(|w| w.starts_with("Split") || w.starts_with("Multi"));
                bail!(other.unwrap_or_else(|| "Unable to identify correct episode(s) using release name and scene mappings".into()));
            }
        }
        let mut mids = look.mids;
        let asked: Vec<i64> = match scope {
            Scope::Title(id) => vec![*id],
            Scope::Some(ids) => ids.clone(),
            Scope::Any => item["mids"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect(),
        };
        if !tv && mids.is_empty() && look.same.is_empty() {
            for mid in &asked {
                if self.index.asked(db, title, item, *mid)? {
                    mids.push(*mid);
                    break;
                }
            }
        }
        if !look.same.is_empty() {
            // As upstream, an ID or the film that was searched for settles which one is meant.
            let same = &look.same;
            let linked = |mid: &i64| -> Result<bool> {
                Ok(item["tmdb"].as_i64().is_some_and(|n| n > 0)
                    && db
                        .prepare_cached("SELECT 1 FROM details WHERE media_id=? AND provider='tmdb' AND external_id=?")?
                        .exists(params![mid, item["tmdb"].as_i64()])?)
            };
            for mid in same {
                if linked(mid)? {
                    mids.push(*mid);
                }
            }
            if mids.is_empty() {
                mids.extend(same.iter().filter(|mid| asked.contains(mid)));
            }
            ensure!(mids.len() == 1, "Multiple movies with this title and year");
        }
        let mid = *mids.first().with_context(|| {
            let what = if item["mode"] == "push" { "existing movie in Library" } else { "correct movie" };
            format!("Unknown Movie. Unable to match to {what} using release title.")
        })?;
        let requested = match scope {
            Scope::Any => true,
            Scope::Title(id) => {
                if tv && look.info.as_ref().unwrap().full {
                    why.push("Full season pack".into());
                }
                mids.contains(id)
            }
            Scope::Some(ids) => ids.iter().any(|id| mids.contains(id)),
        };
        if !requested {
            why.push(if tv { "Episode wasn't requested" } else { "Wrong movie" }.into());
        }
        let mut row = db.prepare_cached("SELECT m.monitored,m.target,m.tags,CASE WHEN m.air='' THEN EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb') ELSE unixepoch(m.air)>unixepoch()+86400 END,EXISTS(SELECT 1 FROM wantable WHERE id=m.id) OR ?2 AND NOT EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND j.state IN ('Queued','Awaiting import')) FROM media m WHERE m.id=?1")?;
        let any = item["any"] == true;
        let rows = mids
            .iter()
            .map(|id| {
                Ok(row.query_row(params![id, any], |r| {
                    Ok((
                        r.get::<_, bool>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, bool>(4)?,
                    ))
                })?)
            })
            .collect::<Result<Vec<_>>>()?;
        if look.info.as_ref().is_some_and(|i| i.full)
            && rows.iter().any(|r| r.3)
            && !restrictions::early(&self.profiles.applying(db, &tags::read(&rows[0].2), item["source"].as_str().unwrap_or_default())?)
        {
            why.push("Full season release rejected. All episodes haven't aired yet.".into());
        }
        if tv
            && let Scope::Some(ids) = scope
            && ids.len() > 1
            && !look.info.as_ref().is_some_and(|i| i.full)
        {
            why.extend(whole_season(db, mid, ids, item["source"].as_str().unwrap_or_default())?);
        }
        let mut idle = false;
        if tv {
            let rests: bool = db
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM details d JOIN series_choices c ON c.series=d.series WHERE d.media_id=? AND c.monitored=0)")?
                .query_row([mid], |r| r.get(0))?;
            if !any && rests {
                why.push("Series is not monitored".into());
                idle = true;
            } else if !any && rows.iter().any(|r| !r.0) {
                why.push(if rows.len() == 1 { "Episode is not monitored" } else { "One or more episodes is not monitored" }.into());
                idle = true;
            }
        } else if !any && !rows[0].0 {
            why.push("Movie is not monitored".into());
            idle = true;
        }
        if !idle && rows.iter().any(|r| !r.4) {
            why.push("No matching monitored title currently eligible".into());
        }
        // A search a person asked for may find a film before its release.
        if !tv && item["user"] != true && item["mode"] != "interactive" {
            object(&mut why, availability::check(db, mid))?;
        }
        let (profile, tags) = (rows[0].1, tags::read(&rows[0].2));
        let target = Target {
            span: self.span(db, &mids, look.info.as_ref().is_some_and(|i| i.full))?,
            mids: &mids,
            tags: &tags,
            profile,
            tv,
        };
        let mut decision = self.judge(db, &target, item, why)?;
        if item["mode"] == "rss" && decision.reasons.is_empty() {
            let mut why = vec![];
            for mid in &mids {
                object(&mut why, self.recent(db, &target, *mid, &decision, title))?;
            }
            decision.reasons = why;
        }
        // The same address can only wait once in the queue.
        if known.as_deref() == Some("Blocked") && decision.reasons.is_empty() {
            decision.reasons.push("Release is blocklisted".into());
        }
        Ok(Decision { name: look.name, requested, ..decision })
    }
}
fn now(db: &Connection) -> Result<i64> {
    Ok(db.prepare_cached("SELECT unixepoch()")?.query_row([], |r| r.get(0))?)
}
/// When the releases were published that wait for any of these titles.
fn waiting_dates(db: &Connection, mids: &[i64]) -> Result<Vec<String>> {
    Ok(db
        .prepare_cached("SELECT coalesce(json_extract(d.body,'$.date'),'') FROM deferred d WHERE EXISTS(SELECT 1 FROM json_each(coalesce(json_extract(d.body,'$.mids'),json_array(d.mid))) w JOIN json_each(?) m ON m.value=w.value)")?
        .query_map([json!(mids).to_string()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
/// When a release with this delay may be taken. The oldest that waits for the same title counts for all.
fn ready(db: &Connection, mids: &[i64], date: &str, delay: i64) -> Result<i64> {
    let mut oldest = match preferences::published(db, date)? {
        Some(time) => time,
        None => now(db)?,
    };
    for other in waiting_dates(db, mids)? {
        // It has to be older than the delay, not just as old.
        oldest = oldest.min(preferences::published(db, &other)?.map_or(i64::MAX, |time| time + 1));
    }
    Ok(oldest.saturating_add(delay.saturating_mul(60)))
}
pub fn explain(db: &Connection, result: &mut Value) -> Result<()> {
    let matching = Matching::load(db)?;
    for item in result["items"].as_array_mut().context("Invalid results")? {
        match matching.weigh(db, item, &Scope::Any) {
            Ok(d) => {
                item["score"] = json!(d.score);
                item["customFormatScore"] = json!(d.format_score);
                item["delay"] = json!(d.delay);
                item["quality"] = json!(d.grade.quality);
                item["mediaId"] = json!(d.mids[0]);
                let (kind, title): (String, String) = db.prepare_cached("SELECT kind,title FROM media WHERE id=?")?.query_row([d.mids[0]], |r| Ok((r.get(0)?, r.get(1)?)))?;
                item["kind"] = json!(kind);
                item["match"] = json!(title);
                if !d.reasons.is_empty() {
                    item["reason"] = json!(d.reasons.join(". "));
                }
            }
            Err(e) if e.is::<rusqlite::Error>() => return Err(e),
            Err(e) => item["reason"] = json!(e.to_string()),
        }
    }
    Ok(())
}
/// A targeted search may return loosely related titles. Only those it was for can be enqueued.
pub(crate) fn queue_matches(
    db: &mut Connection,
    items: &[Value],
    scope: &Scope,
    how: How,
) -> Result<usize> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let count = queue_in_transaction(&tx, items, scope, how)?;
    tx.commit()?;
    Ok(count)
}
fn queue_in_transaction(
    tx: &rusqlite::Transaction<'_>,
    items: &[Value],
    scope: &Scope,
    how: How,
) -> Result<usize> {
    let matching = Matching::load(tx)?;
    let auto = how != How::Review && option(&tx, "dispatch")? == "1";
    let mut count = 0;
    {
        let mut add = tx.prepare("INSERT OR IGNORE INTO jobs(title,url,media_id) VALUES(?,?,?)")?;
        let mut ranked = Vec::new();
        for item in items {
            let title = item["title"].as_str().context("Missing release title")?;
            let url = item["url"].as_str().context("Missing release link")?;
            let Decision {
                mids,
                order,
                score,
                delay,
                grade,
                bytes,
                ..
            } = match matching.decide(&tx, item, scope) {
                Ok(decision) => decision,
                Err(e) if e.is::<rusqlite::Error>() => return Err(e),
                Err(_) => continue,
            };
            let source = item["source"].as_str().unwrap_or("");
            let flags = item["flags"].as_str().unwrap_or("");
            let mode = item["mode"].as_str().unwrap_or("");
            let mid = mids[0];
            // What waits for one of the same titles is compared with it when the delays are checked.
            let alike = mode != "push" && !waiting_dates(tx, &mids)?.is_empty();
            if how == How::Schedule && item["released"] != true && (delay > 0 || alike) {
                let mut item = item.clone();
                item["mids"] = json!(mids);
                if preferences::published(tx, item["date"].as_str().unwrap_or_default())?.is_none() {
                    item["date"] = tx.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')", [], |r| r.get::<_, String>(0))?.into();
                }
                let due = if delay > 0 { ready(tx, &mids, item["date"].as_str().unwrap_or_default(), delay)? } else { now(tx)? };
                tx.prepare_cached("INSERT OR IGNORE INTO deferred(url,mid,score,quality,source,body,ready) SELECT ?1,?2,?3,?4,?5,?6,?7 WHERE NOT EXISTS(SELECT 1 FROM jobs WHERE url=?1)")?.execute(params![url,mid,score,grade.quality,source,item.to_string(),due])?;
                continue;
            }
            ranked.push((
                order,
                mids,
                title,
                url,
                source,
                bytes,
                item["seeders"].as_i64(),
                item["released"] == true,
                format!("{mode}|{flags}"),
                grade,
                item["date"].as_str().unwrap_or_default(),
                match item["protocol"].as_str().unwrap_or_default() {
                    "" if releases::protocol(item) == "torrent" => "torrent",
                    known => known,
                },
                item["hash"].as_str(),
                item["client"].as_str().unwrap_or_default(),
                item,
            ));
        }
        ranked.sort_by_key(|item| std::cmp::Reverse(item.0));
        // Each title is taken once, so a pack and its single episodes are never sent together.
        let mut taken = HashMap::new();
        for (_, mids, title, url, source, bytes, seeds, delayed, flag_context, grade, date, protocol, hash, named, item) in ranked {
            if let Some(job) = mids.iter().find_map(|mid| taken.get(mid)) {
                if auto {
                    tx.prepare_cached("INSERT INTO runners_up(job,body) VALUES(?,?)")?.execute(params![job, item.to_string()])?;
                }
                continue;
            }
            if add.execute(params![title, url, mids[0]])? != 1 {
                continue;
            }
            let job = tx.last_insert_rowid();
            for mid in mids {
                tx.prepare_cached("INSERT OR IGNORE INTO job_media(job,media_id) VALUES(?,?)")?
                    .execute([job, mid])?;
                taken.insert(mid, job);
            }
            // A push may come from an indexer that is not set up here, and may name its client.
            let client = if auto && !named.is_empty() {
                named.to_owned()
            } else if auto && flag_context.starts_with("push|") {
                route(tx, source)?.unwrap_or_else(|| clients::ANY.to_owned())
            } else if auto {
                tx.prepare_cached("SELECT coalesce(nullif(r.client,''),'*') FROM providers p LEFT JOIN routes r ON p.name=r.provider WHERE p.enabled=1 AND p.name=? AND (?=0 OR EXISTS(SELECT 1 FROM deferred_routes dr WHERE dr.url=? AND dr.source=p.name AND dr.client=coalesce(nullif(r.client,''),'*')))")?.query_row(params![source,delayed,url],|r|r.get::<_,String>(0)).optional()?.unwrap_or_default()
            } else {
                String::new()
            };
            describe_job(tx, job, &Release { source, client: &client, bytes, seeds, context: &flag_context, date, protocol, hash }, grade)?;
            count += 1;
        }
    }
    Ok(count)
}
struct Release<'a> {
    source: &'a str,
    client: &'a str,
    bytes: u64,
    seeds: Option<i64>,
    /// Who asked for it, and its indexer flags.
    context: &'a str,
    date: &'a str,
    protocol: &'a str,
    hash: Option<&'a str>,
}
/// Everything that is remembered about a release beside its name and address.
fn describe_job(tx: &Connection, job: i64, release: &Release, grade: grade::Grade) -> Result<()> {
    tx.execute(
        "INSERT INTO automation_jobs(job,source,client,bytes) VALUES(?,?,?,?)",
        params![job, release.source, release.client, release.bytes],
    )?;
    tx.execute("INSERT OR REPLACE INTO release_data(job,seeds) VALUES(?,?)", params![job, release.seeds])?;
    upgrade::record_job(tx, job, grade)?;
    torrent::remember(tx, job, release.hash)?;
    tx.execute("INSERT OR REPLACE INTO release_flags(job,body) VALUES(?,?)", params![job, release.context])?;
    tx.execute("INSERT OR REPLACE INTO job_dates(job,published) VALUES(?,?)", params![job, release.date])?;
    tx.execute("INSERT OR REPLACE INTO job_protocol(job,protocol) VALUES(?,?)", params![job, release.protocol])?;
    Ok(())
}
/// Queue what a person chose, whatever speaks against it.
pub fn take(db: &mut Connection, item: &Value, mids: &[i64], grade: grade::Grade) -> Result<()> {
    let title = item["title"].as_str().context("Missing release title")?;
    let url = item["url"].as_str().context("Missing release link")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let known: Option<(i64, String)> = tx.query_row("SELECT id,state FROM jobs WHERE url=?", [url], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    if let Some((job, state)) = known {
        ensure!(!matches!(state.as_str(), "Queued" | "Awaiting import"), "This release is already in the queue");
        // The older one keeps its history. Its address belongs to the new one.
        tx.execute("UPDATE jobs SET url=NULL WHERE id=?", [job])?;
    }
    tx.execute("INSERT INTO jobs(title,url,media_id) VALUES(?,?,?)", params![title, url, mids.first()])?;
    let job = tx.last_insert_rowid();
    for mid in mids {
        tx.execute("INSERT OR IGNORE INTO job_media(job,media_id) VALUES(?,?)", [job, *mid])?;
    }
    let release = Release {
        source: item["source"].as_str().unwrap_or(""),
        client: "",
        bytes: item["bytes"].as_u64().unwrap_or(0),
        seeds: item["seeders"].as_i64(),
        context: &format!("interactive|{}", item["flags"].as_str().unwrap_or("")),
        date: item["date"].as_str().unwrap_or_default(),
        protocol: match item["protocol"].as_str().unwrap_or_default() {
            "" if releases::protocol(item) == "torrent" => "torrent",
            known => known,
        },
        hash: item["hash"].as_str(),
    };
    describe_job(&tx, job, &release, grade)?;
    if item["spoken"].is_array() {
        tx.execute("INSERT OR REPLACE INTO job_languages(job,body) VALUES(?,?)", params![job, item["spoken"].to_string()])?;
    }
    tx.commit()?;
    Ok(())
}

/// A person wants these now. One that no client takes stays in the queue.
pub fn grab_delayed(db: &mut Connection, kind: Option<&str>, ids: &[i64]) -> Result<()> {
    ensure!(
        !ids.is_empty() && ids.len() <= 500,
        "Select 1 to 500 delayed releases"
    );
    let mut chosen = vec![];
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for id in ids {
        if *id >= 0 {
            return Err(Status(404, "Select a delayed queue item".into()).into());
        }
        let (url,source,mid,raw):(String,String,i64,String)=tx.prepare_cached("SELECT d.url,d.source,d.mid,d.body FROM deferred_handles h JOIN deferred d ON d.url=h.url JOIN media m ON m.id=d.mid LEFT JOIN providers p ON p.name=d.source WHERE h.id=-?1 AND (p.enabled=1 OR json_extract(d.body,'$.mode')='push') AND (?2 IS NULL OR m.kind=?2)")?.query_row(params![id,kind],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).context("No matching delay on an enabled indexer")?;
        let mut item: Value = serde_json::from_str(&raw)?;
        ensure!(
            item["url"] == url && item["source"] == source,
            "Delayed release changed"
        );
        item["released"] = json!(true);
        let client = item["client"].as_str().map(str::to_owned);
        ensure!(
            queue_in_transaction(&tx, &[item], &Scope::Some(vec![mid]), How::Schedule)? == 1,
            "Release no longer eligible or already queued"
        );
        tx.execute("DELETE FROM deferred WHERE url=?", [&url])?;
        chosen.push((url, client));
    }
    tx.commit()?;
    let mut problem = None;
    for (url, client) in chosen {
        if let Err(e) = send_now(db, &url, client.as_deref()) {
            problem = Some(e);
        }
    }
    problem.map_or(Ok(()), |e| bail!("{}. The release stays in the queue.", e.to_string().trim_end_matches('.')))
}
/// What to look for on the indexers.
#[derive(Clone, Debug)]
pub enum Wish {
    /// Everything new.
    Feed,
    Title(i64),
    /// Several episodes of one season, searched for together.
    Season(Vec<i64>),
    /// One episode that the search for its season didn't find, and the indexers that only give season packs.
    /// The others have a limit for these.
    Left(i64, Vec<i64>),
}
pub struct Place {
    pub kind: String,
    pub title: String,
    pub tmdb: Option<i64>,
    pub series: String,
    pub season: i64,
    pub episode: i64,
    pub air: String,
    pub subtitle: String,
}
pub fn place(db: &Connection, mid: i64) -> Result<Place> {
    Ok(db.prepare_cached("SELECT m.kind,m.title,CASE WHEN d.provider='tmdb' THEN coalesce(s.tmdb,d.external_id) END,coalesce(d.series,''),coalesce(d.season,-1),coalesce(d.episode,-1),m.air,coalesce(d.subtitle,'') FROM media m LEFT JOIN details d ON d.media_id=m.id LEFT JOIN shows s ON s.series=d.series WHERE m.id=?")?
        .query_row([mid], |r| {
            Ok(Place {
                kind: r.get(0)?,
                title: r.get(1)?,
                tmdb: r.get(2)?,
                series: r.get(3)?,
                season: r.get(4)?,
                episode: r.get(5)?,
                air: r.get(6)?,
                subtitle: r.get(7)?,
            })
        })?)
}
/// The questions to ask for one wish. Series are named by episode, by date or by absolute number.
pub fn queries(db: &Connection, wish: &Wish) -> Result<Vec<Fields>> {
    let mids = match wish {
        Wish::Feed => return Ok(vec![Fields::from([("q".into(), String::new())])]),
        Wish::Title(mid) | Wish::Left(mid, _) => std::slice::from_ref(mid),
        Wish::Season(mids) => mids,
    };
    let to = place(db, *mids.first().context("Nothing to search for")?)?;
    let ask_as = |other: Option<&str>, q: String, season: Option<String>, ep: Option<String>| {
        let mut f = Fields::from([
            ("q".to_owned(), q),
            ("target_kind".to_owned(), to.kind.clone()),
        ]);
        let named = to.kind == "movie" || season.is_some();
        for (key, value) in [
            ("target_tmdb", to.tmdb.filter(|_| named && other.is_none()).map(|n| n.to_string())),
            (
                "target_title",
                Some(other.unwrap_or(&to.series).to_owned()).filter(|s| named && !s.is_empty()),
            ),
            ("target_season", season),
            ("target_ep", ep),
        ] {
            if let Some(value) = value {
                f.insert(key.into(), value);
            }
        }
        f
    };
    let ask = |q, season, ep| ask_as(None, q, season, ep);
    if to.kind == "movie" || to.series.is_empty() {
        let mut f = ask(to.title.clone(), None, None);
        // Every name of a film, for indexers that are asked by name.
        if to.kind == "movie"
            && let Some(film) = trackers::criteria(db, wish)?.pop()
            && let Some(year) = film.year
        {
            f.insert("target_names".into(), json!(film.titles).to_string());
            f.insert("target_year".into(), year.to_string());
            f.insert("target_imdb".into(), film.imdb.trim_start_matches("tt").to_owned());
        }
        return Ok(vec![f]);
    }
    let plain = |s: &str| {
        library::plain(s).split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let name = plain(&to.series);
    // Names from TheXEM for one scene season. The first is always the series itself.
    let names = scene::names_of(db, &to.series)?;
    let titles = |season: i64| {
        let mut seen = std::collections::HashSet::from([name.to_lowercase()]);
        let mut out = vec![(None, name.clone())];
        for n in names.iter().filter(|n| n.season < 0 || n.season == season) {
            let other = plain(&n.title);
            if seen.insert(other.to_lowercase()) {
                out.push((Some(n.title.as_str()), other));
            }
        }
        out
    };
    let kind = resolve::kind(db, &to.series)?;
    let season = matches!(wish, Wish::Season(_));
    if to.season == 0 {
        let mut out = vec![];
        for mid in mids {
            let to = place(db, *mid)?;
            let row = scene::of(db, *mid)?;
            let (season, episode) = (row.season.unwrap_or(0), row.episode.unwrap_or(to.episode));
            for (other, name) in titles(season) {
                out.push(ask_as(
                    other,
                    format!("{name} S{season:02}E{episode:02}"),
                    Some(season.to_string()),
                    Some(episode.to_string()),
                ));
                if !to.subtitle.is_empty() {
                    out.push(ask(format!("{name} {}", library::plain(&to.subtitle)), None, None));
                }
            }
        }
        return Ok(out);
    }
    if kind == resolve::Kind::Anime {
        let numbers = resolve::absolute(&resolve::episodes(db, &to.series)?);
        let mut whole = vec![];
        let mut single = vec![];
        for mid in mids {
            let row = scene::of(db, *mid)?;
            let scene_season = row.season.unwrap_or(to.season);
            if season {
                // A season's own name needs no number.
                for n in names.iter().filter(|n| n.season == scene_season) {
                    let own = plain(&n.title);
                    if episode::clean(&n.title) != episode::clean(&to.series) && !whole.contains(&own) {
                        whole.push(own);
                    }
                }
            }
            if let Some(n) = row.absolute.or(numbers.get(mid).copied()) {
                single.extend(titles(scene_season).into_iter().map(|(_, name)| format!("{name} {n:02}")));
            }
        }
        let mut out: Vec<_> = whole.into_iter().chain(single).map(|q| ask(q, None, None)).collect();
        for mid in mids.iter().filter(|_| !season) {
            let row = scene::of(db, *mid)?;
            let (season, episode) = (row.season.unwrap_or(to.season), row.episode.unwrap_or(to.episode));
            for (other, name) in titles(season) {
                let mut f = ask_as(other, format!("{name} S{season:02}E{episode:02}"), Some(season.to_string()), Some(episode.to_string()));
                f.insert("target_standard".into(), "1".into());
                out.push(f);
            }
        }
        for f in &mut out {
            f.insert("target_anime".into(), "1".into());
        }
        return Ok(out);
    }
    if kind == resolve::Kind::Daily && !to.air.is_empty() {
        if !season {
            let day = to.air.get(5..).unwrap_or_default().replace('-', "/");
            return Ok(vec![ask(
                format!("{name} {}", to.air.replace('-', " ")),
                to.air.get(..4).map(str::to_owned),
                Some(day),
            )]);
        }
        let mut years = std::collections::BTreeSet::new();
        for mid in mids {
            years.extend(place(db, *mid)?.air.get(..4).map(str::to_owned));
        }
        return Ok(years
            .into_iter()
            .map(|year| ask(format!("{name} {year}"), Some(year), None))
            .collect());
    }
    // One library season can have been released as several.
    let mut groups = std::collections::BTreeMap::<i64, Vec<i64>>::new();
    for mid in mids {
        let row = scene::of(db, *mid)?;
        let number = match row.episode {
            Some(n) => n,
            None => place(db, *mid)?.episode,
        };
        groups.entry(row.season.unwrap_or(to.season)).or_default().push(number);
    }
    let mut out = vec![];
    // A wish for a whole season stays one, unless it was released in parts.
    let parts = groups.len() > 1;
    for (number, episodes) in groups {
        let one = !season || parts && episodes.len() == 1;
        for (other, name) in titles(number) {
            out.push(if one {
                ask_as(
                    other,
                    format!("{name} S{number:02}E{:02}", episodes[0]),
                    Some(number.to_string()),
                    Some(episodes[0].to_string()),
                )
            } else {
                ask_as(other, format!("{name} S{number:02}"), Some(number.to_string()), None)
            });
        }
    }
    Ok(out)
}
/// Ask every question and return each release once.
pub fn ask(db: &Connection, wish: &Wish, mode: &str) -> Result<(Vec<Value>, usize)> {
    let mut items: Vec<Value> = vec![];
    let mut errors = 0;
    let mut seen = std::collections::HashSet::new();
    match wish {
        _ if indexer::none(db, mode)? => (),
        Wish::Feed => (),
        Wish::Title(mid) | Wish::Left(mid, _) => titles::searched(db, &[*mid])?,
        Wish::Season(mids) => titles::searched(db, mids)?,
    }
    let about = trackers::criteria(db, wish)?;
    let mut questions = queries(db, wish)?;
    let generic = !questions.is_empty();
    if !generic {
        let tv = if matches!(about.first().map(|c| &c.want), Some(trackers::Want::Film)) { "movie" } else { "episode" };
        questions.push(Fields::from([("target_kind".into(), tv.into())]));
    }
    if let Wish::Left(_, packs) = wish {
        // The search for a season of anime has already asked for each absolute number.
        if questions.iter().any(|f| f.contains_key("target_standard")) {
            questions.retain(|f| f.contains_key("target_standard"));
        }
        let spent = indexer::spent(db, packs)?;
        for f in &mut questions {
            f.insert("target_spent".into(), spent.clone());
        }
        // However many names a series has, an episode counts once.
        if let Some(f) = questions.first_mut() {
            f.insert("target_counts".into(), "1".into());
        }
    }
    for (n, f) in questions.iter().enumerate() {
        // Trackers with requests of their own are asked once, about everything.
        let mut result = indexer::ask(db, f, generic, if n == 0 { &about } else { &[] }, mode)?;
        errors += result["errors"]
            .as_array()
            .context("Missing provider status")?
            .len();
        let Value::Array(found) = result["items"].take() else {
            bail!("Invalid search response")
        };
        items.extend(found.into_iter().filter(|item| {
            seen.insert((
                item["indexerId"].as_i64(),
                item["url"].as_str().unwrap_or_default().to_owned(),
            ))
        }));
    }
    Ok((items, errors))
}
pub(crate) fn search_for(db: &mut Connection, wish: &Wish, how: How) -> Result<(usize, usize)> {
    search_with(db, wish, how, false)
}
fn search_with(db: &mut Connection, wish: &Wish, how: How, any: bool) -> Result<(usize, usize)> {
    let (scope, mode) = match wish {
        Wish::Feed => (Scope::Any, "rss"),
        Wish::Title(mid) | Wish::Left(mid, _) => (Scope::Title(*mid), "automatic"),
        Wish::Season(mids) => (Scope::Some(mids.clone()), "automatic"),
    };
    let (mut items, errors) = ask(db, wish, mode)?;
    if how != How::Schedule && !matches!(wish, Wish::Feed) {
        for item in &mut items {
            item["user"] = json!(true);
            item["any"] = json!(any);
        }
    }
    Ok((queue_matches(db, &items, &scope, how)?, errors))
}
pub fn poll(db: &mut Connection, scheduled: bool) -> Result<String> {
    let _guard = POLL
        .try_lock()
        .map_err(|_| anyhow::anyhow!("RSS Sync already running"))?;
    let (count, errors) = search_for(db, &Wish::Feed, How::Schedule)?;
    let mut note = format!("RSS Sync queued {count} releases. {errors} indexers failed.");
    // A cycle does this in steps of its own.
    if !scheduled {
        release_due(db)?;
        if option(db, "dispatch")? == "1" {
            note = format!("{note} {}", dispatch(db)?);
        }
    }
    Ok(note)
}
fn how(scheduled: bool) -> How {
    if scheduled { How::Schedule } else { How::Review }
}
/// Every eligible episode in the same season, when they are worth searching for together.
fn season_of(db: &Connection, mid: i64, missing: bool) -> Result<Vec<i64>> {
    Ok(db.prepare_cached("SELECT e.id FROM details w JOIN details d ON d.series=w.series COLLATE NOCASE AND d.season=w.season JOIN eligible e ON e.id=d.media_id WHERE w.media_id=?1 AND (?2=0 OR e.unmet=1) ORDER BY d.episode")?
        .query_map(params![mid, missing], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn wanted(db: &mut Connection, scheduled: bool) -> Result<String> {
    let _guard = POLL
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Search already running"))?;
    let limit = option(db, "backlog")?
        .parse::<usize>()
        .unwrap_or(3)
        .clamp(1, 10);
    let mut cursor = db
        .query_row(
            "SELECT value FROM task_state WHERE name='cursor'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .unwrap_or_default();
    let mut wrapped = cursor.is_empty();
    let mut asked = std::collections::HashSet::<i64>::new();
    let (mut searches, mut titles, mut n, mut bad) = (0, 0, 0, 0);
    while searches < limit {
        let row = db
            .prepare_cached(if scheduled {
                "SELECT id,key FROM eligible WHERE key>? AND unmet=1 ORDER BY key LIMIT 1"
            } else {
                "SELECT id,key FROM wantable WHERE key>? AND unmet=1 ORDER BY key LIMIT 1"
            })?
            .query_row([&cursor], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .optional()?;
        let Some((mid, key)) = row else {
            state(db, "cursor", "")?;
            if wrapped || searches > 0 {
                break;
            }
            wrapped = true;
            cursor.clear();
            continue;
        };
        if !asked.contains(&mid) {
            let together = season_of(db, mid, true)?;
            let wish = if together.len() > 1 {
                asked.extend(&together);
                titles += together.len();
                Wish::Season(together)
            } else {
                titles += 1;
                Wish::Title(mid)
            };
            let (count, errors) = search_for(db, &wish, how(scheduled))?;
            n += count;
            bad += errors;
            searches += 1;
        }
        state(db, "cursor", &key)?;
        cursor = key;
    }
    Ok(format!(
        "Searched {titles} wanted titles. Queued {n}. {bad} failed requests."
    ))
}
/// Search for whole seasons, because the person asked.
pub fn search_series(db: &mut Connection, series: &str, season: Option<i64>) -> Result<String> {
    let mut wishes = vec![];
    let seasons = db
        .prepare("SELECT min(e.id) FROM details d JOIN eligible e ON e.id=d.media_id WHERE d.series=?1 COLLATE NOCASE AND (?2 IS NULL OR d.season=?2) GROUP BY d.season ORDER BY d.season")?
        .query_map(params![series, season], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    for mid in seasons {
        wishes.push(together(season_of(db, mid, false)?));
    }
    search_all(db, &wishes, false, option(db, "episode_search")? == "1")
}
/// Search one by one for the episodes without a file that the search for their season left open.
/// Returns how many were searched for and queued, and the requests that failed.
fn search_left(db: &mut Connection, mids: &[i64]) -> Result<(usize, usize, usize)> {
    let (mut searches, mut queued, mut failed) = (0, 0, 0);
    // Specials are always searched for one by one.
    if place(db, mids[0])?.season == 0 {
        return Ok((0, 0, 0));
    }
    let mut packs = vec![];
    let sources = db
        .prepare("SELECT a.id,a.label FROM season_only o JOIN api_ids a ON a.id=o.source AND a.domain='indexer'")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, name) in sources {
        if whole_season(db, mids[0], mids, &name)?.is_some() {
            packs.push(id);
        }
    }
    for mid in mids {
        ensure!(running(), "Stopped before every search was done");
        // An earlier release can have brought this episode, too.
        if !db.prepare_cached("SELECT 1 FROM eligible WHERE id=? AND quality<0")?.exists([mid])? {
            continue;
        }
        if !indexer::any_left(db, &packs)? {
            break;
        }
        let (n, bad) = search_with(db, &Wish::Left(*mid, packs.clone()), How::Search, false)?;
        searches += 1;
        queued += n;
        failed += bad;
    }
    Ok((searches, queued, failed))
}
/// Search for exactly these titles, whether they are monitored or not.
pub fn search_chosen(db: &mut Connection, ids: &[i64]) -> Result<String> {
    search_all(db, &ids.iter().map(|id| Wish::Title(*id)).collect::<Vec<_>>(), true, false)
}
/// The films of a search that may take a release: those without a file, and those whose profile allows upgrades.
pub fn improvable(db: &Connection, ids: &[i64]) -> Result<Vec<i64>> {
    let mut st = db.prepare_cached("SELECT 1 FROM media m LEFT JOIN profiles p ON p.id=m.target WHERE m.id=? AND (m.quality<0 OR coalesce(p.upgrades,1))")?;
    let mut out = vec![];
    for id in ids {
        if st.exists([id])? {
            out.push(*id);
        }
    }
    Ok(out)
}
/// Search for every title without a file, or for those whose file may still improve.
pub fn search_wanted(db: &mut Connection, tv: bool, missing: bool, only: &Value) -> Result<String> {
    let monitored = only["monitored"] != false;
    // The numbers of qualities and series are those of the Sonarr API.
    let mut only = only.clone();
    if let Some(ids) = only["quality"].as_array() {
        only["quality"] = ids.iter().filter_map(|n| grade::from_tv(n.as_i64()?)).collect();
    }
    let rows = db
        .prepare(&format!(
            "SELECT m.id,coalesce(d.series,''),coalesce(d.season,0) FROM media m LEFT JOIN details d ON d.media_id=m.id
             LEFT JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE
             LEFT JOIN series_types k ON k.series=d.series COLLATE NOCASE
             WHERE m.kind=?1 AND m.monitored=?2 AND {}
              AND (?1='movie' OR (m.air<>'' AND date(m.air)<=date('now')) OR (m.air='' AND d.provider IS NOT 'tmdb'))
              AND NOT EXISTS(SELECT 1 FROM pending_links l WHERE l.series=d.series)
              AND NOT EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND j.state IN ('Queued','Awaiting import'))
              AND (json_extract(?3,'$.seriesId') IS NULL OR a.id=json_extract(?3,'$.seriesId'))
              AND (coalesce(json_array_length(?3,'$.seriesIds'),0)=0 OR a.id IN (SELECT value FROM json_each(?3,'$.seriesIds')))
              AND (coalesce(json_array_length(?3,'$.qualityProfileIds'),0)=0 OR m.target IN (SELECT value FROM json_each(?3,'$.qualityProfileIds')))
              AND (coalesce(json_array_length(?3,'$.seriesType'),0)=0 OR coalesce(k.type,'standard') IN (SELECT value FROM json_each(?3,'$.seriesType')))
              AND (coalesce(json_array_length(?3,'$.seriesTags'),0)=0 OR EXISTS(SELECT 1 FROM json_each(m.tags) t JOIN json_each(?3,'$.seriesTags') w ON w.value=t.value))
              AND (coalesce(json_array_length(?3,'$.quality'),0)=0 OR m.quality IN (SELECT value FROM json_each(?3,'$.quality')))
             ORDER BY d.series,d.season,d.episode,m.id",
            if missing { "m.quality<0" } else { "m.quality>=0 AND m.unmet=1" }
        ))?
        .query_map(params![if tv { "episode" } else { "movie" }, monitored, only.to_string()], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut wishes = vec![];
    for group in rows.chunk_by(|a, b| !a.1.is_empty() && (&a.1, a.2) == (&b.1, b.2)) {
        wishes.push(together(group.iter().map(|row| row.0).collect()));
    }
    search_all(db, &wishes, !monitored, false)
}
fn together(mids: Vec<i64>) -> Wish {
    match mids.as_slice() {
        [one] => Wish::Title(*one),
        _ => Wish::Season(mids),
    }
}
/// `any` also accepts titles that are not monitored, because they were asked for by name.
/// `each` goes on to the single episodes that the search for a season didn't find.
fn search_all(db: &mut Connection, wishes: &[Wish], any: bool, each: bool) -> Result<String> {
    let last: i64 = db.query_row("SELECT coalesce(max(id),0) FROM jobs", [], |r| r.get(0))?;
    let (mut searches, mut queued, mut failed) = (wishes.len(), 0, 0);
    for wish in wishes {
        ensure!(running(), "Stopped before every search was done");
        let (n, bad) = search_with(db, wish, How::Search, any)?;
        queued += n;
        failed += bad;
        if let Wish::Season(mids) = wish
            && each
        {
            let (more, n, bad) = search_left(db, mids)?;
            searches += more;
            queued += n;
            failed += bad;
        }
    }
    if queued > 0 && option(db, "dispatch")? == "1" {
        if any {
            let urls = db
                .prepare("SELECT j.url FROM jobs j JOIN automation_jobs a ON a.job=j.id WHERE j.id>? AND j.state='Queued' AND a.client<>'' AND EXISTS(SELECT 1 FROM job_media g JOIN media m ON m.id=g.media_id WHERE g.job=j.id AND m.monitored=0) ORDER BY j.id")?
                .query_map([last], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for url in urls {
                // It stays in the queue for the person when no client takes it.
                if let Err(e) = send_now(db, &url, None) {
                    event(db, &format!("A chosen release was not sent. {e}"))?;
                }
            }
        }
        dispatch(db)?;
    }
    Ok(format!(
        "Ran {searches} searches. Queued {queued}. {failed} failed requests."
    ))
}
/// The releases that lost to a queued one.
fn runners_up(db: &Connection, job: i64) -> Result<Vec<Value>> {
    db.prepare_cached("SELECT body FROM runners_up WHERE job=? ORDER BY id")?
        .query_map([job], |r| r.get::<_, String>(0))?
        .map(|body| {
            // Their delays are over. The client is chosen anew.
            let mut item: Value = serde_json::from_str(&body?)?;
            item["released"] = Value::Null;
            Ok(item)
        })
        .collect()
}
/// Queue the best of the releases that lost to one that could not be had. Upstream does so within one check
/// and forgets a refusal, so the next check may offer the release again. One that is `gone` from its indexer
/// stays known, and its titles are only searched for again when nothing else is left.
fn next_best(db: &Connection, job: i64, others: &[Value], gone: bool) -> Result<usize> {
    let tx = db.unchecked_transaction()?;
    if !gone {
        tx.execute("DELETE FROM jobs WHERE id=?", [job])?;
    }
    let count = queue_in_transaction(&tx, others, &Scope::Any, How::Search)?;
    if gone && count > 0 {
        tx.execute("DELETE FROM failed_searches WHERE media IN (SELECT media_id FROM job_media WHERE job=?)", [job])?;
    }
    tx.commit()?;
    Ok(count)
}
/// Only matches produced with automatic sending enabled get a route. A transfer receipt is
/// claimed transactionally in client::send before any bytes are sent to the download client.
pub fn dispatch(db: &Connection) -> Result<String> {
    if option(db, "dispatch")? != "1" {
        return Ok("Automatic sending is off".into());
    }
    let limit = match option(db, "send_limit")?.parse::<usize>() {
        Ok(0) => usize::MAX,
        chosen => chosen.unwrap_or(3).min(20),
    };
    let say = |note: &str| -> Result<()> {
        if !db.prepare_cached("SELECT 1 FROM events WHERE note=? AND stamp>datetime('now','-1 day')")?.exists([note])? {
            event(db, note)?;
        }
        Ok(())
    };
    let mut sent = 0;
    let mut held = 0;
    // A refused release makes way for the next best, which is sent in another round.
    let mut tried = std::collections::HashSet::new();
    let mut more = true;
    while more {
        more = false;
        let matching = Matching::load(db)?;
        let rows=db.prepare("SELECT a.job,a.client,j.title,m.tags,m.id,a.bytes,j.url,m.target,m.kind,a.source,coalesce((SELECT protocol FROM job_protocol WHERE job=j.id),'') FROM automation_jobs a JOIN jobs j ON j.id=a.job JOIN media m ON m.id=j.media_id LEFT JOIN routes r ON r.provider=a.source LEFT JOIN providers p ON p.name=a.source LEFT JOIN release_flags f ON f.job=a.job WHERE a.submitted=0 AND a.client<>'' AND j.state='Queued' AND (f.body LIKE 'push|%' OR p.enabled=1 AND a.client=coalesce(nullif(r.client,''),'*')) AND NOT EXISTS(SELECT 1 FROM job_media g JOIN media m ON m.id=g.media_id WHERE g.job=j.id AND (m.monitored=0 OR EXISTS(SELECT 1 FROM details d JOIN pending_links l ON l.series=d.series WHERE d.media_id=m.id) OR NOT (m.kind='movie' OR date(m.air)<=date('now') OR (m.air='' AND NOT EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb'))))) AND NOT EXISTS(SELECT 1 FROM transfers WHERE job=j.id) ORDER BY a.job")?.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,i64>(4)?,r.get::<_,u64>(5)?,r.get::<_,String>(6)?,r.get::<_,i64>(7)?,r.get::<_,String>(8)?,r.get::<_,String>(9)?,r.get::<_,String>(10)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for (job, client, title, tags, mid, size, url, profile, kind, source, protocol) in rows {
            if tried.contains(&job) {
                continue;
            }
            if sent >= limit || option(db, "dispatch")? != "1" {
                break;
            }
            tried.insert(job);
            let tags = tags::read(&tags);
            let seeds = db
                .query_row("SELECT seeds FROM release_data WHERE job=?", [job], |r| {
                    r.get::<_, Option<u64>>(0)
                })
                .optional()?
                .flatten();
            let date = db
                .prepare_cached("SELECT published FROM job_dates WHERE job=?")?
                .query_row([job], |r| r.get::<_, String>(0))
                .optional()?
                .unwrap_or_default();
            let context: String = db
                .prepare_cached("SELECT body FROM release_flags WHERE job=?")?
                .query_row([job], |r| r.get(0))
                .optional()?
                .unwrap_or_default();
            let (mode, flags) = context.split_once('|').unwrap_or(("", ""));
            let item = json!({"title":title,"url":url,"bytes":size,"seeders":seeds,"date":date,"mode":mode,"flags":flags,"source":source});
            let mids = db
                .prepare_cached("SELECT g.media_id FROM job_media g LEFT JOIN details d ON d.media_id=g.media_id WHERE g.job=? ORDER BY g.media_id<>?,d.season,d.episode")?
                .query_map([job, mid], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<i64>>>()?;
            let target = Target {
                span: (false, 0, 0),
                mids: &mids,
                tags: &tags,
                profile,
                tv: kind == "episode",
            };
            if matching.judge(db, &target, &item, vec![]).and_then(Decision::accepted).is_err() {
                db.execute("UPDATE automation_jobs SET client='' WHERE job=?", [job])?;
                event(
                    db,
                    &format!("Job {job} needs manual review. Release requirements changed."),
                )?;
                held += 1;
                continue;
            }
            // An indexer that just failed to give a file is left alone for a while.
            if db.prepare_cached("SELECT 1 FROM indexer_policy WHERE source=? AND retry_after>unixepoch()")?.exists([&source])? {
                held += 1;
                continue;
            }
            if let Some(why) = limits::waits(db, &source)? {
                held += 1;
                say(&format!("{title} waits. {why}"))?;
                continue;
            }
            let fixed = (client != clients::ANY).then_some(client.as_str());
            let protocol = match (protocol.as_str(), fixed) {
                ("", None) => "usenet",
                (known, _) => known,
            };
            // Read before sending, because a release that is given up forgets them.
            let others = runners_up(db, job)?;
            let sending = clients::pick(db, protocol, &tags, fixed)
                .and_then(|client| client::send(db, &client, job));
            match sending {
                Ok(note) => {
                    sent += 1;
                    event(db, &note)?;
                }
                Err(e) => {
                    held += 1;
                    let gone = e.downcast_ref::<torrent::Dropped>().is_some_and(|d| !d.block);
                    if e.is::<client::Rejected>() || gone || e.is::<torrent::Faulty>() && !others.is_empty() {
                        // SQLite may give the number of the dropped job to the next one.
                        tried.remove(&job);
                        more |= next_best(db, job, &others, gone)? > 0;
                        say(&format!("Skipped {title}. {e}"))?;
                        continue;
                    }
                    // The release stays queued while no client can take it, so say so once a day.
                    say(&format!("Job {job} was not sent. {e}"))?;
                }
            }
        }
    }
    Ok(format!("Sent {sent} releases. {held} were not sent."))
}
fn route(db: &Connection, source: &str) -> Result<Option<String>> {
    Ok(db
        .prepare_cached("SELECT client FROM routes WHERE provider=? AND client<>''")?
        .query_row([source], |r| r.get(0))
        .optional()?)
}
/// Send the release that was just queued from this address, without waiting for the next cycle.
pub fn send_now(db: &Connection, url: &str, named: Option<&str>) -> Result<String> {
    let (job, source, tags, protocol): (i64, String, String, String) = db
        .prepare_cached("SELECT j.id,a.source,coalesce(m.tags,'[]'),coalesce((SELECT protocol FROM job_protocol WHERE job=j.id),'') FROM jobs j JOIN automation_jobs a ON a.job=j.id LEFT JOIN media m ON m.id=j.media_id WHERE j.url=? AND j.state='Queued' ORDER BY j.id DESC LIMIT 1")?
        .query_row([url], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .context("The release is no longer queued")?;
    let client = match named {
        Some(client) => client.to_owned(),
        None => {
            let fixed = route(db, &source)?;
            let protocol = if protocol.is_empty() && fixed.is_none() { "usenet" } else { &protocol };
            clients::pick(db, protocol, &tags::read(&tags), fixed.as_deref())?
        }
    };
    let note = client::send(db, &client, job)?;
    event(db, &note)?;
    Ok(note)
}
fn record(db: &Connection, path: &str, status: &str) -> Result<()> {
    let note = format!("{path} • {status}");
    event(db, &note)?;
    let time: String = db.query_row("SELECT datetime('now')", [], |r| r.get(0))?;
    state(
        db,
        &format!("task:{path}"),
        &format!("{time} UTC • {status}"),
    )
}
/// Search again for titles whose download failed. Each is tried once, straight away. A season that
/// failed as a whole is searched for as a whole, as upstream.
fn replace_failed(db: &mut Connection) -> Result<String> {
    let mut groups = std::collections::BTreeMap::<(String, i64), Vec<(i64, bool)>>::new();
    {
        let mut st = db.prepare("SELECT f.media,lower(coalesce(d.series,'')),iif(d.series IS NULL,f.media,d.season),e.id IS NOT NULL FROM failed_searches f LEFT JOIN details d ON d.media_id=f.media LEFT JOIN eligible e ON e.id=f.media ORDER BY d.episode")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            groups.entry((r.get(1)?, r.get(2)?)).or_default().push((r.get(0)?, r.get(3)?));
        }
    }
    let mut wishes = vec![];
    for ((series, season), rows) in groups {
        let whole = rows.len() > 1
            && db
                .prepare_cached("SELECT count(*) FROM details WHERE series=? COLLATE NOCASE AND season=?")?
                .query_row(params![series, season], |r| r.get::<_, usize>(0))?
                == rows.len();
        if whole {
            wishes.push(rows);
        } else {
            wishes.extend(rows.into_iter().map(|row| vec![row]));
        }
    }
    wishes.truncate(20);
    let (mut searches, mut found, mut errors) = (0, 0, 0);
    for rows in wishes {
        for (mid, _) in &rows {
            db.execute("DELETE FROM failed_searches WHERE media=?", [mid])?;
        }
        let open: Vec<i64> = rows.iter().filter(|(_, open)| *open).map(|(mid, _)| *mid).collect();
        let wish = match open.as_slice() {
            [] => continue,
            [one] => Wish::Title(*one),
            _ => Wish::Season(open),
        };
        let (n, bad) = search_for(db, &wish, How::Schedule)?;
        searches += 1;
        found += n;
        errors += bad;
    }
    Ok(format!(
        "Ran {searches} searches for replacements. Queued {found}. {errors} failed requests."
    ))
}
fn waiting_searches(db: &Connection) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM failed_searches LIMIT 1")?.exists([])?)
}
/// Between full cycles: follow downloads, and import or replace the ones that just ended.
pub fn monitor(db: &mut Connection) -> Result<String> {
    let last = |db: &Connection| {
        db.query_row("SELECT coalesce(max(id),0) FROM job_history WHERE state='Awaiting import'", [], |r| r.get::<_, i64>(0))
    };
    let before = last(db)?;
    let note = client::sync(db)?;
    if last(db)? > before || waiting_searches(db)? {
        run(db, &["scan", "automatic", "tidy", "replace", "dispatch"])?;
    } else if client::import_waiting(db)? {
        // As upstream, every check tries again. The library is not read again for that.
        run(db, &["again", "tidy"])?;
    }
    Ok(note)
}
/// Import what the clients have finished, without waiting for the next cycle.
pub fn completed(db: &mut Connection) -> Result<String> {
    run(db, &["sync", "scan", "automatic", "tidy", "replace", "delayed", "dispatch", "metadata", "notify"])
}
/// Everything that a cycle does, in this order.
pub const STEPS: [&str; 16] =
    ["sync", "lists", "tmdb-due", "scene", "update-definitions", "scan", "automatic", "tidy", "replace", "poll", "wanted", "delayed", "dispatch", "metadata", "updates", "health"];
pub fn cycle(db: &mut Connection) -> Result<String> {
    run(db, &STEPS)
}
fn run(db: &mut Connection, tasks: &[&str]) -> Result<String> {
    let _guard = CYCLE
        .try_lock()
        .map_err(|_| anyhow::anyhow!("An automation cycle is already running"))?;
    let mut errors = 0;
    let indexed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM providers WHERE enabled=1)",
        [],
        |r| r.get(0),
    )?;
    match maintenance::due(db) {
        Ok(Some(file)) => {
            system::ran(db, "Backup", std::time::SystemTime::now())?;
            record(db, "backup", &format!("Created {file}"))?
        }
        Err(e) => {
            errors += 1;
            record(db, "backup", &format!("Failed • {e}"))?;
        }
        _ => (),
    }
    let mut scan_ok = false;
    for &path in tasks {
        if matches!(path, "lists" | "tmdb-due")
            && (outbound::tmdb_paused().unwrap_or(true) || outbound::remaining().unwrap_or(1) > 0)
        {
            continue;
        }
        let start = std::time::SystemTime::now();
        let result = match path {
            "sync" => client::sync(db),
            "lists" if lists::due(db)? => tmdb::Tmdb::new(db).and_then(|s| lists::sync(db, &s, None, lists::SHORT)),
            "tmdb-due" if option(db, "metadata")? == "1" && !option(db, "tmdb")?.is_empty() => {
                tmdb::Tmdb::new(db).and_then(|source| tmdb::due(db, &source))
            }
            "scene" => match scene::due(db, &scene::Xem::new()) {
                Ok(Some(note)) => Ok(note),
                Ok(None) => continue,
                Err(e) => Err(e),
            },
            "update-definitions" if option(db, "definition_updates")? == "1" && outbound::daily("definitions")? => site::update(db),
            "scan" => library::scan(db).and_then(|n| {
                let offline = library::offline(db, std::path::Path::new("media"))?;
                ensure!(offline.is_empty(), library::warning(&offline));
                scan_ok = true;
                Ok(format!("{n} library changes"))
            }),
            "automatic" if scan_ok && option(db, "auto")? == "1" => {
                import::automatic(db).and_then(|n| {
                    client::unsafe_downloads(db)?;
                    Ok(format!("{n} titles imported"))
                })
            }
            "again" if option(db, "auto")? == "1" && library::offline(db, std::path::Path::new("media"))?.is_empty() => {
                match import::automatic(db).and_then(|n| client::unsafe_downloads(db).map(|_| n)) {
                    Ok(0) => continue,
                    Ok(n) => Ok(format!("{n} titles imported")),
                    Err(e) => Err(e),
                }
            }
            "metadata" => match sidecar::work(db) {
                Ok(Some(note)) => Ok(note),
                Ok(None) => continue,
                Err(e) => Err(e),
            },
            "updates" => {
                if updates::due(db)? {
                    for name in system::steps(path) {
                        system::ran(db, name, start)?;
                    }
                }
                continue;
            }
            "health" => match health::look(db, false) {
                Ok(Some(note)) => Ok(note),
                Ok(None) => continue,
                Err(e) => Err(e),
            },
            "tidy" if client::imported_waiting(db)? => client::tidy(db),
            "replace" if scan_ok && indexed && waiting_searches(db)? => replace_failed(db),
            "poll" if scan_ok && indexed && option(db, "interval")? != "0" => poll(db, true),
            "wanted"
                if scan_ok
                    && indexed
                    && option(db, "backlog")?.parse::<usize>().unwrap_or(0) > 0 =>
            {
                wanted(db, true)
            }
            "delayed" if scan_ok => release_due(db),
            "dispatch" if scan_ok && option(db, "dispatch")? == "1" => dispatch(db),
            _ => continue,
        };
        for name in system::steps(path) {
            system::ran(db, name, start)?;
        }
        match result {
            Ok(s) => record(db, path, &s)?,
            Err(e) => {
                errors += 1;
                record(db, path, &format!("Failed • {e}"))?;
                if path == "automatic" {
                    scan_ok = false
                }
            }
        }
    }
    Ok(format!(
        "Automation finished with {errors} task errors. See History for details."
    ))
}
pub fn start() -> Result<std::thread::JoinHandle<()>> {
    let mut db = open()?;
    Ok(std::thread::spawn(move || {
        let mut swept = std::time::Instant::now();
        let mut checked = swept;
        while running() {
            std::thread::park_timeout(Duration::from_secs(60));
            if !running() {
                break;
            }
            if let Err(e) = tmdb::expire(&db) {
                let _ = event(&db, &format!("Metadata cleanup failed • {e}"));
            }
            if let Err(e) = tmdb::catch_up(&db) {
                let _ = event(&db, &format!("New titles were not read from TMDB • {e}"));
            }
            if swept.elapsed().as_secs() >= 3600 {
                swept = std::time::Instant::now();
                for name in ["CleanUpRecycleBin", "Housekeeping"] {
                    let _ = system::ran(&db, name, std::time::SystemTime::now());
                }
                if let Err(e) = recycle::clean(&mut db) {
                    let _ = event(&db, &format!("Old recycled files were not deleted • {e}"));
                }
                if let Err(e) = logs::trim(&db) {
                    let _ = event(&db, &format!("Log cleanup failed • {e}"));
                }
                if let Err(e) = covers::sweep(&db) {
                    let _ = event(&db, &format!("Artwork cleanup failed • {e}"));
                }
                if let Err(e) = household::refresh(&db) {
                    let _ = event(&db, &format!("Accounts were not compared with the media server • {e}"));
                }
            }
            let due=db.execute("UPDATE settings SET last_run=unixepoch() WHERE enabled=1 AND unixepoch()-last_run>=60*coalesce((SELECT nullif(CAST(value AS INTEGER),0) FROM options WHERE name='interval'),30)",[]);
            if let Ok(1) = due {
                if let Err(e) = cycle(&mut db) {
                    let _ = event(&db, &format!("Automation error • {e}"));
                }
            } else if checked.elapsed().as_secs() + 30 >= 60 * preferences::whole(&db, "check_interval").unwrap_or(1) as u64
                && db.query_row("SELECT enabled FROM settings", [], |r| r.get(0)).unwrap_or(false)
            {
                checked = std::time::Instant::now();
                if let Err(e) = monitor(&mut db) {
                    let _ = event(&db, &format!("Download check failed • {e}"));
                }
            }
            if !matches!(due, Ok(1))
                && db.query_row("SELECT enabled FROM settings", [], |r| r.get(0)).unwrap_or(false)
                && let Err(e) = run(&mut db, &["lists"])
            {
                let _ = event(&db, &format!("List sync failed • {e}"));
            }
        }
    }))
}
/// The delayed releases that the queue leaves out, because a better one waits for the same titles.
pub fn outshone(db: &Connection, tv: bool) -> Result<std::collections::HashSet<i64>> {
    let rows = db
        .prepare_cached("SELECT -h.id,d.body,d.mid,d.score,m.target,m.tags FROM deferred d JOIN deferred_handles h ON h.url=d.url JOIN media m ON m.id=d.mid WHERE m.kind=? ORDER BY h.id")?
        .query_map([if tv { "episode" } else { "movie" }], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, String>(5)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut hidden = std::collections::HashSet::new();
    if rows.len() < 2 {
        return Ok(hidden);
    }
    let (judge, formats) = (quality::Judge::load(db)?, policy::Profiles::load(db)?);
    let mut best = std::collections::HashMap::new();
    for (id, body, mid, score, profile, tagged) in rows {
        let item: Value = serde_json::from_str(&body)?;
        let mut mids: Vec<_> = item["mids"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        if mids.is_empty() {
            mids.push(mid);
        }
        mids.sort_unstable();
        let grade = grade::read(item["title"].as_str().unwrap_or_default(), tv);
        // Radarr doesn't look at the score here.
        let rank = (judge.standing(profile, grade), if tv { score } else { 0 }, formats.waiting(&tags::read(&tagged))?.prefers(releases::protocol(&item)));
        match best.entry(mids) {
            std::collections::hash_map::Entry::Vacant(place) => {
                place.insert((rank, id));
            }
            std::collections::hash_map::Entry::Occupied(mut place) => {
                let loser = if rank > place.get().0 { place.insert((rank, id)).1 } else { id };
                hidden.insert(loser);
            }
        }
    }
    Ok(hidden)
}
/// Looks again at everything that waits, with the delay profiles as they are now. What may be taken is
/// compared with each other, and what is no longer wanted is dropped.
pub fn release_due(db: &mut Connection) -> Result<String> {
    if !db.prepare_cached("SELECT 1 FROM deferred")?.exists([])? {
        return Ok("Queued 0 delayed releases".to_owned());
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut rows = tx
        .prepare("SELECT d.rowid,d.body,coalesce(p.enabled,0) OR coalesce(json_extract(d.body,'$.mode')='push',0) FROM deferred d LEFT JOIN providers p ON p.name=d.source ORDER BY d.ready,d.score DESC,d.quality DESC")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?)))?
        .map(|r| r.map_err(anyhow::Error::from).and_then(|(id, body, enabled)| Ok((id, serde_json::from_str::<Value>(&body)?, enabled))))
        .collect::<Result<Vec<_>>>()?;
    let matching = Matching::load(&tx)?;
    let mut n = 0;
    for again in [false, true] {
        let mut due = vec![];
        let mut left = vec![];
        for (id, item, enabled) in rows {
            let decision = if enabled { matching.decide(&tx, &item, &Scope::Any) } else { Err(anyhow::anyhow!("Its indexer is disabled")) };
            match decision {
                Err(e) if e.is::<rusqlite::Error>() => return Err(e),
                Err(_) => {
                    tx.prepare_cached("DELETE FROM deferred WHERE rowid=?")?.execute([id])?;
                    continue;
                }
                Ok(d) if d.delay > 0 => {
                    let time = ready(&tx, &d.mids, item["date"].as_str().unwrap_or_default(), d.delay)?;
                    tx.prepare_cached("UPDATE deferred SET ready=?1 WHERE rowid=?2 AND ready<>?1")?.execute([time, id])?;
                }
                Ok(_) => {
                    let mut item = item.clone();
                    item["released"] = json!(true);
                    due.push(item);
                }
            }
            left.push((id, item, enabled));
        }
        // The second look drops what lost against the ones that were taken.
        if again || due.is_empty() {
            break;
        }
        n = queue_in_transaction(&tx, &due, &Scope::Any, How::Schedule)?;
        rows = left;
    }
    tx.commit()?;
    Ok(format!("Queued {n} delayed releases"))
}
