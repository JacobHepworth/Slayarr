//! Connections that don't call a web service: email and the person's own script.
use super::*;
use fields::{Input, Settings, field};
use messages::{Named, heading, message};
use ring::rand::SecureRandom;
use services::{EVERYTHING, Kind, PLAIN};
use std::io::Write;
use std::process::Stdio;

pub const EMAIL: Kind = Kind {
    name: "Email",
    title: "Email",
    fields: &[
        field("server", "Server", Input::Text).needed().help("Host name or address of the mail server"),
        field("port", "Port", Input::Number).or("587"),
        field("useEncryption", "Use encryption", Input::Pick(&[(0, "Preferred"), (1, "Always"), (2, "Never")])).help("Preferred uses encryption when the server offers it. Always uses SSL on port 465 and STARTTLS on any other"),
        field("username", "Username", Input::User),
        field("password", "Password", Input::Password),
        field("from", "From address", Input::Text).needed(),
        field("to", "Recipient addresses", Input::Words),
        field("cc", "CC addresses", Input::Words),
        field("bcc", "BCC addresses", Input::Words),
    ],
    check: |s| {
        ensure!((1..=65535).contains(&s.number("port")), "Port must be between 1 and 65535");
        let server = s.text("server");
        ensure!(!server.contains(['/', '@', '?', '#', '%']) && !server.chars().any(|c| c.is_whitespace() || c.is_control()), "Server must be a host name or address");
        address(&s.text("from"))?;
        let all = everyone(s);
        ensure!(!all.is_empty(), "Enter at least one recipient");
        for one in all {
            let (first, last) = one.split_once('@').unwrap_or_default();
            ensure!(!first.is_empty() && !last.is_empty() && address(&one)? == one, "{one} is not a valid email address");
        }
        Ok(())
    },
    test: |s| mail(s, "Slayarr - Test Notification", "Your email settings work. Slayarr can now send you notifications."),
    send: |s, n| {
        let text = message(n);
        let body = match n["event"].as_str().unwrap_or_default() {
            "grab" => format!("{text} sent to queue."),
            "download" => format!("{text} Downloaded and sorted."),
            "complete" => format!("All expected episode files in {text} downloaded and sorted."),
            "added" if n["tv"] != true => format!("{}.", text),
            "fileDeleted" => format!("{text} deleted."),
            "manual" => format!("{text} requires manual interaction."),
            _ => text.to_owned(),
        };
        let named = if n["event"] == "complete" { Named::Never } else { Named::Always };
        mail(s, &heading(n, named, false), &body)
    },
    ..PLAIN
};
fn everyone(s: &Settings) -> Vec<String> {
    ["to", "cc", "bcc"].iter().flat_map(|key| s.words(key)).collect()
}
/// The bare address in "Name <me@example.com>".
fn address(text: &str) -> Result<&str> {
    let bare = match text.split_once('<') {
        Some((_, rest)) => rest.trim_end().strip_suffix('>').unwrap_or_default(),
        None => text.trim(),
    };
    ensure!(
        !bare.is_empty() && !text.chars().any(char::is_control) && !bare.contains(['<', '>', '"', '\\', ' ']),
        "{text} is not a valid email address"
    );
    Ok(bare)
}
/// Header text. Anything but plain ASCII is wrapped as RFC 2047 describes.
fn worded(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if text.is_ascii() {
        return text;
    }
    let (mut out, mut part) = (vec![], String::new());
    for c in text.chars() {
        if part.len() + c.len_utf8() > 45 {
            out.push(std::mem::take(&mut part));
        }
        part.push(c);
    }
    out.push(part);
    out.iter().map(|p| format!("=?utf-8?B?{}?=", http::base64(p.as_bytes()))).collect::<Vec<_>>().join("\r\n ")
}
fn sender(from: &str) -> Result<String> {
    let bare = address(from)?;
    let name = from.split_once('<').map_or("", |f| f.0).trim().trim_matches('"');
    Ok(if name.is_empty() {
        bare.to_owned()
    } else if name.is_ascii() && !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ') {
        format!("\"{}\" <{bare}>", name.replace(['"', '\\'], ""))
    } else {
        format!("{} <{bare}>", worded(name))
    })
}
fn random() -> Result<String> {
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut bytes).map_err(|_| anyhow::anyhow!("No random numbers available"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn letter(s: &Settings, subject: &str, body: &str) -> Result<String> {
    let from = s.text("from");
    let domain = address(&from)?.rsplit('@').next().unwrap_or("localhost").to_owned();
    let date = httpdate::fmt_http_date(std::time::SystemTime::now()).replace("GMT", "+0000");
    let mut out = format!("From: {}\r\nDate: {date}\r\nSubject: {}\r\nMessage-ID: <{}@{domain}>\r\n", sender(&from)?, worded(subject), random()?);
    for (key, name) in [("to", "To"), ("cc", "Cc")] {
        let all = s.words(key);
        if !all.is_empty() {
            out.push_str(&format!("{name}: {}\r\n", all.join(",\r\n ")));
        }
    }
    let coded = http::base64(body.as_bytes());
    out.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n");
    for line in coded.as_bytes().chunks(76) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push_str("\r\n");
    }
    Ok(out)
}
/// A file that is gone once it is no longer needed.
pub struct Passing(std::path::PathBuf);
impl Passing {
    pub fn new(name: &str, data: &[u8]) -> Result<Self> {
        let file = Self(std::env::temp_dir().join(format!("slayarr-{name}-{}", random()?)));
        std::fs::File::create_new(&file.0)?.write_all(data)?;
        Ok(file)
    }
    pub fn path(&self) -> std::borrow::Cow<'_, str> {
        self.0.to_string_lossy()
    }
}
impl Drop for Passing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
fn mail(s: &Settings, subject: &str, body: &str) -> Result<()> {
    let (port, encryption) = (s.number("port"), s.number("useEncryption"));
    let direct = port == 465 && encryption != 2;
    let (user, password) = (s.text("username"), s.text("password"));
    let login = if user.trim().is_empty() { String::new() } else { format!("{}:{}@", http::segment(&user), http::segment(&password)) };
    let mut config = format!("url = {}\n", http::quoted(&format!("{}://{login}{}:{port}", if direct { "smtps" } else { "smtp" }, s.text("server")))?);
    match encryption {
        _ if direct => (),
        0 => config.push_str("ssl\n"),
        1 => config.push_str("ssl-reqd\n"),
        _ => (),
    }
    config.push_str(&format!("mail-from = {}\n", http::quoted(&format!("<{}>", address(&s.text("from"))?))?));
    for to in everyone(s) {
        config.push_str(&format!("mail-rcpt = {}\n", http::quoted(&format!("<{}>", address(&to)?))?));
    }
    // The settings, with the password, take curl's standard input, so the message goes through a file.
    let file = Passing::new("mail", letter(s, subject, body)?.as_bytes())?;
    config.push_str(&format!("upload-file = {}\n", http::quoted(&file.path())?));
    let mut child = http_command()
        .args(["-q", "--globoff", "-sS", "--connect-timeout", "10", "--max-time", "30", "--proto", "=smtp,smtps", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    child.stdin.take().context("Missing request stream")?.write_all(config.as_bytes())?;
    match child.wait()?.code() {
        Some(0) => Ok(()),
        Some(6 | 7) => bail!("The mail server can't be reached"),
        Some(28) => bail!("The mail server didn't answer in time"),
        Some(35 | 60 | 64) => bail!("The mail server doesn't offer the encryption you chose, or its certificate isn't trusted"),
        Some(67) => bail!("The mail server rejected the username or password"),
        code => bail!("The mail server refused the message (curl code {})", code.unwrap_or(-1)),
    }
}

pub const SCRIPT: Kind = Kind {
    name: "CustomScript",
    title: "Custom Script",
    events: EVERYTHING,
    fields: &[
        field("path", "Path", Input::Path).needed().help("Full path of an executable file inside the container"),
        field("arguments", "Arguments", Input::Retired),
    ],
    check: |s| {
        ensure!(s.text("arguments").is_empty(), "Custom scripts can't have arguments");
        script_allowed()?;
        script_path(&s.text("path"))
    },
    test: |s| {
        ensure!(std::path::Path::new(&s.text("path")).is_file(), "File does not exist");
        let common = |app: &str| [("EventType", "Test"), ("InstanceName", "Slayarr"), ("ApplicationUrl", "")].map(|(k, v)| (format!("{app}_{k}"), v.to_owned()));
        let code = run(&s.text("path"), common("Radarr").into_iter().chain(common("Sonarr")).collect())?;
        ensure!(code == 0, "Script exited with code: {code}");
        Ok(())
    },
    // As upstream, what the script returns later doesn't count.
    send: |s, n| run(&s.text("path"), variables(n)).map(|_| ()),
    ..PLAIN
};
/// Whoever runs the container can rule out scripts, whatever the settings say.
pub fn script_allowed() -> Result<()> {
    ensure!(!switched("SLAYARR_DISABLE_SCRIPTS"), "Scripts are switched off by SLAYARR_DISABLE_SCRIPTS");
    Ok(())
}
pub fn script_path(path: &str) -> Result<()> {
    ensure!(path.starts_with('/') && !path.chars().any(char::is_control) && !path.split('/').any(|p| matches!(p, "." | "..")), "Enter the full path of the script");
    for folder in ["/bin", "/boot", "/lib", "/sbin", "/proc", "/usr/bin", "/usr/sbin", "/usr/local/bin", "/usr/local/sbin"] {
        ensure!(!std::path::Path::new(path).starts_with(folder), "The script can't be in the system folder {folder}");
    }
    Ok(())
}
fn run(path: &str, all: Vec<(String, String)>) -> Result<i32> {
    script_allowed()?;
    let safe = |v: String| v.replace('\0', "");
    let status = process(path)
        .envs(all.into_iter().map(|(k, v)| (k, safe(v))))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .with_context(|| format!("The script {path} can't be started. Check that it is executable"))?;
    Ok(status.code().unwrap_or(-1))
}
/// "True", "Manual", "900": as .NET writes the values that upstream hands to a script.
pub fn plain(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(on) => if *on { "True" } else { "False" }.into(),
        Value::String(s) => s.clone(),
        // Two channels are 2, not 2.0.
        Value::Number(n) => n.as_f64().filter(|f| n.is_f64() && f.fract() == 0.).map_or_else(|| n.to_string(), |f| format!("{f:.0}")),
        v => v.to_string(),
    }
}
pub fn capital(v: &Value) -> String {
    let text = plain(v);
    let mut all = text.chars();
    all.next().map(|c| c.to_uppercase().chain(all).collect()).unwrap_or_default()
}
/// 2013-01-01 or 2013-01-01T20:00:00Z as 01/01/2013 20:00:00.
pub fn moment(v: &Value) -> String {
    let text = plain(v);
    let (date, time) = text.split_once('T').unwrap_or((&text, "00:00:00"));
    match date.split('-').collect::<Vec<_>>()[..] {
        [y, m, d] => format!("{m}/{d}/{y} {}", time.trim_end_matches('Z')),
        _ => String::new(),
    }
}
pub fn joined(all: &Value, by: &str, read: impl Fn(&Value) -> String) -> String {
    all.as_array().into_iter().flatten().map(read).collect::<Vec<_>>().join(by)
}
fn flags(v: &Value) -> String {
    let all = joined(v, ", ", plain);
    if all.is_empty() { "0".into() } else { all }
}
fn parent(path: &Value) -> String {
    path.as_str().and_then(|p| std::path::Path::new(p).parent()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}
fn variables(n: &Value) -> Vec<(String, String)> {
    let (tv, event, media) = (n["tv"] == true, n["event"].as_str().unwrap_or_default(), &n["media"]);
    let mut out: Vec<(String, String)> = vec![];
    // What concerns Slayarr itself is told in both forms.
    let apps: &[&str] = if !media.is_null() { if tv { &["Sonarr"] } else { &["Radarr"] } } else { &["Radarr", "Sonarr"] };
    let mut put = |name: &str, value: String| out.extend(apps.iter().map(|app| (format!("{app}_{name}"), value.clone())));
    put("EventType", match (event, tv) {
        ("grab", _) => "Grab",
        ("download" | "complete", _) => "Download",
        ("rename", _) => "Rename",
        ("added", false) => "MovieAdded",
        ("added", true) => "SeriesAdd",
        ("deleted", false) => "MovieDelete",
        ("deleted", true) => "SeriesDelete",
        ("fileDeleted", false) => "MovieFileDelete",
        ("fileDeleted", true) => "EpisodeFileDelete",
        ("health", _) => "HealthIssue",
        ("restored", _) => "HealthRestored",
        ("update", _) => "ApplicationUpdate",
        ("request", _) => "Request",
        _ => "ManualInteractionRequired",
    }.into());
    put("InstanceName", "Slayarr".into());
    put("ApplicationUrl", String::new());
    let title = if tv { "Series" } else { "Movie" };
    if !media.is_null() {
        for (name, key) in [("Id", "id"), ("Title", "title"), ("Year", "year"), ("Path", "path"), ("ImdbId", "imdbId"), ("TmdbId", "tmdbId")] {
            // Radarr leaves out the folder here.
            if !(name == "Path" && event == "grab" && !tv) {
                put(&format!("{title}_{name}"), plain(&media[key]));
            }
        }
        put(&format!("{title}_OriginalLanguage"), media["language"]["id"].as_i64().map_or("", languages::three_letters).into());
        put(&format!("{title}_Genres"), joined(&media["genres"], "|", plain));
        put(&format!("{title}_Tags"), joined(&media["tags"], "|", plain));
        if tv {
            put("Series_TitleSlug", services::slug(media["title"].as_str().unwrap_or_default()));
            put("Series_TvdbId", plain(&media["tvdbId"]));
            put("Series_TvMazeId", "0".into());
            put("Series_Type", capital(&media["type"]));
            put("Series_OriginalCountry", String::new());
        } else {
            if !matches!(event, "rename" | "added") {
                put("Movie_Overview", plain(&media["overview"]));
            }
            if matches!(event, "grab" | "download" | "rename") {
                put("Movie_In_Cinemas_Date", moment(&media["inCinemas"]));
                put("Movie_Physical_Release_Date", moment(&media["physicalRelease"]));
            }
        }
    }
    let (release, formats, episodes) = (&n["release"], &n["formats"], &n["episodes"]);
    let kind = capital(&json!(services::release_type(n)));
    let file = if tv { "EpisodeFile" } else { "MovieFile" };
    if matches!(event, "grab" | "download" | "complete" | "manual") {
        put("Download_Client", plain(&n["client"]));
        put("Download_Client_Type", plain(&n["clientType"]));
        put("Download_Id", plain(&n["downloadId"]));
    }
    if matches!(event, "grab" | "download" | "complete") {
        for (name, key) in [("Title", "title"), ("Indexer", "indexer"), ("Size", "size")] {
            put(&format!("Release_{name}"), plain(&release[key]));
        }
        if tv {
            put("Release_ReleaseType", if event == "download" && release.is_null() { String::new() } else { kind });
        }
    }
    let own = match event {
        "grab" => Some("Release".to_owned()),
        "download" | "complete" | "fileDeleted" => Some(file.to_owned()),
        _ => None,
    };
    if let (true, Some(own)) = (tv, &own) {
        let all = |key: &str, by: &str| joined(episodes, by, |e| plain(&e[key]));
        if event != "complete" {
            put(&format!("{own}_EpisodeCount"), episodes.as_array().map_or(0, Vec::len).to_string());
        }
        if event != "grab" {
            put(&format!("{own}_EpisodeIds"), all("id", ","));
        } else {
            // TMDB has no absolute numbers.
            put("Release_AbsoluteEpisodeNumbers", joined(episodes, ",", |_| String::new()));
        }
        put(&format!("{own}_SeasonNumber"), plain(&episodes[0]["seasonNumber"]));
        put(&format!("{own}_EpisodeNumbers"), all("episodeNumber", ","));
        put(&format!("{own}_EpisodeAirDates"), all("airDate", ","));
        put(&format!("{own}_EpisodeAirDatesUtc"), joined(episodes, ",", |e| moment(&e["airDateUtc"])));
        put(&format!("{own}_EpisodeTitles"), all("title", "|"));
        put(&format!("{own}_EpisodeOverviews"), all("overview", "|"));
        if event != "fileDeleted" {
            put(&format!("{own}_FinaleTypes"), joined(episodes, "|", |_| String::new()));
        }
    }
    if event == "grab" {
        put("Release_ReleaseGroup", plain(&release["group"]));
        put("Release_Quality", plain(&release["quality"]));
        put("Release_QualityVersion", plain(&release["qualityVersion"]));
        put(if tv { "Release_IndexerFlags" } else { "IndexerFlags" }, flags(&release["flags"]));
    }
    if let (true, Some(own)) = (matches!(event, "grab" | "download"), &own) {
        put(&format!("{own}_CustomFormat"), joined(&formats["customFormats"], "|", |f| plain(&f["name"])));
        put(&format!("{own}_CustomFormatScore"), plain(&formats["customFormatScore"]));
    }
    let f = &n["file"];
    if matches!(event, "download" | "fileDeleted") {
        for (name, key) in [("Id", "id"), ("RelativePath", "relativePath"), ("Path", "path"), ("Quality", "quality"), ("QualityVersion", "qualityVersion"), ("ReleaseGroup", "releaseGroup"), ("SceneName", "sceneName")] {
            put(&format!("{file}_{name}"), plain(&f[key]));
        }
    }
    match event {
        "download" => {
            put(&format!("{file}_SourcePath"), plain(&f["sourcePath"]));
            put(&format!("{file}_SourceFolder"), parent(&f["sourcePath"]));
            let info = &f["mediaInfo"];
            if !info.is_null() {
                for (name, key) in [("AudioChannels", "audioChannels"), ("AudioCodec", "audioCodec"), ("Height", "height"), ("Width", "width"), ("VideoCodec", "videoCodec"), ("VideoDynamicRangeType", "videoDynamicRangeType")] {
                    put(&format!("{file}_MediaInfo_{name}"), plain(&info[key]));
                }
                for (name, key) in [("AudioLanguages", "audioLanguages"), ("Languages", "audioTracks"), ("Subtitles", "subtitles")] {
                    put(&format!("{file}_MediaInfo_{name}"), joined(&info[key], " / ", plain));
                }
            }
            let old = &n["replaced"];
            let upgrade = old.as_array().is_some_and(|a| !a.is_empty());
            put("IsUpgrade", plain(&json!(upgrade)));
            if upgrade {
                put("DeletedRelativePaths", joined(old, "|", |f| plain(&f["relativePath"])));
                put("DeletedPaths", joined(old, "|", |f| plain(&f["path"])));
                put("DeletedDateAdded", joined(old, "|", |f| moment(&f["dateAdded"])));
                put("DeletedRecycleBinPaths", joined(old, "|", |f| plain(&f["recycleBinPath"])));
            }
        }
        "complete" => {
            let files = &n["files"];
            put("EpisodeFile_Count", files.as_array().map_or(0, Vec::len).to_string());
            for (name, key) in [("Ids", "id"), ("RelativePaths", "relativePath"), ("Paths", "path"), ("Qualities", "quality"), ("QualityVersions", "qualityVersion"), ("ReleaseGroups", "releaseGroup"), ("SceneNames", "sceneName")] {
                put(&format!("EpisodeFile_{name}"), joined(files, "|", |f| plain(&f[key])));
            }
            let from = if release.is_null() { f } else { release };
            put("Release_Group", plain(&from[if release.is_null() { "releaseGroup" } else { "group" }]));
            put("Release_Quality", plain(&from["quality"]));
            put("Release_QualityVersion", plain(&from["qualityVersion"]));
            put("SourcePath", plain(&n["sourcePath"]));
            put("SourceFolder", parent(&n["sourcePath"]));
            put("DestinationPath", plain(&n["destinationPath"]));
            put("DestinationFolder", parent(&n["destinationPath"]));
        }
        "rename" => {
            let all = &n["renamed"];
            for (name, key, by) in [("Ids", "id", ","), ("RelativePaths", "relativePath", "|"), ("Paths", "path", "|"), ("PreviousRelativePaths", "previousRelativePath", "|"), ("PreviousPaths", "previousPath", "|")] {
                put(&format!("{file}_{name}"), joined(all, by, |f| plain(&f[key])));
            }
        }
        "added" if !tv => put("Movie_AddMethod", capital(&n["addMethod"])),
        "deleted" => put(&format!("{title}_DeletedFiles"), plain(&n["deletedFiles"])),
        "fileDeleted" => {
            put(&format!("{file}_DeleteReason"), capital(&n["reason"]));
            if !tv {
                put("MovieFile_Size", plain(&f["size"]));
            }
        }
        "health" | "restored" => {
            let name = if event == "health" { "Health_Issue" } else { "Health_Restored" };
            put(&format!("{name}_Level"), capital(&n["health"]["level"]));
            put(&format!("{name}_Message"), plain(&n["health"]["message"]));
            put(&format!("{name}_Type"), plain(&n["health"]["type"]));
            put(&format!("{name}_Wiki"), String::new());
        }
        "request" => {
            put("Request_Message", plain(&n["message"]));
            for (name, key) in [("Person", "person"), ("Action", "action"), ("Kind", "kind"), ("Title", "title"), ("Year", "year"), ("TmdbId", "tmdbId"), ("Approved", "approved"), ("Url", "url")] {
                put(&format!("Request_{name}"), plain(&n["request"][key]));
            }
        }
        "update" => {
            put("Update_Message", plain(&n["message"]));
            put("Update_NewVersion", plain(&n["newVersion"]));
            put("Update_PreviousVersion", plain(&n["previousVersion"]));
        }
        "manual" => {
            put("Download_Size", plain(&release["size"]));
            put("Download_Title", plain(&release["title"]));
        }
        _ => (),
    }
    out
}

#[test]
fn mail_headers_stay_whole() {
    assert_eq!(address("Me <me@example.com>").unwrap(), "me@example.com");
    assert!(address("a@example.com\r\nBcc: b@example.com").is_err());
    assert_eq!(worded("a\r\nb"), "a  b");
    assert_eq!(worded("Ünï"), "=?utf-8?B?w5xuw68=?=");
    assert_eq!(sender("O'Hara, Sam <s@example.com>").unwrap(), "\"O'Hara, Sam\" <s@example.com>");
}
