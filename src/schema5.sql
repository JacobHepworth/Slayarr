PRAGMA journal_mode=WAL;
-- A zero-row outer loop skips large backfills on every subsequent open.
-- Preserve the previous version until the end of the migration transaction.
CREATE TEMP TABLE slayarr_upgrade AS SELECT 1 AS active FROM pragma_user_version WHERE user_version<4;
CREATE TABLE IF NOT EXISTS media(
 id INTEGER PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL, key TEXT NOT NULL UNIQUE,
 monitored INTEGER NOT NULL DEFAULT 1, target INTEGER NOT NULL DEFAULT 1080,
 quality INTEGER NOT NULL DEFAULT -1, path TEXT, air TEXT NOT NULL DEFAULT '',
 tag TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS category ON media(kind,key);
CREATE INDEX IF NOT EXISTS wanted ON media(key) WHERE monitored=1 AND quality<target;
CREATE INDEX IF NOT EXISTS schedule ON media(air,key) WHERE air<>'';
CREATE TABLE IF NOT EXISTS providers(name TEXT PRIMARY KEY,url TEXT NOT NULL,enabled INTEGER DEFAULT 1);
CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY,title TEXT,url TEXT UNIQUE,media_id INTEGER,state TEXT DEFAULT 'Queued');
CREATE INDEX IF NOT EXISTS status ON jobs(state,id);
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, stamp TEXT DEFAULT CURRENT_TIMESTAMP, note TEXT NOT NULL);

CREATE INDEX IF NOT EXISTS missing ON media(key) WHERE monitored=1 AND quality=-1;
CREATE TABLE IF NOT EXISTS settings(id INTEGER PRIMARY KEY CHECK(id=1),enabled INTEGER DEFAULT 0,last_run INTEGER DEFAULT 0);
INSERT OR IGNORE INTO settings(id) VALUES(1);
CREATE UNIQUE INDEX IF NOT EXISTS active_job ON jobs(media_id) WHERE media_id IS NOT NULL AND state='Queued';
CREATE TABLE IF NOT EXISTS details(media_id INTEGER PRIMARY KEY,provider TEXT,external_id INTEGER,series TEXT,season INTEGER,episode INTEGER,subtitle TEXT,summary TEXT);
CREATE INDEX IF NOT EXISTS by_season ON details(series,season,episode);

