PRAGMA journal_mode=WAL;
-- A zero-row outer loop skips large backfills on every subsequent open.
-- Preserve the previous version until the end of the migration transaction.
CREATE TEMP TABLE slayarr_upgrade AS SELECT 1 AS active FROM pragma_user_version WHERE user_version<4;
CREATE INDEX IF NOT EXISTS category ON media(kind,key);
CREATE INDEX IF NOT EXISTS wanted ON media(key) WHERE monitored=1 AND unmet=1;
CREATE INDEX IF NOT EXISTS media_profile ON media(target);
CREATE INDEX IF NOT EXISTS schedule ON media(air,key) WHERE air<>'';
CREATE TABLE IF NOT EXISTS providers(name TEXT PRIMARY KEY,url TEXT NOT NULL,enabled INTEGER DEFAULT 1);
CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY,title TEXT,url TEXT UNIQUE,media_id INTEGER,state TEXT DEFAULT 'Queued');
CREATE INDEX IF NOT EXISTS status ON jobs(state,id);
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, stamp TEXT DEFAULT CURRENT_TIMESTAMP, note TEXT NOT NULL);

CREATE INDEX IF NOT EXISTS missing ON media(key) WHERE monitored=1 AND quality=-1;
CREATE TABLE IF NOT EXISTS settings(id INTEGER PRIMARY KEY CHECK(id=1),enabled INTEGER DEFAULT 0,last_run INTEGER DEFAULT 0);
INSERT OR IGNORE INTO settings(id) VALUES(1);
-- A person may grab another release while one is on its way.
DROP INDEX IF EXISTS active_job;
CREATE TABLE IF NOT EXISTS details(media_id INTEGER PRIMARY KEY,provider TEXT,external_id INTEGER,series TEXT,season INTEGER,episode INTEGER,subtitle TEXT,summary TEXT);
CREATE INDEX IF NOT EXISTS by_season ON details(series,season,episode);

