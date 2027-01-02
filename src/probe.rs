//! What a video file says about itself, read with ffprobe and remembered until the file changes.
use super::*;
use rusqlite::OptionalExtension;
use std::{
    io::Read,
    path::Path,
    process::Stdio,
    sync::LazyLock,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(300);
pub enum Reading {
    /// ffprobe is not installed, so nothing can be said about any file.
    Unavailable,
    /// ffprobe could not make sense of the file.
    Unreadable,
    Info(Value),
}
fn command() -> Command {
    let mut cmd = process("ffprobe");
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd
}
pub fn available() -> bool {
    static FOUND: LazyLock<bool> = LazyLock::new(|| {
        command()
            .arg("-version")
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    *FOUND
}
pub fn enabled(db: &Connection) -> Result<bool> {
    Ok(catalog::option(db, "media_info")? != "0")
}
fn run(path: &Path, extra: &[&str]) -> Result<Value> {
    let mut file = std::ffi::OsString::from("file:");
    file.push(path);
    let mut child = command()
        // A playlist hidden in a video file must not make ffprobe open an address.
        .args(["-loglevel", "error", "-protocol_whitelist", "file"])
        .args(["-print_format", "json"])
        .args(extra)
        .arg(file)
        .stdout(Stdio::piped())
        .spawn()?;
    let mut out = child.stdout.take().context("No output from ffprobe")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let read = out.by_ref().take(32 << 20).read_to_string(&mut text);
        read.map(|_| text)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > LIMIT {
            child.kill()?;
            child.wait()?;
            bail!("ffprobe took too long");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text = reader
        .join()
        .map_err(|_| anyhow::anyhow!("Unreadable output from ffprobe"))??;
    ensure!(status.success(), "ffprobe could not read the file");
    Ok(serde_json::from_str(&text)?)
}
fn number(v: &Value) -> f64 {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
        .unwrap_or(0.0)
}
/// A tag by name, whatever its case.
fn tag<'a>(stream: &'a Value, name: &str) -> &'a str {
    stream["tags"]
        .as_object()
        .and_then(|tags| tags.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)))
        .and_then(|(_, v)| v.as_str())
        .unwrap_or("")
        .trim()
}
fn seconds(stream: &Value) -> f64 {
    let own = number(&stream["duration"]);
    if own > 0.0 {
        return own;
    }
    // Matroska keeps "01:23:45.678" in a tag.
    tag(stream, "duration")
        .split(':')
        .try_fold(0.0, |sum, part| Some(sum * 60.0 + part.parse::<f64>().ok()?))
        .unwrap_or(0.0)
}
fn bitrate(stream: &Value) -> i64 {
    let own = number(&stream["bit_rate"]) as i64;
    if own > 0 {
        own
    } else {
        tag(stream, "bps").parse().unwrap_or(0)
    }
}
fn title(stream: &Value) -> &str {
    let title = tag(stream, "title");
    if title.is_empty() { tag(stream, "name") } else { title }
}
fn depth(pixels: &str) -> i64 {
    static DEPTH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?:^p[024]|[a-z])(9|10|12|14|16|48|64)(?:le|be)$").unwrap()
    });
    match DEPTH.captures(pixels).map(|c| c[1].to_owned()).as_deref() {
        // Packed RGB counts the whole pixel.
        Some("48" | "64") => 16,
        Some(bits) => bits.parse().unwrap_or(8),
        None => 8,
    }
}
fn dynamic_range(depth: i64, video: &Value, side: &[&Value]) -> &'static str {
    let find = |name: &str| {
        side.iter().find(|v| {
            v["side_data_type"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(name))
        })
    };
    let transfer = video["color_transfer"].as_str().unwrap_or("");
    let plus = find("HDR Dynamic Metadata SMPTE2094-40 (HDR10+)").is_some();
    if depth < 10 {
        return "";
    }
    if let Some(vision) = find("DOVI configuration record") {
        return match vision["dv_bl_signal_compatibility_id"].as_i64() {
            Some(1 | 6) if plus => "DV HDR10Plus",
            Some(1 | 6) => "DV HDR10",
            Some(2) => "DV SDR",
            Some(4) => "DV HLG",
            _ => "DV",
        };
    }
    if video["color_primaries"] != "bt2020" {
        return "";
    }
    match transfer {
        "arib-std-b67" => "HLG",
        "smpte2084" if plus => "HDR10Plus",
        "smpte2084"
            if find("Mastering display metadata").is_some()
                || find("Content light level metadata").is_some() =>
        {
            "HDR10"
        }
        "smpte2084" => "PQ",
        _ => "",
    }
}
fn examine(path: &Path) -> Result<Value> {
    const SHOW: [&str; 2] = ["-show_format", "-show_streams"];
    let layout = |v: &Value| -> bool {
        v["streams"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["codec_type"] == "audio")
            .is_some_and(|s| s["channel_layout"].as_str().is_some_and(|s| !s.is_empty()))
    };
    let mut found = run(path, &[&SHOW[..], &["-probesize", "50000000"]].concat())?;
    if !layout(&found) {
        found = run(
            path,
            &[
                &SHOW[..],
                &["-probesize", "150000000", "-analyzeduration", "150000000"],
            ]
            .concat(),
        )?;
    }
    let mut streams: Vec<&Value> = found["streams"].as_array().into_iter().flatten().collect();
    streams.sort_by_key(|s| s["index"].as_i64());
    let of = |kind: &str| -> Vec<&Value> {
        streams
            .iter()
            .filter(|s| s["codec_type"] == kind)
            .copied()
            .collect()
    };
    let (videos, audio, subtitles) = (of("video"), of("audio"), of("subtitle"));
    // A cover picture is often listed before the film itself.
    let at = videos
        .iter()
        .position(|s| s["codec_name"] != "mjpeg" && s["codec_name"] != "png")
        .unwrap_or(0);
    let empty = Value::Null;
    let video = videos.get(at).copied().unwrap_or(&empty);
    let depth = depth(video["pix_fmt"].as_str().unwrap_or(""));
    let mut frames = Value::Null;
    if video["color_transfer"] == "smpte2084" {
        frames = run(
            path,
            &[
                "-show_frames",
                "-read_intervals",
                "%+#1",
                "-select_streams",
                &format!("v:{at}"),
            ],
        )?;
    }
    let side: Vec<&Value> = [&video["side_data_list"], &frames["frames"][0]["side_data_list"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .collect();
    let length = [Some(video), audio.first().copied()]
        .into_iter()
        .flatten()
        .map(seconds)
        .find(|n| *n > 0.0)
        .unwrap_or_else(|| number(&found["format"]["duration"]));
    let fps = video["r_frame_rate"]
        .as_str()
        .and_then(|s| s.split_once('/'))
        .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
        .filter(|n| n.is_finite())
        .unwrap_or(0.0);
    let language = |s: &Value| match tag(s, "language") {
        "" => "und".to_owned(),
        code => code.to_owned(),
    };
    Ok(json!({
        "title":tag(&found["format"],"title"),"seconds":length,
        "width":video["width"].as_i64().unwrap_or(0),"height":video["height"].as_i64().unwrap_or(0),
        "codec":video["codec_name"],"codecId":video["codec_tag_string"],"bitrate":bitrate(video),"depth":depth,
        "three":!tag(video,"stereo_mode").is_empty(),"fps":(fps*1000.0).round()/1000.0,"range":dynamic_range(depth,video,&side),
        "interlaced":matches!(video["field_order"].as_str(),Some("tt"|"bb"|"tb"|"bt")),
        "audio":audio.iter().map(|s|json!({"language":language(s),"codec":s["codec_name"],"codecId":s["codec_tag_string"],"profile":s["profile"],"bitrate":bitrate(s),"channels":s["channels"].as_i64().unwrap_or(0),"layout":s["channel_layout"],"title":title(s)})).collect::<Vec<_>>(),
        "subtitles":subtitles.iter().filter(|s|!tag(s,"language").is_empty()).map(|s|json!({"language":language(s),"codec":s["codec_name"],"title":title(s),"forced":s["disposition"]["forced"]==1,"hearingImpaired":s["disposition"]["hearing_impaired"]==1})).collect::<Vec<_>>()
    }))
}
/// Size and time of a file. A change in either makes the stored details worthless.
pub fn stamp(path: &Path) -> Result<String> {
    let m = path.metadata()?;
    Ok(match m.modified()?.duration_since(std::time::UNIX_EPOCH) {
        Ok(time) => format!("{}-{}", m.len(), time.as_nanos()),
        // Some files carry a date before 1970.
        Err(e) => format!("{}--{}", m.len(), e.duration().as_nanos()),
    })
}
fn stored(db: &Connection, path: &Path) -> Result<Option<Value>> {
    let row = db
        .prepare_cached("SELECT stamp,body FROM media_info WHERE path=?")?
        .query_row([path.to_string_lossy()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()?;
    Ok(match row {
        Some((old, body)) if stamp(path).is_ok_and(|now| now == old) => {
            Some(serde_json::from_str(&body)?)
        }
        _ => None,
    })
}
pub fn read(db: &Connection, path: &Path) -> Result<Reading> {
    if !available() {
        return Ok(Reading::Unavailable);
    }
    let info = match stored(db, path)? {
        Some(info) => info,
        None => {
            let stamp = stamp(path)?;
            let info = examine(path).unwrap_or(Value::Null);
            db.prepare_cached("INSERT OR REPLACE INTO media_info(path,stamp,body) VALUES(?,?,?)")?
                .execute(params![path.to_string_lossy(), stamp, info.to_string()])?;
            info
        }
    };
    Ok(if info.is_null() {
        Reading::Unreadable
    } else {
        Reading::Info(info)
    })
}
/// Details that are already known, without reading the file.
pub fn known(db: &Connection, path: &str) -> Result<Option<Value>> {
    if !enabled(db)? {
        return Ok(None);
    }
    Ok(stored(db, Path::new(path))?.filter(|v| !v.is_null()))
}
/// The details of a file that has just been imported are those of its source.
pub fn carry(db: &Connection, from: &Path, to: &Path) -> Result<()> {
    if let Some(info) = stored(db, from)? {
        db.prepare_cached("INSERT OR REPLACE INTO media_info(path,stamp,body) VALUES(?,?,?)")?
            .execute(params![to.to_string_lossy(), stamp(to)?, info.to_string()])?;
    }
    Ok(())
}
/// Whether there is a moving picture. The cover of a song is listed as a video, too, with an impossible speed.
pub fn pictures(info: &Value) -> bool {
    let cover = matches!(info["codec"].as_str(), Some("mjpeg" | "png")) && number(&info["fps"]) > 1000.0;
    info["codec"].is_string() && !cover
}
/// Resolution from the picture itself, which outranks what any name says.
pub fn resolution(info: &Value) -> i64 {
    let (width, height) = (
        info["width"].as_i64().unwrap_or(0),
        info["height"].as_i64().unwrap_or(0),
    );
    for (wide, high, resolution) in [
        (3200, 2100, 2160),
        (1800, 1000, 1080),
        (1200, 700, 720),
        (1000, 560, 576),
    ] {
        if width >= wide || height >= high {
            return resolution;
        }
    }
    if width > 0 && height > 0 { 480 } else { 0 }
}
pub fn regrade(info: &Value, grade: grade::Grade, tv: bool) -> grade::Grade {
    grade.measured(
        resolution(info),
        info["title"].as_str().unwrap_or_default(),
        tv,
    )
}
/// The language of each track, leaving out commentary. None where the code is missing or unknown.
pub fn spoken(info: &Value) -> Vec<Option<i64>> {
    let tracks = info["audio"].as_array().into_iter().flatten();
    tracks
        .filter(|s| !s["title"].as_str().unwrap_or("").to_lowercase().contains("commentary"))
        .map(|s| languages::of_code(s["language"].as_str().unwrap_or("")))
        .collect()
}
/// Spoken languages, leaving out commentary.
pub fn languages(info: &Value) -> Vec<i64> {
    let mut out = vec![];
    for id in spoken(info).into_iter().flatten() {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}
/// Read library files whose details are still unknown. A large library is spread over several scans.
pub fn refresh(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM media_info WHERE path LIKE 'media/%' AND NOT EXISTS(SELECT 1 FROM media WHERE media.path=media_info.path)",[])?;
    let downloads = db
        .prepare("SELECT path FROM media_info WHERE path NOT LIKE 'media/%'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for path in downloads.iter().filter(|p| !Path::new(p).exists()) {
        db.execute("DELETE FROM media_info WHERE path=?", [path])?;
    }
    if !enabled(db)? || !available() {
        return Ok(());
    }
    let started = Instant::now();
    let files = db
        .prepare("SELECT m.path,max(m.kind='episode'),max(f.quality) FROM media m LEFT JOIN file_attributes f ON f.path=m.path WHERE m.path IS NOT NULL GROUP BY m.path")?
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (file, tv, quality) in files {
        let path = Path::new(&file);
        if !path.is_file() || stored(db, path)?.is_some() {
            continue;
        }
        if started.elapsed() > Duration::from_secs(20) {
            break;
        }
        if let Reading::Info(info) = read(db, path)?
            && quality.is_none()
        {
            let name = file.rsplit('/').next().unwrap_or(&file);
            let grade = regrade(&info, grade::read(name, tv), tv);
            db.prepare_cached("UPDATE media SET quality=?1 WHERE path=?2 AND quality<>?1")?
                .execute(params![grade.quality, file])?;
        }
    }
    Ok(())
}
/// Reasons not to import a file by itself, as a code and a message.
pub fn objections(
    db: &Connection,
    path: &Path,
    tv: bool,
    mids: &[i64],
) -> Result<Vec<(&'static str, &'static str)>> {
    let mut out = vec![];
    let working = preferences::working_folders(db)?;
    if path.parent().is_some_and(|folders| {
        folders.iter().any(|part| {
            let part = part.to_string_lossy();
            working.iter().any(|name| part.starts_with(name))
        })
    }) {
        out.push(("unpacking", "File is still being unpacked"));
    }
    if !tv && in_parts(path)? {
        out.push((
            "multiPartMovie",
            "File is suspected multi-part file, Slayarr doesn't support this",
        ));
    }
    if tv {
        out.extend(naming::untitled(db, mids)?);
    }
    let reading = read(db, path)?;
    if let Reading::Info(info) = &reading
        && enabled(db)?
        && info["audio"].as_array().is_none_or(Vec::is_empty)
    {
        out.push(("noAudio", "No audio tracks detected"));
    }
    // Specials may be any length.
    let special = tv && {
        let mut st = db.prepare_cached("SELECT season FROM details WHERE media_id=?")?;
        let mut found = false;
        for mid in mids {
            found |= st.query_row([mid], |r| r.get::<_, Option<i64>>(0)).optional()? == Some(Some(0));
        }
        found
    };
    // Links and disc images have no length that can be read.
    let ending = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let exempt = matches!(ending.as_str(), "flv" | "strm") || !tv && matches!(ending.as_str(), "iso" | "img" | "m2ts");
    if !special && !exempt {
        match reading {
            Reading::Unavailable => (),
            Reading::Unreadable => out.push((
                "sampleIndeterminate",
                "Unable to determine if file is a sample",
            )),
            Reading::Info(info) => {
                let shortest = match expected(db, tv, mids)? {
                    ..=3 => 15.0,
                    ..=10 => 90.0,
                    ..=30 => 300.0,
                    _ => 600.0,
                };
                if number(&info["seconds"]) < shortest {
                    out.push(("sample", "Sample"));
                }
            }
        }
    }
    Ok(out)
}
/// Minutes the title should last.
fn expected(db: &Connection, tv: bool, mids: &[i64]) -> Result<i64> {
    let mut st = db.prepare_cached("SELECT coalesce(nullif(e.minutes,0),json_extract(t.body,'$.runtime'),0) FROM media m LEFT JOIN details d ON d.media_id=m.id LEFT JOIN episode_runtime e ON e.media_id=m.id LEFT JOIN shows s ON s.series=d.series LEFT JOIN metadata t ON t.kind=iif(m.kind='movie','movie','series') AND t.tmdb=coalesce(s.tmdb,iif(d.provider='tmdb',d.external_id,NULL)) WHERE m.id=?")?;
    let mut total = 0;
    for mid in mids {
        total += st.query_row([mid], |r| r.get::<_, i64>(0)).optional()?.unwrap_or(0);
    }
    Ok(if tv && total == 0 { 45 } else { total })
}
/// Whether another file in the folder differs only by a disc or part number.
fn in_parts(path: &Path) -> Result<bool> {
    static PARTS: LazyLock<[regex::Regex; 2]> = LazyLock::new(|| {
        ["[0-9]+", "[a-d]+"].map(|end| {
            regex::Regex::new(&format!(
                r"(?i)[ _.-]*(?:cd|dvd|p(?:(?:ar)?t)?|dis[ck])[ _.-]*{end}"
            ))
            .unwrap()
        })
    });
    let folder = path.parent().context("Missing folder")?;
    let own = path.to_string_lossy();
    if !PARTS.iter().any(|r| r.is_match(&own)) {
        return Ok(false);
    }
    let mut names = vec![];
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            names.push(entry.path().to_string_lossy().into_owned());
        }
    }
    Ok(PARTS.iter().any(|r| {
        let same = r.replace_all(&own, "");
        names.iter().filter(|n| r.replace_all(n, "") == same).count() > 1
    }))
}
fn channels(stream: &Value) -> f64 {
    let layout = stream["layout"].as_str().unwrap_or("");
    layout
        .get(..3)
        .filter(|s| s.as_bytes()[1] == b'.')
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|n| *n > 0.0)
        .unwrap_or_else(|| number(&stream["channels"]))
}
fn audio_codec(stream: &Value) -> String {
    let get = |key: &str| stream[key].as_str().unwrap_or("").trim();
    let (codec, id, profile) = (get("codec"), get("codecId"), get("profile"));
    match (codec, id, profile) {
        ("", ..) => "",
        (_, "thd+", _) | ("truehd", _, "Dolby TrueHD + Dolby Atmos") => "TrueHD Atmos",
        ("truehd", ..) => "TrueHD",
        ("flac", ..) => "FLAC",
        ("dts", _, "DTS:X" | "DTS-HD MA + DTS:X" | "DTS-HD MA + DTS:X IMAX") => "DTS-X",
        ("dts", _, "DTS-HD MA" | "DTS-ES" | "DTS-HD HRA" | "DTS Express" | "DTS 96/24") => profile,
        ("dts", ..) => "DTS",
        (_, "ec+3", _) | ("eac3", _, "Dolby Digital Plus + Dolby Atmos") => "EAC3 Atmos",
        ("eac3", ..) => "EAC3",
        ("ac3", ..) => "AC3",
        ("aac", "A_AAC/MPEG4/LC/SBR", _) | ("aac", _, "HE-AAC") => "HE-AAC",
        ("aac", _, "xHE-AAC") => "xHE-AAC",
        ("aac", ..) => "AAC",
        ("mp3", ..) => "MP3",
        ("mp2", ..) => "MP2",
        ("opus", ..) => "Opus",
        ("vorbis", ..) => "Vorbis",
        ("wmav1" | "wmav2" | "wmapro", ..) => "WMA",
        _ if codec.starts_with("pcm_") || codec.starts_with("adpcm_") => "PCM",
        _ => codec,
    }
    .to_owned()
}
/// The release name decides between names for the same codec, such as x264 and AVC.
fn video_codec(info: &Value, release: &str) -> String {
    let (codec, id) = (
        info["codec"].as_str().unwrap_or("").trim(),
        info["codecId"].as_str().unwrap_or(""),
    );
    let release = release.to_lowercase();
    let named = |names: [&'static str; 3]| {
        names
            .into_iter()
            .find(|n| release.contains(&n.to_lowercase()))
            .unwrap_or(names[2])
    };
    match (codec, id) {
        ("", _) => "",
        (_, "x264" | "x265" | "x266") => id,
        ("h264", _) => named(["AVC", "x264", "h264"]),
        ("hevc", _) => named(["HEVC", "x265", "h265"]),
        ("vvc", _) => named(["VVC", "x266", "h266"]),
        ("mpeg2video", _) => "MPEG2",
        ("mpeg1video", _) => "MPEG",
        _ if codec == "mpeg4" || codec.contains("msmpeg4") => {
            match id.to_ascii_uppercase().as_str() {
                "XVID" => "XviD",
                "DIV3" | "DX50" | "DIVX" => "DivX",
                _ => "",
            }
        }
        ("vc1", _) => "VC1",
        ("av1", _) => "AV1",
        _ if codec.contains("vp6") => "VP6",
        ("vp7", _) => "VP7",
        ("vp8", _) => "VP8",
        ("vp9", _) => "VP9",
        ("wmv1" | "wmv2" | "wmv3", _) => "WMV",
        (
            "qtrle" | "rpza" | "rv10" | "rv20" | "rv30" | "rv40" | "cinepak" | "rawvideo"
            | "msvideo1",
            _,
        ) => "",
        _ => codec,
    }
    .to_owned()
}
/// The mediaInfo object of both APIs.
pub fn resource(info: &Value, release: &str) -> Value {
    let list = |key: &str| info[key].as_array().cloned().unwrap_or_default();
    let (audio, subtitles) = (list("audio"), list("subtitles"));
    let codes = |streams: &[Value]| {
        streams
            .iter()
            .filter_map(|s| s["language"].as_str())
            .collect::<Vec<_>>()
            .join("/")
    };
    let first = audio.first().cloned().unwrap_or_default();
    let total = number(&info["seconds"]) as i64;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    let range = info["range"].as_str().unwrap_or("");
    let mut out = json!({
        "audioBitrate":first["bitrate"].as_i64().unwrap_or(0),"audioChannels":channels(&first),"audioCodec":audio_codec(&first),
        "audioLanguages":codes(&audio),"audioStreamCount":audio.len(),
        "videoBitDepth":info["depth"],"videoBitrate":info["bitrate"],"videoCodec":video_codec(info,release),"videoFps":info["fps"],
        "videoDynamicRange":if range.is_empty(){""}else{"HDR"},"videoDynamicRangeType":range,
        "resolution":format!("{}x{}",info["width"],info["height"]),
        "runTime":if hours>0{format!("{hours}:{minutes:02}:{seconds:02}")}else{format!("{minutes}:{seconds:02}")},
        "scanType":if info["interlaced"]==true{"Interlaced"}else{"Progressive"},"subtitles":codes(&subtitles)
    });
    out["audioStreams"] = audio
        .iter()
        .map(|s| json!({"language":s["language"],"codec":audio_codec(s),"profile":s["profile"],"channels":channels(s),"channelPositions":s["layout"],"bitrate":s["bitrate"],"title":s["title"]}))
        .collect();
    out["subtitleStreams"] = subtitles
        .iter()
        .map(|s| json!({"language":s["language"],"format":s["codec"],"title":s["title"],"forced":s["forced"],"hearingImpaired":s["hearingImpaired"]}))
        .collect();
    out
}

#[test]
fn stream_details() {
    for (pixels, bits) in [
        ("yuv420p", 8),
        ("yuv420p10le", 10),
        ("p010le", 10),
        ("gbrp12le", 12),
        ("rgb48be", 16),
        ("nv12", 8),
        ("", 8),
    ] {
        assert_eq!(depth(pixels), bits, "{pixels}");
    }
    let pq = json!({"color_transfer":"smpte2084","color_primaries":"bt2020"});
    let vision = |id: i64| json!({"side_data_type":"DOVI configuration record","dv_bl_signal_compatibility_id":id});
    let plus = json!({"side_data_type":"HDR Dynamic Metadata SMPTE2094-40 (HDR10+)"});
    let light = json!({"side_data_type":"Content light level metadata"});
    assert_eq!(dynamic_range(10, &pq, &[]), "PQ");
    assert_eq!(dynamic_range(10, &pq, &[&light]), "HDR10");
    assert_eq!(dynamic_range(10, &pq, &[&plus, &light]), "HDR10Plus");
    assert_eq!(dynamic_range(10, &pq, &[&vision(1)]), "DV HDR10");
    assert_eq!(dynamic_range(10, &pq, &[&vision(5)]), "DV");
    assert_eq!(dynamic_range(8, &pq, &[&light]), "");
    let at = |w: i64, h: i64| resolution(&json!({"width":w,"height":h}));
    assert_eq!(
        [at(3840, 1600), at(1920, 800), at(1440, 1080), at(1280, 534), at(1024, 576), at(720, 480), at(0, 0)],
        [2160, 1080, 1080, 720, 576, 480, 0]
    );
    let sound = |codec: &str, id: &str, profile: &str| audio_codec(&json!({"codec":codec,"codecId":id,"profile":profile}));
    assert_eq!(sound("eac3", "ec+3", ""), "EAC3 Atmos");
    assert_eq!(sound("dts", "", "DTS-HD MA"), "DTS-HD MA");
    assert_eq!(sound("pcm_s16le", "", ""), "PCM");
    assert_eq!(video_codec(&json!({"codec":"hevc"}), "Film.2010.x265"), "x265");
    assert_eq!(seconds(&json!({"tags":{"DURATION":"01:00:02.500000000"}})), 3602.5);
}
