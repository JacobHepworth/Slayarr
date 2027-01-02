//! Creates a new database or brings an older one up to date, inside the caller's transaction.
use super::*;
use rusqlite::OptionalExtension;

pub const VERSION: i64 = 9;
pub const SCHEMA: &str = include_str!("schema.sql");
/// The last schema that stored resolutions instead of exact qualities. Older snapshots are checked against it.
pub const SCHEMA_5: &str = include_str!("schema5.sql");
/// The last schema that stored one tag per title, by its label.
const SCHEMA_7: &str = include_str!("schema7.sql");

/// Whether the folder and file of an item are named as the settings say: 0 is standard, 1 is abnormal.
const NAMING: &str = "ALTER TABLE media ADD COLUMN naming_convention BOOLEAN NOT NULL DEFAULT 0 CHECK(naming_convention IN (0,1))";
/// Makes an empty database look as version 8 did before items had their naming, to recognise its snapshots.
pub fn without_naming(db: &Connection) -> Result<()> {
    db.execute_batch("DROP TRIGGER live_naming; ALTER TABLE media DROP COLUMN naming_convention")?;
    Ok(())
}

/// Accounts as version 8 had them: one media server, and one link for each account.
const ACCOUNTS_8: &str = "DROP VIEW accounts; DROP TABLE media_server; DROP TABLE account_links;
CREATE TABLE IF NOT EXISTS media_server(id INTEGER PRIMARY KEY CHECK(id=1),kind TEXT NOT NULL,server TEXT NOT NULL,name TEXT NOT NULL,address TEXT NOT NULL,key TEXT NOT NULL,
 owner TEXT NOT NULL,newcomers INTEGER NOT NULL DEFAULT 1,inherit INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS account_links(person INTEGER PRIMARY KEY,server TEXT NOT NULL,subject TEXT NOT NULL,admin INTEGER NOT NULL,present INTEGER NOT NULL DEFAULT 1,UNIQUE(server,subject));
CREATE VIEW IF NOT EXISTS accounts AS
SELECT p.id,p.name,p.auto,p.enabled,length(p.verifier)=32 AS own,l.person IS NOT NULL AS linked,s.id IS NOT NULL AS here,coalesce(l.present,0) AS present,r.admin AS role,
 coalesce(r.admin,s.inherit=1 AND l.present=1 AND l.admin=1,0) AS admin,
 p.enabled=1 AND (length(p.verifier)=32 OR s.id IS NOT NULL AND l.present=1) AS able
FROM people p LEFT JOIN account_links l ON l.person=p.id LEFT JOIN media_server s ON s.server=l.server LEFT JOIN account_roles r ON r.person=p.id;
PRAGMA user_version=8;";
/// Makes an empty database look as version 8 did, to recognise its snapshots.
pub fn with_one_server(db: &Connection) -> Result<()> {
    db.execute_batch(ACCOUNTS_8)?;
    Ok(())
}
/// Whether the accounts are still those of version 8.
fn one_server(db: &Connection) -> Result<bool> {
    Ok(db.prepare("SELECT 1 FROM pragma_table_info('media_server') WHERE name='id'")?.exists([])?)
}

/// Objects whose definition changed in version 6. They are recreated by the schema that follows.
const REPLACED: &str = "DROP VIEW IF EXISTS eligible;
DROP INDEX IF EXISTS wanted; DROP INDEX IF EXISTS below;
DROP TRIGGER IF EXISTS count_insert; DROP TRIGGER IF EXISTS count_delete; DROP TRIGGER IF EXISTS count_change;
DROP TRIGGER IF EXISTS quality_unlink; DROP TRIGGER IF EXISTS quality_changed; DROP TRIGGER IF EXISTS profile_cutoff;
DROP TRIGGER IF EXISTS series_cutoff; DROP TRIGGER IF EXISTS inherit_series_quality;
DROP TRIGGER IF EXISTS forget_job_metadata; DROP TRIGGER IF EXISTS clean_profile_scores;";

/// Objects as they were in version 6, to recognise its snapshots. Version 7 gave a release several titles.
pub const BEFORE_7: &str = "DROP VIEW IF EXISTS eligible; DROP VIEW IF EXISTS combined_queue; DROP INDEX IF EXISTS one_command;
CREATE VIEW eligible AS
SELECT m.* FROM media m
WHERE m.monitored=1
 AND NOT EXISTS(SELECT 1 FROM details d JOIN pending_links l ON l.series=d.series WHERE d.media_id=m.id)
 AND ((m.air<>'' AND date(m.air)<=date('now')) OR (m.air='' AND NOT EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb')))
 AND NOT EXISTS(SELECT 1 FROM jobs WHERE media_id=m.id AND state IN ('Queued','Awaiting import'))
 AND NOT EXISTS(SELECT 1 FROM retries WHERE media_id=m.id AND (failures>=3 OR after_time>unixepoch()));
CREATE VIEW IF NOT EXISTS combined_queue AS
 SELECT id,title,state,media_id,NULL AS ready,NULL AS delayed_bytes FROM jobs WHERE state IN ('Queued','Awaiting import')
 UNION ALL SELECT -h.id,json_extract(d.body,'$.title'),'Delayed',d.mid,d.ready,coalesce(json_extract(d.body,'$.bytes'),0) FROM deferred d JOIN deferred_handles h ON h.url=d.url;
CREATE UNIQUE INDEX IF NOT EXISTS one_command ON commands(name) WHERE status IN ('queued','started');";

/// The statement of a schema that starts with `start`.
fn statement<'a>(schema: &'a str, start: &str) -> Result<&'a str> {
    let from = schema.find(start).with_context(|| format!("Missing {start}"))?;
    let end = schema[from..].find(");").with_context(|| format!("Missing {start}"))?;
    Ok(&schema[from..from + end + 2])
}
/// An empty database as version 6 or 7 left it, to recognise snapshots.
pub fn install_7(db: &Connection, version: i64) -> Result<()> {
    db.execute_batch(statement(SCHEMA_5, "CREATE TABLE IF NOT EXISTS media(")?)?;
    db.execute_batch("ALTER TABLE media ADD COLUMN unmet INTEGER NOT NULL DEFAULT 1")?;
    db.execute_batch(SCHEMA_7)?;
    if version == 6 {
        db.execute_batch(BEFORE_7)?;
    }
    Ok(())
}
/// Tables that stored one tag by its label until version 8.
const LABELLED: [&str; 9] = [
    "rules", "restrictions", "formats", "tag_rules", "filters", "language_assignment", "feed_filters", "ignored_identity", "delay_positions",
];
/// Renames those tables, so that the schema creates new ones, and converts the tags of the titles.
fn set_aside(db: &Connection) -> Result<()> {
    // The schema creates all triggers and views again. Without this, renaming would rewrite them.
    let old = db
        .prepare("SELECT type,name FROM sqlite_schema WHERE type IN ('trigger','view')")?
        .query_map([], |r| Ok(format!("DROP {} IF EXISTS \"{}\";", r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    db.execute_batch(&old.concat())?;
    db.execute_batch("DROP TABLE IF EXISTS assigned_tags; DROP INDEX IF EXISTS tags; DROP INDEX IF EXISTS assigned_languages;")?;
    db.execute_batch(statement(SCHEMA, "CREATE TABLE IF NOT EXISTS api_ids(")?)?;
    // Upstream allows fewer characters in a label. Two labels never become one.
    let labels = db
        .prepare("SELECT id,label FROM api_ids WHERE domain='tag' ORDER BY id")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    db.execute_batch("CREATE TEMP TABLE old_tags(label TEXT PRIMARY KEY,id INTEGER NOT NULL)")?;
    let mut known: HashMap<String, i64> = labels.into_iter().map(|(id, label)| (label, id)).collect();
    let mut sources = vec!["SELECT tag FROM media".to_owned()];
    for name in LABELLED {
        if table(db, name)? {
            db.execute_batch(&format!("DROP TABLE IF EXISTS old_{name}; ALTER TABLE {name} RENAME TO old_{name}"))?;
            sources.push(format!("SELECT tag FROM old_{name}"));
        }
    }
    let used = db
        .prepare(&format!("SELECT DISTINCT tag FROM ({}) WHERE tag<>'' ORDER BY tag", sources.join(" UNION ALL ")))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for label in used {
        if !known.contains_key(&label) {
            db.execute("INSERT INTO api_ids(domain,label) VALUES('tag',?)", [&label])?;
            known.insert(label, db.last_insert_rowid());
        }
    }
    let mut taken = std::collections::HashSet::new();
    let mut known: Vec<_> = known.into_iter().collect();
    known.sort_by_key(|k| k.1);
    // Labels that are fine already keep their name when another one becomes the same.
    let (fine, other): (Vec<_>, Vec<_>) = known.into_iter().partition(|(label, _)| tags::cleaned(label) == *label);
    for (old, id) in fine.into_iter().chain(other) {
        let base = tags::cleaned(&old);
        let base = if base.is_empty() { format!("tag-{id}") } else { base };
        let mut label = base.clone();
        let mut n = 2;
        while !taken.insert(label.clone()) {
            label = format!("{base}-{n}");
            n += 1;
        }
        if label != old {
            db.execute("UPDATE api_ids SET label=? WHERE id=?", params![label, id])?;
        }
        db.execute("INSERT INTO old_tags VALUES(?,?)", params![old, id])?;
    }
    db.execute_batch(
        "ALTER TABLE media ADD COLUMN tags TEXT NOT NULL DEFAULT '[]';
UPDATE media SET tags=(SELECT json_array(id) FROM old_tags WHERE label=media.tag) WHERE tag<>'';
ALTER TABLE media DROP COLUMN tag;",
    )?;
    Ok(())
}
/// Copies the rows that `set_aside` renamed.
fn bring_back(db: &Connection) -> Result<()> {
    for (name, columns, values) in [
        ("rules", "id,tags,required,excluded,preferred,limit_mb", "o.rowid,{},coalesce(o.required,''),coalesce(o.excluded,''),coalesce(o.preferred,''),coalesce(o.limit_mb,0)"),
        ("restrictions", "id,tags,usenet_delay,torrent_delay,minimum,seeders,score", "o.rowid,{},o.delay,o.delay,o.minimum,o.seeders,o.score"),
        ("formats", "rowid,name,tags,expression,score,mode", "o.rowid,o.name,{},o.expression,o.score,o.mode"),
        ("tag_rules", "id,kind,tags,body", "o.id,coalesce(o.kind,''),{},json_array(json_object('name','Title','implementation','TitleSpecification','negate',json('false'),'required',json('false'),'values',json_object('value',coalesce(o.term,''))))"),
        ("filters", "id,name,kind,query,tags,view", "o.id,o.name,o.kind,o.query,{},o.view"),
        ("language_assignment", "tags,profile", "{},o.profile"),
        ("feed_filters", "tags,required,excluded", "{},o.required,o.excluded"),
        ("ignored_identity", "key,media_id,kind,air,target,monitored,tags,quality", "o.key,o.media_id,o.kind,o.air,o.target,o.monitored,{},o.quality"),
    ] {
        if table(db, &format!("old_{name}"))? {
            if name == "restrictions" {
                db.execute("DELETE FROM restrictions", [])?;
            }
            let values = values.replace("{}", "coalesce((SELECT json_array(id) FROM old_tags WHERE label=o.tag),'[]')");
            db.execute_batch(&format!("INSERT INTO {name}({columns}) SELECT {values} FROM old_{name} o"))?;
        }
    }
    // Words were text with commas.
    let rules = db
        .prepare("SELECT id,required,excluded FROM rules")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, required, excluded) in rules {
        let list = |text: &str| json!(text.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>()).to_string();
        if table(db, "old_rules")? {
            db.execute("UPDATE rules SET required=?,excluded=? WHERE id=?", params![list(&required), list(&excluded), id])?;
        }
    }
    if table(db, "old_delay_positions")? {
        db.execute_batch("UPDATE restrictions SET position=coalesce((SELECT p.position FROM old_delay_positions p JOIN old_restrictions o ON o.tag=p.tag WHERE o.rowid=restrictions.id),position)")?;
    }
    // The default is always the first.
    db.execute_batch(
        "UPDATE restrictions SET id=(SELECT max(id)+1 FROM restrictions) WHERE id=1 AND tags<>'[]';
UPDATE restrictions SET id=1,position=2147483647 WHERE tags='[]';
INSERT OR IGNORE INTO restrictions(id,tags) VALUES(1,'[]');",
    )?;
    resources::number_delays(db)?;
    for name in LABELLED {
        db.execute_batch(&format!("DROP TABLE IF EXISTS old_{name}"))?;
    }
    db.execute_batch("DROP TABLE temp.old_tags")?;
    Ok(())
}
/// Whether nothing was ever stored here.
pub fn unused(db: &Connection) -> Result<bool> {
    Ok(!table(db, "media")?)
}
/// A new installation works by itself, as Radarr and Sonarr do. An existing one keeps its settings.
pub fn begin(db: &Connection) -> Result<()> {
    db.execute_batch(
        "UPDATE settings SET enabled=1;
INSERT OR IGNORE INTO options(name,value) VALUES('dispatch','1'),('auto','1'),('metadata','1'),('send_limit','0'),('accounts','new'),('setup','open');",
    )?;
    Ok(())
}
pub fn install(db: &Connection) -> Result<()> {
    let old: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        old <= VERSION,
        "Database belongs to a newer version of Slayarr"
    );
    db.execute_batch(statement(SCHEMA_5, "CREATE TABLE IF NOT EXISTS media(")?)?;
    if !db
        .prepare("SELECT 1 FROM pragma_table_info('media') WHERE name='unmet'")?
        .exists([])?
    {
        db.execute_batch(REPLACED)?;
        // One when the title still wants a file or a better one. Triggers keep it current.
        db.execute_batch("ALTER TABLE media ADD COLUMN unmet INTEGER NOT NULL DEFAULT 1")?;
    }
    if old < 7 {
        db.execute_batch("DROP VIEW IF EXISTS combined_queue; DROP INDEX IF EXISTS one_command;")?;
    }
    // Version 8 replaced the single webhook and the lists that held films and series together.
    let hooked = table(db, "deliveries")?;
    if hooked {
        db.execute_batch("DROP TRIGGER IF EXISTS on_new_job; DROP TRIGGER IF EXISTS on_changed_job; DROP TRIGGER IF EXISTS on_link; DROP TABLE IF EXISTS deliveries;
DROP TRIGGER IF EXISTS forget_list; DROP TRIGGER IF EXISTS change_list; DROP TRIGGER IF EXISTS forget_list_owner;
DROP TABLE IF EXISTS list_owned; DROP TABLE IF EXISTS list_members; DROP TABLE IF EXISTS list_staging; DROP TABLE IF EXISTS list_walk;")?;
    }
    let labelled = db
        .prepare("SELECT 1 FROM pragma_table_info('media') WHERE name='tag'")?
        .exists([])?;
    if labelled {
        set_aside(db)?;
    }
    if !db.prepare("SELECT 1 FROM pragma_table_info('media') WHERE name='naming_convention'")?.exists([])? {
        db.execute_batch(NAMING)?;
    }
    let single = one_server(db)?;
    if single {
        db.execute_batch(
            "DROP VIEW IF EXISTS accounts;
CREATE TEMP TABLE old_server AS SELECT * FROM media_server; CREATE TEMP TABLE old_links AS SELECT * FROM account_links;
DROP TABLE media_server; DROP TABLE account_links;",
        )?;
    }
    db.execute_batch(SCHEMA)?;
    if single {
        // Earlier versions kept Ferrofin as a kind of its own.
        db.execute_batch(
            "INSERT INTO media_server(kind,server,name,address,key,owner,newcomers,inherit) SELECT replace(kind,'ferrofin','jellyfin'),server,name,address,key,owner,newcomers,inherit FROM old_server;
INSERT INTO account_links(person,server,subject,admin,present) SELECT person,server,subject,admin,present FROM old_links;
DROP TABLE temp.old_server; DROP TABLE temp.old_links;",
        )?;
    }
    if hooked {
        connections::convert(db)?;
        lists::convert(db)?;
    }
    if labelled {
        bring_back(db)?;
    }
    if labelled && old > 0 {
        keep_names(db)?;
        separate_series(db)?;
    }
    if old < 7 {
        db.execute_batch("INSERT OR IGNORE INTO job_media(job,media_id) SELECT id,media_id FROM jobs WHERE media_id IS NOT NULL")?;
    }
    let fresh = !db.prepare("SELECT 1 FROM profiles")?.exists([])?;
    if fresh && old == 0 {
        quality::seed(db)?;
    } else if old < 6 {
        exact_qualities(db)?;
    }
    Ok(())
}
/// A series used to be monitored as long as one of its episodes was.
fn separate_series(db: &Connection) -> Result<()> {
    db.execute("INSERT OR IGNORE INTO series_choices(series) SELECT series FROM series_names", [])?;
    db.execute("INSERT INTO season_policy(series,season,monitored) SELECT d.series,d.season,max(m.monitored) FROM details d JOIN media m ON m.id=d.media_id WHERE d.series IS NOT NULL AND d.season IS NOT NULL GROUP BY d.series COLLATE NOCASE,d.season ON CONFLICT(series,season) DO UPDATE SET monitored=coalesce(monitored,excluded.monitored)", [])?;
    let old = db.prepare("SELECT 1 FROM pragma_table_info('shows') WHERE name='monitored'")?.exists([])?;
    if old {
        db.execute_batch("UPDATE series_choices AS c SET follow=s.monitored FROM shows s WHERE s.series=c.series;
ALTER TABLE shows DROP COLUMN monitored;")?;
    }
    db.execute("UPDATE series_choices AS c SET monitored=0 WHERE follow=0 AND NOT EXISTS(SELECT 1 FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=c.series AND m.monitored=1)", [])?;
    Ok(())
}
/// Slayarr used to rename every file its own way. Those who relied on that keep the same names.
fn keep_names(db: &Connection) -> Result<()> {
    let (gap, word) = match catalog::option(db, "separator")?.as_str() {
        "dot" => (".", "."),
        "underscore" => ("_", "_"),
        _ => (" ", " "),
    };
    let quality = format!("{{Quality{word}Full}}");
    let quality = if catalog::option(db, "brackets")? == "1" { format!("[{quality}]") } else { quality };
    let set = |name: &str, value: &str| -> Result<()> {
        db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", [name, value])?;
        Ok(())
    };
    if catalog::option(db, "movie_template")?.is_empty() {
        set("movie_template", &format!("{{Movie{word}Title}}{gap}{{Release{word}Year}}{gap}{quality}"))?;
    }
    let mut episodes = catalog::option(db, "episode_template")?;
    if episodes.is_empty() {
        episodes = format!("{{Series{word}Title}}{gap}S{{season:00}}E{{episode:00}}{gap}{quality}");
    }
    for (name, value) in [
        ("episode_template", episodes.as_str()),
        ("daily_template", &episodes),
        ("anime_template", &episodes),
        ("rename_movies", "1"),
        ("rename_episodes", "1"),
        // All numbers, one after another.
        ("multi_style", "2"),
    ] {
        set(name, value)?;
    }
    db.execute("DELETE FROM options WHERE name IN ('separator','brackets')", [])?;
    Ok(())
}
fn table(db: &Connection, name: &str) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?")?
        .exists([name])?)
}
/// Exact quality for something previously known only by its resolution.
fn exact(name: &str, resolution: i64, tv: bool) -> i64 {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let read = grade::read(name, tv).quality;
    let size = |id| match grade::get(id) {
        Some(q) if q.resolution == 576 || q.id == 2 => 480,
        Some(q) => q.resolution,
        None => 0,
    };
    if resolution <= 0 || size(read) == resolution {
        return read.max(0);
    }
    // Sources such as CAM carry no resolution, so the old number was only the size in the name.
    if read > 0 && size(read) == 0 {
        return read;
    }
    let source = grade::get(read).map_or(grade::Source::Unknown, |q| q.source);
    match grade::find(source, resolution, false, tv) {
        0 => grade::find(grade::Source::Tv, resolution, false, tv),
        id => id,
    }
}
fn exact_qualities(db: &Connection) -> Result<()> {
    let tiers = [480, 720, 1080, 2160];
    for (n, id) in tiers.into_iter().enumerate() {
        quality::convert(db, id, &format!("{id}p"), id, &tiers[n..], true, 0)?;
    }
    if table(db, "quality_profiles")? {
        let rows = db
            .prepare("SELECT id,name,cutoff,allowed,upgrades,min_score FROM quality_profiles")?
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, name, cutoff, allowed, upgrades, score) in rows {
            let allowed: Vec<i64> = serde_json::from_str(&allowed)?;
            quality::convert(db, id, &name, cutoff, &allowed, upgrades, score)?;
        }
    }
    if table(db, "quality_assignment")? {
        db.execute_batch("UPDATE media SET target=(SELECT profile FROM quality_assignment WHERE mid=media.id) WHERE id IN(SELECT mid FROM quality_assignment);")?;
    }
    db.execute_batch("UPDATE shows SET target=(SELECT profile FROM series_quality q WHERE q.series=shows.series) WHERE EXISTS(SELECT 1 FROM series_quality q WHERE q.series=shows.series);
UPDATE media SET target=1080 WHERE target NOT IN(SELECT id FROM profiles);
UPDATE shows SET target=1080 WHERE target NOT IN(SELECT id FROM profiles);
UPDATE import_lists SET target=1080 WHERE target NOT IN(SELECT id FROM profiles);
UPDATE season_policy SET target=NULL WHERE target NOT IN(SELECT id FROM profiles);")?;
    let mut bounds = HashMap::new();
    if table(db, "quality_bounds")? {
        let mut st = db.prepare("SELECT resolution,minimum,preferred,maximum FROM quality_bounds")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            bounds.insert(r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?));
        }
    }
    quality::convert_limits(db, &bounds)?;
    // Each statement reads a key, a name, a stored resolution and whether it belongs to a series.
    for (read, write) in [
        (
            "SELECT id,coalesce(path,title),quality,kind='episode' FROM media WHERE quality>=0",
            "UPDATE media SET quality=?2 WHERE id=?1",
        ),
        (
            "SELECT f.rowid,f.path,f.quality,EXISTS(SELECT 1 FROM media m WHERE m.path=f.path AND m.kind='episode') FROM file_attributes f WHERE f.quality IS NOT NULL",
            "UPDATE file_attributes SET quality=?2 WHERE rowid=?1",
        ),
        (
            "SELECT id,path,quality,kind='episode' FROM recycled_files WHERE quality IS NOT NULL",
            "UPDATE recycled_files SET quality=?2 WHERE id=?1",
        ),
        (
            "SELECT i.rowid,f.path,i.quality,i.kind='episode' FROM ignored_identity i JOIN ignored_files f ON f.key=i.key WHERE i.quality>=0",
            "UPDATE ignored_identity SET quality=?2 WHERE rowid=?1",
        ),
        (
            "SELECT d.rowid,json_extract(d.body,'$.title'),0,m.kind='episode' FROM deferred d JOIN media m ON m.id=d.mid",
            "UPDATE deferred SET quality=?2 WHERE rowid=?1",
        ),
    ] {
        let rows = db
            .prepare(read)?
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, i64>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut write = db.prepare(write)?;
        for (id, name, resolution, tv) in rows {
            write.execute(params![id, exact(&name, resolution, tv)])?;
        }
    }
    let jobs = db.prepare("SELECT j.id,j.title,m.kind='episode' FROM jobs j JOIN media m ON m.id=j.media_id WHERE j.state IN ('Queued','Awaiting import')")?.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?.unwrap_or_default(),r.get::<_,bool>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for (job, title, tv) in jobs {
        record_job(db, job, grade::read(&title, tv))?;
    }
    db.execute_batch("DROP TABLE IF EXISTS quality_assignment; DROP TABLE IF EXISTS quality_profiles;
DROP TABLE IF EXISTS quality_bounds; DROP TABLE IF EXISTS expected_quality;
DELETE FROM release_cache;
UPDATE library_counts SET (total,available,missing,below)=(SELECT count(*),coalesce(sum(quality>=0),0),coalesce(sum(monitored=1 AND quality<0),0),coalesce(sum(monitored=1 AND quality>=0 AND unmet=1),0) FROM media WHERE kind=library_counts.kind);")?;
    Ok(())
}
pub fn record_job(db: &Connection, job: i64, grade: grade::Grade) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO job_quality VALUES(?,?,?,?,?)",
        params![job, grade.quality, grade.version, grade.real, grade.repack],
    )?;
    Ok(())
}
pub fn job_grade(db: &Connection, job: i64) -> Result<Option<grade::Grade>> {
    Ok(db
        .prepare_cached("SELECT quality,version,real,repack FROM job_quality WHERE job=?")?
        .query_row([job], |r| {
            Ok(grade::Grade {
                quality: r.get(0)?,
                version: r.get(1)?,
                real: r.get(2)?,
                repack: r.get(3)?,
                source_named: true,
                resolution_named: true,
            })
        })
        .optional()?)
}
