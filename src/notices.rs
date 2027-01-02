//! What happened in the library, described once and handed to every connection that wants to know.
//! A notice is a JSON object, so that it can wait in the database until it is delivered.
use super::*;
use rusqlite::OptionalExtension;
use std::path::Path;

/// The date of a film's release at home, or the last possible one, as Radarr reports it.
const FILM: &str = "SELECT m.title,substr(m.air,1,4),m.tags,d.external_id,coalesce(d.summary,''),(SELECT coalesce(physical,date(cinema,'+90 days'),'9999-12-31') FROM film_release WHERE id=m.id) FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' WHERE m.id=?";

fn absolute(path: &Path) -> Result<String> {
    Ok(std::env::current_dir()?.join(path).to_string_lossy().into_owned())
}
fn language(meta: &Value) -> Value {
    meta["language"]
        .as_str()
        .and_then(languages::of_code)
        .map_or(Value::Null, languages::lang)
}
fn images(meta: &Value) -> Value {
    [("poster", "poster"), ("fanart", "backdrop")]
        .iter()
        .filter_map(|(kind, key)| Some((kind, meta[key].as_str()?)))
        .map(|(kind, path)| {
            let url = format!("https://image.tmdb.org/t/p/original{path}");
            json!({"coverType":kind,"url":url,"remoteUrl":url})
        })
        .collect()
}
fn add_metadata(row: &mut Value, meta: &Value) {
    row["genres"] = json!(meta["genres"].as_array().cloned().unwrap_or_default());
    row["images"] = images(meta);
    row["language"] = language(meta);
    row["rating"] = meta["vote"].clone();
    row["imdbId"] = json!(meta["imdb"].as_str().unwrap_or_default());
}
/// The root folder above the folder of a title.
fn root(db: &Connection, folder: Option<&Path>) -> Result<Option<String>> {
    folder.map(|f| absolute(&folders::root_of(db, Path::new("media"), f)?)).transpose()
}
pub fn film(db: &Connection, mid: i64) -> Result<Value> {
    let (title, year, own, tmdb, overview, released): (String, String, String, Option<i64>, String, String) = db
        .prepare_cached(FILM)?
        .query_row([mid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
    let plain = library::plain(&title);
    let plain = plain.trim();
    let (name, named) = folders::dated(plain);
    let year = if named.is_empty() { &year } else { named };
    let folder = folders::film(db, Path::new("media"), Some(mid), &title).ok();
    let root = root(db, folder.as_deref())?;
    let mut row = json!({"id":mid,"title":name,"year":year.parse::<i64>().unwrap_or(0),"tmdbId":tmdb.unwrap_or(0),"overview":overview,"releaseDate":released,"root":root,
        "path":folder.map(|f| absolute(&f)).transpose()?,"tags":labels(db, &own)?});
    let dates: Option<(Option<String>, Option<String>)> = db
        .prepare_cached("SELECT cinema,physical FROM film_release WHERE id=?")?
        .query_row([mid], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    (row["inCinemas"], row["physicalRelease"]) = dates.map(|(a, b)| (json!(a), json!(b))).unwrap_or_default();
    let meta = tmdb.map(|id| tmdb::cached(db, "movie", id)).transpose()?.unwrap_or_default();
    add_metadata(&mut row, &meta);
    Ok(row)
}
pub fn series(db: &Connection, name: &str) -> Result<Value> {
    let (id, name): (i64, String) = db
        .prepare_cached("SELECT id,label FROM api_ids WHERE domain='series' AND label=? COLLATE NOCASE")?
        .query_row([name], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let show: Option<(i64, String, String)> = db
        .prepare_cached("SELECT tmdb,premiered,summary FROM shows WHERE series=?")?
        .query_row([&name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let own = tags::store(tags_of_series(db, &name)?);
    let kind: Option<String> = db
        .prepare_cached("SELECT type FROM series_types WHERE series=?")?
        .query_row([&name], |r| r.get(0))
        .optional()?;
    let (tmdb, premiered, summary) = show.unwrap_or_default();
    let folder = folders::series(db, Path::new("media"), &name).ok();
    let root = root(db, folder.as_deref())?;
    let year = premiered.get(..4).and_then(|y| y.parse::<i64>().ok()).unwrap_or(0);
    let mut row = json!({"id":id,"title":name,"year":year,"tmdbId":tmdb,"overview":summary,"firstAired":premiered,"root":root,
        "path":folder.map(|f| absolute(&f)).transpose()?,"tags":labels(db, &own)?,"type":kind.unwrap_or_else(|| "standard".into())});
    let meta = if tmdb > 0 { tmdb::cached(db, "series", tmdb)? } else { Value::Null };
    add_metadata(&mut row, &meta);
    row["tvdbId"] = json!(meta["tvdb"].as_i64().unwrap_or(0));
    Ok(row)
}
fn episodes(db: &Connection, mids: &[i64]) -> Result<Vec<Value>> {
    let mut found = db.prepare_cached("SELECT json_object('id',m.id,'title',coalesce(d.subtitle,m.title),'seasonNumber',d.season,'episodeNumber',d.episode,'overview',d.summary,'airDate',m.air,'airDateUtc',strftime('%Y-%m-%dT%H:%M:%SZ',nullif(m.air,'')),'seriesId',(SELECT id FROM api_ids WHERE domain='series' AND label=d.series)) FROM media m JOIN details d ON d.media_id=m.id WHERE m.id IN (SELECT value FROM json_each(?)) ORDER BY d.season,d.episode")?;
    found
        .query_map([json!(mids).to_string()], |r| r.get::<_, String>(0))?
        .map(|row| Ok(serde_json::from_str(&row?)?))
        .collect()
}
fn series_of(db: &Connection, mid: i64) -> Result<Option<String>> {
    Ok(db
        .prepare_cached("SELECT series FROM details WHERE media_id=?")?
        .query_row([mid], |r| r.get(0))
        .optional()?
        .flatten())
}
fn kind_of(db: &Connection, mid: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT kind='episode' FROM media WHERE id=?")?.query_row([mid], |r| r.get(0))?)
}
/// The film, or the series and its episodes, that a notice is about.
fn about(db: &Connection, tv: bool, mids: &[i64]) -> Result<Value> {
    let first = *mids.first().context("No title")?;
    if !tv {
        return Ok(json!({"tv":false,"media":film(db, first)?}));
    }
    let name = series_of(db, first)?.context("Episode without a series")?;
    Ok(json!({"tv":true,"media":series(db, &name)?,"episodes":episodes(db, mids)?}))
}
/// Messages carry the labels of tags.
fn labels(db: &Connection, own: &str) -> Result<Value> {
    let found: String = db
        .prepare_cached("SELECT json_group_array(label) FROM (SELECT t.label FROM json_each(?) j JOIN api_ids t ON t.id=j.value AND t.domain='tag' ORDER BY t.label)")?
        .query_row([own], |r| r.get(0))?;
    Ok(serde_json::from_str(&found)?)
}
fn tags_of_series(db: &Connection, name: &str) -> Result<Vec<i64>> {
    Ok(db
        .prepare_cached("SELECT DISTINCT j.value FROM details d JOIN media m ON m.id=d.media_id JOIN json_each(m.tags) j WHERE d.series=? COLLATE NOCASE ORDER BY 1")?
        .query_map([name], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
fn time(db: &Connection, seconds: i64) -> Result<String> {
    Ok(db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?,'unixepoch')", [seconds], |r| r.get(0))?)
}
/// A stored file and the formats it matches. Works before the library has been scanned again.
fn file(db: &Connection, tv: bool, mid: i64, path: &Path, folder: &Value) -> Result<(Value, Value)> {
    let raw = path.to_string_lossy();
    let full = absolute(path)?;
    let (quality, body): (i64, String) = db
        .prepare_cached("SELECT coalesce(quality,0),coalesce(body,'{}') FROM file_attributes WHERE path=?")?
        .query_row([&raw], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?
        .unwrap_or_else(|| (0, "{}".into()));
    let quality = if quality > 0 {
        quality
    } else {
        db.prepare_cached("SELECT quality FROM media WHERE id=?")?.query_row([mid], |r| r.get(0))?
    };
    let body: Value = serde_json::from_str(&body)?;
    let subject = formats::Subject::file(db, mid, &raw, quality, tv)?;
    let release = quality::release_name(db, &raw)?;
    let relative = folder.as_str().and_then(|f| full.strip_prefix(f)).map(|r| r.trim_start_matches('/'));
    let on_disk = path.metadata().ok();
    let added = on_disk
        .as_ref()
        .and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let mut row = json!({"id":mid,"path":full,"relativePath":relative.unwrap_or(&full),"quality":grade::name(subject.grade.quality, tv),
        "qualityVersion":subject.grade.version,"releaseGroup":subject.group(),"sceneName":body["sceneName"],
        "size":on_disk.map_or(0, |m| m.len()),"dateAdded":time(db, added)?,"flags":flag_names(body["indexerFlags"].as_u64().unwrap_or(0), tv),
        "languages":body["languages"].as_array().cloned().unwrap_or_else(|| subject.languages().iter().map(|id| languages::lang(*id)).collect())});
    let model = grade::model(subject.grade.quality, tv);
    row["picture"] = json!({"resolution":model["resolution"],"source":model["source"]});
    if let Some(info) = probe::known(db, &raw)? {
        row["picture"]["interlaced"] = json!(info["interlaced"] == true);
        let brief = probe::resource(&info, &release);
        let list = |key: &str| {
            let mut seen = vec![];
            for code in brief[key].as_str().unwrap_or_default().split('/').filter(|c| !c.is_empty()) {
                if !seen.contains(&code) {
                    seen.push(code);
                }
            }
            json!(seen)
        };
        row["mediaInfo"] = json!({"audioChannels":brief["audioChannels"],"audioCodec":brief["audioCodec"],"audioLanguages":list("audioLanguages"),"height":info["height"],"width":info["width"],
            "audioTracks":brief["audioLanguages"].as_str().unwrap_or_default().split('/').filter(|c| !c.is_empty()).collect::<Vec<_>>(),"subtitles":list("subtitles"),"videoCodec":brief["videoCodec"],"videoDynamicRange":brief["videoDynamicRange"],"videoDynamicRangeType":brief["videoDynamicRangeType"]});
    }
    Ok((row, matched(db, tv, mid, &release, &subject)?))
}
fn matched(db: &Connection, tv: bool, mid: i64, release: &str, subject: &formats::Subject) -> Result<Value> {
    let profile: i64 = db.prepare_cached("SELECT target FROM media WHERE id=?")?.query_row([mid], |r| r.get(0))?;
    let (score, ids) = policy::Profiles::load(db)?.score(profile, &tags::of_title(db, mid)?, release, subject);
    let names: Vec<_> = formats::named(db, &ids, tv)?
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| json!({"id":f["id"],"name":f["name"]}))
        .collect();
    Ok(json!({"customFormats":names,"customFormatScore":score}))
}
/// The names an application has for stored flags.
fn flag_names(bits: u64, tv: bool) -> Value {
    match profiles::flags_for_app(bits, tv) {
        0 => json!([]),
        own => json!(profiles::flag_names(own, tv).split(", ").collect::<Vec<_>>()),
    }
}
/// The release a job was taken for and the client that has it.
fn job(db: &Connection, tv: bool, job: i64, notice: &mut Value) -> Result<()> {
    type Row = (String, Option<i64>, String, u64, String, String, String, Option<String>, Option<String>);
    let row: Option<Row> = db
        .prepare_cached("SELECT coalesce(j.title,''),j.media_id,coalesce(a.source,''),coalesce(a.bytes,0),coalesce(f.body,''),coalesce(p.published,''),coalesce(o.location,''),t.client,t.remote FROM jobs j LEFT JOIN automation_jobs a ON a.job=j.id LEFT JOIN release_flags f ON f.job=j.id LEFT JOIN job_dates p ON p.job=j.id LEFT JOIN transfer_outputs o ON o.job=j.id LEFT JOIN transfers t ON t.job=j.id WHERE j.id=?")?
        .query_row([job], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
        })
        .optional()?;
    let Some((title, mid, source, bytes, context, published, output, client, remote)) = row else {
        return Ok(());
    };
    let grade = upgrade::job_grade(db, job)?.unwrap_or_else(|| grade::read(&title, tv));
    let tokens = context.split_once('|').map_or("", |(_, flags)| flags);
    let mut subject = formats::Subject::release(&title, tv, grade, bytes, tokens);
    if let Some(mid) = mid {
        subject = subject.for_title(db, mid)?.as_grabbed(db, job)?;
        notice["formats"] = matched(db, tv, mid, &title, &subject)?;
    }
    notice["release"] = json!({"title":title,"indexer":source,"size":bytes,"published":published,"flags":flag_names(profiles::flag_bits(tokens), tv),"quality":grade::name(grade.quality, tv),"qualityVersion":grade.version,
        "group":subject.group(),"languages":subject.languages().iter().map(|id| languages::lang(*id)).collect::<Vec<_>>(),"formats":notice["formats"]["customFormats"].as_array().map(|a| a.iter().map(|f| f["name"].clone()).collect::<Vec<_>>()),"score":notice["formats"]["customFormatScore"]});
    if let Some(client) = client {
        notice["client"] = json!(clients::label(db, &client)?);
        notice["clientType"] = json!(clients::kind(&client)?.name);
        notice["downloadId"] = json!(remote);
        notice["output"] = json!(output);
    }
    Ok(())
}
pub fn seasons(rows: &[Value]) -> String {
    let all: std::collections::BTreeSet<i64> = rows.iter().filter_map(|e| e["seasonNumber"].as_i64()).collect();
    let (Some(first), Some(last)) = (all.first(), all.last()) else {
        return String::new();
    };
    if all.len() == 1 {
        format!("Season {first}")
    } else if (last - first + 1) as usize == all.len() {
        format!("Seasons {first}-{last}")
    } else {
        format!("Seasons {}", all.iter().map(i64::to_string).collect::<Vec<_>>().join(", "))
    }
}
/// The one-line description of a release or file that the message services show.
fn message(notice: &Value, quality: &Value, version: i64, pack: bool) -> String {
    let media = &notice["media"];
    let title = media["title"].as_str().unwrap_or_default();
    let mut quality = quality.as_str().unwrap_or("Unknown").to_owned();
    if notice["tv"] != true {
        if version > 1 {
            quality.push_str(" Proper");
        }
        return format!("{title} ({}) [{quality}] https://www.imdb.com/title/{}/", media["year"], media["imdbId"].as_str().unwrap_or_default());
    }
    if version > 1 {
        quality.push_str(&if media["type"] == "anime" { format!(" v{version}") } else { " Proper".into() });
    }
    let rows = notice["episodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let Some(first) = rows.first() else {
        return format!("{title} - [{quality}]");
    };
    let name = |row: &Value| row["title"].as_str().unwrap_or_default().to_owned();
    if !pack && media["type"] == "daily" {
        return format!("{title} - {} - {} [{quality}]", first["airDate"].as_str().unwrap_or_default(), name(first));
    }
    if pack || rows.iter().any(|r| r["seasonNumber"] != first["seasonNumber"]) {
        return format!("{title} - {} [{quality}]", seasons(rows));
    }
    let numbers: String = rows.iter().map(|r| format!("x{:02}", r["episodeNumber"].as_i64().unwrap_or(0))).collect();
    let names = rows.iter().map(name).collect::<Vec<_>>().join(" + ");
    format!("{title} - {}{numbers} - {names} [{quality}]", first["seasonNumber"])
}
fn describe(notice: &mut Value, source: &str, pack: bool) {
    let from = &notice[source];
    let text = message(notice, &from["quality"], from["qualityVersion"].as_i64().unwrap_or(1), pack);
    notice["message"] = json!(text);
}
/// Reporting must never undo the work it reports on.
fn quietly(db: &Connection, result: Result<()>) {
    if let Err(e) = result {
        let _ = db.execute("INSERT INTO events(note) VALUES(?)", [format!("A notification could not be prepared • {}", logs::redact(&e.to_string()))]);
    }
}
fn job_mids(db: &Connection, job: i64) -> Result<Vec<i64>> {
    Ok(db
        .prepare_cached("SELECT g.media_id FROM job_media g LEFT JOIN details d ON d.media_id=g.media_id WHERE g.job=? ORDER BY d.season,d.episode,g.media_id")?
        .query_map([job], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// What a client with tags may be told about a release, by the numbers that its setting has for them.
pub fn words(db: &Connection, id: i64, tv: bool, kinds: &[String]) -> Result<Vec<String>> {
    let mids = job_mids(db, id)?;
    if mids.is_empty() {
        return Ok(vec![]);
    }
    let mut notice = about(db, tv, &mids)?;
    job(db, tv, id, &mut notice)?;
    let (media, release) = (&notice["media"], &notice["release"]);
    let meta = match media["tmdbId"].as_i64().filter(|n| *n > 0) {
        Some(id) => tmdb::cached(db, if tv { "series" } else { "movie" }, id)?,
        None => Value::Null,
    };
    let text = |v: &Value| v.as_str().map(str::to_owned).or_else(|| v.as_i64().map(|n| n.to_string()));
    let mut out = vec![];
    for kind in kinds {
        if kind == "2" {
            out.extend(release["languages"].as_array().into_iter().flatten().filter_map(|l| text(&l["name"])));
            continue;
        }
        out.extend(match kind.as_str() {
            "0" if tv => media["title"].as_str().map(services::slug),
            "0" => text(&meta["collection"]["name"]),
            "1" => text(&release["quality"]),
            "3" => text(&release["group"]),
            "4" => text(&media["year"]),
            "5" => text(&release["indexer"]),
            _ => text(&meta[if tv { "network" } else { "studio" }]),
        });
    }
    out.retain(|t: &String| !t.is_empty());
    Ok(out)
}
pub fn grabbed(db: &Connection, id: i64) {
    quietly(db, (|| {
        let mids = job_mids(db, id)?;
        let Some(&first) = mids.first() else { return Ok(()) };
        connections::report(db, "grab", &tags::of_title(db, first)?, || {
            let tv = kind_of(db, first)?;
            let mut notice = about(db, tv, &mids)?;
            job(db, tv, id, &mut notice)?;
            describe(&mut notice, "release", false);
            Ok(notice)
        })
    })())
}
/// A file and its details, noted before it is moved or removed.
pub struct Gone {
    tags: Vec<i64>,
    notice: Value,
}
pub fn before_removal(db: &Connection, path: &str) -> Option<Gone> {
    let noted = (|| -> Result<Option<Gone>> {
        if !connections::any(db)? {
            return Ok(None);
        }
        let mids = db
            .prepare_cached("SELECT m.id FROM media m LEFT JOIN details d ON d.media_id=m.id WHERE m.path=? ORDER BY d.season,d.episode")?
            .query_map([path], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<i64>>>()?;
        let Some(&mid) = mids.first() else { return Ok(None) };
        let tv = kind_of(db, mid)?;
        let mut notice = about(db, tv, &mids)?;
        let (file, formats) = file(db, tv, mid, Path::new(path), &notice["media"]["path"])?;
        notice["file"] = file;
        notice["formats"] = formats;
        describe(&mut notice, "file", false);
        Ok(Some(Gone { tags: tags::of_title(db, mid)?, notice }))
    })();
    noted.unwrap_or_else(|e| {
        quietly(db, Err(e));
        None
    })
}
/// `reason` is "manual", "upgrade" or "missingFromDisk". An unknown title is one that was never identified.
pub fn removed(db: &Connection, gone: &Gone, reason: &str) {
    quietly(db, connections::report(db, if reason == "upgrade" { "fileReplaced" } else { "fileDeleted" }, &gone.tags, || {
        let mut notice = gone.notice.clone();
        notice["reason"] = json!(reason);
        Ok(notice)
    }))
}
pub struct Import<'a> {
    pub mids: &'a [i64],
    pub job: Option<i64>,
    pub source: &'a Path,
    pub destination: &'a Path,
    pub replaced: &'a [(Gone, std::path::PathBuf)],
}
/// What a person's import script is told before the file is in the library. `body` holds what its name says.
pub fn importing(db: &Connection, import: &Import, grade: grade::Grade, body: &Value, release: &str, old: &[String]) -> Result<Value> {
    let first = *import.mids.first().context("No title")?;
    let tv = kind_of(db, first)?;
    let mut notice = about(db, tv, import.mids)?;
    if let Some(id) = import.job {
        job(db, tv, id, &mut notice)?;
    }
    let home = notice["media"]["path"].clone();
    let relative = |full: &str| home.as_str().and_then(|f| full.strip_prefix(f)).unwrap_or(full).trim_start_matches('/').to_owned();
    let mut row = file(db, tv, first, import.source, &home)?.0;
    let full = absolute(import.destination)?;
    row["relativePath"] = json!(relative(&full));
    row["path"] = json!(full);
    row["quality"] = json!(grade::name(grade.quality, tv));
    row["qualityVersion"] = json!(grade.version);
    row["releaseGroup"] = body["releaseGroup"].clone();
    row["sceneName"] = body["sceneName"].clone();
    let subject = formats::Subject::release(release, tv, grade, import.source.metadata()?.len(), "").for_title(db, first)?;
    notice["formats"] = matched(db, tv, first, release, &subject)?;
    notice["file"] = row;
    notice["replaced"] = old
        .iter()
        .map(|path| {
            let added = Path::new(path).metadata()?.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let full = absolute(Path::new(path))?;
            Ok(json!({"relativePath":relative(&full),"path":full,"dateAdded":time(db, added)?}))
        })
        .collect::<Result<_>>()?;
    Ok(notice)
}
pub fn imported(db: &Connection, import: &Import) {
    quietly(db, (|| {
        let Some(&first) = import.mids.first() else { return Ok(()) };
        let upgrade = !import.replaced.is_empty();
        // Upstream removes the old file first, and a collection elsewhere must end up with the new one.
        for (gone, _) in import.replaced {
            removed(db, gone, "upgrade");
        }
        connections::report(db, if upgrade { "upgrade" } else { "download" }, &tags::of_title(db, first)?, || {
            let tv = kind_of(db, first)?;
            let mut notice = about(db, tv, import.mids)?;
            if let Some(id) = import.job {
                job(db, tv, id, &mut notice)?;
            }
            let (mut file, formats) = file(db, tv, first, import.destination, &notice["media"]["path"])?;
            file["sourcePath"] = json!(absolute(import.source)?);
            notice["file"] = file;
            notice["formats"] = formats;
            notice["replaced"] = import
                .replaced
                .iter()
                .map(|(gone, saved)| {
                    let mut old = gone.notice["file"].clone();
                    old["recycleBinPath"] = json!(absolute(saved)?);
                    Ok(old)
                })
                .collect::<Result<_>>()?;
            describe(&mut notice, "file", false);
            Ok(notice)
        })?;
        if import.job.is_none() && kind_of(db, first)? {
            finished(db, import.mids, None, import.source)?;
        }
        Ok(())
    })())
}
/// Every episode of a download has arrived. Sonarr tells this apart from the import of each file.
fn finished(db: &Connection, mids: &[i64], id: Option<i64>, source: &Path) -> Result<()> {
    let Some(&first) = mids.first() else { return Ok(()) };
    connections::report(db, "complete", &tags::of_title(db, first)?, || {
        let mut notice = about(db, true, mids)?;
        if let Some(id) = id {
            job(db, true, id, &mut notice)?;
        }
        let mut files = vec![];
        for mid in mids {
            let destination: Option<String> = match id {
                Some(_) => db.prepare_cached("SELECT path FROM media WHERE id=?")?.query_row([mid], |r| r.get(0))?,
                None => db.prepare_cached("SELECT destination FROM imported WHERE source=?")?.query_row([import::source_name(if source.starts_with("media") { Path::new("media") } else { files::downloads() }, source)?], |r| r.get(0)).optional()?,
            };
            let Some(path) = destination else { continue };
            let full = json!(absolute(Path::new(&path))?);
            let place = match files.iter().position(|f: &Value| f["path"] == full) {
                Some(place) => place,
                None => {
                    let mut row = file(db, true, *mid, Path::new(&path), &notice["media"]["path"])?.0;
                    row["episodes"] = json!([]);
                    files.push(row);
                    files.len() - 1
                }
            };
            let own = notice["episodes"].as_array().into_iter().flatten().find(|e| e["id"] == *mid).cloned();
            if let (Some(all), Some(own)) = (files[place]["episodes"].as_array_mut(), own) {
                all.push(own);
            }
        }
        let Some(one) = files.first().cloned() else { bail!("No imported file") };
        let folders: Vec<Vec<&str>> = files.iter().filter_map(|f| f["path"].as_str()).map(|p| p.split('/').collect()).collect();
        let shared = folders.iter().skip(1).fold(folders[0].clone(), |all, path| {
            all.into_iter().zip(path).take_while(|(a, b)| a == *b).map(|(a, _)| a).collect()
        });
        notice["destinationPath"] = json!(shared.join("/"));
        notice["sourcePath"] = match notice["output"].as_str() {
            Some(output) => json!(output),
            None => json!(absolute(source)?),
        };
        let name = notice["release"]["title"].as_str().map(str::to_owned);
        let pack = name.as_deref().and_then(episode::read).is_some_and(|i| i.full);
        notice["files"] = json!(files);
        notice["file"] = one;
        let from = if notice["release"].is_null() { "file" } else { "release" };
        describe(&mut notice, from, pack);
        Ok(notice)
    })
}
/// `jobs` were waiting for their files and are now closed.
pub fn completed(db: &Connection, jobs: &[i64]) {
    for &id in jobs {
        quietly(db, (|| {
            let mids = job_mids(db, id)?;
            match mids.first() {
                Some(&first) if kind_of(db, first)? => finished(db, &mids, Some(id), Path::new("")),
                _ => Ok(()),
            }
        })())
    }
}
/// Renamed files as (ID, old path, new path), grouped by title.
pub fn renamed(db: &Connection, files: &[(i64, String, String)]) {
    quietly(db, (|| {
        if !connections::any(db)? {
            return Ok(());
        }
        let mut titles: Vec<(String, Vec<&(i64, String, String)>)> = vec![];
        for row in files {
            let key = series_of(db, row.0)?.unwrap_or_else(|| row.0.to_string());
            match titles.iter_mut().find(|t| t.0 == key) {
                Some(title) => title.1.push(row),
                None => titles.push((key, vec![row])),
            }
        }
        for (_, rows) in titles {
            let first = rows[0].0;
            connections::report(db, "rename", &tags::of_title(db, first)?, || {
                let tv = kind_of(db, first)?;
                let mut notice = about(db, tv, &rows.iter().map(|r| r.0).collect::<Vec<_>>())?;
                let mut all = vec![];
                for (mid, old, new) in &rows {
                    let (mut row, _) = file(db, tv, *mid, Path::new(new), &notice["media"]["path"])?;
                    let old = absolute(Path::new(old))?;
                    let home = notice["media"]["path"].as_str().unwrap_or_default();
                    row["previousRelativePath"] = json!(old.strip_prefix(home).unwrap_or(&old).trim_start_matches('/'));
                    row["previousPath"] = json!(old);
                    all.push(row);
                }
                notice["renamed"] = json!(all);
                Ok(notice)
            })?;
        }
        Ok(())
    })())
}
/// `how` is "manual", "list" or "collection".
pub fn added(db: &Connection, tv: bool, id: i64, how: &str) {
    quietly(db, (|| {
        let (title, folder) = if tv {
            let name: String = db.query_row("SELECT label FROM api_ids WHERE domain='series' AND id=?", [id], |r| r.get(0))?;
            let folder = folders::series(db, Path::new("media"), &name)?;
            (name, folder)
        } else {
            let title = library::label(db, id)?;
            let folder = folders::film(db, Path::new("media"), Some(id), &title)?;
            (title, folder)
        };
        logs::add(db, &format!("Added {title} to the library in {}", folder.display()))
    })());
    quietly(db, title_notice(db, "added", tv, id, |notice| {
        notice["addMethod"] = json!(how);
        let title = notice["media"]["title"].as_str().unwrap_or_default();
        notice["message"] = json!(if tv { title.to_owned() } else { format!("{title} added to library") });
    }))
}
/// Call this before the title leaves the database. `files` says whether its files go too.
pub fn deleted(db: &Connection, tv: bool, id: i64, files: bool) {
    quietly(db, title_notice(db, "deleted", tv, id, |notice| {
        notice["deletedFiles"] = json!(files);
        let kind = if tv { "Series" } else { "Movie" };
        let fate = if files { "and all files were deleted" } else { "files were not deleted" };
        let joint = if files { " " } else { ", " };
        notice["message"] = json!(format!("{} - {kind} removed{joint}{fate}", notice["media"]["title"].as_str().unwrap_or_default()));
    }))
}
/// `id` is the film's own, or the one the API gives a series.
fn title_notice(db: &Connection, event: &str, tv: bool, id: i64, fill: impl Fn(&mut Value)) -> Result<()> {
    let name: Option<String> = if tv {
        Some(db.query_row("SELECT label FROM api_ids WHERE domain='series' AND id=?", [id], |r| r.get(0))?)
    } else {
        None
    };
    let own = match &name {
        Some(name) => tags_of_series(db, name)?,
        None => tags::of_title(db, id)?,
    };
    connections::report(db, event, &own, || {
        let media = match &name {
            Some(name) => series(db, name)?,
            None => film(db, id)?,
        };
        let mut notice = json!({"tv":tv,"media":media});
        fill(&mut notice);
        Ok(notice)
    })
}
/// A finished download that can't be imported on its own. Each one is reported once.
pub fn needs_help(db: &Connection, id: i64, messages: &Value) {
    quietly(db, (|| {
        let mids = job_mids(db, id)?;
        let Some(&first) = mids.first() else { return Ok(()) };
        if db.execute("INSERT OR IGNORE INTO help_wanted(job) VALUES(?)", [id])? == 0 {
            return Ok(());
        }
        connections::report(db, "manual", &tags::of_title(db, first)?, || {
            let tv = kind_of(db, first)?;
            let mut notice = about(db, tv, &mids)?;
            job(db, tv, id, &mut notice)?;
            notice["status"] = json!("Warning");
            notice["statusMessages"] = messages.clone();
            describe(&mut notice, "release", false);
            Ok(notice)
        })
    })())
}
/// A file whose pictures need a person's decision. `new` files are reported, and others once for each download.
pub fn held(db: &Connection, new: bool, jobs: &[i64], mids: &[i64], path: &std::path::Path, reason: &str) {
    quietly(db, (|| {
        let mut new = new;
        for job in jobs {
            // The download itself needs no second report.
            new |= db.execute("INSERT OR IGNORE INTO help_wanted(job) VALUES(?)", [job])? > 0;
        }
        let Some(&first) = mids.first().filter(|_| new) else { return Ok(()) };
        connections::report(db, "manual", &tags::of_title(db, first)?, || {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let mut notice = about(db, kind_of(db, first)?, mids)?;
            if let Some(job_id) = jobs.first() {
                let tv = notice["tv"] == true;
                job(db, tv, *job_id, &mut notice)?;
            }
            notice["status"] = json!("Warning");
            notice["statusMessages"] = json!([{"title":name,"messages":[reason]}]);
            notice["message"] = json!(format!("{name} was not imported. {reason}"));
            Ok(notice)
        })
    })())
}
/// Somebody asked for something on the request page. `about` describes it for services that take more than a text.
pub fn requested(db: &Connection, message: &str, item: Option<i64>, about: &Value) {
    quietly(db, (|| {
        let own = match (item, about["kind"] == "series") {
            (Some(id), false) => tags::of_title(db, id)?,
            (Some(id), true) => {
                let name: String = db.query_row("SELECT label FROM api_ids WHERE domain='series' AND id=?", [id], |r| r.get(0))?;
                tags_of_series(db, &name)?
            }
            _ => vec![],
        };
        connections::report(db, "request", &own, || {
            let mut about = about.clone();
            // Where the administrator approves it. Only the person knows the address that works on a phone.
            let home = preferences::text(db, "application_url")?;
            if home.starts_with("http://") || home.starts_with("https://") {
                about["url"] = json!(format!("{}/#Requests", home.trim_end_matches('/')));
            }
            Ok(json!({"message":message,"request":about}))
        })
    })())
}
/// Tells connections about a new version, once, after the first start with it.
pub fn updated(db: &Connection) -> Result<()> {
    let now = env!("CARGO_PKG_VERSION");
    let before = catalog::option(db, "version")?;
    if before == now {
        return Ok(());
    }
    db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('version',?)", [now])?;
    if !before.is_empty() {
        connections::report(db, "update", &[], || {
            Ok(json!({"message":format!("Slayarr updated from {before} to {now}"),"previousVersion":before,"newVersion":now}))
        })?;
    }
    Ok(())
}
/// Compares the health checks with those of the last look, and reports what is new and what is over.
pub fn health(db: &Connection, known: &mut HashMap<String, Value>, found: &Value) -> Result<()> {
    let key = |row: &Value| format!("{}|{}", row["source"].as_str().unwrap_or_default(), row["id"]);
    let rows: HashMap<String, Value> = found.as_array().into_iter().flatten().map(|row| (key(row), row.clone())).collect();
    let tell = |event: &str, row: &Value| {
        let severe = row["type"] == "error";
        connections::report_health(db, event, severe, || {
            let text = row["message"].as_str().unwrap_or_default();
            let message = if event == "restored" { format!("The following issue is now resolved: {text}") } else { text.to_owned() };
            Ok(json!({"message":message,"health":{"level":row["type"],"message":text,"type":row["source"]}}))
        })
    };
    for (key, row) in &rows {
        if !known.contains_key(key) {
            tell("health", row)?;
        }
    }
    for (key, row) in known.iter() {
        if !rows.contains_key(key) {
            tell("restored", row)?;
        }
    }
    *known = rows;
    bell::health(db, known)
}
