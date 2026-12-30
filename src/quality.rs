//! Ordered quality profiles, size limits and the rules that decide whether a release is an upgrade.
use super::*;
use grade::Grade;
use rusqlite::OptionalExtension;

/// The profile given to titles found on disk. It cannot be deleted.
pub const DEFAULT: i64 = 1080;
const FIRST_GROUP: i64 = 1000;
#[derive(Clone, Debug)]
struct Item {
    /// Zero for a single quality. Groups are numbered from 1000, as in the originals.
    group: i64,
    name: String,
    qualities: Vec<i64>,
    allowed: bool,
}
impl Item {
    fn single(id: i64, allowed: bool) -> Self {
        Self {
            group: 0,
            name: String::new(),
            qualities: vec![id],
            allowed,
        }
    }
    fn json(&self) -> Value {
        json!({"id":self.group,"name":self.name,"items":self.qualities,"allowed":self.allowed})
    }
}
#[derive(Clone, Debug)]
pub struct Profile {
    pub id: i64,
    name: String,
    cutoff: i64,
    items: Vec<Item>,
    upgrades: bool,
    min_score: i64,
    cutoff_score: i64,
    min_increment: i64,
    /// For films only: any, the original one or a certain one.
    language: i64,
}
fn parse_items(raw: &str) -> Result<Vec<Item>> {
    serde_json::from_str::<Vec<Value>>(raw)?
        .iter()
        .map(|v| {
            Ok(Item {
                group: v["id"].as_i64().unwrap_or(0),
                name: v["name"].as_str().unwrap_or_default().to_owned(),
                qualities: v["items"]
                    .as_array()
                    .context("Damaged quality profile")?
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect(),
                allowed: v["allowed"] == true,
            })
        })
        .collect()
}
/// Every quality in the default order, with the usual web groups.
fn default_items(allowed: impl Fn(i64) -> bool) -> Vec<Item> {
    let mut items: Vec<Item> = vec![];
    for q in &grade::ALL {
        if !q.group.is_empty()
            && let Some(last) = items.last_mut().filter(|i| i.name == q.group)
        {
            last.qualities.push(q.id);
            last.allowed |= allowed(q.id);
            continue;
        }
        let mut item = Item::single(q.id, allowed(q.id));
        if !q.group.is_empty() {
            item.group = FIRST_GROUP + items.iter().filter(|i| i.group > 0).count() as i64;
            item.name = q.group.to_owned();
        }
        items.push(item);
    }
    items
}
impl Profile {
    fn row(r: &rusqlite::Row) -> rusqlite::Result<(Self, String)> {
        Ok((
            Self {
                id: r.get(0)?,
                name: r.get(1)?,
                cutoff: r.get(2)?,
                items: vec![],
                upgrades: r.get(4)?,
                min_score: r.get(5)?,
                cutoff_score: r.get(6)?,
                min_increment: r.get(7)?,
                language: r.get(8)?,
            },
            r.get(3)?,
        ))
    }
    fn position(&self, quality: i64) -> i64 {
        self.items
            .iter()
            .position(|i| i.qualities.contains(&quality))
            .map_or(-1, |n| n as i64)
    }
    fn allows(&self, quality: i64) -> bool {
        self.items
            .iter()
            .any(|i| i.allowed && i.qualities.contains(&quality))
    }
    /// The position that ends upgrading. With upgrades off, any allowed quality is enough.
    fn enough(&self) -> i64 {
        let found = if self.upgrades {
            self.items.iter().position(|i| {
                i.group > 0 && i.group == self.cutoff || i.qualities.contains(&self.cutoff)
            })
        } else {
            self.items.iter().position(|i| i.allowed)
        };
        found.map_or(0, |n| n as i64)
    }
    fn quality_unmet(&self, quality: i64) -> bool {
        self.position(quality) < self.enough()
    }
    fn store(&self, db: &Connection) -> Result<()> {
        db.execute("INSERT INTO profiles(id,name,cutoff,items,upgrades,min_score,cutoff_score,min_increment) VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(id) DO UPDATE SET name=?2,cutoff=?3,items=?4,upgrades=?5,min_score=?6,cutoff_score=?7,min_increment=?8",params![self.id,self.name,self.cutoff,Value::Array(self.items.iter().map(Item::json).collect()).to_string(),self.upgrades,self.min_score,self.cutoff_score,self.min_increment])?;
        db.execute("INSERT OR REPLACE INTO profile_language VALUES(?,?)", [self.id, self.language])?;
        db.execute("DELETE FROM profile_quality WHERE profile=?", [self.id])?;
        let mut add = db.prepare_cached("INSERT INTO profile_quality VALUES(?,?,?,?,?)")?;
        let enough = self.enough();
        for (n, item) in self.items.iter().enumerate() {
            for q in &item.qualities {
                add.execute(params![
                    self.id,
                    q,
                    n as i64,
                    item.allowed,
                    n as i64 >= enough
                ])?;
            }
        }
        judge_all(db, Some(self.id))
    }
    fn json(&self, tv: bool) -> Value {
        let entry = |id: i64, allowed: bool| json!({"quality":grade::model(id,tv),"items":[],"allowed":allowed});
        let mut items = vec![];
        for item in &self.items {
            let visible = visible(item, tv);
            match visible.as_slice() {
                [] => {}
                [only] => items.push(entry(*only, item.allowed)),
                _ => items.push(json!({"id":item.group,"name":item.name,"allowed":item.allowed,"items":visible.iter().map(|q|entry(*q,item.allowed)).collect::<Vec<_>>()})),
            }
        }
        let mut out = json!({"id":self.id,"name":self.name,"upgradeAllowed":self.upgrades,"cutoff":self.cutoff_for(tv),"items":items,"minFormatScore":self.min_score,"cutoffFormatScore":self.cutoff_score,"minUpgradeFormatScore":self.min_increment,"formatItems":[]});
        if !tv {
            out["language"] = languages::lang(self.language);
        }
        out
    }
    /// Sonarr cannot show a film-only cutoff, so it sees the nearest quality it knows.
    fn cutoff_for(&self, tv: bool) -> i64 {
        if !tv {
            return self.cutoff;
        }
        let at = self
            .items
            .iter()
            .position(|i| {
                i.group > 0 && i.group == self.cutoff || i.qualities.contains(&self.cutoff)
            })
            .unwrap_or(0);
        let shown = |i: &&Item| i.allowed && !visible(i, true).is_empty();
        let Some(item) = self.items[at..]
            .iter()
            .find(shown)
            .or_else(|| self.items[..at].iter().rev().find(shown))
        else {
            return 0;
        };
        match visible(item, true).as_slice() {
            [only] => grade::tv_id(*only).unwrap_or(0),
            _ => item.group,
        }
    }
}
fn visible(item: &Item, tv: bool) -> Vec<i64> {
    item.qualities
        .iter()
        .copied()
        .filter(|q| !tv || grade::tv_id(*q).is_some())
        .collect()
}
/// Refresh which titles still want a better file.
fn judge_all(db: &Connection, profile: Option<i64>) -> Result<()> {
    db.prepare_cached("UPDATE media SET unmet=1-unmet WHERE (?1 IS NULL OR target=?1) AND unmet=EXISTS(SELECT 1 FROM profile_quality p WHERE p.profile=media.target AND p.quality=media.quality AND p.met=1)")?.execute([profile])?;
    Ok(())
}
const COLUMNS: &str = "id,name,cutoff,items,upgrades,min_score,cutoff_score,min_increment,coalesce((SELECT language FROM profile_language WHERE profile=profiles.id),-1)";
fn load(db: &Connection, id: i64) -> Result<Option<Profile>> {
    db.prepare_cached(&format!("SELECT {COLUMNS} FROM profiles WHERE id=?"))?
        .query_row([id], Profile::row)
        .optional()?
        .map(|(mut p, raw)| {
            p.items = parse_items(&raw)?;
            Ok(p)
        })
        .transpose()
}
pub fn all(db: &Connection) -> Result<Vec<Profile>> {
    db.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM profiles ORDER BY name COLLATE NOCASE"
    ))?
    .query_map([], Profile::row)?
    .map(|row| {
        let (mut p, raw) = row?;
        p.items = parse_items(&raw)?;
        Ok(p)
    })
    .collect()
}
impl Profile {
    /// What a list to choose from needs.
    pub fn brief(&self) -> Value {
        json!({"id":self.id,"name":self.name})
    }
}
/// The language that a profile asks films to have.
pub fn language(db: &Connection, profile: i64) -> Result<i64> {
    Ok(db.prepare_cached("SELECT language FROM profile_language WHERE profile=?")?.query_row([profile], |r| r.get(0)).optional()?.unwrap_or(languages::ANY))
}
/// The languages whose titles are worth searching for: that of the profile and those its formats prefer.
pub fn wanted_languages(db: &Connection, profile: i64) -> Result<Vec<i64>> {
    let mut out = db
        .prepare_cached("SELECT DISTINCT json_extract(c.body,'$.values.value') FROM format_conditions c JOIN formats f ON f.name=c.format LEFT JOIN profile_format_scores s ON s.format_name=f.name AND s.profile=? WHERE coalesce(s.score,f.score)>0 AND json_extract(c.body,'$.implementation')='LanguageSpecification' AND coalesce(json_extract(c.body,'$.negate'),0)=0 AND json_extract(c.body,'$.values.value')>0")?
        .query_map([profile], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    out.push(language(db, profile)?);
    Ok(out)
}
/// Refuse a profile number that does not exist.
pub fn known(db: &Connection, id: i64) -> Result<()> {
    ensure!(
        db.prepare_cached("SELECT 1 FROM profiles WHERE id=?")?
            .exists([id])?,
        "Unknown quality profile"
    );
    Ok(())
}
/// The six profiles a new Radarr or Sonarr starts with.
pub fn seed(db: &Connection) -> Result<()> {
    let at = |id: i64, sizes: &[i64]| {
        grade::get(id).is_some_and(|q| {
            sizes.contains(&q.resolution) && q.modifier != 3 && q.modifier != 4 && q.id != 0
        })
    };
    let low = [24, 25, 26, 27, 28, 29, 1, 2, 8, 12, 20, 21];
    let rows: [(i64, &str, i64, Vec<i64>); 6] = [
        (
            1,
            "Any",
            20,
            grade::ALL
                .iter()
                .map(|q| q.id)
                .filter(|q| !matches!(q, 0 | 10))
                .collect(),
        ),
        (480, "SD", 20, low.to_vec()),
        (720, "HD-720p", 6, vec![]),
        (1080, "HD-1080p", 7, vec![]),
        (2160, "Ultra-HD", 31, vec![]),
        (2, "HD - 720p/1080p", 6, vec![]),
    ];
    for (id, name, cutoff, listed) in rows {
        let sizes: &[i64] = match id {
            720 => &[720],
            1080 => &[1080],
            2160 => &[2160],
            2 => &[720, 1080],
            _ => &[],
        };
        Profile {
            id,
            name: name.into(),
            cutoff,
            items: default_items(|q| {
                if sizes.is_empty() {
                    listed.contains(&q)
                } else {
                    at(q, sizes)
                }
            }),
            upgrades: false,
            min_score: 0,
            cutoff_score: 0,
            min_increment: 1,
            language: languages::ORIGINAL,
        }
        .store(db)?;
    }
    for tv in [false, true] {
        for q in &grade::ALL {
            if let Some((min, preferred, max)) = default_limits(q.id, tv) {
                db.execute(
                    "INSERT OR IGNORE INTO quality_limits VALUES(?,?,?,?,?,?)",
                    params![
                        kind(tv),
                        q.id,
                        grade::name(q.id, tv),
                        min,
                        preferred,
                        max
                    ],
                )?;
            }
        }
    }
    Ok(())
}
/// Turn a profile made of resolutions into one made of exact qualities, without moving its cutoff:
/// every file that was good enough before still is.
pub fn convert(
    db: &Connection,
    id: i64,
    name: &str,
    cutoff: i64,
    allowed: &[i64],
    upgrades: bool,
    min_score: i64,
) -> Result<()> {
    let ordinary = |id: i64| {
        grade::get(id).is_some_and(|q| {
            let size = match q.resolution {
                576 => 480,
                0 if q.id == 2 => 480,
                n => n,
            };
            allowed.contains(&size) && matches!(q.modifier, 0 | 5) && q.id != 23
        })
    };
    let items = default_items(ordinary);
    let cutoff = match cutoff {
        480 => 1,
        720 => 4,
        2160 => 16,
        _ => 9,
    };
    Profile {
        id,
        name: name.into(),
        cutoff,
        items,
        upgrades,
        min_score,
        cutoff_score: min_score.min(0),
        min_increment: 1,
        language: languages::ANY,
    }
    .store(db)
}
fn kind(tv: bool) -> &'static str {
    if tv { "episode" } else { "movie" }
}
type Limits = (Option<f64>, Option<f64>, Option<f64>);
/// Megabytes per minute: minimum, preferred and maximum, as each original ships them.
fn default_limits(id: i64, tv: bool) -> Option<Limits> {
    if !tv {
        let (preferred, max) = if grade::order(id) >= grade::order(7) {
            (None, None)
        } else {
            (Some(95.), Some(100.))
        };
        return Some((Some(0.), preferred, max));
    }
    let (min, max) = match id {
        0 => (1., Some(199.9)),
        1 | 2 | 8 | 12 | 20 | 21 => (2., Some(100.)),
        4 => (3., Some(125.)),
        9 => (4., Some(125.)),
        10 => (4., None),
        5 | 14 => (3., Some(130.)),
        6 | 3 | 15 => (4., Some(130.)),
        7 => (4., Some(155.)),
        16 => (35., Some(199.9)),
        30 | 17 | 18 | 19 | 31 => (35., None),
        _ => return None,
    };
    Some((Some(min), Some(95.), max))
}
/// The largest size that may be entered, in MiB per minute.
pub fn highest(tv: bool) -> i64 {
    if tv { 1000 } else { 2000 }
}
/// The rules for a set of sizes.
fn sizes(v: &Value, tv: bool) -> Result<Limits> {
    let value = |k: &str| match &v[k] {
        Value::Null => Ok(None),
        n => n.as_f64().map(Some).with_context(|| format!("Expected a number for {k}")),
    };
    let (min, preferred, max) = (value("minSize")?, value("preferredSize")?, value("maxSize")?);
    let top = highest(tv) as f64;
    for (name, size, least, most) in [
        ("Min Size", min, 0., preferred.unwrap_or(top)),
        ("Preferred Size", preferred, min.unwrap_or(0.), max.unwrap_or(top)),
        ("Max Size", max, preferred.unwrap_or(0.), top),
    ] {
        let Some(size) = size else { continue };
        ensure!(size >= least, "'{name}' must be greater than or equal to '{least}'.");
        ensure!(size <= most, "'{name}' must be less than or equal to '{most}'.");
    }
    Ok((min, preferred, max))
}
/// The limits that count for one title. Those of a series are in its profile.
fn limits_for(db: &Connection, tv: bool, profile: i64, id: i64) -> Result<Limits> {
    let own = db
        .prepare_cached("SELECT minimum,preferred,maximum FROM profile_limits WHERE ?1 AND profile=?2 AND quality=?3")?
        .query_row(params![tv, profile, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    own.map_or_else(|| limits(db, tv, id), Ok)
}
fn set_profile_limits(db: &Connection, profile: i64, quality: i64, (min, preferred, max): Limits) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO profile_limits VALUES(?,?,?,?,?)")?
        .execute(params![profile, quality, min, preferred, max])?;
    Ok(())
}
/// The sizes that a profile saved through Sonarr's API has for its qualities.
fn own_limits(db: &Connection, profile: i64, items: &Value) -> Result<()> {
    for row in items.as_array().into_iter().flatten() {
        for one in std::iter::once(row).chain(row["items"].as_array().into_iter().flatten()) {
            let Some(q) = one["quality"]["id"].as_i64().and_then(|n| grade::accept(n, true)) else { continue };
            let own = |k: &str| one[k].as_f64();
            set_profile_limits(db, profile, q, (own("minSize"), own("preferredSize"), own("maxSize")))?;
        }
    }
    Ok(())
}
fn show_limits(db: &Connection, profile: i64, items: &mut Value) -> Result<()> {
    for row in items.as_array_mut().into_iter().flatten() {
        if let Some(q) = row["quality"]["id"].as_i64().and_then(|n| grade::accept(n, true)) {
            let (min, preferred, max) = limits_for(db, true, profile, q)?;
            for (k, n) in [("minSize", min), ("preferredSize", preferred), ("maxSize", max)] {
                if let Some(n) = n {
                    row[k] = json!(n);
                }
            }
        }
        show_limits(db, profile, &mut row["items"])?;
    }
    Ok(())
}
fn limits(db: &Connection, tv: bool, id: i64) -> Result<Limits> {
    Ok(db
        .prepare_cached(
            "SELECT minimum,preferred,maximum FROM quality_limits WHERE kind=? AND quality=?",
        )?
        .query_row(params![kind(tv), id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?
        .unwrap_or((None, None, None)))
}
/// Used when upgrading a database whose limits were set per resolution, if at all.
pub fn convert_limits(db: &Connection, bounds: &HashMap<i64, Limits>) -> Result<()> {
    for tv in [false, true] {
        for q in &grade::ALL {
            if default_limits(q.id, tv).is_none() {
                continue;
            }
            let size = if q.resolution == 576 || q.id == 2 {
                480
            } else {
                q.resolution
            };
            let (min, preferred, max) = bounds.get(&size).copied().unwrap_or((None, None, None));
            db.execute(
                "INSERT OR IGNORE INTO quality_limits VALUES(?,?,?,?,?,?)",
                params![kind(tv), q.id, grade::name(q.id, tv), min, preferred, max],
            )?;
        }
    }
    Ok(())
}
fn definition_id(id: i64, tv: bool) -> i64 {
    grade::ALL
        .iter()
        .filter(|q| !tv || grade::tv_id(q.id).is_some())
        .position(|q| q.id == id)
        .map_or(0, |n| n as i64 + 1)
}
fn by_definition(id: i64, tv: bool) -> Result<i64> {
    grade::ALL
        .iter()
        .map(|q| q.id)
        .find(|q| definition_id(*q, tv) == id && (!tv || grade::tv_id(*q).is_some()))
        .context("Unknown quality or ID mismatch")
}
pub fn definitions(db: &Connection, tv: bool) -> Result<Value> {
    let mut out = vec![];
    for q in &grade::ALL {
        if tv && grade::tv_id(q.id).is_none() {
            continue;
        }
        let id = definition_id(q.id, tv);
        let (min, preferred, max) = limits(db, tv, q.id)?;
        let title: Option<String> = db
            .prepare_cached("SELECT title FROM quality_limits WHERE kind=? AND quality=?")?
            .query_row(params![kind(tv), q.id], |r| r.get(0))
            .optional()?;
        out.push(json!({"id":id,"title":title.unwrap_or_else(||grade::name(q.id,tv).into()),"weight":grade::weight(q.id,tv),"quality":grade::model(q.id,tv),"minSize":min,"preferredSize":preferred,"maxSize":max}));
    }
    Ok(Value::Array(out))
}
/// What the person calls a quality.
pub fn title(db: &Connection, quality: i64, tv: bool) -> Result<String> {
    let own: Option<String> = db
        .prepare_cached("SELECT title FROM quality_limits WHERE kind=? AND quality=?")?
        .query_row(params![kind(tv), quality], |r| r.get(0))
        .optional()?;
    Ok(own.filter(|s| !s.is_empty()).unwrap_or_else(|| grade::name(quality, tv).to_owned()))
}
/// The sizes of films go back to Radarr's, and the names too if asked. Sonarr has its sizes in the profiles, which
/// a reset leaves alone.
pub fn reset(db: &Connection, tv: bool, titles: bool) -> Result<()> {
    for q in &grade::ALL {
        if titles {
            db.prepare_cached("UPDATE quality_limits SET title=? WHERE kind=? AND quality=?")?
                .execute(params![grade::name(q.id, tv), kind(tv), q.id])?;
        }
        if !tv && let Some((min, preferred, max)) = default_limits(q.id, false) {
            db.prepare_cached("UPDATE quality_limits SET minimum=?,preferred=?,maximum=? WHERE kind='movie' AND quality=?")?
                .execute(params![min, preferred, max, q.id])?;
        }
    }
    Ok(())
}
pub fn set_limits(db: &Connection, tv: bool, version: &str, id: i64, v: &Value) -> Result<Value> {
    let quality = by_definition(id, tv)?;
    ensure!(
        v.get("id").is_none_or(|x| x == id),
        "Unknown quality or ID mismatch"
    );
    let before = limits(db, tv, quality)?;
    // The newer API of Sonarr has names here and sizes in the profiles.
    let new = if version == "v5" { before } else { sizes(v, tv)? };
    if tv && version != "v5" {
        if new == (None, None, None) {
            // Nothing to pass on: every profile keeps the sizes it had.
            for p in all(db)? {
                set_profile_limits(db, p.id, quality, limits_for(db, true, p.id, quality)?)?;
            }
        } else {
            db.execute("DELETE FROM profile_limits WHERE quality=?", [quality])?;
        }
    }
    let (min, preferred, max) = new;
    let title = v["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 150)
        .unwrap_or(grade::name(quality, tv));
    db.execute(
        "INSERT OR REPLACE INTO quality_limits VALUES(?,?,?,?,?,?)",
        params![kind(tv), quality, title, min, preferred, max],
    )?;
    definitions(db, tv)?
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .cloned()
        .context("Unknown quality")
}

fn completed(db: &Connection, mut profile: Value, tv: bool) -> Result<Value> {
    let id = profile["id"]
        .as_i64()
        .context("Missing profile identifier")?;
    let mut query=db.prepare_cached("SELECT json_object('id',f.rowid,'format',f.rowid,'name',f.name,'score',coalesce(s.score,f.score)) FROM formats f LEFT JOIN profile_format_scores s ON s.profile=? AND s.format_name=f.name ORDER BY f.name COLLATE NOCASE,f.rowid")?;
    let mut items = Vec::<Value>::new();
    let mut rows = query.query([id])?;
    while let Some(row) = rows.next()? {
        items.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    profile["formatItems"] = json!(items);
    if tv {
        show_limits(db, id, &mut profile["items"])?;
    }
    Ok(profile)
}
fn blank() -> Profile {
    Profile {
        id: 0,
        name: String::new(),
        cutoff: 0,
        items: default_items(|_| false),
        upgrades: false,
        min_score: 0,
        cutoff_score: 0,
        min_increment: 1,
        language: languages::ORIGINAL,
    }
}
pub fn template(db: &Connection, tv: bool) -> Result<Value> {
    completed(db, blank().json(tv), tv)
}
pub fn list(db: &Connection, tv: bool) -> Result<Value> {
    all(db)?
        .iter()
        .map(|p| completed(db, p.json(tv), tv))
        .collect::<Result<Vec<_>>>()
        .map(Value::Array)
}
fn incoming_items(v: &Value, tv: bool) -> Result<Vec<Item>> {
    let rows = v["items"]
        .as_array()
        .filter(|a| !a.is_empty())
        .context("'Items' must not be empty.")?;
    let quality = |v: &Value| -> Result<i64> {
        v["quality"]["id"]
            .as_i64()
            .and_then(|n| grade::accept(n, tv))
            .context("Unknown quality")
    };
    let mut items = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut groups = std::collections::HashSet::new();
    for row in rows {
        let name = row["name"].as_str().unwrap_or_default().trim();
        let allowed = row["allowed"] == true;
        let item = if row["quality"].is_null() {
            let id = row["id"].as_i64().unwrap_or(0);
            ensure!(id != 0, "Groups must have an ID");
            ensure!(!name.is_empty(), "Groups must have a name");
            ensure!(groups.insert(id), "Groups must have a unique ID");
            let members = row["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            ensure!(members.len() > 1, "Groups must contain multiple qualities");
            Item {
                group: id,
                name: name.to_owned(),
                qualities: members.iter().map(quality).collect::<Result<_>>()?,
                allowed,
            }
        } else {
            ensure!(name.is_empty(), "Individual qualities should not be named");
            Item::single(quality(row)?, allowed)
        };
        for q in &item.qualities {
            ensure!(seen.insert(*q), "Qualities can only be used once");
        }
        items.push(item);
    }
    ensure!(
        items.iter().any(|i| i.allowed),
        "Must contain at least one allowed quality"
    );
    ensure!(
        grade::ALL
            .iter()
            .filter(|q| !tv || grade::tv_id(q.id).is_some())
            .all(|q| seen.contains(&q.id)),
        "Must contain all qualities"
    );
    Ok(items)
}
/// Put back the film-only qualities Sonarr never saw, each beside the one it followed before.
fn keep_hidden(items: &mut Vec<Item>, before: &[Item]) {
    let mut previous: Option<i64> = None;
    for old in before {
        let shown = visible(old, true);
        let hidden = old
            .qualities
            .iter()
            .copied()
            .filter(|q| !shown.contains(q))
            .collect::<Vec<_>>();
        if let Some(anchor) = shown.first() {
            if !hidden.is_empty()
                && let Some(item) = items.iter_mut().find(|i| i.qualities.contains(anchor))
            {
                if item.group == 0 {
                    item.group = old.group;
                    item.name = old.name.clone();
                }
                item.qualities.extend(&hidden);
            }
            previous = shown.last().copied();
        } else if !hidden.is_empty() {
            let at = previous
                .and_then(|q| items.iter().position(|i| i.qualities.contains(&q)))
                .map_or(0, |n| n + 1);
            items.insert(at, old.clone());
            previous = hidden.last().copied();
        }
    }
}
pub fn save(db: &Connection, id: Option<i64>, v: &Value, tv: bool) -> Result<Value> {
    let name = v["name"].as_str().map(str::trim).unwrap_or_default();
    ensure!(!name.is_empty(), "'Name' must not be empty.");
    ensure!(name.len() <= 150, "'Name' is too long.");
    let current = match id {
        Some(id) => Some(load(db, id)?.context("Unknown quality profile")?),
        None => None,
    };
    let number = |key: &str, default: i64| -> Result<i64> {
        match v.get(key).filter(|n| !n.is_null()) {
            Some(n) => Ok(i64::from(i32::try_from(
                n.as_i64()
                    .with_context(|| format!("Expected an integer for {key}"))?,
            )?)),
            None => Ok(default),
        }
    };
    let min_score = number("minFormatScore", 0)?;
    let min_increment = number("minUpgradeFormatScore", 1)?;
    ensure!(
        min_increment >= 1,
        "'Min Upgrade Format Score' must be greater than or equal to '1'."
    );
    let mut cutoff = v["cutoff"].as_i64().unwrap_or(-1);
    let mut items = incoming_items(v, tv)?;
    let group = items.iter().find(|i| i.group > 0 && i.group == cutoff);
    if group.is_none() {
        cutoff = grade::accept(cutoff, tv).unwrap_or(-1);
    }
    ensure!(
        items.iter().any(|i| i.allowed
            && if i.group > 0 {
                i.group == cutoff
            } else {
                i.qualities[0] == cutoff
            }),
        "Cutoff must be an allowed quality or group"
    );
    if tv {
        for row in v["items"].as_array().into_iter().flatten() {
            sizes(row, true)?;
        }
        let before = current
            .as_ref()
            .map_or_else(|| blank().items, |p| p.items.clone());
        keep_hidden(&mut items, &before);
        if let Some(p) = &current
            && v["cutoff"].as_i64() == Some(p.cutoff_for(true))
            && items.iter().any(|i| {
                i.allowed
                    && (i.group > 0 && i.group == p.cutoff || i.qualities.contains(&p.cutoff))
            })
        {
            cutoff = p.cutoff;
        }
    }
    let kept = current.as_ref().map_or(languages::ORIGINAL, |p| p.language);
    let language = if tv || v["language"].is_null() {
        kept
    } else {
        let id = v["language"]["id"].as_i64().filter(|n| *n == languages::ANY || *n == languages::ORIGINAL || languages::known(*n));
        id.context("Unknown language")?
    };
    let own = if db.is_autocommit() {
        Some(db.unchecked_transaction()?)
    } else {
        None
    };
    let weights = weights(db, v, min_score)?;
    let id = match id {
        Some(id) => id,
        None => db.query_row(
            "SELECT max(10000,coalesce(max(id),0))+1 FROM profiles",
            [],
            |r| r.get(0),
        )?,
    };
    ensure!(
        !db.prepare_cached("SELECT 1 FROM profiles WHERE name=? COLLATE NOCASE AND id<>?")?
            .exists(params![name, id])?,
        "A quality profile with this name already exists"
    );
    let profile = Profile {
        id,
        name: name.to_owned(),
        cutoff,
        items,
        upgrades: match v.get("upgradeAllowed").filter(|b| !b.is_null()) {
            Some(b) => b.as_bool().context("Expected a boolean")?,
            None => false,
        },
        min_score,
        cutoff_score: number("cutoffFormatScore", 0)?,
        min_increment,
        language,
    };
    profile.store(db)?;
    if let Some(weights) = weights {
        db.execute("DELETE FROM profile_format_scores WHERE profile=?", [id])?;
        let mut insert = db.prepare_cached(
            "INSERT INTO profile_format_scores(profile,format_name,score) VALUES(?,?,?)",
        )?;
        for (format, weight) in weights {
            insert.execute(params![id, format, weight])?;
        }
    }
    if tv {
        own_limits(db, id, &v["items"])?;
    }
    let result = completed(db, profile.json(tv), tv)?;
    if let Some(tx) = own {
        tx.commit()?;
    }
    Ok(result)
}
/// Read the custom format scores of a submitted profile. Leaving them out keeps the saved ones.
fn weights(db: &Connection, v: &Value, min_score: i64) -> Result<Option<HashMap<String, i32>>> {
    let Some(items) = v.get("formatItems").filter(|i| !i.is_null()) else {
        return Ok(None);
    };
    let mut weights = HashMap::new();
    for entry in items.as_array().context("Expected custom format scores")? {
        let fid = entry
            .get("format")
            .or_else(|| entry.get("id"))
            .and_then(Value::as_i64)
            .context("Expected custom format ID")?;
        let weight = i32::try_from(
            entry["score"]
                .as_i64()
                .context("Expected an integer score")?,
        )?;
        let label: String = db
            .prepare_cached("SELECT name FROM formats WHERE rowid=?")?
            .query_row([fid], |r| r.get(0))
            .context("Unknown custom format")?;
        ensure!(
            entry["name"].as_str().is_none_or(|name| name == label),
            "Custom format changed. Reload the profile."
        );
        ensure!(
            weights.insert(label, weight).is_none(),
            "Duplicate custom format"
        );
    }
    let count: usize = db.query_row("SELECT count(*) FROM formats", [], |r| r.get(0))?;
    ensure!(
        weights.len() == count,
        "All Custom Formats and no extra ones need to be present inside your Profile! Try refreshing your browser."
    );
    let best = weights.values().copied().max().unwrap_or(0);
    let sum: i64 = weights
        .values()
        .filter(|n| **n > 0)
        .map(|n| i64::from(*n))
        .sum();
    ensure!(
        weights.is_empty() && min_score <= 0
            || sum >= min_score
            || !weights.is_empty() && i64::from(best) >= min_score,
        "Minimum Custom Format Score can never be satisfied"
    );
    Ok(Some(weights))
}
/// Whether a title, a list or a setting has this profile.
fn used(db: &Connection, id: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT EXISTS(SELECT 1 FROM media WHERE target=?1) OR EXISTS(SELECT 1 FROM shows WHERE target=?1) OR EXISTS(SELECT 1 FROM season_policy WHERE target=?1) OR EXISTS(SELECT 1 FROM series_quality WHERE profile=?1) OR EXISTS(SELECT 1 FROM import_lists WHERE target=?1) OR EXISTS(SELECT 1 FROM lists WHERE json_extract(options,'$.qualityProfileId')=?1) OR EXISTS(SELECT 1 FROM ignored_identity WHERE target=?1)")?
        .query_row([id], |r| r.get(0))?)
}
pub fn remove(db: &Connection, id: i64) -> Result<()> {
    ensure!(
        id != DEFAULT,
        "This profile is used for titles found on disk"
    );
    ensure!(
        !used(db, id)?
            && db.execute("DELETE FROM profiles WHERE id=?", [id])? == 1,
        "Choose an unused quality profile"
    );
    db.execute("DELETE FROM profile_limits WHERE profile=?", [id])?;
    Ok(())
}
pub fn assign(db: &Connection, mid: i64, profile: i64) -> Result<()> {
    known(db, profile)?;
    ensure!(
        db.execute(
            "UPDATE media SET target=? WHERE id=?",
            params![profile, mid]
        )? == 1,
        "Unknown library item"
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Propers {
    Upgrade,
    Keep,
    Ignore,
}
pub fn propers(db: &Connection) -> Result<Propers> {
    Ok(match catalog::option(db, "propers")?.as_str() {
        "doNotUpgrade" => Propers::Keep,
        "doNotPrefer" => Propers::Ignore,
        _ => Propers::Upgrade,
    })
}
pub fn propers_name(db: &Connection) -> Result<&'static str> {
    Ok(match propers(db)? {
        Propers::Upgrade => "preferAndUpgrade",
        Propers::Keep => "doNotUpgrade",
        Propers::Ignore => "doNotPrefer",
    })
}
/// The file a title already has.
pub struct Existing {
    pub grade: Grade,
    pub score: i64,
    pub group: Option<String>,
    /// Days since it was added.
    pub age: i64,
}
pub struct Candidate<'a> {
    pub grade: Grade,
    pub score: i64,
    pub title: &'a str,
    pub tv: bool,
    /// Found by watching a feed rather than by searching for this title.
    pub feed: bool,
}
pub struct Judge {
    profiles: HashMap<i64, Profile>,
    propers: Propers,
}
impl Judge {
    pub fn load(db: &Connection) -> Result<Self> {
        Ok(Self {
            profiles: all(db)?.into_iter().map(|p| (p.id, p)).collect(),
            propers: propers(db)?,
        })
    }
    fn profile(&self, id: i64) -> Result<&Profile> {
        self.profiles.get(&id).context("Unknown quality profile")
    }
    /// Higher is better: position in the profile, then revision unless those are ignored.
    pub fn standing(&self, profile: i64, grade: Grade) -> (i64, i64, i64) {
        let position = self.profiles.get(&profile).map_or_else(
            || grade::order(grade.quality),
            |p| p.position(grade.quality),
        );
        if self.propers == Propers::Ignore {
            (position, 0, 0)
        } else {
            (position, grade.real, grade.version)
        }
    }
    /// Whether nothing better is allowed.
    pub fn is_best(&self, profile: i64, quality: i64) -> bool {
        self.profiles.get(&profile).is_some_and(|p| {
            p.items.iter().rposition(|i| i.allowed).is_some_and(|best| p.position(quality) >= best as i64)
        })
    }
    /// A corrected copy of the file that is there. For series it depends on the setting for propers.
    pub fn corrects(&self, new: Grade, old: Grade, tv: bool) -> bool {
        new.quality == old.quality && new.revision() > old.revision() && (!tv || self.propers == Propers::Upgrade)
    }
    /// Every quality, revision and score rule that applies before a release is grabbed.
    pub fn grab(&self, profile: i64, new: &Candidate, old: Option<&Existing>) -> Result<()> {
        let mut why = vec![];
        let mut later = vec![];
        self.objections(profile, new, old, false, &mut why, &mut later)?;
        why.into_iter().chain(later).next().map_or(Ok(()), |first| bail!(first))
    }
    /// Everything against a release for one title. In a season pack, a file that is good enough does
    /// not reject the pack by itself. Tells whether this title would be better off. What goes to
    /// `later` only counts when nothing else is against the release.
    pub fn objections(&self, profile: i64, new: &Candidate, old: Option<&Existing>, part: bool, why: &mut Vec<String>, later: &mut Vec<String>) -> Result<bool> {
        let p = self.profile(profile)?;
        let add = |why: &mut Vec<String>, r: Result<()>| {
            if let Err(e) = r {
                let e = e.to_string();
                if !why.contains(&e) {
                    why.push(e);
                }
            }
        };
        if !p.allows(new.grade.quality) {
            add(why, Err(anyhow::anyhow!("{} is not wanted in profile", grade::name(new.grade.quality, false))));
        }
        if new.score < p.min_score {
            add(why, Err(anyhow::anyhow!("Custom format score {} is below the profile minimum {}", new.score, p.min_score)));
        }
        let Some(old) = old else { return Ok(true) };
        let same_revised = new.grade.quality == old.grade.quality && new.grade.revision() > old.grade.revision();
        let (better, revision) = match self.improves(p, new, old) {
            Ok(revision) => (true, revision),
            Err(_) if part => (false, same_revised),
            Err(e) => {
                add(why, Err(e));
                (false, same_revised)
            }
        };
        add(why, self.allowed(p, new, old, revision));
        if self.propers != Propers::Ignore {
            add(why, self.proper(new, old, revision));
            add(later, self.repack(new, old, revision));
        }
        Ok(better)
    }
    fn allowed(&self, p: &Profile, new: &Candidate, old: &Existing, revision: bool) -> Result<()> {
        // Turning upgrades off still lets a corrected copy of the same quality through.
        ensure!(
            p.upgrades
                || revision
                || (p.position(new.grade.quality), new.grade.revision())
                    <= (p.position(old.grade.quality), old.grade.revision())
                    && new.score <= old.score,
            "Existing file and the quality profile does not allow upgrades"
        );
        Ok(())
    }
    fn proper(&self, new: &Candidate, old: &Existing, revision: bool) -> Result<()> {
        if revision && new.feed {
            ensure!(
                self.propers == Propers::Upgrade,
                "Proper downloading is disabled"
            );
            ensure!(old.age <= 7, "Proper for old file");
        }
        Ok(())
    }
    fn repack(&self, new: &Candidate, old: &Existing, revision: bool) -> Result<()> {
        if new.grade.repack && revision {
            ensure!(
                self.propers == Propers::Upgrade,
                "Repack downloading is disabled"
            );
            let group = old
                .group
                .as_deref()
                .filter(|g| !g.is_empty())
                .context("Unable to determine release group for the existing file")?;
            let mine = grade::release_group(new.title, new.tv)
                .context("Unable to determine release group for this release")?;
            ensure!(
                group.eq_ignore_ascii_case(&mine),
                "Release is a repack for a different release group"
            );
        }
        Ok(())
    }
    /// A corrected anime episode only replaces one from the same group.
    pub fn same_group(&self, old: &Existing, new: Grade, group: Option<&str>) -> Result<()> {
        if self.propers == Propers::Ignore
            || new.quality != old.grade.quality
            || new.revision() <= old.grade.revision()
        {
            return Ok(());
        }
        let named = |g: Option<&str>| g.filter(|g| !g.is_empty()).map(str::to_owned);
        let have = named(old.group.as_deref()).context("Existing release group is unknown")?;
        let mine = named(group).context("Release group is unknown")?;
        ensure!(
            have == mine,
            "{mine} does not match existing release group {have}"
        );
        Ok(())
    }
    /// Whether a release from a feed is better than one that was sent a moment ago.
    pub fn regrab(&self, profile: i64, new: &Candidate, sent: &Existing) -> Result<()> {
        self.improves(self.profile(profile)?, new, sent)?;
        Ok(())
    }
    /// Fails unless the cutoff is unmet and this is an upgrade. Tells whether only the revision is newer.
    fn improves(&self, p: &Profile, new: &Candidate, old: &Existing) -> Result<bool> {
        let newer = new.grade.revision() > old.grade.revision();
        let revision = newer && new.grade.quality == old.grade.quality;
        let unmet = p.quality_unmet(old.grade.quality) || revision;
        let score_goal = if p.upgrades {
            p.cutoff_score
        } else {
            p.min_score
        };
        ensure!(
            unmet || old.score < score_goal,
            "Existing file meets cutoff"
        );
        self.upgrade(p, new, old, unmet)?;
        Ok(revision)
    }
    fn upgrade(&self, p: &Profile, new: &Candidate, old: &Existing, unmet: bool) -> Result<()> {
        let better = p.position(new.grade.quality) - p.position(old.grade.quality);
        let revision = new.grade.revision().cmp(&old.grade.revision());
        if better > 0 && unmet {
            return Ok(());
        }
        ensure!(better >= 0, "Existing file has a better quality");
        if self.propers != Propers::Ignore && revision.is_gt() {
            return Ok(());
        }
        ensure!(p.upgrades, "The quality profile does not allow upgrades");
        ensure!(
            self.propers == Propers::Ignore || !revision.is_lt(),
            "Existing file has a better revision"
        );
        ensure!(better == 0, "Existing file meets the quality cutoff");
        ensure!(
            new.score > old.score,
            "Existing file has an equal or higher custom format score"
        );
        ensure!(
            old.score < p.cutoff_score,
            "Existing file meets the custom format cutoff"
        );
        ensure!(
            new.score >= old.score + p.min_increment,
            "Custom format score improves by less than the profile requires"
        );
        Ok(())
    }
    /// The rules for replacing a file with one that has already been downloaded.
    pub fn import(
        &self,
        profile: i64,
        grade: Grade,
        score: i64,
        old: Option<&Existing>,
    ) -> Result<()> {
        let p = self.profile(profile)?;
        let Some(old) = old else { return Ok(()) };
        let better = p.position(grade.quality) - p.position(old.grade.quality);
        ensure!(better >= 0, "Not an upgrade for the existing file");
        if better == 0 {
            ensure!(
                self.propers == Propers::Ignore || grade.revision() >= old.grade.revision(),
                "Not a quality revision upgrade for the existing file"
            );
            ensure!(
                grade.quality != old.grade.quality
                    || grade.revision() != old.grade.revision()
                    || score >= old.score,
                "Not a custom format upgrade for the existing file"
            );
        }
        Ok(())
    }
}
const MB: f64 = 1048576.;
/// Known running time in minutes, or zero.
pub fn runtime(db: &Connection, mid: i64) -> Result<f64> {
    Ok(db.prepare_cached("SELECT CAST(json_extract(t.body,'$.runtime') AS REAL) FROM details d LEFT JOIN shows s ON s.series=d.series JOIN metadata t ON t.tmdb=coalesce(s.tmdb,d.external_id) AND t.kind=iif(d.series IS NULL,'movie','series') WHERE d.provider='tmdb' AND d.media_id=?")?.query_row([mid],|r|r.get::<_,Option<f64>>(0)).optional()?.flatten().filter(|n|*n>0.).unwrap_or(0.))
}
/// A new series often has no running time yet. Assume 45 minutes while its first episodes air.
fn new_series(db: &Connection, mid: i64) -> Result<bool> {
    Ok(db.prepare_cached("WITH me AS (SELECT d.series,d.season,m.air FROM details d JOIN media m ON m.id=d.media_id WHERE d.media_id=?1),
 pilot AS (SELECT d.season,m.air FROM me JOIN details d ON d.series=me.series COLLATE NOCASE JOIN media m ON m.id=d.media_id WHERE d.season>0 ORDER BY d.season,d.episode LIMIT 1)
 SELECT NOT EXISTS(SELECT 1 FROM me) OR EXISTS(SELECT 1 FROM me JOIN pilot USING(season) WHERE me.air='' OR date(me.air)<=date(iif(pilot.air='','now',pilot.air),'+1 day'))")?.query_row([mid],|r|r.get(0))?)
}
/// The running time of everything in a release, in minutes.
fn total_runtime(db: &Connection, mids: &[i64]) -> Result<f64> {
    mids.iter().map(|mid| runtime(db, *mid)).sum()
}
pub fn check_size(
    db: &Connection,
    mids: &[i64],
    tv: bool,
    profile: i64,
    quality: i64,
    bytes: u64,
) -> Result<()> {
    if bytes == 0 {
        return Ok(());
    }
    let mut minutes = total_runtime(db, mids)?;
    if minutes == 0. {
        if !tv {
            minutes = 110.;
        } else if new_series(db, *mids.first().context("No matching title")?)? {
            minutes = 45. * mids.len() as f64;
        }
    }
    ensure!(
        minutes > 0.,
        "Running time is unknown, so the size cannot be checked"
    );
    let (min, _, max) = limits_for(db, tv, profile, quality)?;
    let size = bytes as f64;
    ensure!(
        min.is_none_or(|n| size >= n * MB * minutes),
        "Smaller than the minimum size for this quality"
    );
    ensure!(
        max.is_none_or(|n| n == 0. || size <= n * MB * minutes),
        "Larger than the maximum size for this quality"
    );
    Ok(())
}
/// Closest to the preferred size, or simply the largest, in steps of 200 MB.
pub fn size_order(
    db: &Connection,
    mids: &[i64],
    tv: bool,
    profile: i64,
    quality: i64,
    bytes: u64,
) -> Result<i64> {
    let step = |n: f64| (n / (200. * MB)).round_ties_even() as i64;
    let minutes = total_runtime(db, mids)?;
    let preferred = limits_for(db, tv, profile, quality)?.1.filter(|_| minutes > 0.);
    Ok(match preferred {
        Some(rate) => -step(bytes as f64 - rate * MB * minutes).abs(),
        None => step(bytes as f64),
    })
}
/// Quality of a file from its name, corrected by anything the person or an import recorded about it.
pub fn file_grade(db: &Connection, path: &str, quality: i64, tv: bool) -> Result<Grade> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let body = attributes(db, path)?.unwrap_or_default();
    Ok(grade::read(name, tv).recorded(Some(quality), &body))
}
pub fn attributes(db: &Connection, path: &str) -> Result<Option<Value>> {
    db.prepare_cached("SELECT body FROM file_attributes WHERE path=?")?
        .query_row([path], |r| r.get::<_, String>(0))
        .optional()?
        .map(|s| Ok(serde_json::from_str(&s)?))
        .transpose()
}
/// The release name a file came from when that is known, otherwise its own name.
pub fn release_name(db: &Connection, path: &str) -> Result<String> {
    if let Some(name) = attributes(db, path)?
        .and_then(|v| v["sceneName"].as_str().map(str::to_owned))
        .filter(|s| !s.is_empty())
    {
        return Ok(name);
    }
    let source: Option<String> = db
        .prepare_cached("SELECT source FROM imported WHERE destination=? ORDER BY rowid DESC")?
        .query_row([path], |r| r.get(0))
        .optional()?;
    let path = source.as_deref().unwrap_or(path);
    Ok(path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_owned())
}
/// Close queued work once every title in it has a file at least as good as the release promised.
pub fn settle_jobs(db: &Connection) -> Result<()> {
    let waiting = db.prepare_cached("SELECT j.id,m.quality,m.path,m.target,m.kind,m.unmet,q.quality,q.version,q.real,g.media_id FROM jobs j JOIN job_media g ON g.job=j.id JOIN media m ON m.id=g.media_id LEFT JOIN job_quality q ON q.job=j.id WHERE j.state='Awaiting import' AND m.quality>=0")?.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,i64>(3)?,r.get::<_,String>(4)?,r.get::<_,bool>(5)?,r.get::<_,Option<i64>>(6)?,r.get::<_,Option<i64>>(7)?,r.get::<_,Option<i64>>(8)?,r.get::<_,i64>(9)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if !waiting.is_empty() {
        let judge = Judge::load(db)?;
        for (job, quality, path, profile, kind, unmet, wanted, version, real, mid) in waiting {
            let done = match wanted {
                None => !unmet,
                Some(wanted) => {
                    let tv = kind == "episode";
                    let have = file_grade(db, path.as_deref().unwrap_or_default(), quality, tv)?;
                    let promised = Grade {
                        version: version.unwrap_or(1),
                        real: real.unwrap_or(0),
                        ..Grade::of(wanted)
                    };
                    judge.standing(profile, have) >= judge.standing(profile, promised)
                }
            };
            db.prepare_cached("UPDATE job_media SET done=? WHERE job=? AND media_id=? AND done<>?1")?
                .execute([i64::from(done), job, mid])?;
        }
        // A season pack stays open until every episode in it has arrived.
        let done = db.prepare_cached("UPDATE jobs SET state='Completed' WHERE state='Awaiting import' AND EXISTS(SELECT 1 FROM job_media WHERE job=jobs.id) AND NOT EXISTS(SELECT 1 FROM job_media WHERE job=jobs.id AND done=0) RETURNING id")?.query_map([],|r|r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        notices::completed(db, &done);
    }
    db.execute("DELETE FROM retries WHERE EXISTS(SELECT 1 FROM media WHERE id=retries.media_id AND unmet=0)",[])?;
    Ok(())
}
pub fn write(
    db: &mut Connection,
    method: &Method,
    app: &str,
    version: &str,
    resource: &str,
    tail: &[&str],
    v: &Value,
) -> Result<(Value, u16)> {
    let tv = app == "sonarr";
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let ret = match (method, resource, tail) {
        (Method::Post, "qualityprofile", []) => {
            (save(&tx, None, v, tv)?, 201)
        }
        (Method::Put, "qualityprofile", [id]) => (
            save(&tx, Some(id.parse()?), v, tv)?,
            202,
        ),
        (Method::Delete, "qualityprofile", [id]) => {
            remove(&tx, id.parse()?)?;
            (Value::Null, if version == "v5" { 204 } else { 200 })
        }
        (Method::Put, "qualitydefinition", [] | ["update"]) => {
            let mut results = vec![];
            for item in v.as_array().context("Expected definitions")? {
                results.push(set_limits(
                    &tx,
                    tv,
                    version,
                    item["id"].as_i64().context("Missing ID")?,
                    item,
                )?);
            }
            (Value::Array(results), if version == "v5" { 200 } else { 202 })
        }
        (Method::Put, "qualitydefinition", [id]) => (
            set_limits(&tx, tv, version, id.parse()?, v)?,
            202,
        ),
        _ => bail!("Unsupported quality action"),
    };
    tx.commit()?;
    Ok(ret)
}
pub fn api(db: &mut Connection, path: &str, f: &Fields) -> Result<Value> {
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let id = || get("id").parse::<i64>();
    match path {
        "quality" => {
            return Ok(
                json!({"profiles":list(db,false)?,"template":template(db,false)?,"definitions":{"movie":definitions(db,false)?,"series":definitions(db,true)?},"propers":propers_name(db)?,"languages":languages::resources(false),"films":grade::ALL.iter().filter(|q| grade::tv_id(q.id).is_none()).map(|q| q.id).collect::<Vec<_>>(),"used":all(db)?.iter().map(|p| Ok((p.id, used(db, p.id)?))).collect::<Result<Vec<_>>>()?.into_iter().filter(|p| p.1).map(|p| p.0).collect::<Vec<_>>()}),
            );
        }
        "quality-names" => {
            let profiles = all(db)?
                .into_iter()
                .map(|p| json!([p.id, p.name]))
                .collect::<Vec<_>>();
            let names = grade::ALL
                .iter()
                .map(|q| json!([q.id, q.name]))
                .collect::<Vec<_>>();
            return Ok(json!({"profiles":profiles,"qualities":names}));
        }
        "quality-for" => {
            let current: i64 =
                db.query_row("SELECT target FROM media WHERE id=?", [id()?], |r| r.get(0))?;
            return Ok(json!({"profiles":list(db,false)?,"selected":current}));
        }
        // The sizes of one profile, for series.
        "quality-limits" => {
            let profile = id()?;
            let mut rows = definitions(db, true)?;
            for row in rows.as_array_mut().into_iter().flatten() {
                let quality = by_definition(row["id"].as_i64().unwrap_or(0), true)?;
                let (min, preferred, max) = limits_for(db, true, profile, quality)?;
                row["minSize"] = json!(min);
                row["preferredSize"] = json!(preferred);
                row["maxSize"] = json!(max);
                row["film"] = json!(quality);
            }
            return Ok(rows);
        }
        "quality-assign" => {
            let tx = writing(db)?;
            let profile = get("profile").parse()?;
            for id in get("ids").split(',') {
                assign(&tx, id.parse()?, profile)?;
            }
            tx.commit()?;
        }
        "save-quality" => {
            let body: Value = serde_json::from_str(get("body"))?;
            let tx = writing(db)?;
            let saved = save(&tx, if get("id").is_empty() { None } else { Some(id()?) }, &body, false)?;
            // The sizes that this profile has for series, by quality.
            let profile = saved["id"].as_i64().context("Missing profile identifier")?;
            for (quality, own) in body["sizes"].as_object().into_iter().flatten() {
                let quality = quality.parse()?;
                ensure!(grade::tv_id(quality).is_some(), "Unknown quality");
                set_profile_limits(&tx, profile, quality, sizes(own, true)?)?;
            }
            tx.commit()?;
        }
        "delete-quality" => remove(db, id()?)?,
        "quality-limit" if !get("profile").is_empty() => {
            let profile = get("profile").parse()?;
            known(db, profile)?;
            let quality = by_definition(id()?, true)?;
            set_profile_limits(db, profile, quality, sizes(&serde_json::from_str(get("body"))?, true)?)?;
        }
        "quality-limit" => {
            set_limits(
                db,
                get("kind") == "series",
                "",
                id()?,
                &serde_json::from_str(get("body"))?,
            )?;
        }
        "quality-propers" => set_propers(db, get("mode"))?,
        _ => bail!("Unknown quality operation"),
    }
    Ok(json!({"message":"Quality settings updated"}))
}
pub fn set_propers(db: &Connection, mode: &str) -> Result<()> {
    ensure!(
        matches!(mode, "preferAndUpgrade" | "doNotUpgrade" | "doNotPrefer"),
        "Unknown proper and repack setting"
    );
    db.execute(
        "INSERT OR REPLACE INTO options(name,value) VALUES('propers',?)",
        [mode],
    )?;
    Ok(())
}