CREATE TABLE IF NOT EXISTS options(name TEXT PRIMARY KEY,value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS rules(tag TEXT PRIMARY KEY,required TEXT,excluded TEXT,preferred TEXT,limit_mb INTEGER);
CREATE TABLE IF NOT EXISTS metrics(provider TEXT PRIMARY KEY,calls INTEGER DEFAULT 0,failed INTEGER DEFAULT 0,results INTEGER DEFAULT 0,elapsed INTEGER DEFAULT 0,last_run TEXT,last_ok INTEGER);
CREATE TABLE IF NOT EXISTS transfers(job INTEGER PRIMARY KEY,client TEXT,remote TEXT,status TEXT,progress INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS imported(source TEXT PRIMARY KEY,destination TEXT,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE INDEX IF NOT EXISTS tags ON media(tag,key) WHERE tag<>'';
CREATE INDEX IF NOT EXISTS below ON media(key) WHERE monitored=1 AND quality>=0 AND quality<target;
-- External IDs live in separate TMDB namespaces. Preserve local data when retiring another source.
CREATE TABLE IF NOT EXISTS pending_links(series TEXT PRIMARY KEY);
INSERT OR IGNORE INTO pending_links SELECT DISTINCT series FROM slayarr_upgrade CROSS JOIN details WHERE series IS NOT NULL AND provider IS NOT NULL AND provider<>'tmdb';
UPDATE details SET provider=NULL,external_id=NULL WHERE media_id IN
 (SELECT media_id FROM slayarr_upgrade CROSS JOIN details WHERE provider IS NOT NULL AND provider<>'tmdb');
DROP INDEX IF EXISTS by_provider;
CREATE UNIQUE INDEX IF NOT EXISTS movie_identity ON details(external_id) WHERE provider='tmdb' AND series IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS episode_identity ON details(external_id) WHERE provider='tmdb' AND series IS NOT NULL;
CREATE TABLE IF NOT EXISTS shows(
 tmdb INTEGER PRIMARY KEY, series TEXT NOT NULL UNIQUE COLLATE NOCASE, name TEXT NOT NULL,
 premiered TEXT NOT NULL, summary TEXT NOT NULL, target INTEGER NOT NULL, monitored INTEGER NOT NULL DEFAULT 1,
 specials INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS season_policy(series TEXT COLLATE NOCASE,season INTEGER, monitored INTEGER, target INTEGER,PRIMARY KEY(series,season));
CREATE TABLE IF NOT EXISTS refresh_queue(kind TEXT,tmdb INTEGER, due INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(kind,tmdb));
CREATE INDEX IF NOT EXISTS refresh_due ON refresh_queue(due,kind,tmdb);
INSERT OR IGNORE INTO refresh_queue(kind,tmdb) SELECT 'movie',external_id FROM slayarr_upgrade CROSS JOIN details WHERE provider='tmdb' AND series IS NULL AND external_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS routes(provider TEXT PRIMARY KEY,client TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS automation_jobs(job INTEGER PRIMARY KEY,source TEXT NOT NULL,client TEXT NOT NULL,bytes INTEGER,submitted INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS waiting_jobs ON automation_jobs(job) WHERE submitted=0 AND client<>'';
CREATE TABLE IF NOT EXISTS task_state(name TEXT PRIMARY KEY,value TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS media_jobs ON jobs(media_id,state);
CREATE INDEX IF NOT EXISTS linked_legacy ON details(provider,series);

CREATE TABLE IF NOT EXISTS series_names(series TEXT PRIMARY KEY COLLATE NOCASE, sortkey TEXT GENERATED ALWAYS AS (lower(series)||'|series') STORED UNIQUE);
CREATE INDEX IF NOT EXISTS season_titles ON details(series COLLATE NOCASE,season,media_id);
CREATE TRIGGER IF NOT EXISTS series_added AFTER INSERT ON details WHEN new.series IS NOT NULL
BEGIN INSERT OR IGNORE INTO series_names(series) VALUES(new.series); END;
CREATE TRIGGER IF NOT EXISTS show_added AFTER INSERT ON shows
BEGIN INSERT OR IGNORE INTO series_names(series) VALUES(new.series); END;
INSERT OR IGNORE INTO series_names(series) SELECT DISTINCT series FROM slayarr_upgrade CROSS JOIN details WHERE series IS NOT NULL;
INSERT OR IGNORE INTO series_names(series) SELECT series FROM slayarr_upgrade CROSS JOIN shows;

CREATE TABLE IF NOT EXISTS retries(media_id INTEGER PRIMARY KEY,failures INTEGER NOT NULL,after_time INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS job_checks(job INTEGER PRIMARY KEY, last_check INTEGER NOT NULL);
DROP VIEW IF EXISTS eligible;
CREATE VIEW eligible AS
SELECT m.* FROM media m
WHERE m.monitored=1 AND m.quality<m.target
 AND (m.quality<0 OR NOT EXISTS(SELECT 1 FROM quality_assignment a JOIN quality_profiles q ON q.id=a.profile WHERE a.mid=m.id AND q.upgrades=0))
 AND NOT EXISTS(SELECT 1 FROM details d JOIN pending_links l ON l.series=d.series WHERE d.media_id=m.id)
 AND ((m.air<>'' AND date(m.air)<=date('now')) OR (m.air='' AND NOT EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb')))
 AND NOT EXISTS(SELECT 1 FROM jobs WHERE media_id=m.id AND state IN ('Queued','Awaiting import'))
 AND NOT EXISTS(SELECT 1 FROM retries WHERE media_id=m.id AND (failures>=3 OR after_time>unixepoch()));
CREATE TABLE IF NOT EXISTS alternate_keys(media_id INTEGER PRIMARY KEY, alias TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS alias_lookup ON alternate_keys(alias);
CREATE TABLE IF NOT EXISTS external_names(media_id INTEGER NOT NULL, alias TEXT NOT NULL, PRIMARY KEY(media_id,alias));
CREATE INDEX IF NOT EXISTS external_name ON external_names(alias);
CREATE VIEW IF NOT EXISTS file_aliases AS SELECT media_id,alias FROM alternate_keys UNION ALL SELECT media_id,alias FROM external_names;
CREATE INDEX IF NOT EXISTS series_folded ON details(series COLLATE NOCASE,season,episode);
CREATE INDEX IF NOT EXISTS queued_imports ON jobs(media_id) WHERE state='Awaiting import';

CREATE TABLE IF NOT EXISTS api_ids(id INTEGER PRIMARY KEY,domain TEXT NOT NULL,label TEXT NOT NULL,UNIQUE(domain,label));
CREATE TRIGGER IF NOT EXISTS series_handle AFTER INSERT ON series_names BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('series',new.series); END;
CREATE TRIGGER IF NOT EXISTS indexer_handle AFTER INSERT ON providers BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('indexer',new.name); END;
CREATE TRIGGER IF NOT EXISTS tag_added AFTER INSERT ON media WHEN new.tag<>'' BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('tag',new.tag); END;
CREATE TRIGGER IF NOT EXISTS tag_changed AFTER UPDATE OF tag ON media WHEN new.tag<>'' BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('tag',new.tag); END;
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'series',series FROM slayarr_upgrade CROSS JOIN series_names;
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'indexer',name FROM slayarr_upgrade CROSS JOIN providers;
INSERT OR IGNORE INTO api_ids(domain,label) SELECT DISTINCT 'tag',tag FROM slayarr_upgrade CROSS JOIN media WHERE tag<>'';

CREATE TABLE IF NOT EXISTS metadata(kind TEXT,tmdb INTEGER,poster TEXT,body TEXT NOT NULL,PRIMARY KEY(kind,tmdb));
CREATE TABLE IF NOT EXISTS tmdb_fetched(kind TEXT NOT NULL,tmdb INTEGER NOT NULL,fetched INTEGER NOT NULL,PRIMARY KEY(kind,tmdb));
CREATE TABLE IF NOT EXISTS import_lists(id INTEGER PRIMARY KEY,name TEXT NOT NULL,source TEXT NOT NULL,remote INTEGER NOT NULL,target INTEGER NOT NULL,enabled INTEGER NOT NULL DEFAULT 0,page INTEGER DEFAULT 1,due INTEGER DEFAULT 0,UNIQUE(source,remote));
CREATE TABLE IF NOT EXISTS exclusions(kind TEXT,tmdb INTEGER,title TEXT NOT NULL,PRIMARY KEY(kind,tmdb));
CREATE TABLE IF NOT EXISTS capabilities(source TEXT PRIMARY KEY, body TEXT NOT NULL, stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS indexer_policy(source TEXT PRIMARY KEY, priority INTEGER NOT NULL DEFAULT 25, rss INTEGER NOT NULL DEFAULT 1, automatic INTEGER NOT NULL DEFAULT 1, interactive INTEGER NOT NULL DEFAULT 1, cats TEXT DEFAULT '', fail_streak INTEGER DEFAULT 0, retry_after INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS indexer_events(id INTEGER PRIMARY KEY,source TEXT,stamp TEXT DEFAULT CURRENT_TIMESTAMP,success INTEGER,elapsed INTEGER,hits INTEGER,mode TEXT);
CREATE INDEX IF NOT EXISTS indexer_events_provider ON indexer_events(source,id);

-- Maintain dashboard totals in the transaction that mutates each title.
CREATE TABLE IF NOT EXISTS library_counts(
 kind TEXT PRIMARY KEY, total INTEGER NOT NULL, available INTEGER NOT NULL,
 missing INTEGER NOT NULL, below INTEGER NOT NULL);
INSERT INTO library_counts
SELECT kind,count(*),sum(quality>=0),sum(monitored=1 AND quality<0),sum(monitored=1 AND quality>=0 AND quality<target)
FROM slayarr_upgrade CROSS JOIN media GROUP BY kind
ON CONFLICT(kind) DO UPDATE SET total=excluded.total,available=excluded.available,missing=excluded.missing,below=excluded.below;
INSERT OR IGNORE INTO library_counts VALUES('episode',0,0,0,0),('movie',0,0,0,0);
CREATE TRIGGER IF NOT EXISTS count_insert AFTER INSERT ON media BEGIN
    UPDATE library_counts SET total=total+1,available=available+(NEW.quality>=0),
    missing=missing+(NEW.monitored=1 AND NEW.quality<0),
    below=below+(NEW.monitored=1 AND NEW.quality>=0 AND NEW.quality<NEW.target) WHERE kind=NEW.kind;
END;
CREATE TRIGGER IF NOT EXISTS count_delete AFTER DELETE ON media BEGIN
    UPDATE library_counts SET total=total-1,available=available-(OLD.quality>=0),
    missing=missing-(OLD.monitored=1 AND OLD.quality<0),
    below=below-(OLD.monitored=1 AND OLD.quality>=0 AND OLD.quality<OLD.target) WHERE kind=OLD.kind;
END;
CREATE TRIGGER IF NOT EXISTS count_change AFTER UPDATE OF quality,target,monitored,kind ON media
WHEN OLD.quality<>NEW.quality OR OLD.target<>NEW.target OR OLD.monitored<>NEW.monitored OR OLD.kind<>NEW.kind BEGIN
    UPDATE library_counts SET total=total-1,available=available-(OLD.quality>=0),
    missing=missing-(OLD.monitored=1 AND OLD.quality<0),
    below=below-(OLD.monitored=1 AND OLD.quality>=0 AND OLD.quality<OLD.target) WHERE kind=OLD.kind;
    UPDATE library_counts SET total=total+1,available=available+(NEW.quality>=0),
    missing=missing+(NEW.monitored=1 AND NEW.quality<0),
    below=below+(NEW.monitored=1 AND NEW.quality>=0 AND NEW.quality<NEW.target) WHERE kind=NEW.kind;
END;
CREATE TABLE IF NOT EXISTS formats(name TEXT PRIMARY KEY,tag TEXT NOT NULL,expression TEXT NOT NULL,score INTEGER NOT NULL,mode TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS restrictions(tag TEXT PRIMARY KEY,delay INTEGER NOT NULL,minimum INTEGER NOT NULL,seeders INTEGER NOT NULL,score INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS tag_rules(id INTEGER PRIMARY KEY,term TEXT,kind TEXT,tag TEXT,UNIQUE(term,kind));
CREATE TABLE IF NOT EXISTS deferred(url TEXT PRIMARY KEY,mid INTEGER,score INTEGER,quality INTEGER,source TEXT,body TEXT,ready INTEGER);
CREATE INDEX IF NOT EXISTS deferred_due ON deferred(ready);
CREATE INDEX IF NOT EXISTS deferred_media ON deferred(mid,ready);
CREATE TABLE IF NOT EXISTS deliveries(id INTEGER PRIMARY KEY,event TEXT NOT NULL,title TEXT NOT NULL,attempt INTEGER DEFAULT 0,due INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS deliveries_due ON deliveries(due);
DROP TRIGGER IF EXISTS on_new_job;
DROP TRIGGER IF EXISTS on_changed_job;
DROP TRIGGER IF EXISTS on_link;
CREATE TRIGGER IF NOT EXISTS on_new_job AFTER INSERT ON jobs WHEN EXISTS(SELECT 1 FROM options WHERE name='webhook' AND value<>'') AND NOT EXISTS(SELECT 1 FROM options WHERE name='hook_grab' AND value='0') BEGIN
INSERT INTO deliveries(event,title) VALUES('Queued',NEW.title); END;
CREATE TRIGGER IF NOT EXISTS on_changed_job AFTER UPDATE OF state ON jobs WHEN NEW.state<>OLD.state AND EXISTS(SELECT 1 FROM options WHERE name='webhook' AND value<>'') AND NOT EXISTS(SELECT 1 FROM options WHERE name='hook_grab' AND value='0') BEGIN
INSERT INTO deliveries(event,title) VALUES(NEW.state,NEW.title); END;
CREATE TRIGGER IF NOT EXISTS on_link AFTER INSERT ON imported WHEN EXISTS(SELECT 1 FROM options WHERE name='webhook' AND value<>'') AND NOT EXISTS(SELECT 1 FROM options WHERE name='hook_import' AND value='0') BEGIN
INSERT INTO deliveries(event,title) VALUES('Imported',NEW.destination); END;
-- Never infer ownership of existing manual or legacy tags.
CREATE TABLE IF NOT EXISTS removable_rules(rule INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS assigned_tags(mid INTEGER PRIMARY KEY,rule INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS tags_by_rule ON assigned_tags(rule);
CREATE VIEW IF NOT EXISTS tag_candidates AS
 SELECT m.id AS mid,(SELECT r.id FROM tag_rules r WHERE (r.kind='' OR r.kind=m.kind)
 AND instr(lower(m.title),lower(r.term))>0 ORDER BY r.id LIMIT 1) AS rule
 FROM media m WHERE m.tag='';
CREATE TRIGGER IF NOT EXISTS apply_assigned_tag AFTER INSERT ON assigned_tags BEGIN
 UPDATE media SET tag=(SELECT tag FROM tag_rules WHERE id=new.rule) WHERE id=new.mid AND tag='';
END;
CREATE TRIGGER IF NOT EXISTS forget_changed_tag AFTER UPDATE OF tag ON media
WHEN new.tag<>old.tag AND old.tag<>'' AND EXISTS(SELECT 1 FROM api_ids WHERE domain='tag' AND label=old.tag) BEGIN
 DELETE FROM assigned_tags WHERE mid=new.id;
END;
CREATE TRIGGER IF NOT EXISTS forget_deleted_tag AFTER DELETE ON media BEGIN
 DELETE FROM assigned_tags WHERE mid=old.id;
END;
DROP TRIGGER IF EXISTS on_title;
CREATE TRIGGER on_title AFTER INSERT ON media WHEN new.tag='' AND EXISTS(SELECT 1 FROM tag_rules) BEGIN
 INSERT INTO assigned_tags SELECT mid,rule FROM tag_candidates WHERE mid=new.id AND rule IS NOT NULL;
END;
CREATE TRIGGER IF NOT EXISTS retag_title AFTER UPDATE OF title,kind ON media
WHEN (new.title<>old.title OR new.kind<>old.kind) AND EXISTS(SELECT 1 FROM tag_rules) BEGIN
 UPDATE media SET tag='' WHERE id=new.id AND EXISTS(
 SELECT 1 FROM assigned_tags a JOIN removable_rules x ON x.rule=a.rule JOIN tag_rules r ON r.id=a.rule
 WHERE a.mid=new.id AND r.tag=new.tag AND ((r.kind<>'' AND r.kind<>new.kind) OR instr(lower(new.title),lower(r.term))=0));
 INSERT INTO assigned_tags SELECT mid,rule FROM tag_candidates WHERE mid=new.id AND rule IS NOT NULL;
END;
CREATE TRIGGER IF NOT EXISTS retire_tag_rule BEFORE DELETE ON tag_rules BEGIN
 UPDATE media SET tag='' WHERE id IN (SELECT mid FROM assigned_tags WHERE rule=old.id)
 AND tag=old.tag AND EXISTS(SELECT 1 FROM removable_rules WHERE rule=old.id);
 DELETE FROM assigned_tags WHERE rule=old.id;
 DELETE FROM removable_rules WHERE rule=old.id;
END;
CREATE TRIGGER IF NOT EXISTS change_tag_rule AFTER UPDATE OF term,kind,tag ON tag_rules
WHEN new.term<>old.term OR new.kind<>old.kind OR (new.tag<>old.tag AND EXISTS(SELECT 1 FROM api_ids WHERE domain='tag' AND label=old.tag)) BEGIN
 UPDATE media SET tag='' WHERE id IN (SELECT mid FROM assigned_tags WHERE rule=new.id)
 AND tag=old.tag AND EXISTS(SELECT 1 FROM removable_rules WHERE rule=new.id)
 AND (old.tag<>new.tag OR (new.kind<>'' AND kind<>new.kind) OR instr(lower(title),lower(new.term))=0);
 DELETE FROM assigned_tags WHERE rule=new.id AND old.tag<>new.tag;
END;
CREATE TABLE IF NOT EXISTS release_data(job INTEGER PRIMARY KEY,seeds INTEGER);
CREATE TABLE IF NOT EXISTS job_history(id INTEGER PRIMARY KEY,job INTEGER,state TEXT,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE INDEX IF NOT EXISTS history_job ON job_history(job,id);
CREATE INDEX IF NOT EXISTS history_stamp ON job_history(stamp,id);
CREATE TRIGGER IF NOT EXISTS record_queued AFTER INSERT ON jobs BEGIN INSERT INTO job_history(job,state) VALUES(NEW.id,NEW.state);END;
CREATE TRIGGER IF NOT EXISTS record_state AFTER UPDATE OF state ON jobs WHEN NEW.state<>OLD.state BEGIN INSERT INTO job_history(job,state) VALUES(NEW.id,NEW.state);END;
CREATE TRIGGER IF NOT EXISTS record_sent AFTER UPDATE OF remote ON transfers WHEN OLD.remote IS NULL AND NEW.remote IS NOT NULL BEGIN INSERT INTO job_history(job,state) VALUES(NEW.job,'Sent');END;
CREATE TABLE IF NOT EXISTS filters(id INTEGER PRIMARY KEY,name TEXT NOT NULL UNIQUE,kind TEXT NOT NULL,query TEXT NOT NULL,tag TEXT NOT NULL,view TEXT NOT NULL);



-- An automatic route is granted only when a scheduled match first enters the delay window.
CREATE TABLE IF NOT EXISTS deferred_routes(url TEXT PRIMARY KEY,source TEXT,client TEXT);
CREATE TRIGGER IF NOT EXISTS delay_started AFTER INSERT ON deferred
BEGIN
 INSERT OR IGNORE INTO deferred_routes
 SELECT new.url,new.source,r.client FROM routes r JOIN providers p ON p.name=r.provider
 WHERE r.provider=new.source AND p.enabled=1 AND r.client<>'' AND (SELECT value FROM options WHERE name='dispatch')='1';
END;
CREATE TRIGGER IF NOT EXISTS delay_finished AFTER DELETE ON deferred
BEGIN DELETE FROM deferred_routes WHERE url=old.url; END;
CREATE TRIGGER IF NOT EXISTS route_removed AFTER DELETE ON routes
BEGIN
 DELETE FROM deferred_routes WHERE source=old.provider;
 UPDATE automation_jobs SET client='' WHERE source=old.provider AND submitted=0;
END;
CREATE TRIGGER IF NOT EXISTS route_set AFTER INSERT ON routes
BEGIN DELETE FROM deferred_routes WHERE source=new.provider; END;
CREATE TRIGGER IF NOT EXISTS provider_disabled AFTER UPDATE OF enabled ON providers WHEN new.enabled=0
BEGIN
 DELETE FROM deferred_routes WHERE source=new.name;
 UPDATE automation_jobs SET client='' WHERE source=new.name AND submitted=0;
END;
CREATE TABLE IF NOT EXISTS commands(
 id INTEGER PRIMARY KEY,name TEXT NOT NULL,priority TEXT NOT NULL,status TEXT NOT NULL DEFAULT 'queued',
 queued TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,started TEXT,ended TEXT,message TEXT NOT NULL DEFAULT 'Queued'
);
CREATE TABLE IF NOT EXISTS command_inputs(command INTEGER PRIMARY KEY,body TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS finish_command_input AFTER UPDATE OF status ON commands WHEN new.status NOT IN ('queued','started') BEGIN DELETE FROM command_inputs WHERE command=new.id; END;
CREATE TRIGGER IF NOT EXISTS delete_command_input AFTER DELETE ON commands BEGIN DELETE FROM command_inputs WHERE command=old.id; END;
CREATE UNIQUE INDEX IF NOT EXISTS one_command ON commands(name) WHERE status IN ('queued','started');
CREATE INDEX IF NOT EXISTS queued_commands ON commands(status,id) WHERE status='queued';
CREATE TABLE IF NOT EXISTS extras(
 id INTEGER PRIMARY KEY, media_id INTEGER NOT NULL, path TEXT NOT NULL UNIQUE,
 extension TEXT NOT NULL,kind TEXT NOT NULL,tags TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS extra_title ON extras(media_id,path);
CREATE TABLE IF NOT EXISTS transfer_outputs(job INTEGER PRIMARY KEY,host TEXT NOT NULL,location TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS transfers_remote ON transfers(remote) WHERE remote IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS transfer_output_removed AFTER DELETE ON transfers BEGIN DELETE FROM transfer_outputs WHERE job=old.job; END;
CREATE TRIGGER IF NOT EXISTS transfer_output_changed AFTER UPDATE OF remote ON transfers WHEN old.remote IS NOT new.remote BEGIN DELETE FROM transfer_outputs WHERE job=old.job; END;
CREATE TABLE IF NOT EXISTS path_mappings(
 id INTEGER PRIMARY KEY,host TEXT NOT NULL COLLATE NOCASE,remote TEXT NOT NULL,local TEXT NOT NULL,
 UNIQUE(host,remote)
);
CREATE INDEX IF NOT EXISTS shared_file ON media(path) WHERE path IS NOT NULL;
CREATE TABLE IF NOT EXISTS sync_profiles(id INTEGER PRIMARY KEY,name TEXT UNIQUE COLLATE NOCASE NOT NULL,rss INTEGER NOT NULL,automatic INTEGER NOT NULL,interactive INTEGER NOT NULL,seeders INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS sync_assignment(source TEXT PRIMARY KEY,profile INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS assignment_by_profile ON sync_assignment(profile);
CREATE TRIGGER IF NOT EXISTS sync_unassign AFTER DELETE ON providers BEGIN DELETE FROM sync_assignment WHERE source=old.name; END;
DROP VIEW IF EXISTS effective_sources;
CREATE VIEW effective_sources AS
SELECT p.name,p.url,p.enabled,a.id,coalesce(i.cats,'') cats,coalesce(i.priority,25) priority,coalesce(i.retry_after,0) retry_after,
 coalesce(s.rss,i.rss,1) rss,coalesce(s.automatic,i.automatic,1) automatic,coalesce(s.interactive,i.interactive,1) interactive,
 coalesce(s.seeders,0) seeders,coalesce(s.id,0) profile
 FROM providers p JOIN api_ids a ON a.domain='indexer' AND a.label=p.name
 LEFT JOIN indexer_policy i ON i.source=p.name LEFT JOIN sync_assignment x ON x.source=p.name LEFT JOIN sync_profiles s ON s.id=x.profile;
CREATE TABLE IF NOT EXISTS language_profiles(id INTEGER PRIMARY KEY,name TEXT NOT NULL UNIQUE COLLATE NOCASE,allowed TEXT NOT NULL,preferred INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS language_assignment(tag TEXT PRIMARY KEY,profile INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS assigned_languages ON language_assignment(profile);
CREATE TABLE IF NOT EXISTS feed_filters(tag TEXT PRIMARY KEY,required TEXT NOT NULL,excluded TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS release_flags(job INTEGER PRIMARY KEY,body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS rule_names(kind TEXT NOT NULL,local_id INTEGER NOT NULL,label TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 1,PRIMARY KEY(kind,local_id));
CREATE TRIGGER IF NOT EXISTS clear_release_name AFTER DELETE ON rules BEGIN DELETE FROM rule_names WHERE kind='releaseprofile' AND local_id=old.rowid; END;
CREATE TRIGGER IF NOT EXISTS clear_tag_name AFTER DELETE ON tag_rules BEGIN DELETE FROM rule_names WHERE kind='autotagging' AND local_id=old.id; END;
CREATE TRIGGER IF NOT EXISTS identify_tag AFTER INSERT ON tag_rules BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('tag',new.tag); END;
CREATE TRIGGER IF NOT EXISTS identify_tag_change AFTER UPDATE OF tag ON tag_rules BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('tag',new.tag); END;
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'tag',tag FROM slayarr_upgrade CROSS JOIN tag_rules WHERE tag<>'';
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'tag',tag FROM slayarr_upgrade CROSS JOIN rules WHERE tag<>'';
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'tag',tag FROM slayarr_upgrade CROSS JOIN restrictions WHERE tag<>'';
CREATE TRIGGER IF NOT EXISTS identify_restriction AFTER INSERT ON restrictions WHEN new.tag<>'' BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('tag',new.tag); END;
CREATE TRIGGER IF NOT EXISTS identify_rule AFTER INSERT ON rules WHEN new.tag<>'' BEGIN INSERT OR IGNORE INTO api_ids(domain,label) VALUES('tag',new.tag); END;
CREATE TABLE IF NOT EXISTS quality_profiles(id INTEGER PRIMARY KEY,name TEXT UNIQUE COLLATE NOCASE NOT NULL,cutoff INTEGER NOT NULL,allowed TEXT NOT NULL,upgrades INTEGER NOT NULL,min_score INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS profile_format_scores(
 profile INTEGER NOT NULL, format_name TEXT NOT NULL, score INTEGER NOT NULL CHECK(score BETWEEN -2147483648 AND 2147483647),
 PRIMARY KEY(profile,format_name)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS profile_format_lookup ON profile_format_scores(format_name);
CREATE TRIGGER IF NOT EXISTS clean_profile_scores AFTER DELETE ON quality_profiles BEGIN
 DELETE FROM profile_format_scores WHERE profile=old.id;
END;
CREATE TRIGGER IF NOT EXISTS clean_format_scores AFTER DELETE ON formats BEGIN
 DELETE FROM profile_format_scores WHERE format_name=old.name;
END;
CREATE TRIGGER IF NOT EXISTS rename_format_scores AFTER UPDATE OF name ON formats BEGIN
 UPDATE profile_format_scores SET format_name=new.name WHERE format_name=old.name;
END;
CREATE TABLE IF NOT EXISTS quality_assignment(mid INTEGER PRIMARY KEY,profile INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS by_quality_profile ON quality_assignment(profile,mid);
CREATE TABLE IF NOT EXISTS quality_bounds(resolution INTEGER PRIMARY KEY,minimum REAL NOT NULL,preferred REAL,maximum REAL);
CREATE TRIGGER IF NOT EXISTS quality_unlink AFTER DELETE ON media BEGIN DELETE FROM quality_assignment WHERE mid=old.id; END;
CREATE TRIGGER IF NOT EXISTS quality_changed AFTER UPDATE OF target ON media WHEN new.target<>old.target BEGIN
 DELETE FROM quality_assignment WHERE mid=new.id AND NOT EXISTS(SELECT 1 FROM quality_profiles WHERE id=quality_assignment.profile AND cutoff=new.target);
END;
CREATE TRIGGER IF NOT EXISTS profile_cutoff AFTER UPDATE OF cutoff ON quality_profiles WHEN new.cutoff<>old.cutoff BEGIN
 UPDATE media SET target=new.cutoff WHERE id IN (SELECT mid FROM quality_assignment WHERE profile=new.id);
END;
CREATE TABLE IF NOT EXISTS expected_quality(job INTEGER PRIMARY KEY,resolution INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS series_quality(series TEXT PRIMARY KEY COLLATE NOCASE,profile INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS series_quality_by_profile ON series_quality(profile);
CREATE TRIGGER IF NOT EXISTS series_cutoff AFTER UPDATE OF cutoff ON quality_profiles WHEN new.cutoff<>old.cutoff BEGIN
 UPDATE shows SET target=new.cutoff WHERE series IN(SELECT series FROM series_quality WHERE profile=new.id);
END;
CREATE TRIGGER IF NOT EXISTS inherit_series_quality AFTER INSERT ON details WHEN new.series IS NOT NULL AND EXISTS(SELECT 1 FROM series_quality WHERE series=new.series)
BEGIN
 INSERT OR IGNORE INTO quality_assignment SELECT new.media_id,s.profile FROM series_quality s WHERE s.series=new.series
 AND NOT EXISTS(SELECT 1 FROM season_policy WHERE series=new.series AND season=new.season AND target IS NOT NULL);
 UPDATE media SET target=(SELECT q.cutoff FROM quality_assignment a JOIN quality_profiles q ON a.profile=q.id WHERE a.mid=new.media_id)
 WHERE id=new.media_id AND EXISTS(SELECT 1 FROM quality_assignment WHERE mid=new.media_id);
END;
CREATE TABLE IF NOT EXISTS ignored_files(key TEXT PRIMARY KEY,title TEXT NOT NULL,path TEXT NOT NULL,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE INDEX IF NOT EXISTS ignored_path ON ignored_files(path);
CREATE TABLE IF NOT EXISTS ignored_identity(
 key TEXT PRIMARY KEY REFERENCES ignored_files(key) ON DELETE CASCADE,
 media_id INTEGER NOT NULL, kind TEXT NOT NULL, air TEXT NOT NULL,
 target INTEGER NOT NULL, monitored INTEGER NOT NULL, tag TEXT NOT NULL, quality INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS forget_ignored_identity AFTER DELETE ON ignored_files
BEGIN DELETE FROM ignored_identity WHERE key=OLD.key; END;
CREATE TRIGGER IF NOT EXISTS unignore_title AFTER INSERT ON media BEGIN DELETE FROM ignored_files WHERE key=new.key; END;
CREATE TABLE IF NOT EXISTS release_cache(id INTEGER PRIMARY KEY,domain TEXT NOT NULL,source_id INTEGER NOT NULL,url TEXT NOT NULL,body TEXT NOT NULL,expires INTEGER NOT NULL,UNIQUE(domain,source_id,url));
CREATE INDEX IF NOT EXISTS release_expiry ON release_cache(expires);
CREATE TABLE IF NOT EXISTS pushed_releases(id INTEGER PRIMARY KEY,domain TEXT NOT NULL,body TEXT NOT NULL,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS job_dates(job INTEGER PRIMARY KEY,published TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_job_metadata AFTER DELETE ON jobs BEGIN
 DELETE FROM job_dates WHERE job=old.id;
 DELETE FROM expected_quality WHERE job=old.id;
 DELETE FROM release_flags WHERE job=old.id;
END;
CREATE INDEX IF NOT EXISTS event_pages ON events((id-1)/1000, stamp);

-- Local application connections. Existing configurations inherit both libraries.
CREATE TABLE IF NOT EXISTS targets(
 id INTEGER PRIMARY KEY CHECK (id IN (1,2)), label TEXT NOT NULL UNIQUE COLLATE NOCASE,
 enabled INTEGER NOT NULL DEFAULT 1, all_sources INTEGER NOT NULL DEFAULT 1, removed INTEGER NOT NULL DEFAULT 0);
INSERT OR IGNORE INTO targets(id,label) VALUES(1,'Series'),(2,'Movies');
CREATE TABLE IF NOT EXISTS target_selection(target INTEGER,source INTEGER,PRIMARY KEY(target,source)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS forget_source_selection BEFORE DELETE ON providers BEGIN
 DELETE FROM target_selection WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
END;
CREATE TABLE IF NOT EXISTS library_sources(target INTEGER,source INTEGER,rss INTEGER,automatic INTEGER,interactive INTEGER,priority INTEGER,hidden INTEGER DEFAULT 0,PRIMARY KEY(target,source)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS remove_library_source BEFORE DELETE ON providers BEGIN
 DELETE FROM library_sources WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
END;
DROP VIEW IF EXISTS target_sources;
CREATE VIEW target_sources AS
 SELECT t.id AS target,p.id AS source,p.name,p.enabled,p.seeders,coalesce(l.priority,p.priority) AS priority,
 p.rss AND coalesce(l.rss,1) AS rss, p.automatic AND coalesce(l.automatic,1) AS automatic,p.interactive AND coalesce(l.interactive,1) AS interactive
 FROM targets t CROSS JOIN effective_sources p LEFT JOIN library_sources l ON l.source=p.id AND l.target=t.id
 WHERE t.enabled=1 AND t.removed=0 AND coalesce(l.hidden,0)=0 AND
 (t.all_sources=1 OR EXISTS(SELECT 1 FROM target_selection s WHERE s.target=t.id AND s.source=p.id));
-- Record only episodes whose filename still needs to be parsed.
CREATE TABLE IF NOT EXISTS episode_index_queue(mid INTEGER PRIMARY KEY);
INSERT OR IGNORE INTO episode_index_queue SELECT m.id FROM slayarr_upgrade CROSS JOIN media m
 WHERE m.kind='episode' AND NOT EXISTS(SELECT 1 FROM details d WHERE d.media_id=m.id);
CREATE TRIGGER IF NOT EXISTS queue_local_episode AFTER INSERT ON media WHEN new.kind='episode' BEGIN
 INSERT OR IGNORE INTO episode_index_queue VALUES(new.id);
END;
CREATE TRIGGER IF NOT EXISTS forget_local_episode AFTER DELETE ON media WHEN old.kind='episode' BEGIN
 DELETE FROM episode_index_queue WHERE mid=old.id;
END;
CREATE TRIGGER IF NOT EXISTS finish_local_episode AFTER INSERT ON details WHEN new.series IS NOT NULL BEGIN
 DELETE FROM episode_index_queue WHERE mid=new.media_id;
END;
CREATE INDEX IF NOT EXISTS cached_source ON release_cache(source_id);
CREATE INDEX IF NOT EXISTS deferred_source ON deferred(source);
CREATE TRIGGER IF NOT EXISTS invalidate_source AFTER UPDATE OF url,enabled ON providers
WHEN new.url<>old.url OR new.enabled=0 BEGIN
 DELETE FROM release_cache WHERE source_id=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
 DELETE FROM deferred WHERE source=old.name;
END;
CREATE TRIGGER IF NOT EXISTS remove_candidates AFTER DELETE ON providers BEGIN
 DELETE FROM release_cache WHERE source_id=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
 DELETE FROM deferred WHERE source=old.name;
END;
CREATE TABLE IF NOT EXISTS file_attributes(path TEXT PRIMARY KEY,quality INTEGER,body TEXT NOT NULL DEFAULT '{}');
CREATE TABLE IF NOT EXISTS sidecar_settings(kind TEXT PRIMARY KEY,label TEXT NOT NULL,enabled INTEGER NOT NULL,plot INTEGER NOT NULL,actors INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS list_policy(kind TEXT PRIMARY KEY,mode TEXT NOT NULL,tag INTEGER);
CREATE TABLE IF NOT EXISTS list_owned(kind TEXT,tmdb INTEGER,PRIMARY KEY(kind,tmdb)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS list_members(list INTEGER,kind TEXT,tmdb INTEGER,PRIMARY KEY(list,kind,tmdb)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS list_staging(list INTEGER,kind TEXT,tmdb INTEGER,PRIMARY KEY(list,kind,tmdb)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS lists_for_title ON list_members(kind,tmdb,list);
CREATE INDEX IF NOT EXISTS staging_for_title ON list_staging(kind,tmdb,list);
CREATE TABLE IF NOT EXISTS list_walk(list INTEGER PRIMARY KEY,pages INTEGER,next INTEGER);
CREATE TRIGGER IF NOT EXISTS forget_list AFTER DELETE ON import_lists BEGIN
 DELETE FROM list_walk WHERE list=old.id;
 DELETE FROM list_members WHERE list=old.id;
 DELETE FROM list_staging WHERE list=old.id;
END;
CREATE TRIGGER IF NOT EXISTS change_list AFTER UPDATE OF remote,source ON import_lists WHEN old.remote<>new.remote OR old.source<>new.source BEGIN
 DELETE FROM list_walk WHERE list=old.id;
 DELETE FROM list_members WHERE list=old.id;
 DELETE FROM list_staging WHERE list=old.id;
END;
CREATE TRIGGER IF NOT EXISTS forget_list_owner AFTER DELETE ON refresh_queue BEGIN
 DELETE FROM list_owned WHERE kind=old.kind AND tmdb=old.tmdb;
END;

CREATE TABLE IF NOT EXISTS list_movie_catalog(tmdb INTEGER PRIMARY KEY,title TEXT NOT NULL,air TEXT,summary TEXT,poster TEXT);
CREATE INDEX IF NOT EXISTS collection_by_id ON metadata(json_extract(body,'$.collection.id')) WHERE kind='movie';

CREATE TABLE IF NOT EXISTS naming_formats(name TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS format_renamed AFTER UPDATE OF name ON formats BEGIN
 UPDATE naming_formats SET name=new.name WHERE name=old.name;
END;
CREATE TRIGGER IF NOT EXISTS format_removed AFTER DELETE ON formats BEGIN
 DELETE FROM naming_formats WHERE name=old.name;
END;
CREATE TABLE IF NOT EXISTS delay_positions(tag TEXT PRIMARY KEY,position INTEGER NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS delay_retagged AFTER UPDATE OF tag ON restrictions BEGIN
 UPDATE delay_positions SET tag=new.tag WHERE tag=old.tag;
END;
CREATE TRIGGER IF NOT EXISTS delay_removed AFTER DELETE ON restrictions BEGIN
 DELETE FROM delay_positions WHERE tag=old.tag;
END;

CREATE TABLE IF NOT EXISTS version_history(
 id INTEGER PRIMARY KEY, version TEXT NOT NULL, branch TEXT NOT NULL,
 previous_schema INTEGER NOT NULL, current_schema INTEGER NOT NULL,
 observed TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS local_proxies(id INTEGER PRIMARY KEY,name TEXT NOT NULL UNIQUE COLLATE NOCASE,port INTEGER NOT NULL CHECK(port BETWEEN 1 AND 65535),tag INTEGER UNIQUE NOT NULL);
CREATE TABLE IF NOT EXISTS provider_tags(source TEXT PRIMARY KEY,tag INTEGER NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS provider_tag ON provider_tags(tag);
CREATE TRIGGER IF NOT EXISTS remove_provider_tag AFTER DELETE ON providers BEGIN
 DELETE FROM provider_tags WHERE source=old.name;
END;
CREATE VIEW IF NOT EXISTS provider_proxy AS SELECT t.source,p.port FROM provider_tags t JOIN local_proxies p ON p.tag=t.tag;
-- Delayed releases have stable positive handles in the UI and negative IDs on the combined queue.
CREATE TABLE IF NOT EXISTS deferred_handles(id INTEGER PRIMARY KEY AUTOINCREMENT,url TEXT NOT NULL UNIQUE);
INSERT INTO deferred_handles(url) SELECT url FROM deferred d WHERE NOT EXISTS(SELECT 1 FROM deferred_handles h WHERE h.url=d.url);
CREATE TRIGGER IF NOT EXISTS assign_deferred_handle AFTER INSERT ON deferred BEGIN
 INSERT INTO deferred_handles(url) VALUES(new.url);
END;
CREATE TRIGGER IF NOT EXISTS retire_deferred_handle AFTER DELETE ON deferred BEGIN
 DELETE FROM deferred_handles WHERE url=old.url;
END;
CREATE VIEW IF NOT EXISTS combined_queue AS
 SELECT id,title,state,media_id,NULL AS ready,NULL AS delayed_bytes FROM jobs WHERE state IN ('Queued','Awaiting import')
 UNION ALL SELECT -h.id,json_extract(d.body,'$.title'),'Delayed',d.mid,d.ready,coalesce(json_extract(d.body,'$.bytes'),0) FROM deferred d JOIN deferred_handles h ON h.url=d.url;
CREATE TABLE IF NOT EXISTS managed_roots(id INTEGER PRIMARY KEY AUTOINCREMENT,kind TEXT NOT NULL,path TEXT NOT NULL COLLATE NOCASE,UNIQUE(kind,path));
INSERT OR IGNORE INTO managed_roots(id,kind,path) VALUES(1,'shared','media');
CREATE TABLE IF NOT EXISTS root_assignment(kind TEXT NOT NULL,tmdb INTEGER NOT NULL,root INTEGER NOT NULL,PRIMARY KEY(kind,tmdb)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS assigned_root ON root_assignment(root);
CREATE TRIGGER IF NOT EXISTS clear_root_assignment AFTER DELETE ON refresh_queue BEGIN
 DELETE FROM root_assignment WHERE kind=old.kind AND tmdb=old.tmdb;
END;
CREATE TABLE IF NOT EXISTS recycled_files(id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT NOT NULL,kind TEXT NOT NULL,quality INTEGER,body TEXT,stamp TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
CREATE INDEX IF NOT EXISTS shared_file_case ON media(path COLLATE NOCASE) WHERE path IS NOT NULL;
CREATE TABLE IF NOT EXISTS snapshot_catalog(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT UNIQUE NOT NULL,bytes INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS cached_download_handle ON release_cache(source_id,body) WHERE domain='prowlarr';
CREATE TABLE IF NOT EXISTS tmdb_totals(id INTEGER PRIMARY KEY CHECK(id=1),linked INTEGER NOT NULL CHECK(linked>=0));
INSERT INTO tmdb_totals(id,linked)
 SELECT 1,(SELECT count(*) FROM refresh_queue)
 WHERE NOT EXISTS(SELECT 1 FROM tmdb_totals WHERE id=1) OR EXISTS(SELECT 1 FROM slayarr_upgrade)
 ON CONFLICT(id) DO UPDATE SET linked=excluded.linked;
CREATE TRIGGER IF NOT EXISTS tmdb_link_added AFTER INSERT ON refresh_queue BEGIN
 UPDATE tmdb_totals SET linked=linked+1 WHERE id=1;
END;
CREATE TRIGGER IF NOT EXISTS tmdb_link_removed AFTER DELETE ON refresh_queue BEGIN
 UPDATE tmdb_totals SET linked=linked-1 WHERE id=1;
END;
CREATE TABLE IF NOT EXISTS local_account(id INTEGER PRIMARY KEY CHECK(id=1),username TEXT NOT NULL,salt BLOB NOT NULL CHECK(length(salt)=32),verifier BLOB NOT NULL CHECK(length(verifier)=32));
-- A list response and a detail response have independent lifetimes.
CREATE TABLE IF NOT EXISTS list_fetched(tmdb INTEGER PRIMARY KEY,fetched INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS list_expiry ON list_fetched(fetched);
CREATE INDEX IF NOT EXISTS detail_expiry ON tmdb_fetched(fetched,kind,tmdb);
CREATE VIEW IF NOT EXISTS retention_window AS SELECT unixepoch()-180*86400 AS cutoff,unixepoch() AS current_time_s;
CREATE VIEW IF NOT EXISTS stale_details AS SELECT kind,tmdb FROM tmdb_fetched
 WHERE fetched<=(SELECT cutoff FROM retention_window) OR fetched>(SELECT current_time_s FROM retention_window);
CREATE VIEW IF NOT EXISTS stale_list AS SELECT tmdb FROM list_fetched
 WHERE fetched<=(SELECT cutoff FROM retention_window) OR fetched>(SELECT current_time_s FROM retention_window);
CREATE VIEW IF NOT EXISTS list_preview AS
 SELECT c.tmdb,c.title,c.air,
 CASE WHEN f.tmdb IS NOT NULL THEN c.summary END AS summary,
 CASE WHEN f.tmdb IS NOT NULL THEN c.poster END AS poster
 FROM list_movie_catalog c LEFT JOIN list_fetched f ON f.tmdb=c.tmdb
 AND f.fetched>(SELECT cutoff FROM retention_window) AND f.fetched<=(SELECT current_time_s FROM retention_window);
-- Delete each clock and scrub its payload in the same SQLite statement.
CREATE TRIGGER IF NOT EXISTS expire_list_payload AFTER DELETE ON list_fetched BEGIN
 UPDATE list_movie_catalog SET summary=NULL,poster=NULL WHERE tmdb=old.tmdb;
END;
CREATE TRIGGER IF NOT EXISTS expire_detail_payload AFTER DELETE ON tmdb_fetched BEGIN
 UPDATE details SET summary=NULL WHERE old.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=old.tmdb;
 UPDATE details SET summary=NULL WHERE old.kind='series' AND provider='tmdb'
  AND series=(SELECT series FROM shows WHERE tmdb=old.tmdb);
 UPDATE shows SET summary='' WHERE old.kind='series' AND tmdb=old.tmdb;
 UPDATE metadata SET poster=NULL,body='{}' WHERE kind=old.kind AND tmdb=old.tmdb;
END;
CREATE TRIGGER IF NOT EXISTS forget_list_fetch AFTER DELETE ON list_movie_catalog BEGIN
 DELETE FROM list_fetched WHERE tmdb=old.tmdb;
END;
-- Unknown-age provider payloads must not acquire a new lifetime during upgrade.
CREATE TEMP TABLE retention_upgrade AS SELECT 1 FROM pragma_user_version WHERE user_version<5;
INSERT OR IGNORE INTO tmdb_fetched(kind,tmdb,fetched)
 SELECT kind,tmdb,0 FROM retention_upgrade CROSS JOIN metadata WHERE kind IN ('movie','series') AND tmdb IS NOT NULL;
INSERT OR IGNORE INTO tmdb_fetched(kind,tmdb,fetched)
 SELECT 'movie',external_id,0 FROM retention_upgrade CROSS JOIN details WHERE provider='tmdb' AND series IS NULL AND external_id IS NOT NULL;
INSERT OR IGNORE INTO tmdb_fetched(kind,tmdb,fetched)
 SELECT 'series',tmdb,0 FROM retention_upgrade CROSS JOIN shows;
INSERT OR IGNORE INTO list_fetched(tmdb,fetched)
 SELECT tmdb,0 FROM retention_upgrade CROSS JOIN list_movie_catalog;
DROP TABLE temp.retention_upgrade;
DROP TABLE temp.slayarr_upgrade;
PRAGMA user_version=5;