CREATE TABLE IF NOT EXISTS options(name TEXT PRIMARY KEY,value TEXT NOT NULL);
-- Browser sign-ins, by a digest of their cookie. Sessions an identity provider ended stay listed for a week.
CREATE TABLE IF NOT EXISTS sessions(id BLOB PRIMARY KEY,owner TEXT NOT NULL,sid TEXT NOT NULL,subject TEXT NOT NULL,id_token TEXT NOT NULL,remember INTEGER NOT NULL,expires INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS signed_out(sid TEXT PRIMARY KEY,stamp INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS rules(id INTEGER PRIMARY KEY,tags TEXT NOT NULL DEFAULT '[]',excluded_tags TEXT NOT NULL DEFAULT '[]',required TEXT NOT NULL,excluded TEXT NOT NULL,preferred TEXT NOT NULL,limit_mb INTEGER NOT NULL,indexers TEXT NOT NULL DEFAULT '[]',aired INTEGER NOT NULL DEFAULT 0,grace INTEGER NOT NULL DEFAULT 0,early INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS metrics(provider TEXT PRIMARY KEY,calls INTEGER DEFAULT 0,failed INTEGER DEFAULT 0,results INTEGER DEFAULT 0,elapsed INTEGER DEFAULT 0,last_run TEXT,last_ok INTEGER);
CREATE TABLE IF NOT EXISTS transfers(job INTEGER PRIMARY KEY,client TEXT,remote TEXT,status TEXT,progress INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS imported(source TEXT PRIMARY KEY,destination TEXT,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
-- Every listed file is looked up by where it went.
CREATE INDEX IF NOT EXISTS imported_destination ON imported(destination);
CREATE INDEX IF NOT EXISTS below ON media(key) WHERE monitored=1 AND quality>=0 AND unmet=1;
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
 premiered TEXT NOT NULL, summary TEXT NOT NULL, target INTEGER NOT NULL, specials INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS season_policy(series TEXT COLLATE NOCASE,season INTEGER, monitored INTEGER, target INTEGER,PRIMARY KEY(series,season));
CREATE TABLE IF NOT EXISTS refresh_queue(kind TEXT,tmdb INTEGER, due INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(kind,tmdb));
CREATE INDEX IF NOT EXISTS refresh_due ON refresh_queue(due,kind,tmdb);
INSERT OR IGNORE INTO refresh_queue(kind,tmdb) SELECT 'movie',external_id FROM slayarr_upgrade CROSS JOIN details WHERE provider='tmdb' AND series IS NULL AND external_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS routes(provider TEXT PRIMARY KEY,client TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS automation_jobs(job INTEGER PRIMARY KEY,source TEXT NOT NULL,client TEXT NOT NULL,bytes INTEGER,submitted INTEGER DEFAULT 0);
CREATE INDEX IF NOT EXISTS waiting_jobs ON automation_jobs(job) WHERE submitted=0 AND client<>'';
-- When the tasks that upstream lists ran last.
CREATE TABLE IF NOT EXISTS task_runs(name TEXT PRIMARY KEY,started INTEGER NOT NULL,ended INTEGER NOT NULL) WITHOUT ROWID;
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
-- Every title a release was taken for. A season pack has one row per episode.
CREATE TABLE IF NOT EXISTS job_media(job INTEGER NOT NULL,media_id INTEGER NOT NULL,done INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(job,media_id)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS job_titles ON job_media(media_id,job);
CREATE TRIGGER IF NOT EXISTS link_job AFTER INSERT ON jobs WHEN new.media_id IS NOT NULL BEGIN
 INSERT OR IGNORE INTO job_media(job,media_id) VALUES(new.id,new.media_id);
END;
CREATE TRIGGER IF NOT EXISTS link_job_later AFTER UPDATE OF media_id ON jobs WHEN new.media_id IS NOT NULL AND new.media_id IS NOT old.media_id BEGIN
 INSERT OR IGNORE INTO job_media(job,media_id) VALUES(new.id,new.media_id);
END;
CREATE TRIGGER IF NOT EXISTS unlink_job AFTER DELETE ON jobs BEGIN DELETE FROM job_media WHERE job=old.id; END;
CREATE TRIGGER IF NOT EXISTS unlink_job_title AFTER DELETE ON media BEGIN DELETE FROM job_media WHERE media_id=old.id; END;
-- Standard, daily or anime. A series without a row is standard.
CREATE TABLE IF NOT EXISTS series_types(series TEXT PRIMARY KEY COLLATE NOCASE,type TEXT NOT NULL);
-- The language in which TMDB is asked about a series. A series without a row follows the settings.
-- stale: some episodes may still be in the language before.
CREATE TABLE IF NOT EXISTS series_languages(series TEXT PRIMARY KEY COLLATE NOCASE,language INTEGER NOT NULL,stale INTEGER NOT NULL DEFAULT 0);
-- Numbers and names used by releases, from TheXEM. A row without a title is a number that belongs to
-- an episode the library can't identify. A name with season -1 stands for the whole series.
CREATE TABLE IF NOT EXISTS scene_numbers(id INTEGER PRIMARY KEY,tmdb INTEGER NOT NULL,media_id INTEGER UNIQUE,season INTEGER,episode INTEGER,absolute INTEGER,unverified INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS scene_numbers_series ON scene_numbers(tmdb);
CREATE TABLE IF NOT EXISTS scene_series(tmdb INTEGER PRIMARY KEY,checked INTEGER,active INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS scene_known(tvdb INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS scene_names(id INTEGER PRIMARY KEY,tvdb INTEGER NOT NULL,title TEXT NOT NULL,season INTEGER NOT NULL,clean TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS scene_names_clean ON scene_names(clean);
CREATE INDEX IF NOT EXISTS scene_names_series ON scene_names(tvdb);
CREATE TRIGGER IF NOT EXISTS forget_scene_episode AFTER DELETE ON media BEGIN DELETE FROM scene_numbers WHERE media_id=old.id; END;
CREATE TRIGGER IF NOT EXISTS forget_scene_series AFTER DELETE ON shows BEGIN
 DELETE FROM scene_numbers WHERE tmdb=old.tmdb;
 DELETE FROM scene_series WHERE tmdb=old.tmdb;
END;
-- Cinema, digital and physical dates from TMDB, and how early each film may be downloaded.
CREATE TABLE IF NOT EXISTS films(media_id INTEGER PRIMARY KEY,minimum TEXT NOT NULL DEFAULT 'released',cinema TEXT,digital TEXT,physical TEXT,folder TEXT);
CREATE INDEX IF NOT EXISTS film_folders ON films(folder) WHERE folder IS NOT NULL;
CREATE TABLE IF NOT EXISTS series_folders(series TEXT PRIMARY KEY COLLATE NOCASE,path TEXT,seasons INTEGER NOT NULL DEFAULT 1);
CREATE TRIGGER IF NOT EXISTS forget_film AFTER DELETE ON media BEGIN DELETE FROM films WHERE media_id=old.id; END;
-- When a title was added and last searched for.
CREATE TABLE IF NOT EXISTS title_times(media_id INTEGER PRIMARY KEY,added INTEGER,searched INTEGER);
CREATE TRIGGER IF NOT EXISTS title_added AFTER INSERT ON media BEGIN INSERT INTO title_times(media_id,added) SELECT new.id,unixepoch() WHERE NOT EXISTS(SELECT 1 FROM title_times WHERE media_id=new.id); END;
CREATE TRIGGER IF NOT EXISTS forget_title_times AFTER DELETE ON media BEGIN DELETE FROM title_times WHERE media_id=old.id; DELETE FROM resting WHERE media_id=old.id; DELETE FROM episode_extra WHERE media_id=old.id; END;
-- What is chosen for a whole series: whether it is monitored, and whether later seasons are.
CREATE TABLE IF NOT EXISTS series_choices(series TEXT PRIMARY KEY COLLATE NOCASE,monitored INTEGER NOT NULL DEFAULT 1,follow INTEGER NOT NULL DEFAULT 1,added INTEGER);
CREATE TRIGGER IF NOT EXISTS series_chosen AFTER INSERT ON series_names BEGIN INSERT INTO series_choices(series,added) SELECT new.series,unixepoch() WHERE NOT EXISTS(SELECT 1 FROM series_choices WHERE series=new.series); END;
-- Episodes that are monitored themselves while their series is not. They are not wanted, so media.monitored is 0.
CREATE TABLE IF NOT EXISTS resting(media_id INTEGER PRIMARY KEY);
CREATE TRIGGER IF NOT EXISTS series_rests AFTER UPDATE OF monitored ON series_choices WHEN old.monitored<>new.monitored AND new.monitored=0 BEGIN
 INSERT INTO resting SELECT m.id FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=new.series COLLATE NOCASE AND m.monitored=1 AND NOT EXISTS(SELECT 1 FROM resting WHERE media_id=m.id);
 UPDATE media SET monitored=0 WHERE id IN (SELECT media_id FROM details WHERE series=new.series COLLATE NOCASE) AND monitored=1;
END;
CREATE TRIGGER IF NOT EXISTS series_wakes AFTER UPDATE OF monitored ON series_choices WHEN old.monitored<>new.monitored AND new.monitored=1 BEGIN
 UPDATE media SET monitored=1 WHERE id IN (SELECT r.media_id FROM details d JOIN resting r ON r.media_id=d.media_id WHERE d.series=new.series COLLATE NOCASE);
 DELETE FROM resting WHERE media_id IN (SELECT media_id FROM details WHERE series=new.series COLLATE NOCASE);
END;
-- Setting media.monitored always means the episode's own choice.
CREATE TRIGGER IF NOT EXISTS episode_rests AFTER UPDATE OF monitored ON media
WHEN new.kind='episode' AND old.monitored=0 AND EXISTS(SELECT 1 FROM details d JOIN series_choices c ON c.series=d.series WHERE d.media_id=new.id AND c.monitored=0) BEGIN
 DELETE FROM resting WHERE media_id=new.id;
 INSERT INTO resting SELECT new.id WHERE new.monitored=1;
 UPDATE media SET monitored=0 WHERE id=new.id AND monitored=1;
END;
CREATE TRIGGER IF NOT EXISTS episode_joins AFTER INSERT ON details
WHEN new.series IS NOT NULL AND EXISTS(SELECT 1 FROM series_choices WHERE series=new.series AND monitored=0) BEGIN
 INSERT INTO resting SELECT id FROM media WHERE id=new.media_id AND monitored=1 AND NOT EXISTS(SELECT 1 FROM resting WHERE media_id=new.media_id);
 UPDATE media SET monitored=0 WHERE id=new.media_id AND monitored=1;
END;
-- A season keeps its own choice, which starts as that of its first episode.
CREATE TRIGGER IF NOT EXISTS season_chosen AFTER INSERT ON details WHEN new.series IS NOT NULL AND new.season IS NOT NULL BEGIN
 INSERT INTO season_policy(series,season,monitored) SELECT new.series,new.season,m.monitored OR EXISTS(SELECT 1 FROM resting WHERE media_id=m.id) FROM media m WHERE m.id=new.media_id AND NOT EXISTS(SELECT 1 FROM season_policy WHERE series=new.series AND season=new.season);
END;
-- What TMDB says about one episode only.
CREATE TABLE IF NOT EXISTS episode_extra(media_id INTEGER PRIMARY KEY,still TEXT,finale TEXT);
-- When each file came into the library. The conflict rule of a statement would replace one in its triggers.
CREATE TABLE IF NOT EXISTS file_times(path TEXT PRIMARY KEY,added INTEGER NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS file_added AFTER UPDATE OF path ON media WHEN new.path IS NOT NULL BEGIN INSERT INTO file_times SELECT new.path,unixepoch() WHERE NOT EXISTS(SELECT 1 FROM file_times WHERE path=new.path); END;
CREATE TRIGGER IF NOT EXISTS file_found AFTER INSERT ON media WHEN new.path IS NOT NULL BEGIN INSERT INTO file_times SELECT new.path,unixepoch() WHERE NOT EXISTS(SELECT 1 FROM file_times WHERE path=new.path); END;
CREATE TRIGGER IF NOT EXISTS file_left AFTER UPDATE OF path ON media WHEN old.path IS NOT NULL AND new.path IS NOT old.path BEGIN
 DELETE FROM file_times WHERE path=old.path AND NOT EXISTS(SELECT 1 FROM media WHERE path=old.path);
END;
CREATE TRIGGER IF NOT EXISTS file_forgotten AFTER DELETE ON media WHEN old.path IS NOT NULL BEGIN
 DELETE FROM file_times WHERE path=old.path AND NOT EXISTS(SELECT 1 FROM media WHERE path=old.path);
END;
-- How films of a collection are added.
CREATE TABLE IF NOT EXISTS collection_choices(tmdb INTEGER PRIMARY KEY,root TEXT NOT NULL DEFAULT '',search INTEGER NOT NULL DEFAULT 0,tags TEXT NOT NULL DEFAULT '[]');
-- What ffprobe found in each file, valid while the file's size and time stay the same.
CREATE TABLE IF NOT EXISTS media_info(path TEXT PRIMARY KEY,stamp TEXT NOT NULL,body TEXT NOT NULL) WITHOUT ROWID;
-- Pictures of downloads that a classifier looked at, valid while the file and the classifier stay the same.
CREATE TABLE IF NOT EXISTS image_checks(path TEXT PRIMARY KEY,stamp TEXT NOT NULL,done INTEGER NOT NULL DEFAULT 0,seen INTEGER NOT NULL DEFAULT 0,flagged INTEGER NOT NULL DEFAULT 0,problem TEXT NOT NULL DEFAULT '') WITHOUT ROWID;
-- Videos in which the screenshots of their episodes were looked for.
CREATE TABLE IF NOT EXISTS screen_checks(path TEXT PRIMARY KEY,stamp TEXT NOT NULL,episodes TEXT NOT NULL,done INTEGER NOT NULL DEFAULT 0,compared INTEGER NOT NULL DEFAULT 0,found INTEGER NOT NULL DEFAULT 0,problem TEXT NOT NULL DEFAULT '') WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS episode_runtime(media_id INTEGER PRIMARY KEY,minutes INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_episode_runtime AFTER DELETE ON media BEGIN DELETE FROM episode_runtime WHERE media_id=old.id; END;
-- A linked film without dates uses its primary date for the cinema. The date of a local title is its release.
DROP VIEW IF EXISTS film_release;
CREATE VIEW film_release AS
WITH dates AS (
 SELECT m.id,coalesce(f.minimum,'released') AS minimum,EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb') AS linked,
  date(iif(coalesce(f.cinema,f.digital,f.physical) IS NULL AND EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb'),m.air,f.cinema)) AS cinema,
  date(iif(EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb'),f.digital,m.air)) AS digital,
  date(f.physical) AS physical,
  coalesce((SELECT CAST(value AS INTEGER) FROM options WHERE name='availability_delay'),0) AS delay
 FROM media m LEFT JOIN films f ON f.media_id=m.id WHERE m.kind='movie'),
home AS (SELECT *,min(coalesce(digital,physical),coalesce(physical,digital)) AS home FROM dates),
since AS (SELECT *,CASE
  WHEN minimum IN ('tba','announced') OR (linked=0 AND digital IS NULL) THEN ''
  WHEN minimum='inCinemas' AND cinema IS NOT NULL THEN cinema
  ELSE coalesce(home,date(cinema,'+90 days')) END AS since FROM home)
SELECT id,minimum,linked,cinema,digital,physical,delay,
 iif(minimum IN ('tba','announced'),min(coalesce(cinema,home),coalesce(home,cinema)),nullif(since,'')) AS released,
 coalesce(since='' OR unixepoch(since)+delay*86400<=unixepoch(),0) AS available,
 CASE WHEN coalesce(home,date(cinema,'+90 days'))<=date('now') THEN 'released' WHEN cinema<=date('now') THEN 'inCinemas' ELSE 'announced' END AS status
FROM since;
-- Every dated release. A film has up to three.
DROP VIEW IF EXISTS release_days;
CREATE VIEW release_days AS
 SELECT id,kind,key,title,monitored,air AS day,'' AS label FROM media WHERE kind='episode' AND air<>''
 UNION ALL SELECT m.id,m.kind,m.key,m.title,m.monitored,r.cinema,' (Theatrical Release)' FROM media m JOIN film_release r ON r.id=m.id WHERE r.cinema IS NOT NULL
 UNION ALL SELECT m.id,m.kind,m.key,m.title,m.monitored,r.digital,iif(r.linked,' (Digital Release)','') FROM media m JOIN film_release r ON r.id=m.id WHERE r.digital IS NOT NULL
 UNION ALL SELECT m.id,m.kind,m.key,m.title,m.monitored,r.physical,' (Physical Release)' FROM media m JOIN film_release r ON r.id=m.id WHERE r.physical IS NOT NULL;
-- What a person may search for. A film may be searched for before its release.
DROP VIEW IF EXISTS eligible;
DROP VIEW IF EXISTS wantable;
CREATE VIEW wantable AS
SELECT m.* FROM media m
WHERE m.monitored=1
 AND NOT EXISTS(SELECT 1 FROM details d JOIN pending_links l ON l.series=d.series WHERE d.media_id=m.id)
 AND (m.kind='movie' OR (m.air<>'' AND date(m.air)<=date('now')) OR (m.air='' AND NOT EXISTS(SELECT 1 FROM details WHERE media_id=m.id AND provider='tmdb')))
 AND NOT EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND j.state IN ('Queued','Awaiting import'));
CREATE VIEW eligible AS SELECT * FROM wantable w WHERE w.kind<>'movie' OR EXISTS(SELECT 1 FROM film_release r WHERE r.id=w.id AND r.available=1);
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
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'series',series FROM slayarr_upgrade CROSS JOIN series_names;
INSERT OR IGNORE INTO api_ids(domain,label) SELECT 'indexer',name FROM slayarr_upgrade CROSS JOIN providers;

CREATE TABLE IF NOT EXISTS metadata(kind TEXT,tmdb INTEGER,poster TEXT,body TEXT NOT NULL,PRIMARY KEY(kind,tmdb));
CREATE INDEX IF NOT EXISTS metadata_poster ON metadata(poster) WHERE poster IS NOT NULL;
-- Cast and crew of films. They expire with the rest of the film's TMDB details.
CREATE TABLE IF NOT EXISTS credits(id INTEGER PRIMARY KEY AUTOINCREMENT,tmdb INTEGER NOT NULL,crew INTEGER NOT NULL,credit TEXT NOT NULL,
 person INTEGER NOT NULL,name TEXT NOT NULL,role TEXT,department TEXT,job TEXT,position INTEGER NOT NULL,photo TEXT,UNIQUE(tmdb,crew,credit));
CREATE TRIGGER IF NOT EXISTS credits_removed AFTER DELETE ON metadata WHEN old.kind='movie' BEGIN DELETE FROM credits WHERE tmdb=old.tmdb; END;
CREATE TABLE IF NOT EXISTS tmdb_fetched(kind TEXT NOT NULL,tmdb INTEGER NOT NULL,fetched INTEGER NOT NULL,PRIMARY KEY(kind,tmdb));
CREATE TABLE IF NOT EXISTS import_lists(id INTEGER PRIMARY KEY,name TEXT NOT NULL,source TEXT NOT NULL,remote INTEGER NOT NULL,target INTEGER NOT NULL,enabled INTEGER NOT NULL DEFAULT 0,page INTEGER DEFAULT 1,due INTEGER DEFAULT 0,UNIQUE(source,remote));
CREATE TABLE IF NOT EXISTS exclusions(kind TEXT,tmdb INTEGER,title TEXT NOT NULL,PRIMARY KEY(kind,tmdb));
CREATE TABLE IF NOT EXISTS exclusion_info(kind TEXT NOT NULL,tmdb INTEGER NOT NULL,year INTEGER NOT NULL,tvdb INTEGER NOT NULL,PRIMARY KEY(kind,tmdb)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS exclusion_removed AFTER DELETE ON exclusions BEGIN
 DELETE FROM exclusion_info WHERE kind=old.kind AND tmdb=old.tmdb;
END;
-- Filters that another program keeps for itself. Those of the web page are in `filters`.
CREATE TABLE IF NOT EXISTS custom_filters(id INTEGER PRIMARY KEY,app TEXT NOT NULL,type TEXT,label TEXT,body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS capabilities(source TEXT PRIMARY KEY, body TEXT NOT NULL, stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS indexer_policy(source TEXT PRIMARY KEY, priority INTEGER NOT NULL DEFAULT 25, rss INTEGER NOT NULL DEFAULT 1, automatic INTEGER NOT NULL DEFAULT 1, interactive INTEGER NOT NULL DEFAULT 1, cats TEXT DEFAULT '', fail_streak INTEGER DEFAULT 0, retry_after INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS indexer_events(id INTEGER PRIMARY KEY,source TEXT,stamp TEXT DEFAULT CURRENT_TIMESTAMP,success INTEGER,elapsed INTEGER,hits INTEGER,mode TEXT);
CREATE INDEX IF NOT EXISTS indexer_events_provider ON indexer_events(source,id);

-- Maintain dashboard totals in the transaction that mutates each title.
CREATE TABLE IF NOT EXISTS library_counts(
 kind TEXT PRIMARY KEY, total INTEGER NOT NULL, available INTEGER NOT NULL,
 missing INTEGER NOT NULL, below INTEGER NOT NULL);
INSERT INTO library_counts
SELECT kind,count(*),sum(quality>=0),sum(monitored=1 AND quality<0),sum(monitored=1 AND quality>=0 AND unmet=1)
FROM slayarr_upgrade CROSS JOIN media GROUP BY kind
ON CONFLICT(kind) DO UPDATE SET total=excluded.total,available=excluded.available,missing=excluded.missing,below=excluded.below;
INSERT OR IGNORE INTO library_counts VALUES('episode',0,0,0,0),('movie',0,0,0,0);
CREATE TRIGGER IF NOT EXISTS count_insert AFTER INSERT ON media BEGIN
    UPDATE library_counts SET total=total+1,available=available+(NEW.quality>=0),
    missing=missing+(NEW.monitored=1 AND NEW.quality<0),
    below=below+(NEW.monitored=1 AND NEW.quality>=0 AND NEW.unmet=1) WHERE kind=NEW.kind;
END;
CREATE TRIGGER IF NOT EXISTS count_delete AFTER DELETE ON media BEGIN
    UPDATE library_counts SET total=total-1,available=available-(OLD.quality>=0),
    missing=missing-(OLD.monitored=1 AND OLD.quality<0),
    below=below-(OLD.monitored=1 AND OLD.quality>=0 AND OLD.unmet=1) WHERE kind=OLD.kind;
END;
CREATE TRIGGER IF NOT EXISTS count_change AFTER UPDATE OF quality,unmet,monitored,kind ON media
WHEN OLD.quality<>NEW.quality OR OLD.unmet<>NEW.unmet OR OLD.monitored<>NEW.monitored OR OLD.kind<>NEW.kind BEGIN
    UPDATE library_counts SET total=total-1,available=available-(OLD.quality>=0),
    missing=missing-(OLD.monitored=1 AND OLD.quality<0),
    below=below-(OLD.monitored=1 AND OLD.quality>=0 AND OLD.unmet=1) WHERE kind=OLD.kind;
    UPDATE library_counts SET total=total+1,available=available+(NEW.quality>=0),
    missing=missing+(NEW.monitored=1 AND NEW.quality<0),
    below=below+(NEW.monitored=1 AND NEW.quality>=0 AND NEW.unmet=1) WHERE kind=NEW.kind;
END;
CREATE TABLE IF NOT EXISTS formats(name TEXT PRIMARY KEY,tags TEXT NOT NULL,expression TEXT NOT NULL,score INTEGER NOT NULL,mode TEXT NOT NULL);
-- Conditions replace a format's single expression when present. Each body is {name,implementation,negate,required,fields}.
CREATE TABLE IF NOT EXISTS format_conditions(format TEXT NOT NULL,position INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(format,position)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS format_conditions_renamed AFTER UPDATE OF name ON formats BEGIN
 UPDATE format_conditions SET format=new.name WHERE format=old.name;
END;
CREATE TRIGGER IF NOT EXISTS format_conditions_removed AFTER DELETE ON formats BEGIN
 DELETE FROM format_conditions WHERE format=old.name;
END;
-- Delay profiles, and limits of Slayarr's own. The first one is for titles that no other matches.
-- Inbox files that were moved into the library. Another file may come under the same name.
CREATE TABLE IF NOT EXISTS moved_sources(source TEXT PRIMARY KEY);
-- Library files that a person passed over when they chose another file for the same title.
CREATE TABLE IF NOT EXISTS passed_over(path TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS restrictions(id INTEGER PRIMARY KEY,tags TEXT NOT NULL,position INTEGER NOT NULL DEFAULT 2147483647,usenet INTEGER NOT NULL DEFAULT 1,torrent INTEGER NOT NULL DEFAULT 1,preferred TEXT NOT NULL DEFAULT 'usenet',usenet_delay INTEGER NOT NULL DEFAULT 0,torrent_delay INTEGER NOT NULL DEFAULT 0,skip_best INTEGER NOT NULL DEFAULT 0,skip_score INTEGER NOT NULL DEFAULT 0,enough_score INTEGER NOT NULL DEFAULT 0,minimum INTEGER NOT NULL DEFAULT 0,seeders INTEGER NOT NULL DEFAULT 0,score INTEGER NOT NULL DEFAULT 0);
INSERT OR IGNORE INTO restrictions(id,tags) VALUES(1,'[]');
CREATE TABLE IF NOT EXISTS tag_rules(id INTEGER PRIMARY KEY,kind TEXT NOT NULL,tags TEXT NOT NULL,body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS deferred(url TEXT PRIMARY KEY,mid INTEGER,score INTEGER,quality INTEGER,source TEXT,body TEXT,ready INTEGER);
CREATE INDEX IF NOT EXISTS deferred_due ON deferred(ready);
CREATE INDEX IF NOT EXISTS deferred_media ON deferred(mid,ready);
-- Services that are told about events. `failed` is when the present series of failures began.
CREATE TABLE IF NOT EXISTS connections(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL UNIQUE COLLATE NOCASE,kind TEXT NOT NULL,settings TEXT NOT NULL DEFAULT '{}',events TEXT NOT NULL DEFAULT '[]',tags TEXT NOT NULL DEFAULT '[]',level INTEGER NOT NULL DEFAULT 0,failed INTEGER,paused INTEGER);
CREATE TABLE IF NOT EXISTS notices(id INTEGER PRIMARY KEY AUTOINCREMENT,connection INTEGER NOT NULL,body TEXT NOT NULL,stamp INTEGER NOT NULL DEFAULT (unixepoch()),due INTEGER NOT NULL DEFAULT 0);
CREATE TRIGGER IF NOT EXISTS forget_connection AFTER DELETE ON connections BEGIN DELETE FROM notices WHERE connection=old.id; END;
-- Downloads whose need for help was reported.
CREATE TABLE IF NOT EXISTS help_wanted(job INTEGER PRIMARY KEY);
CREATE TRIGGER IF NOT EXISTS forget_help_wanted AFTER DELETE ON jobs BEGIN DELETE FROM help_wanted WHERE job=old.id; END;
-- Tags are kept as a sorted JSON list of tag IDs. Every matching rule adds its tags. A rule that no
-- longer matches takes its tags away only if it is listed in removable_rules.
CREATE TABLE IF NOT EXISTS removable_rules(rule INTEGER PRIMARY KEY);
-- Titles the rules have to look at: what was added, edited or refreshed.
CREATE TABLE IF NOT EXISTS tag_due(mid INTEGER PRIMARY KEY);
CREATE TRIGGER IF NOT EXISTS tag_new_title AFTER INSERT ON media WHEN EXISTS(SELECT 1 FROM tag_rules) BEGIN
 INSERT INTO tag_due SELECT new.id WHERE new.id NOT IN tag_due;
END;
CREATE TRIGGER IF NOT EXISTS tag_edited_title AFTER UPDATE OF title,tags,target,air,monitored ON media
WHEN (new.kind='movie' OR new.title<>old.title OR new.tags<>old.tags OR new.target<>old.target) AND EXISTS(SELECT 1 FROM tag_rules) BEGIN
 INSERT INTO tag_due SELECT new.id WHERE new.id NOT IN tag_due;
END;
CREATE TRIGGER IF NOT EXISTS tag_linked_title AFTER INSERT ON details WHEN EXISTS(SELECT 1 FROM tag_rules) BEGIN
 INSERT INTO tag_due SELECT new.media_id WHERE new.media_id NOT IN tag_due;
END;
CREATE TRIGGER IF NOT EXISTS tag_described_title AFTER INSERT ON metadata WHEN new.body<>'{}' AND EXISTS(SELECT 1 FROM tag_rules) BEGIN
 INSERT INTO tag_due SELECT media_id FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb AND media_id NOT IN tag_due;
 INSERT INTO tag_due SELECT m FROM (SELECT min(d.media_id) AS m FROM details d JOIN shows s ON s.series=d.series WHERE new.kind='series' AND s.tmdb=new.tmdb) WHERE m IS NOT NULL AND m NOT IN tag_due;
END;
CREATE TRIGGER IF NOT EXISTS tag_refreshed_title AFTER UPDATE OF body ON metadata WHEN new.body<>'{}' AND EXISTS(SELECT 1 FROM tag_rules) BEGIN
 INSERT INTO tag_due SELECT media_id FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb AND media_id NOT IN tag_due;
 INSERT INTO tag_due SELECT m FROM (SELECT min(d.media_id) AS m FROM details d JOIN shows s ON s.series=d.series WHERE new.kind='series' AND s.tmdb=new.tmdb) WHERE m IS NOT NULL AND m NOT IN tag_due;
END;
-- The episodes of a series share its tags.
CREATE TRIGGER IF NOT EXISTS tag_series AFTER UPDATE OF tags ON media WHEN new.kind='episode' AND new.tags<>old.tags BEGIN
 UPDATE media SET tags=(SELECT tags FROM media WHERE id=new.id)
 WHERE id IN (SELECT media_id FROM details WHERE series=(SELECT series FROM details WHERE media_id=new.id))
 AND tags<>(SELECT tags FROM media WHERE id=new.id);
END;
CREATE TRIGGER IF NOT EXISTS inherit_series_tags AFTER INSERT ON details WHEN new.series IS NOT NULL BEGIN
 UPDATE media SET tags=coalesce((SELECT o.tags FROM details d JOIN media o ON o.id=d.media_id
 WHERE d.series=new.series AND d.media_id<>new.media_id LIMIT 1),tags) WHERE id=new.media_id AND tags='[]';
END;
CREATE TRIGGER IF NOT EXISTS forget_removable_rule AFTER DELETE ON tag_rules BEGIN
 DELETE FROM removable_rules WHERE rule=old.id;
END;
CREATE TABLE IF NOT EXISTS release_data(job INTEGER PRIMARY KEY,seeds INTEGER);
CREATE TABLE IF NOT EXISTS job_history(id INTEGER PRIMARY KEY,job INTEGER,state TEXT,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
-- What happened to files. Each entry shares its number with a row of job_history.
CREATE TABLE IF NOT EXISTS file_history(id INTEGER PRIMARY KEY,media_id INTEGER NOT NULL,title TEXT NOT NULL,body TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS file_history_media ON file_history(media_id);
CREATE TRIGGER IF NOT EXISTS forget_file_history AFTER DELETE ON media BEGIN
 DELETE FROM job_history WHERE id IN(SELECT id FROM file_history WHERE media_id=OLD.id);
 DELETE FROM file_history WHERE media_id=OLD.id;
END;
CREATE INDEX IF NOT EXISTS history_job ON job_history(job,id);
CREATE INDEX IF NOT EXISTS history_stamp ON job_history(stamp,id);
CREATE TRIGGER IF NOT EXISTS record_queued AFTER INSERT ON jobs BEGIN INSERT INTO job_history(job,state) VALUES(NEW.id,NEW.state);END;
CREATE TRIGGER IF NOT EXISTS record_state AFTER UPDATE OF state ON jobs WHEN NEW.state<>OLD.state BEGIN INSERT INTO job_history(job,state) VALUES(NEW.id,NEW.state);END;
CREATE TRIGGER IF NOT EXISTS record_sent AFTER UPDATE OF remote ON transfers WHEN OLD.remote IS NULL AND NEW.remote IS NOT NULL BEGIN INSERT INTO job_history(job,state) VALUES(NEW.job,'Sent');END;
CREATE TABLE IF NOT EXISTS filters(id INTEGER PRIMARY KEY,name TEXT NOT NULL UNIQUE,kind TEXT NOT NULL,query TEXT NOT NULL,tags TEXT NOT NULL,view TEXT NOT NULL);



-- An automatic route is granted only when a scheduled match first enters the delay window.
CREATE TABLE IF NOT EXISTS deferred_routes(url TEXT PRIMARY KEY,source TEXT,client TEXT);
DROP TRIGGER IF EXISTS delay_started;
CREATE TRIGGER delay_started AFTER INSERT ON deferred
BEGIN
 INSERT OR IGNORE INTO deferred_routes
 SELECT new.url,new.source,coalesce(nullif(r.client,''),'*') FROM providers p LEFT JOIN routes r ON r.provider=p.name
 WHERE p.name=new.source AND p.enabled=1 AND (SELECT value FROM options WHERE name='dispatch')='1';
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
-- What a client asked for, and how it ended when that was not simply successful.
CREATE TABLE IF NOT EXISTS command_details(command INTEGER PRIMARY KEY,request TEXT NOT NULL DEFAULT '{}',result TEXT);
CREATE TRIGGER IF NOT EXISTS delete_command_details AFTER DELETE ON commands BEGIN DELETE FROM command_details WHERE command=old.id; END;
-- Different requests of the same command may wait together.
DROP INDEX IF EXISTS one_command;
CREATE INDEX IF NOT EXISTS queued_commands ON commands(status,id) WHERE status='queued';
CREATE TABLE IF NOT EXISTS extras(
 id INTEGER PRIMARY KEY, media_id INTEGER NOT NULL, path TEXT NOT NULL UNIQUE,
 extension TEXT NOT NULL,kind TEXT NOT NULL,tags TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS extra_title ON extras(media_id,path);
CREATE TABLE IF NOT EXISTS transfer_outputs(job INTEGER PRIMARY KEY,host TEXT NOT NULL,location TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS transfers_remote ON transfers(remote) WHERE remote IS NOT NULL;
-- The files of a download that has no folder of its own.
CREATE TABLE IF NOT EXISTS transfer_files(job INTEGER NOT NULL,location TEXT NOT NULL,PRIMARY KEY(job,location)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS transfer_files_removed AFTER DELETE ON transfer_outputs BEGIN DELETE FROM transfer_files WHERE job=old.job; END;
CREATE VIEW IF NOT EXISTS outputs AS
 SELECT o.job,o.host,f.location FROM transfer_outputs o JOIN transfer_files f ON f.job=o.job
 UNION ALL SELECT job,host,location FROM transfer_outputs o WHERE NOT EXISTS(SELECT 1 FROM transfer_files f WHERE f.job=o.job);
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
CREATE TABLE IF NOT EXISTS language_assignment(tags TEXT PRIMARY KEY,profile INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS assigned_languages ON language_assignment(profile);
CREATE TABLE IF NOT EXISTS feed_filters(tags TEXT PRIMARY KEY,required TEXT NOT NULL,excluded TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS release_flags(job INTEGER PRIMARY KEY,body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS rule_names(kind TEXT NOT NULL,local_id INTEGER NOT NULL,label TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 1,PRIMARY KEY(kind,local_id));
CREATE TRIGGER IF NOT EXISTS clear_release_name AFTER DELETE ON rules BEGIN DELETE FROM rule_names WHERE kind='releaseprofile' AND local_id=old.id; END;
CREATE TRIGGER IF NOT EXISTS clear_tag_name AFTER DELETE ON tag_rules BEGIN DELETE FROM rule_names WHERE kind='autotagging' AND local_id=old.id; END;
-- media.quality holds an exact quality number and media.target a profile number.
CREATE TABLE IF NOT EXISTS profiles(
 id INTEGER PRIMARY KEY,name TEXT UNIQUE COLLATE NOCASE NOT NULL,cutoff INTEGER NOT NULL,items TEXT NOT NULL,
 upgrades INTEGER NOT NULL,min_score INTEGER NOT NULL,cutoff_score INTEGER NOT NULL,min_increment INTEGER NOT NULL);
-- One row per profile and quality, written whenever a profile is saved. "met" means no upgrade is needed.
CREATE TABLE IF NOT EXISTS profile_quality(
 profile INTEGER NOT NULL,quality INTEGER NOT NULL,position INTEGER NOT NULL,allowed INTEGER NOT NULL,met INTEGER NOT NULL,
 PRIMARY KEY(profile,quality)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS judge_new_file AFTER INSERT ON media BEGIN
 UPDATE media SET unmet=0 WHERE id=new.id AND EXISTS(SELECT 1 FROM profile_quality WHERE profile=new.target AND quality=new.quality AND met=1);
END;
CREATE TRIGGER IF NOT EXISTS judge_file AFTER UPDATE OF quality,target ON media WHEN new.quality<>old.quality OR new.target<>old.target BEGIN
 UPDATE media SET unmet=NOT EXISTS(SELECT 1 FROM profile_quality WHERE profile=new.target AND quality=new.quality AND met=1) WHERE id=new.id;
END;
CREATE TABLE IF NOT EXISTS profile_format_scores(
 profile INTEGER NOT NULL, format_name TEXT NOT NULL, score INTEGER NOT NULL CHECK(score BETWEEN -2147483648 AND 2147483647),
 PRIMARY KEY(profile,format_name)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS profile_format_lookup ON profile_format_scores(format_name);
-- The language that films with this profile must have, as Radarr's profiles state it. Without a row, any will do.
CREATE TABLE IF NOT EXISTS profile_language(profile INTEGER PRIMARY KEY,language INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS clean_profile_language AFTER DELETE ON profiles BEGIN DELETE FROM profile_language WHERE profile=old.id; END;
CREATE TRIGGER IF NOT EXISTS clean_profile_scores AFTER DELETE ON profiles BEGIN
 DELETE FROM profile_format_scores WHERE profile=old.id;
 DELETE FROM profile_quality WHERE profile=old.id;
END;
CREATE TRIGGER IF NOT EXISTS clean_format_scores AFTER DELETE ON formats BEGIN
 DELETE FROM profile_format_scores WHERE format_name=old.name;
END;
CREATE TRIGGER IF NOT EXISTS rename_format_scores AFTER UPDATE OF name ON formats BEGIN
 UPDATE profile_format_scores SET format_name=new.name WHERE format_name=old.name;
END;
CREATE TABLE IF NOT EXISTS quality_limits(kind TEXT NOT NULL,quality INTEGER NOT NULL,title TEXT NOT NULL,minimum REAL,preferred REAL,maximum REAL,PRIMARY KEY(kind,quality)) WITHOUT ROWID;
-- Sonarr's profiles have size limits of their own. Without a row the shared ones apply.
CREATE TABLE IF NOT EXISTS profile_limits(profile INTEGER NOT NULL,quality INTEGER NOT NULL,minimum REAL,preferred REAL,maximum REAL,PRIMARY KEY(profile,quality)) WITHOUT ROWID;
-- The exact quality and revision each queued release promised.
CREATE TABLE IF NOT EXISTS job_quality(job INTEGER PRIMARY KEY,quality INTEGER NOT NULL,version INTEGER NOT NULL,real INTEGER NOT NULL,repack INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS series_quality(series TEXT PRIMARY KEY COLLATE NOCASE,profile INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS series_quality_by_profile ON series_quality(profile);
CREATE TRIGGER IF NOT EXISTS inherit_series_profile AFTER INSERT ON details WHEN new.series IS NOT NULL AND EXISTS(SELECT 1 FROM series_quality WHERE series=new.series)
BEGIN
 UPDATE media SET target=(SELECT profile FROM series_quality WHERE series=new.series)
 WHERE id=new.media_id AND NOT EXISTS(SELECT 1 FROM season_policy WHERE series=new.series AND season=new.season AND target IS NOT NULL);
END;
CREATE TABLE IF NOT EXISTS ignored_files(key TEXT PRIMARY KEY,title TEXT NOT NULL,path TEXT NOT NULL,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE INDEX IF NOT EXISTS ignored_path ON ignored_files(path);
CREATE TABLE IF NOT EXISTS ignored_identity(
 key TEXT PRIMARY KEY REFERENCES ignored_files(key) ON DELETE CASCADE,
 media_id INTEGER NOT NULL, kind TEXT NOT NULL, air TEXT NOT NULL,
 target INTEGER NOT NULL, monitored INTEGER NOT NULL, tags TEXT NOT NULL, quality INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS forget_ignored_identity AFTER DELETE ON ignored_files
BEGIN DELETE FROM ignored_identity WHERE key=OLD.key; END;
CREATE TRIGGER IF NOT EXISTS unignore_title AFTER INSERT ON media BEGIN DELETE FROM ignored_files WHERE key=new.key; END;
CREATE TABLE IF NOT EXISTS release_cache(id INTEGER PRIMARY KEY,domain TEXT NOT NULL,source_id INTEGER NOT NULL,url TEXT NOT NULL,body TEXT NOT NULL,expires INTEGER NOT NULL,UNIQUE(domain,source_id,url));
CREATE INDEX IF NOT EXISTS release_expiry ON release_cache(expires);
CREATE TABLE IF NOT EXISTS pushed_releases(id INTEGER PRIMARY KEY,domain TEXT NOT NULL,body TEXT NOT NULL,stamp TEXT DEFAULT CURRENT_TIMESTAMP);
CREATE TABLE IF NOT EXISTS job_dates(job INTEGER PRIMARY KEY,published TEXT NOT NULL);
-- Download clients beyond the first of each type. Their settings are options named after "type-id".
CREATE TABLE IF NOT EXISTS extra_clients(id INTEGER PRIMARY KEY AUTOINCREMENT,kind TEXT NOT NULL);
-- What else is known about a download, and whether its client may let go of it.
CREATE TABLE IF NOT EXISTS transfer_state(job INTEGER PRIMARY KEY,message TEXT NOT NULL DEFAULT '',eta INTEGER,imported INTEGER NOT NULL DEFAULT 0,marked INTEGER NOT NULL DEFAULT 0,removed INTEGER NOT NULL DEFAULT 0,ignored INTEGER NOT NULL DEFAULT 0);
CREATE TRIGGER IF NOT EXISTS transfer_state_forgotten AFTER DELETE ON jobs BEGIN DELETE FROM transfer_state WHERE job=old.id; END;
CREATE TRIGGER IF NOT EXISTS transfer_state_restarted AFTER INSERT ON transfers BEGIN DELETE FROM transfer_state WHERE job=new.job; END;
-- What Slayarr's own checks know about an open download. "mark" is its progress, "idle" the seconds without any.
-- "hung": 1 moved to the end of the client's queue, 2 could not be moved, 3 moved but still paused.
CREATE TABLE IF NOT EXISTS download_watch(job INTEGER PRIMARY KEY,checked INTEGER NOT NULL DEFAULT 0,mark TEXT NOT NULL DEFAULT '',idle INTEGER NOT NULL DEFAULT 0,seen INTEGER NOT NULL DEFAULT 0,hung INTEGER NOT NULL DEFAULT 0);
CREATE TRIGGER IF NOT EXISTS download_watch_forgotten AFTER DELETE ON jobs BEGIN DELETE FROM download_watch WHERE job=old.id; END;
CREATE TRIGGER IF NOT EXISTS download_watch_restarted AFTER INSERT ON transfers BEGIN DELETE FROM download_watch WHERE job=new.job; END;
-- Releases that lost to the one queued for the same title. They are tried when it is refused.
CREATE TABLE IF NOT EXISTS runners_up(id INTEGER PRIMARY KEY,job INTEGER NOT NULL,body TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS runners_by_job ON runners_up(job);
CREATE TRIGGER IF NOT EXISTS runners_forgotten AFTER DELETE ON jobs BEGIN DELETE FROM runners_up WHERE job=old.id; END;
CREATE TRIGGER IF NOT EXISTS runners_closed AFTER UPDATE OF state ON jobs WHEN new.state<>'Queued' BEGIN DELETE FROM runners_up WHERE job=new.id; END;
CREATE TRIGGER IF NOT EXISTS runners_sent AFTER UPDATE OF remote ON transfers WHEN new.remote IS NOT NULL BEGIN DELETE FROM runners_up WHERE job=new.job; END;
-- Why a finished download is not imported, as the queue shows it, and whether it waits for a person.
CREATE TABLE IF NOT EXISTS import_notes(job INTEGER PRIMARY KEY,blocked INTEGER NOT NULL,messages TEXT NOT NULL);
CREATE VIEW IF NOT EXISTS import_reasons AS
 SELECT n.job,group_concat(json_extract(m.value,'$.title')||coalesce(': '||(SELECT group_concat(value,'. ') FROM json_each(m.value,'$.messages')),''),' • ') AS text FROM import_notes n,json_each(n.messages) m GROUP BY n.job;
CREATE TRIGGER IF NOT EXISTS import_notes_forgotten AFTER DELETE ON jobs BEGIN DELETE FROM import_notes WHERE job=old.id; END;
CREATE TRIGGER IF NOT EXISTS import_notes_restarted AFTER INSERT ON transfers BEGIN DELETE FROM import_notes WHERE job=new.job; END;
CREATE TRIGGER IF NOT EXISTS import_notes_settled AFTER UPDATE OF state ON jobs WHEN new.state<>'Awaiting import' BEGIN DELETE FROM import_notes WHERE job=new.id; END;
-- Titles to search again because their download failed.
CREATE TABLE IF NOT EXISTS failed_searches(media INTEGER PRIMARY KEY);
-- Seeding goals of each indexer, given to the torrent client.
-- Tags of an indexer in one library. It then only serves titles with one of them.
CREATE TABLE IF NOT EXISTS source_tags(target INTEGER,source TEXT,tags TEXT NOT NULL,PRIMARY KEY(target,source)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS source_tags_removed AFTER DELETE ON providers BEGIN DELETE FROM source_tags WHERE source=old.name; END;
-- Settings of indexers that have a type of their own. An indexer without a row is a plain feed.
CREATE TABLE IF NOT EXISTS indexer_settings(source TEXT PRIMARY KEY,kind TEXT NOT NULL,tv INTEGER NOT NULL,body TEXT NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS indexer_settings_removed AFTER DELETE ON providers BEGIN DELETE FROM indexer_settings WHERE source=old.name; END;
CREATE TABLE IF NOT EXISTS indexer_recent(source TEXT PRIMARY KEY,stamp INTEGER NOT NULL,url TEXT NOT NULL,guid TEXT NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS indexer_recent_removed AFTER DELETE ON providers BEGIN DELETE FROM indexer_recent WHERE source=old.name; END;
CREATE TABLE IF NOT EXISTS seed_goals(source TEXT PRIMARY KEY,ratio REAL,minutes INTEGER);
CREATE TRIGGER IF NOT EXISTS seed_goals_removed AFTER DELETE ON providers BEGIN DELETE FROM seed_goals WHERE source=old.name; END;
CREATE TABLE IF NOT EXISTS job_hash(job INTEGER PRIMARY KEY,hash TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_job_hash AFTER DELETE ON jobs BEGIN DELETE FROM job_hash WHERE job=old.id; END;
-- Indexers beyond those of Radarr and Sonarr, with their settings, and the definition files the person imported.
CREATE TABLE IF NOT EXISTS indexer_definitions(id TEXT PRIMARY KEY,name TEXT NOT NULL,body TEXT NOT NULL,about TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS indexer_setup(source TEXT PRIMARY KEY,kind TEXT NOT NULL,settings TEXT NOT NULL);
-- What a tracker asks of those who download a release, and the cookies of signed-in trackers.
CREATE TABLE IF NOT EXISTS release_goals(url TEXT PRIMARY KEY,ratio REAL,minutes INTEGER,seen INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS indexer_sessions(source TEXT PRIMARY KEY,cookies TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS indexer_setup_removed AFTER DELETE ON providers BEGIN
 DELETE FROM indexer_setup WHERE source=old.name;
 DELETE FROM indexer_sessions WHERE source=old.name;
END;
CREATE TABLE IF NOT EXISTS job_protocol(job INTEGER PRIMARY KEY,protocol TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_job_protocol AFTER DELETE ON jobs BEGIN DELETE FROM job_protocol WHERE job=old.id; END;
-- The languages a person said a release has, when they differ from what its name says.
CREATE TABLE IF NOT EXISTS job_languages(job INTEGER PRIMARY KEY,body TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_job_languages AFTER DELETE ON jobs BEGIN DELETE FROM job_languages WHERE job=old.id; END;
CREATE TRIGGER IF NOT EXISTS forget_job_metadata AFTER DELETE ON jobs BEGIN
 DELETE FROM job_dates WHERE job=old.id;
 DELETE FROM job_quality WHERE job=old.id;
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
-- When a season is older than this many days, an indexer's single episodes don't answer a search for all of it.
CREATE TABLE IF NOT EXISTS season_only(source INTEGER PRIMARY KEY,days INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS season_only_removed BEFORE DELETE ON providers BEGIN
 DELETE FROM season_only WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
END;
-- How many episodes an indexer may be asked for one by one in a day, after searches for their seasons, and those it was.
CREATE TABLE IF NOT EXISTS episode_limits(source INTEGER PRIMARY KEY,most INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS episode_searches(source INTEGER NOT NULL,stamp INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS episode_searches_recent ON episode_searches(source,stamp);
CREATE TRIGGER IF NOT EXISTS episode_limits_removed BEFORE DELETE ON providers BEGIN
 DELETE FROM episode_limits WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
 DELETE FROM episode_searches WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
END;
-- How many queries and grabs an indexer allows in so many seconds, where zero is no limit, and those it had.
CREATE TABLE IF NOT EXISTS indexer_limits(source INTEGER PRIMARY KEY,queries INTEGER NOT NULL,grabs INTEGER NOT NULL,span INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS indexer_uses(source INTEGER NOT NULL,grab INTEGER NOT NULL,stamp INTEGER NOT NULL,times INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS indexer_uses_recent ON indexer_uses(source,grab,stamp);
CREATE TRIGGER IF NOT EXISTS indexer_limits_removed BEFORE DELETE ON providers BEGIN
 DELETE FROM indexer_limits WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
 DELETE FROM indexer_uses WHERE source=(SELECT id FROM api_ids WHERE domain='indexer' AND label=old.name);
END;
DROP VIEW IF EXISTS indexer_usage;
CREATE VIEW indexer_usage AS
 SELECT a.id AS source,p.name,coalesce(l.queries,0) AS queries,coalesce(l.grabs,0) AS grabs,coalesce(l.span,86400) AS span,
 (SELECT coalesce(sum(u.times),0) FROM indexer_uses u WHERE u.source=a.id AND u.grab=0 AND u.stamp>unixepoch()-coalesce(l.span,86400)) AS asked,
 (SELECT coalesce(sum(u.times),0) FROM indexer_uses u WHERE u.source=a.id AND u.grab=1 AND u.stamp>unixepoch()-coalesce(l.span,86400)) AS grabbed
 FROM providers p JOIN api_ids a ON a.domain='indexer' AND a.label=p.name LEFT JOIN indexer_limits l ON l.source=a.id;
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
CREATE TABLE IF NOT EXISTS list_availability(list INTEGER PRIMARY KEY,minimum TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_list_availability AFTER DELETE ON import_lists BEGIN DELETE FROM list_availability WHERE list=old.id; END;
-- Import lists. `import_lists` holds only monitored film collections.
CREATE TABLE IF NOT EXISTS lists(id INTEGER PRIMARY KEY,app TEXT NOT NULL,name TEXT NOT NULL,kind TEXT NOT NULL,settings TEXT NOT NULL DEFAULT '{}',options TEXT NOT NULL DEFAULT '{}',tags TEXT NOT NULL DEFAULT '[]',
 synced INTEGER,removed INTEGER NOT NULL DEFAULT 0,level INTEGER NOT NULL DEFAULT 0,failed INTEGER,paused INTEGER);
CREATE TABLE IF NOT EXISTS list_titles(list INTEGER NOT NULL,tmdb INTEGER NOT NULL,PRIMARY KEY(list,tmdb)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS lists_of_title ON list_titles(tmdb,list);
CREATE TRIGGER IF NOT EXISTS forget_list_titles AFTER DELETE ON lists BEGIN DELETE FROM list_titles WHERE list=old.id; END;
-- MyAnimeList's terms may not allow a server to keep its lists, so they are no longer supported. Without one of
-- its lists, cleaning would take titles for unlisted. The person has to switch it on again.
INSERT INTO events(note) SELECT 'Removed the import list '||name||', because MyAnimeList is no longer supported. Cleaning of series is switched off.' FROM lists WHERE kind='MyAnimeListImport';
UPDATE list_policy SET mode='disabled' WHERE kind='series' AND EXISTS(SELECT 1 FROM lists WHERE kind='MyAnimeListImport');
DELETE FROM lists WHERE kind='MyAnimeListImport';
-- Titles that a list or collection wants added, oldest first.
CREATE TABLE IF NOT EXISTS list_waiting(kind TEXT NOT NULL,tmdb INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(kind,tmdb));
-- TMDB IDs found for what lists call a title.
CREATE TABLE IF NOT EXISTS list_ids(kind TEXT,source TEXT,id TEXT,tmdb INTEGER NOT NULL,PRIMARY KEY(kind,source,id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS list_movie_catalog(tmdb INTEGER PRIMARY KEY,title TEXT NOT NULL,air TEXT,summary TEXT,poster TEXT);
CREATE INDEX IF NOT EXISTS collection_by_id ON metadata(json_extract(body,'$.collection.id')) WHERE kind='movie';

CREATE TABLE IF NOT EXISTS naming_formats(name TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS format_renamed AFTER UPDATE OF name ON formats BEGIN
 UPDATE naming_formats SET name=new.name WHERE name=old.name;
END;
CREATE TRIGGER IF NOT EXISTS format_removed AFTER DELETE ON formats BEGIN
 DELETE FROM naming_formats WHERE name=old.name;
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
-- One row for each title that is still expected.
CREATE VIEW IF NOT EXISTS combined_queue AS
 SELECT j.id,j.title,j.state,g.media_id,NULL AS ready,NULL AS delayed_bytes FROM jobs j JOIN job_media g ON g.job=j.id WHERE j.state IN ('Queued','Awaiting import') AND g.done=0
 UNION ALL SELECT -h.id,json_extract(d.body,'$.title'),'Delayed',t.value,d.ready,coalesce(json_extract(d.body,'$.bytes'),0) FROM deferred d JOIN deferred_handles h ON h.url=d.url JOIN json_each(coalesce(json_extract(d.body,'$.mids'),json_array(d.mid))) t;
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
-- What TMDB says about collections of library films. It expires as other metadata does.
CREATE TABLE IF NOT EXISTS collection_info(tmdb INTEGER PRIMARY KEY,name TEXT,overview TEXT,poster TEXT,backdrop TEXT,fetched INTEGER,due INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS collection_films(collection INTEGER NOT NULL,tmdb INTEGER NOT NULL,title TEXT NOT NULL,air TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(collection,tmdb)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS expire_collection AFTER DELETE ON collection_info BEGIN DELETE FROM collection_films WHERE collection=old.tmdb; END;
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
CREATE TRIGGER IF NOT EXISTS expire_credits AFTER DELETE ON tmdb_fetched WHEN old.kind='movie' BEGIN
 DELETE FROM credits WHERE tmdb=old.tmdb;
END;
CREATE TRIGGER IF NOT EXISTS expire_film_dates AFTER DELETE ON tmdb_fetched WHEN old.kind='movie' BEGIN
 UPDATE films SET cinema=NULL,digital=NULL,physical=NULL WHERE media_id IN (SELECT media_id FROM details WHERE provider='tmdb' AND series IS NULL AND external_id=old.tmdb);
END;
CREATE TRIGGER IF NOT EXISTS expire_episode_runtime AFTER DELETE ON tmdb_fetched WHEN old.kind='series' BEGIN
 DELETE FROM episode_runtime WHERE media_id IN (SELECT media_id FROM details WHERE series=(SELECT series FROM shows WHERE tmdb=old.tmdb));
END;
CREATE TRIGGER IF NOT EXISTS expire_episode_extra AFTER DELETE ON tmdb_fetched WHEN old.kind='series' BEGIN
 DELETE FROM episode_extra WHERE media_id IN (SELECT media_id FROM details WHERE series=(SELECT series FROM shows WHERE tmdb=old.tmdb));
END;
CREATE TRIGGER IF NOT EXISTS forget_list_fetch AFTER DELETE ON list_movie_catalog BEGIN
 DELETE FROM list_fetched WHERE tmdb=old.tmdb;
END;
-- What else TMDB's lists say about the films in the catalogue, and which films TMDB recommends beside one of the
-- library. Both expire as other metadata does. A film that no list names then leaves the catalogue, too.
CREATE TABLE IF NOT EXISTS list_facts(tmdb INTEGER PRIMARY KEY,body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS recommended(film INTEGER NOT NULL,tmdb INTEGER NOT NULL,PRIMARY KEY(film,tmdb)) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS expire_list_facts AFTER DELETE ON list_fetched BEGIN
 DELETE FROM list_facts WHERE tmdb=old.tmdb;
 DELETE FROM list_movie_catalog WHERE tmdb=old.tmdb AND NOT EXISTS(SELECT 1 FROM list_titles WHERE tmdb=old.tmdb);
END;
CREATE TRIGGER IF NOT EXISTS expire_recommended AFTER DELETE ON tmdb_fetched WHEN old.kind='movie' BEGIN
 DELETE FROM recommended WHERE film=old.tmdb;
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
-- What each download client said about itself, for the health checks.
CREATE TABLE IF NOT EXISTS client_facts(client TEXT PRIMARY KEY,settings TEXT NOT NULL,looked INTEGER NOT NULL,body TEXT NOT NULL) WITHOUT ROWID;
-- When an indexer that is left alone first failed.
CREATE TABLE IF NOT EXISTS indexer_trouble(source TEXT PRIMARY KEY,since INTEGER NOT NULL) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS trouble_began AFTER UPDATE OF fail_streak ON indexer_policy WHEN new.fail_streak>0 BEGIN INSERT OR IGNORE INTO indexer_trouble VALUES(new.source,unixepoch()); END;
CREATE TRIGGER IF NOT EXISTS trouble_over AFTER UPDATE OF fail_streak ON indexer_policy WHEN new.fail_streak=0 BEGIN DELETE FROM indexer_trouble WHERE source=new.source; END;
CREATE TRIGGER IF NOT EXISTS trouble_removed AFTER DELETE ON providers BEGIN DELETE FROM indexer_trouble WHERE source=old.name; END;
-- What writes files for media players, as the applications offer it.
CREATE TABLE IF NOT EXISTS writers(id INTEGER PRIMARY KEY AUTOINCREMENT,app TEXT NOT NULL,kind TEXT NOT NULL,name TEXT NOT NULL,enabled INTEGER NOT NULL DEFAULT 0,settings TEXT NOT NULL DEFAULT '{}',tags TEXT NOT NULL DEFAULT '[]');
WITH offered(app,kind,name) AS (VALUES
 ('radarr','XbmcMetadata','Kodi (XBMC) / Emby'),('radarr','MediaBrowserMetadata','Emby (Legacy)'),('radarr','RoksboxMetadata','Roksbox'),('radarr','WdtvMetadata','WDTV'),
 ('sonarr','XbmcMetadata','Kodi (XBMC) / Emby'),('sonarr','PlexMetadata','Plex'),('sonarr','RoksboxMetadata','Roksbox'),('sonarr','WdtvMetadata','WDTV'))
INSERT INTO writers(app,kind,name) SELECT app,kind,name FROM offered o WHERE NOT EXISTS(SELECT 1 FROM writers w WHERE w.app=o.app AND w.kind=o.kind);
-- Titles whose files need another look, and the files that were written. The title is a film's ID or the name of a series.
CREATE TABLE IF NOT EXISTS to_write(app TEXT NOT NULL,title TEXT NOT NULL,due INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(app,title)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS written(writer INTEGER NOT NULL,title TEXT NOT NULL,what TEXT NOT NULL,mid INTEGER NOT NULL,path TEXT NOT NULL,hash TEXT NOT NULL,image INTEGER NOT NULL,stamp INTEGER NOT NULL,PRIMARY KEY(writer,title,what,mid)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS written_paths ON written(path);
CREATE VIEW IF NOT EXISTS titles_to_write AS SELECT m.id mid,m.path,CASE m.kind WHEN 'movie' THEN 'radarr' ELSE 'sonarr' END app,CASE m.kind WHEN 'movie' THEN CAST(m.id AS TEXT) ELSE d.series END title
 FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE EXISTS(SELECT 1 FROM writers w WHERE w.enabled=1 AND w.app=CASE m.kind WHEN 'movie' THEN 'radarr' ELSE 'sonarr' END);
CREATE TRIGGER IF NOT EXISTS write_moved AFTER UPDATE OF path,tags ON media WHEN old.path IS NOT new.path OR old.tags IS NOT new.tags BEGIN
 INSERT OR REPLACE INTO to_write(app,title) SELECT app,title FROM titles_to_write WHERE mid=new.id AND title IS NOT NULL; END;
CREATE TRIGGER IF NOT EXISTS write_new AFTER INSERT ON media WHEN new.path IS NOT NULL BEGIN
 INSERT OR REPLACE INTO to_write(app,title) SELECT app,title FROM titles_to_write WHERE mid=new.id AND title IS NOT NULL; END;
CREATE TRIGGER IF NOT EXISTS write_probed AFTER INSERT ON media_info BEGIN
 INSERT OR REPLACE INTO to_write(app,title) SELECT app,title FROM titles_to_write WHERE mid IN (SELECT id FROM media WHERE path=new.path) AND title IS NOT NULL; END;
CREATE TRIGGER IF NOT EXISTS write_refreshed AFTER INSERT ON tmdb_fetched BEGIN
 INSERT OR REPLACE INTO to_write(app,title) SELECT DISTINCT app,title FROM titles_to_write WHERE path IS NOT NULL AND mid IN (
  SELECT media_id FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb UNION ALL SELECT media_id FROM details WHERE new.kind='series' AND series=(SELECT series FROM shows WHERE tmdb=new.tmdb)); END;
CREATE TRIGGER IF NOT EXISTS write_again AFTER UPDATE OF fetched ON tmdb_fetched BEGIN
 INSERT OR REPLACE INTO to_write(app,title) SELECT DISTINCT app,title FROM titles_to_write WHERE path IS NOT NULL AND mid IN (
  SELECT media_id FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb UNION ALL SELECT media_id FROM details WHERE new.kind='series' AND series=(SELECT series FROM shows WHERE tmdb=new.tmdb)); END;
-- What changed while somebody listens to live updates. `live_on` has a row only then, so it costs nothing otherwise.
CREATE TABLE IF NOT EXISTS live_on(id INTEGER PRIMARY KEY CHECK(id=1));
CREATE TABLE IF NOT EXISTS live(id INTEGER PRIMARY KEY,what TEXT NOT NULL,item INTEGER NOT NULL,action TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS live_film_added AFTER INSERT ON media WHEN EXISTS(SELECT 1 FROM live_on) AND new.kind='movie' BEGIN
 INSERT INTO live(what,item,action) SELECT 'movie',new.id,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_film_edited AFTER UPDATE OF title,path,quality,target,monitored,tags,air ON media WHEN EXISTS(SELECT 1 FROM live_on) AND new.kind='movie' AND (old.title,old.path,old.quality,old.target,old.monitored,old.tags,old.air) IS NOT (new.title,new.path,new.quality,new.target,new.monitored,new.tags,new.air) BEGIN
 INSERT INTO live(what,item,action) SELECT 'movie',new.id,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_film_file AFTER UPDATE OF path ON media WHEN EXISTS(SELECT 1 FROM live_on) AND new.kind='movie' AND old.path IS NOT new.path BEGIN
 INSERT INTO live(what,item,action) SELECT 'moviefile',new.id,iif(new.path IS NULL,'deleted','updated');
 INSERT INTO live(what,item,action) SELECT 'moviestate',new.id,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_film_removed AFTER DELETE ON media WHEN EXISTS(SELECT 1 FROM live_on) AND old.kind='movie' BEGIN
 INSERT INTO live(what,item,action) SELECT 'movie',old.id,'deleted';
END;
CREATE TRIGGER IF NOT EXISTS live_film_dates AFTER UPDATE ON films WHEN EXISTS(SELECT 1 FROM live_on) AND (old.minimum,old.cinema,old.digital,old.physical,old.folder) IS NOT (new.minimum,new.cinema,new.digital,new.physical,new.folder) BEGIN
 INSERT INTO live(what,item,action) SELECT 'movie',new.media_id,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_episode_edited AFTER UPDATE OF monitored,target,tags ON media WHEN EXISTS(SELECT 1 FROM live_on) AND new.kind='episode' AND (old.monitored,old.target,old.tags) IS NOT (new.monitored,new.target,new.tags) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',a.id,'updated' FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series WHERE d.media_id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS live_episode_file AFTER UPDATE OF path ON media WHEN EXISTS(SELECT 1 FROM live_on) AND new.kind='episode' AND old.path IS NOT new.path BEGIN
 INSERT INTO live(what,item,action) SELECT 'episodefile',iif(new.path IS NULL,old.id,(SELECT min(id) FROM media WHERE path=new.path)),iif(new.path IS NULL,'deleted','updated');
 INSERT INTO live(what,item,action) SELECT 'episodestate',new.id,'updated';
 INSERT INTO live(what,item,action) SELECT 'series',a.id,'updated' FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series WHERE d.media_id=new.id;
END;
CREATE TRIGGER IF NOT EXISTS live_series_removed AFTER DELETE ON api_ids WHEN EXISTS(SELECT 1 FROM live_on) AND old.domain='series' BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',old.id,'deleted';
END;
CREATE TRIGGER IF NOT EXISTS live_series_edited AFTER UPDATE ON series_choices WHEN EXISTS(SELECT 1 FROM live_on) AND (old.monitored,old.follow) IS NOT (new.monitored,new.follow) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_type_set AFTER INSERT ON series_types WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_type_changed AFTER UPDATE ON series_types WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_language_set AFTER INSERT ON series_languages WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_language_changed AFTER UPDATE OF language ON series_languages WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_season_set AFTER INSERT ON season_policy WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_season_changed AFTER UPDATE ON season_policy WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_folder_set AFTER INSERT ON series_folders WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_folder_changed AFTER UPDATE ON series_folders WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_profile_set AFTER INSERT ON series_quality WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_series_profile_changed AFTER UPDATE ON series_quality WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'series',id,'updated' FROM api_ids WHERE domain='series' AND label=new.series COLLATE NOCASE;
END;
CREATE TRIGGER IF NOT EXISTS live_fetched AFTER INSERT ON tmdb_fetched WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'movie',media_id,'updated' FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb;
 INSERT INTO live(what,item,action) SELECT 'series',a.id,'updated' FROM shows s JOIN api_ids a ON a.domain='series' AND a.label=s.series COLLATE NOCASE WHERE new.kind='series' AND s.tmdb=new.tmdb;
END;
CREATE TRIGGER IF NOT EXISTS live_fetched_again AFTER UPDATE OF fetched ON tmdb_fetched WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'movie',media_id,'updated' FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb;
 INSERT INTO live(what,item,action) SELECT 'series',a.id,'updated' FROM shows s JOIN api_ids a ON a.domain='series' AND a.label=s.series COLLATE NOCASE WHERE new.kind='series' AND s.tmdb=new.tmdb;
END;
CREATE TRIGGER IF NOT EXISTS live_collection_set AFTER INSERT ON collection_choices WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'collection',new.tmdb,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_collection_followed_set AFTER INSERT ON import_lists WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'collection',new.remote,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_collection_changed AFTER UPDATE ON collection_choices WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'collection',new.tmdb,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_collection_followed_changed AFTER UPDATE ON import_lists WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'collection',new.remote,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_collection_left AFTER DELETE ON import_lists WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'collection',old.remote,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_sent AFTER INSERT ON transfers WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT CASE m.kind WHEN 'movie' THEN 'moviestate' ELSE 'episodestate' END,m.id,'updated' FROM job_media g JOIN media m ON m.id=g.media_id WHERE g.job=new.job;
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_transfer AFTER UPDATE ON transfers WHEN EXISTS(SELECT 1 FROM live_on) AND (old.client,old.remote,old.status,old.progress) IS NOT (new.client,new.remote,new.status,new.progress) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_transfer_state AFTER UPDATE ON transfer_state WHEN EXISTS(SELECT 1 FROM live_on) AND (old.message,old.eta) IS NOT (new.message,new.eta) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_job_added AFTER INSERT ON jobs WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_job_changed AFTER UPDATE OF state ON jobs WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_job_removed AFTER DELETE ON jobs WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_job_noted AFTER INSERT ON import_notes WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_delayed AFTER INSERT ON deferred WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_released AFTER DELETE ON deferred WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'queue',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_command_added AFTER INSERT ON commands WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'command',new.id,'updated';
END;
CREATE TRIGGER IF NOT EXISTS live_command_changed AFTER UPDATE OF status,message ON commands WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'command',new.id,'updated';
 INSERT INTO live(what,item,action) SELECT 'task',0,'sync' WHERE old.status='started';
 INSERT INTO live(what,item,action) SELECT 'commands',0,'sync' WHERE new.name='MessagingCleanup' AND new.status='completed';
END;
CREATE TRIGGER IF NOT EXISTS live_tag_added AFTER INSERT ON api_ids WHEN EXISTS(SELECT 1 FROM live_on) AND new.domain='tag' BEGIN
 INSERT INTO live(what,item,action) SELECT 'tag',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_tag_changed AFTER UPDATE ON api_ids WHEN EXISTS(SELECT 1 FROM live_on) AND new.domain='tag' BEGIN
 INSERT INTO live(what,item,action) SELECT 'tag',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_tag_removed AFTER DELETE ON api_ids WHEN EXISTS(SELECT 1 FROM live_on) AND old.domain='tag' BEGIN
 INSERT INTO live(what,item,action) SELECT 'tag',0,'sync';
END;
-- Titles that TMDB has removed.
CREATE TABLE IF NOT EXISTS gone_titles(kind TEXT NOT NULL,tmdb INTEGER NOT NULL,PRIMARY KEY(kind,tmdb)) WITHOUT ROWID;
-- What was read from each file's name and details, for the lists. `subjects.rs` fills it in; whatever it was read
-- from drops the row when it changes.
CREATE TABLE IF NOT EXISTS file_subjects(media_id INTEGER PRIMARY KEY,path TEXT NOT NULL,quality INTEGER NOT NULL,stamp TEXT NOT NULL,body TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS file_subjects_path ON file_subjects(path);
CREATE TRIGGER IF NOT EXISTS subjects_media_update AFTER UPDATE OF title,path,quality,kind ON media WHEN (old.title,old.path,old.quality,old.kind) IS NOT (new.title,new.path,new.quality,new.kind)
BEGIN DELETE FROM file_subjects WHERE media_id=old.id; END;
CREATE TRIGGER IF NOT EXISTS subjects_media_delete AFTER DELETE ON media BEGIN DELETE FROM file_subjects WHERE media_id=old.id; END;
-- An episode's languages are partly read from the names of its season's episodes.
CREATE TRIGGER IF NOT EXISTS subjects_details_insert AFTER INSERT ON details
BEGIN DELETE FROM file_subjects WHERE media_id=new.media_id OR media_id IN(SELECT media_id FROM details WHERE series=new.series AND season=new.season); END;
CREATE TRIGGER IF NOT EXISTS subjects_details_update AFTER UPDATE OF media_id,provider,external_id,series,season,episode,subtitle ON details
WHEN (old.media_id,old.provider,old.external_id,old.series,old.season,old.episode,old.subtitle) IS NOT (new.media_id,new.provider,new.external_id,new.series,new.season,new.episode,new.subtitle)
BEGIN DELETE FROM file_subjects WHERE media_id IN(old.media_id,new.media_id) OR media_id IN(SELECT media_id FROM details WHERE series=old.series AND season=old.season OR series=new.series AND season=new.season); END;
CREATE TRIGGER IF NOT EXISTS subjects_details_delete AFTER DELETE ON details
BEGIN DELETE FROM file_subjects WHERE media_id=old.media_id OR media_id IN(SELECT media_id FROM details WHERE series=old.series AND season=old.season); END;
CREATE TRIGGER IF NOT EXISTS subjects_shows_insert AFTER INSERT ON shows
BEGIN DELETE FROM file_subjects WHERE media_id IN(SELECT media_id FROM details WHERE series=new.series COLLATE NOCASE); END;
CREATE TRIGGER IF NOT EXISTS subjects_shows_update AFTER UPDATE OF tmdb,series ON shows WHEN (old.tmdb,old.series) IS NOT (new.tmdb,new.series)
BEGIN DELETE FROM file_subjects WHERE media_id IN(SELECT media_id FROM details WHERE series=old.series COLLATE NOCASE OR series=new.series COLLATE NOCASE); END;
CREATE TRIGGER IF NOT EXISTS subjects_shows_delete AFTER DELETE ON shows
BEGIN DELETE FROM file_subjects WHERE media_id IN(SELECT media_id FROM details WHERE series=old.series COLLATE NOCASE); END;
-- Only the original language is read from TMDB's details.
CREATE TRIGGER IF NOT EXISTS subjects_metadata_insert AFTER INSERT ON metadata
BEGIN DELETE FROM file_subjects WHERE media_id IN(SELECT media_id FROM details WHERE new.kind='movie' AND series IS NULL AND external_id=new.tmdb
 UNION ALL SELECT d.media_id FROM shows s JOIN details d ON d.series=s.series COLLATE NOCASE WHERE new.kind='series' AND s.tmdb=new.tmdb); END;
CREATE TRIGGER IF NOT EXISTS subjects_metadata_update AFTER UPDATE OF kind,tmdb,body ON metadata
WHEN old.kind IS NOT new.kind OR old.tmdb IS NOT new.tmdb OR json_extract(old.body,'$.language') IS NOT json_extract(new.body,'$.language')
BEGIN DELETE FROM file_subjects WHERE media_id IN(SELECT media_id FROM details WHERE series IS NULL AND external_id IN(old.tmdb,new.tmdb)
 UNION ALL SELECT d.media_id FROM shows s JOIN details d ON d.series=s.series COLLATE NOCASE WHERE s.tmdb IN(old.tmdb,new.tmdb)); END;
CREATE TRIGGER IF NOT EXISTS subjects_metadata_delete AFTER DELETE ON metadata
BEGIN DELETE FROM file_subjects WHERE media_id IN(SELECT media_id FROM details WHERE old.kind='movie' AND series IS NULL AND external_id=old.tmdb
 UNION ALL SELECT d.media_id FROM shows s JOIN details d ON d.series=s.series COLLATE NOCASE WHERE old.kind='series' AND s.tmdb=old.tmdb); END;
CREATE TRIGGER IF NOT EXISTS subjects_attributes_insert AFTER INSERT ON file_attributes BEGIN DELETE FROM file_subjects WHERE path=new.path; END;
CREATE TRIGGER IF NOT EXISTS subjects_attributes_update AFTER UPDATE ON file_attributes BEGIN DELETE FROM file_subjects WHERE path IN(old.path,new.path); END;
CREATE TRIGGER IF NOT EXISTS subjects_attributes_delete AFTER DELETE ON file_attributes BEGIN DELETE FROM file_subjects WHERE path=old.path; END;
CREATE TRIGGER IF NOT EXISTS subjects_imported_insert AFTER INSERT ON imported BEGIN DELETE FROM file_subjects WHERE path=new.destination; END;
CREATE TRIGGER IF NOT EXISTS subjects_imported_update AFTER UPDATE ON imported BEGIN DELETE FROM file_subjects WHERE path IN(old.destination,new.destination); END;
CREATE TRIGGER IF NOT EXISTS subjects_imported_delete AFTER DELETE ON imported BEGIN DELETE FROM file_subjects WHERE path=old.destination; END;
CREATE TRIGGER IF NOT EXISTS subjects_probe_insert AFTER INSERT ON media_info BEGIN DELETE FROM file_subjects WHERE path=new.path; END;
CREATE TRIGGER IF NOT EXISTS subjects_probe_update AFTER UPDATE ON media_info BEGIN DELETE FROM file_subjects WHERE path IN(old.path,new.path); END;
CREATE TRIGGER IF NOT EXISTS subjects_probe_delete AFTER DELETE ON media_info BEGIN DELETE FROM file_subjects WHERE path=old.path; END;
CREATE TRIGGER IF NOT EXISTS subjects_option_insert AFTER INSERT ON options WHEN new.name='media_info' BEGIN DELETE FROM file_subjects; END;
CREATE TRIGGER IF NOT EXISTS subjects_option_update AFTER UPDATE ON options WHEN new.name='media_info' OR old.name='media_info' BEGIN DELETE FROM file_subjects; END;
CREATE TRIGGER IF NOT EXISTS subjects_option_delete AFTER DELETE ON options WHEN old.name='media_info' BEGIN DELETE FROM file_subjects; END;
-- Whether an item is named as the settings say is stored in media.naming_convention: 0 is standard and 1 is abnormal. `naming::settle`
-- works it out for the items listed here, and for everything when 0 is listed. That is so at each start, because
-- another version may make other names.
CREATE TABLE IF NOT EXISTS naming_due(mid INTEGER PRIMARY KEY);
INSERT OR IGNORE INTO naming_due VALUES(0);
CREATE TRIGGER IF NOT EXISTS naming_file_found AFTER INSERT ON media WHEN new.path IS NOT NULL BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT new.id AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_file_changed AFTER UPDATE OF title,path,quality,air,tags ON media WHEN (old.path IS NOT NULL OR new.path IS NOT NULL) AND (old.title,old.path,old.quality,old.air,old.tags) IS NOT (new.title,new.path,new.quality,new.air,new.tags) BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT new.id AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_linked AFTER INSERT ON details BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT new.media_id AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_relinked AFTER UPDATE OF provider,external_id,series,season,episode,subtitle ON details WHEN (old.provider,old.external_id,old.series,old.season,old.episode,old.subtitle) IS NOT (new.provider,new.external_id,new.series,new.season,new.episode,new.subtitle) BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT new.media_id AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=old.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_unlinked AFTER DELETE ON details WHEN old.series IS NOT NULL BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=old.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_described AFTER INSERT ON metadata BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT media_id AS m FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb) WHERE m IS NOT NULL AND m NOT IN naming_due;
 INSERT INTO naming_due SELECT m FROM (SELECT min(d.media_id) AS m FROM shows s JOIN details d ON d.series=s.series COLLATE NOCASE WHERE new.kind='series' AND s.tmdb=new.tmdb) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_refreshed AFTER UPDATE OF body ON metadata WHEN old.body<>new.body BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT media_id AS m FROM details WHERE new.kind='movie' AND provider='tmdb' AND series IS NULL AND external_id=new.tmdb) WHERE m IS NOT NULL AND m NOT IN naming_due;
 INSERT INTO naming_due SELECT m FROM (SELECT min(d.media_id) AS m FROM shows s JOIN details d ON d.series=s.series COLLATE NOCASE WHERE new.kind='series' AND s.tmdb=new.tmdb) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_show_added AFTER INSERT ON shows BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=new.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_show_changed AFTER UPDATE OF tmdb,series,premiered ON shows WHEN (old.tmdb,old.series,old.premiered) IS NOT (new.tmdb,new.series,new.premiered) BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=new.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_film_folder_set AFTER INSERT ON films WHEN new.folder IS NOT NULL BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT new.media_id AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_film_folder_changed AFTER UPDATE OF folder ON films WHEN old.folder IS NOT new.folder BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT new.media_id AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_series_folder_set AFTER INSERT ON series_folders BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=new.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_series_folder_changed AFTER UPDATE OF path,seasons ON series_folders WHEN (old.path,old.seasons) IS NOT (new.path,new.seasons) BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=new.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_series_folder_forgotten AFTER DELETE ON series_folders BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=old.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_series_type_set AFTER INSERT ON series_types BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=new.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_series_type_changed AFTER UPDATE OF type ON series_types WHEN (old.type) IS NOT (new.type) BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=new.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_series_type_forgotten AFTER DELETE ON series_types BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT min(media_id) AS m FROM details WHERE series=old.series COLLATE NOCASE) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_attributes_set AFTER INSERT ON file_attributes BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT id AS m FROM media WHERE path=new.path) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_attributes_changed AFTER UPDATE ON file_attributes BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT id AS m FROM media WHERE path=new.path) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_attributes_forgotten AFTER DELETE ON file_attributes BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT id AS m FROM media WHERE path=old.path) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_details_set AFTER INSERT ON media_info BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT id AS m FROM media WHERE path=new.path) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_details_changed AFTER UPDATE ON media_info BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT id AS m FROM media WHERE path=new.path) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_details_forgotten AFTER DELETE ON media_info BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT id AS m FROM media WHERE path=old.path) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_option_set AFTER INSERT ON options WHEN new.name IN ('movie_template','episode_template','daily_template','anime_template','movie_folder','series_folder','season_folder','specials_folder','movie_replace','movie_colon','episode_replace','episode_colon','episode_colon_text','multi_style','rating_country','media_info') BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_option_changed AFTER UPDATE ON options WHEN old.value<>new.value AND new.name IN ('movie_template','episode_template','daily_template','anime_template','movie_folder','series_folder','season_folder','specials_folder','movie_replace','movie_colon','episode_replace','episode_colon','episode_colon_text','multi_style','rating_country','media_info') BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_option_forgotten AFTER DELETE ON options WHEN old.name IN ('movie_template','episode_template','daily_template','anime_template','movie_folder','series_folder','season_folder','specials_folder','movie_replace','movie_colon','episode_replace','episode_colon','episode_colon_text','multi_style','rating_country','media_info') BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_quality_renamed AFTER UPDATE OF title ON quality_limits WHEN old.title<>new.title BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_format_chosen AFTER INSERT ON naming_formats BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_format_renamed AFTER UPDATE ON naming_formats BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_format_dropped AFTER DELETE ON naming_formats BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_format_changed AFTER UPDATE OF tags,expression,mode ON formats WHEN new.name IN naming_formats BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_condition_added AFTER INSERT ON format_conditions WHEN new.format IN naming_formats BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS naming_condition_removed AFTER DELETE ON format_conditions WHEN old.format IN naming_formats BEGIN
 INSERT INTO naming_due SELECT m FROM (SELECT 0 AS m) WHERE m IS NOT NULL AND m NOT IN naming_due;
END;
CREATE TRIGGER IF NOT EXISTS live_naming AFTER UPDATE OF naming_convention ON media WHEN EXISTS(SELECT 1 FROM live_on) AND old.naming_convention<>new.naming_convention BEGIN
 INSERT INTO live(what,item,action) SELECT 'naming',0,'sync' WHERE NOT EXISTS(SELECT 1 FROM live WHERE what='naming');
END;
-- Everyone with an account. The view `accounts` says what each may do. An account from a media server has an empty verifier,
-- unless it also has a password at Slayarr.
CREATE TABLE IF NOT EXISTS people(
 id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL UNIQUE COLLATE NOCASE,salt BLOB NOT NULL,verifier BLOB NOT NULL,
 auto INTEGER NOT NULL DEFAULT 0,enabled INTEGER NOT NULL DEFAULT 1);
-- What was asked for. Person 0 is an administrator without an account. `item` is the library's own number: a film, or a series in api_ids.
-- `parts` holds the seasons of a new title. `state` is pending, working while it is carried out, approved, resolved or declined.
CREATE TABLE IF NOT EXISTS requests(
 id INTEGER PRIMARY KEY AUTOINCREMENT,person INTEGER NOT NULL,action TEXT NOT NULL,kind TEXT NOT NULL,tmdb INTEGER,item INTEGER,
 title TEXT NOT NULL,year TEXT NOT NULL,poster TEXT,parts TEXT NOT NULL DEFAULT '[]',season INTEGER,episode INTEGER,
 problem TEXT NOT NULL DEFAULT '',note TEXT NOT NULL DEFAULT '',profile INTEGER,
 state TEXT NOT NULL DEFAULT 'pending',reply TEXT NOT NULL DEFAULT '',created INTEGER NOT NULL DEFAULT (unixepoch()));
CREATE INDEX IF NOT EXISTS requests_by_person ON requests(person,id);
CREATE INDEX IF NOT EXISTS requests_open ON requests(state,id);
CREATE TRIGGER IF NOT EXISTS forget_person AFTER DELETE ON people BEGIN
 DELETE FROM requests WHERE person=old.id;
 DELETE FROM sessions WHERE owner='person:'||old.id;
END;
-- The media servers whose people may sign in here: one Jellyfin, one Plex, or both. `key` is the API key, or the token of
-- the owner at Plex. `newcomers` lets everyone there in, and `inherit` makes its administrators those of Slayarr.
CREATE TABLE IF NOT EXISTS media_server(kind TEXT PRIMARY KEY CHECK(kind IN ('jellyfin','plex')),server TEXT NOT NULL UNIQUE,name TEXT NOT NULL,address TEXT NOT NULL,key TEXT NOT NULL,
 owner TEXT NOT NULL,newcomers INTEGER NOT NULL DEFAULT 1,inherit INTEGER NOT NULL DEFAULT 1);
-- Who an account is on each server, and what that server last said about them.
CREATE TABLE IF NOT EXISTS account_links(person INTEGER NOT NULL,server TEXT NOT NULL,subject TEXT NOT NULL,admin INTEGER NOT NULL,present INTEGER NOT NULL DEFAULT 1,PRIMARY KEY(person,server),UNIQUE(server,subject));
-- What the administrator decided about an account. Without a row, the media servers decide.
CREATE TABLE IF NOT EXISTS account_roles(person INTEGER PRIMARY KEY,admin INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_account AFTER DELETE ON people BEGIN
 DELETE FROM account_links WHERE person=old.id;
 DELETE FROM account_roles WHERE person=old.id;
END;
-- `own` is a password at Slayarr, `here` a link with a connected server, `present` whether one of those lets the person in,
-- and `able` whether the account can sign in at all.
CREATE VIEW IF NOT EXISTS accounts AS
SELECT p.id,p.name,p.auto,p.enabled,length(p.verifier)=32 AS own,s.person IS NOT NULL AS here,coalesce(s.present,0) AS present,r.admin AS role,
 coalesce(r.admin,s.admin,0) AS admin,
 p.enabled=1 AND (length(p.verifier)=32 OR coalesce(s.present,0)=1) AS able
FROM people p LEFT JOIN (SELECT l.person,max(l.present=1) AS present,max(m.inherit=1 AND l.present=1 AND l.admin=1) AS admin FROM account_links l JOIN media_server m ON m.server=l.server GROUP BY l.person) s ON s.person=p.id
 LEFT JOIN account_roles r ON r.person=p.id;
-- More about people: the tags that titles get when they ask for them, and their ID at Jellyfin or a server like it.
CREATE TABLE IF NOT EXISTS person_details(person INTEGER PRIMARY KEY,tags TEXT NOT NULL DEFAULT '[]',jellyfin TEXT UNIQUE);
CREATE TRIGGER IF NOT EXISTS forget_person_details AFTER DELETE ON people BEGIN
 DELETE FROM person_details WHERE person=old.id;
END;
-- What the administrator allows one person, where it differs from the request settings: movies and seasons in the days that
-- count, and lookups at TMDB in an hour. 0 is no limit.
CREATE TABLE IF NOT EXISTS person_limits(person INTEGER PRIMARY KEY,movies INTEGER,seasons INTEGER,lookups INTEGER);
CREATE TRIGGER IF NOT EXISTS forget_person_limits AFTER DELETE ON people BEGIN
 DELETE FROM person_limits WHERE person=old.id;
END;
-- The plot of a requested title. It leaves with its request, after 180 days at the latest.
CREATE TABLE IF NOT EXISTS request_texts(request INTEGER PRIMARY KEY,summary TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS forget_request_text AFTER DELETE ON requests BEGIN
 DELETE FROM request_texts WHERE request=old.id;
END;
-- When a requested title that is not in the library yet comes out: in cinemas or on television, and to buy or to stream.
CREATE TABLE IF NOT EXISTS request_days(request INTEGER PRIMARY KEY,first TEXT,home TEXT);
CREATE TRIGGER IF NOT EXISTS forget_request_days AFTER DELETE ON requests BEGIN
 DELETE FROM request_days WHERE request=old.id;
END;
CREATE TRIGGER IF NOT EXISTS forget_requested_film AFTER DELETE ON media WHEN old.kind='movie' BEGIN
 DELETE FROM requests WHERE kind='movie' AND item=old.id;
END;
CREATE TRIGGER IF NOT EXISTS forget_requested_series AFTER DELETE ON api_ids WHEN old.domain='series' BEGIN
 DELETE FROM requests WHERE kind='series' AND item=old.id;
END;
CREATE TRIGGER IF NOT EXISTS live_request_added AFTER INSERT ON requests WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'request',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_request_edited AFTER UPDATE OF state ON requests WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'request',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_request_removed AFTER DELETE ON requests WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'request',0,'sync';
END;
-- What the bell in the header shows. `topic` tells problems apart, and `gone` hides one that is still there.
CREATE TABLE IF NOT EXISTS bell(id INTEGER PRIMARY KEY AUTOINCREMENT,event TEXT NOT NULL,title TEXT NOT NULL,message TEXT NOT NULL,link TEXT NOT NULL DEFAULT '',topic TEXT NOT NULL DEFAULT '',count INTEGER NOT NULL DEFAULT 1,seen INTEGER NOT NULL DEFAULT 0,gone INTEGER NOT NULL DEFAULT 0,created INTEGER NOT NULL DEFAULT (unixepoch()));
CREATE TRIGGER IF NOT EXISTS bell_film_removed AFTER DELETE ON media WHEN old.kind='movie' BEGIN
 UPDATE bell SET link='' WHERE link='Movie?q='||old.id;
END;
CREATE TRIGGER IF NOT EXISTS bell_series_removed AFTER DELETE ON api_ids WHEN old.domain='series' BEGIN
 UPDATE bell SET link='' WHERE link='Show?q='||old.id;
END;
CREATE TRIGGER IF NOT EXISTS live_bell_added AFTER INSERT ON bell WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'bell',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_bell_edited AFTER UPDATE ON bell WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'bell',0,'sync';
END;
CREATE TRIGGER IF NOT EXISTS live_bell_removed AFTER DELETE ON bell WHEN EXISTS(SELECT 1 FROM live_on) BEGIN
 INSERT INTO live(what,item,action) SELECT 'bell',0,'sync';
END;
-- The number of a deleted job is given to a later one, which must not find anything of the old one.
CREATE TRIGGER IF NOT EXISTS forget_job AFTER DELETE ON jobs BEGIN
 DELETE FROM automation_jobs WHERE job=old.id;
 DELETE FROM job_checks WHERE job=old.id;
 DELETE FROM job_history WHERE job=old.id;
 DELETE FROM release_data WHERE job=old.id;
 DELETE FROM transfers WHERE job=old.id;
END;
-- Versions without that trigger left such rows behind. What happened to files is kept.
DELETE FROM automation_jobs WHERE job NOT IN(SELECT id FROM jobs);
DELETE FROM job_checks WHERE job NOT IN(SELECT id FROM jobs);
DELETE FROM job_history WHERE job NOT IN(SELECT id FROM jobs) AND id NOT IN(SELECT id FROM file_history);
DELETE FROM release_data WHERE job NOT IN(SELECT id FROM jobs);
DELETE FROM transfers WHERE job NOT IN(SELECT id FROM jobs);
DROP TABLE temp.slayarr_upgrade;
PRAGMA user_version=9;
