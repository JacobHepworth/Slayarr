//! Message services: each gets a heading and a line of text, or a card built from the notice.
use super::*;
use fields::{Choices, Input, Settings, field};
use http::Request;
use services::{Kind, PLAIN};

const PRIORITIES: Choices = &[(-2, "Silent"), (-1, "Quiet"), (0, "Normal"), (1, "High"), (2, "Emergency")];
const FILM_LINKS: Choices = &[(0, "TMDb"), (1, "IMDb"), (2, "Trakt")];
const SERIES_LINKS: Choices = &[(0, "IMDb"), (1, "TVDb"), (2, "TVMaze"), (3, "Trakt")];
const TEST: &str = "This is a test message from Slayarr";

/// Which headings carry the name of the application.
#[derive(Clone, Copy, PartialEq)]
pub enum Named {
    Never,
    Always,
    /// Not on series that are added or deleted, or on deleted episodes.
    Mostly,
    /// Only what concerns the application itself.
    System,
}
fn event(n: &Value) -> &str {
    n["event"].as_str().unwrap_or_default()
}
fn is_tv(n: &Value) -> bool {
    n["tv"] == true
}
pub fn message(n: &Value) -> &str {
    n["message"].as_str().unwrap_or_default()
}
/// The page that a tap on the message opens.
fn target(n: &Value) -> Option<&str> {
    n["request"]["url"].as_str()
}
/// `upgraded` is for services that name an upgrade apart from a first download.
pub fn heading(n: &Value, named: Named, upgraded: bool) -> String {
    let tv = is_tv(n);
    let better = upgraded && n["replaced"].as_array().is_some_and(|a| !a.is_empty());
    let text = match event(n) {
        "test" => "Test Notification",
        "grab" if tv => "Episode Grabbed",
        "grab" => "Movie Grabbed",
        "download" if tv => "Episode Downloaded",
        "download" if better => "Movie Upgraded",
        "download" => "Movie Downloaded",
        "complete" => "Import Complete",
        "added" if tv => "Series Added",
        "added" => "Movie Added",
        "deleted" if tv => "Series Deleted",
        "deleted" => "Movie Deleted",
        "fileDeleted" if tv => "Episode Deleted",
        "fileDeleted" => "Movie File Deleted",
        "health" => "Health Check Failure",
        "restored" => "Health Check Restored",
        "update" => "Application Updated",
        "request" => "New Request",
        _ => "Manual Interaction",
    };
    let branded = match named {
        Named::Never => false,
        Named::Always => true,
        Named::Mostly => !(tv && matches!(event(n), "added" | "deleted" | "fileDeleted")),
        Named::System => matches!(event(n), "health" | "restored" | "update" | "manual" | "request"),
    };
    if branded { format!("Slayarr - {text}") } else { text.into() }
}
fn trial() -> Value {
    json!({"event":"test","message":TEST})
}
fn picture<'a>(n: &'a Value, kind: &str) -> Option<&'a str> {
    n["media"]["images"].as_array()?.iter().find(|i| i["coverType"] == kind)?["remoteUrl"].as_str()
}
/// (Type, label, address) of the chosen pages about the title, in the order they were chosen.
fn links(s: &Settings, n: &Value) -> Vec<(i64, &'static str, String)> {
    let media = &n["media"];
    if media.is_null() {
        return vec![];
    }
    let imdb = media["imdbId"].as_str().filter(|id| !id.is_empty());
    let id = |key: &str| media[key].as_i64().filter(|id| *id > 0);
    let tv = is_tv(n);
    s.numbers(if tv { "sonarr.metadataLinks" } else { "radarr.metadataLinks" })
        .into_iter()
        .filter_map(|link| {
            let (label, url) = match (tv, link) {
                (false, 0) => ("TMDb", format!("https://www.themoviedb.org/movie/{}", id("tmdbId")?)),
                (false, 1) | (true, 0) => ("IMDb", format!("https://www.imdb.com/title/{}", imdb?)),
                (false, 2) => ("Trakt", format!("https://trakt.tv/movies/{}", imdb?)),
                (true, 1) => ("TVDb", format!("http://www.thetvdb.com/?tab=series&id={}", id("tvdbId")?)),
                (true, 3) => ("Trakt", format!("http://trakt.tv/search/tvdb/{}?id_type=show", id("tvdbId")?)),
                _ => return None,
            };
            Some((link, label, url))
        })
        .collect()
}
fn filled(text: &str) -> Option<&str> {
    Some(text).filter(|t| !t.trim().is_empty())
}
fn post(url: &str, pairs: &[(&str, &str)]) -> Result<()> {
    Request::post(url).form(pairs).ok()?;
    Ok(())
}
/// Sends to each of several places. One that fails doesn't keep the message from the others.
fn each<T>(places: &[T], send: impl Fn(&T) -> Result<()>) -> Result<()> {
    let failed: Vec<_> = places.iter().filter_map(|p| send(p).err()).collect();
    if failed.len() == places.len() {
        return failed.into_iter().next().map_or(Ok(()), Err);
    }
    ensure!(failed.is_empty(), "Unable to send to every recipient. {}", failed[0]);
    Ok(())
}
fn between(s: &Settings, key: &str, label: &str, range: std::ops::RangeInclusive<i64>) -> Result<()> {
    ensure!(range.contains(&s.number(key)), "{label} must be between {} and {}", range.start(), range.end());
    Ok(())
}
fn optional_url(s: &Settings, key: &str, label: &str) -> Result<()> {
    filled(&s.text(key)).map_or(Ok(()), |url| fields::url(label, url))
}

pub const APPRISE: Kind = Kind {
    name: "Apprise",
    title: "Apprise",
    fields: &[
        field("serverUrl", "Server URL", Input::Url).needed().help("Address of your Apprise server, with its port if it needs one"),
        field("configurationKey", "Configuration key", Input::Text).help("Name of a configuration saved on the server. Leave blank when you use stateless URLs"),
        field("statelessUrls", "Stateless URLs", Input::Text).help("One or more Apprise addresses, separated by commas. Leave blank when you use a configuration key"),
        field("notificationType", "Notification type", Input::Pick(&[(0, "Info"), (1, "Success"), (2, "Warning"), (3, "Failure")])),
        field("tags", "Tags", Input::Words).help("Only tell the services with these tags"),
        field("includePoster", "Include poster", Input::Flag),
        field("authUsername", "Username", Input::User),
        field("authPassword", "Password", Input::Password),
    ],
    check: |s| {
        let (key, urls) = (s.text("configurationKey"), s.text("statelessUrls"));
        ensure!(filled(&key).is_some() != filled(&urls).is_some(), "Use either a configuration key or stateless URLs");
        ensure!(key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'), "A configuration key has only a-z, 0-9 and -");
        ensure!(filled(&urls).is_none() || s.words("tags").is_empty(), "Stateless URLs don't support tags");
        Ok(())
    },
    test: |s| apprise(s, &trial()),
    send: apprise,
    address: |s| Some(s.text("serverUrl")),
    ..PLAIN
};
fn apprise(s: &Settings, n: &Value) -> Result<()> {
    let text = if event(n) == "added" && !is_tv(n) {
        format!("{} ({}) added to library", n["media"]["title"].as_str().unwrap_or_default(), n["media"]["year"])
    } else {
        message(n).to_owned()
    };
    let kind = ["info", "success", "warning", "failure"][s.number("notificationType").clamp(0, 3) as usize];
    let mut body = json!({"title":heading(n, Named::Never, true),"body":text,"type":kind});
    let mut url = format!("{}/notify", s.text("serverUrl").trim_end_matches('/'));
    let key = s.text("configurationKey");
    if filled(&key).is_some() {
        url = format!("{url}/{}", http::segment(&key));
    } else {
        body["urls"] = json!(s.text("statelessUrls"));
    }
    let tags = s.words("tags");
    if !tags.is_empty() {
        body["tag"] = json!(tags.join(","));
    }
    if let Some(poster) = picture(n, "poster").filter(|_| s.flag("includePoster")) {
        body["attachment"] = json!(poster);
    }
    let mut request = Request::post(url).header("Accept", "application/json").json(&body);
    let (user, password) = (s.text("authUsername"), s.text("authPassword"));
    if filled(&user).or(filled(&password)).is_some() {
        request = request.basic(&user, &password);
    }
    request.ok()?;
    Ok(())
}

pub const GOTIFY: Kind = Kind {
    name: "Gotify",
    title: "Gotify",
    fields: &[
        field("server", "Gotify server", Input::Text).needed().help("Address of the server, starting with http:// or https://"),
        field("appToken", "App token", Input::Key).needed().help("Made by Gotify for an application"),
        field("priority", "Priority", Input::Pick(&[(0, "Min"), (2, "Low"), (5, "Normal"), (8, "High")])).or("5"),
        field("includeMoviePoster", "Include movie poster", Input::Flag).films(),
        field("includeSeriesPoster", "Include series poster", Input::Flag).tv(),
        field("metadataLinks", "Metadata links", Input::Several(FILM_LINKS)).films().help("Pages about the film to link to"),
        field("metadataLinks", "Metadata links", Input::Several(SERIES_LINKS)).tv().help("Pages about the series to link to"),
        field("preferredMetadataLink", "Preferred metadata link", Input::Pick(FILM_LINKS)).films().help("The page that opens from the notification"),
        field("preferredMetadataLink", "Preferred metadata link", Input::Pick(SERIES_LINKS)).tv().or("1").help("The page that opens from the notification"),
    ],
    check: |s| {
        fields::url("Gotify server", &s.text("server"))?;
        for app in ["radarr", "sonarr"] {
            let all = s.numbers(&format!("{app}.metadataLinks"));
            ensure!(all.is_empty() || all.contains(&s.number(&format!("{app}.preferredMetadataLink"))), "The preferred metadata link must be one of the selected links");
        }
        Ok(())
    },
    test: |s| gotify(s, &trial()),
    send: gotify,
    address: |s| Some(s.text("server")),
    ..PLAIN
};
fn gotify(s: &Settings, n: &Value) -> Result<()> {
    let tv = is_tv(n);
    let (app, poster) = if tv { ("sonarr", "sonarr.includeSeriesPoster") } else { ("radarr", "radarr.includeMoviePoster") };
    let mut text = format!("{}\n", message(n));
    let mut extra = json!({});
    let mut markdown = false;
    if let Some(url) = picture(n, "poster").filter(|_| s.flag(poster)) {
        text.push_str(&format!("\r![]({url})\n"));
        extra["bigImageUrl"] = json!(url);
        markdown = true;
    }
    let links = links(s, n);
    if !links.is_empty() {
        text.push('\n');
        markdown = true;
    }
    for (kind, label, url) in links {
        text.push_str(&format!("[{label}]({url})\n"));
        if kind == s.number(&format!("{app}.preferredMetadataLink")) {
            extra["click"] = json!({"url":url});
        }
    }
    if let Some(url) = target(n) {
        extra["click"] = json!({"url":url});
    }
    let mut extras = json!({"client::display":{"contentType":if markdown { "text/markdown" } else { "text/plain" }}});
    if extra != json!({}) {
        extras["client::notification"] = extra;
    }
    let url = format!("{}/message", s.text("server").trim_end_matches('/'));
    Request::post(http::with_query(&url, &[("token", &s.text("appToken"))]))
        .json(&json!({"title":heading(n, Named::Never, false),"message":text,"priority":s.number("priority"),"extras":extras}))
        .ok()?;
    Ok(())
}

pub const JOIN: Kind = Kind {
    name: "Join",
    title: "Join",
    fields: &[
        field("apiKey", "API key", Input::Key).needed().help("From your Join account"),
        field("deviceNames", "Device names", Input::Text).help("Full or partial names, separated by commas. Leave blank for every device"),
        field("priority", "Notification priority", Input::Pick(PRIORITIES)).or("0"),
    ],
    test: |s| join(s, &trial()),
    send: join,
    address: |_| Some(JOIN_URL.into()),
    ..PLAIN
};
const JOIN_URL: &str = "https://joinjoaomgcd.appspot.com/_ah/api/messaging/v1/sendPush";
fn join(s: &Settings, n: &Value) -> Result<()> {
    let names = s.text("deviceNames");
    let device = filled(&names).map_or(("deviceId", "group.all"), |names| ("deviceNames", names));
    let url = http::with_query(JOIN_URL, &[device, ("apikey", &s.text("apiKey")), ("title", &heading(n, Named::Always, false)), ("text", message(n)), ("priority", &s.number("priority").to_string())]);
    let answer = Request::get(url).ok()?.json()?;
    ensure!(answer["userAuthError"] != true, "Join rejected the API key");
    ensure!(answer["success"] == true, "{}", answer["errorMessage"].as_str().unwrap_or("Join did not accept the message"));
    Ok(())
}

pub const MAILGUN: Kind = Kind {
    name: "MailGun",
    title: "Mailgun",
    fields: &[
        field("apiKey", "API key", Input::Key).needed().help("From your Mailgun account"),
        field("useEuEndpoint", "Use EU endpoint", Input::Flag).help("For an account in Mailgun's European region"),
        field("from", "From address", Input::Text).needed(),
        field("senderDomain", "Sender domain", Input::Text),
        field("recipients", "Recipient addresses", Input::Words).needed(),
    ],
    test: |s| mailgun(s, &trial()),
    send: mailgun,
    address: |s| Some(mailgun_url(s).into()),
    ..PLAIN
};
fn mailgun_url(s: &Settings) -> &'static str {
    if s.flag("useEuEndpoint") { "https://api.eu.mailgun.net/v3" } else { "https://api.mailgun.net/v3" }
}
fn mailgun(s: &Settings, n: &Value) -> Result<()> {
    let named = if event(n) == "restored" { Named::Always } else { Named::Never };
    let text = if event(n) == "fileDeleted" { format!("{} deleted.", message(n)) } else { message(n).into() };
    let (from, subject, all) = (s.text("from"), heading(n, named, true), s.words("recipients"));
    let mut form = vec![("from", from.as_str())];
    form.extend(all.iter().map(|to| ("to", to.as_str())));
    form.extend([("subject", subject.as_str()), ("text", &text)]);
    Request::post(format!("{}/{}/messages", mailgun_url(s), http::segment(&s.text("senderDomain")))).basic("api", &s.text("apiKey")).form(&form).ok()?;
    Ok(())
}

pub const NOTIFIARR: Kind = Kind {
    name: "Notifiarr",
    title: "Notifiarr",
    events: services::EVERYTHING,
    fields: &[field("apiKey", "API key", Input::Key).needed().help("From your Notifiarr profile")],
    test: |s| notifiarr(s, &services::webhook_test(), false),
    send: |s, n| notifiarr(s, &services::payload(n), is_tv(n)),
    address: |_| Some("https://notifiarr.com".into()),
    ..PLAIN
};
fn notifiarr(s: &Settings, body: &Value, tv: bool) -> Result<()> {
    let app = if tv { "sonarr" } else { "radarr" };
    let reply = Request::post(format!("https://notifiarr.com/api/v1/notification/{app}"))
        .header("Accept", "application/json")
        .header("X-API-Key", &s.text("apiKey"))
        .json(body)
        .send()?;
    // 400 only means that this integration has no channel on Notifiarr yet.
    ensure!(reply.good() || reply.status == 400, "{}", if reply.status == 401 { "Notifiarr rejected the API key" } else { "Notifiarr is not available" });
    Ok(())
}

const NTFY_URL: &str = "https://ntfy.sh";
pub const NTFY: Kind = Kind {
    name: "Ntfy",
    title: "ntfy.sh",
    fields: &[
        field("serverUrl", "Server URL", Input::Url).help("Leave blank to use the public server, https://ntfy.sh"),
        field("accessToken", "Access token", Input::Password).help("Optional. Used before a username and password"),
        field("userName", "Username", Input::User),
        field("password", "Password", Input::Password),
        field("priority", "Priority", Input::Pick(&[(1, "Min"), (2, "Low"), (3, "Default"), (4, "High"), (5, "Max")])).or("3"),
        field("topics", "Topics", Input::Words).needed().help("Topics to send to"),
        field("tags", "Ntfy tags and emojis", Input::Words),
        field("clickUrl", "Click URL", Input::Url).help("Opens when you tap the notification"),
        field("headers", "Headers", Input::Pairs),
    ],
    check: |s| {
        optional_url(s, "serverUrl", "Server URL")?;
        optional_url(s, "clickUrl", "Click URL")?;
        let reserved = ["announcements", "app", "docs", "settings", "stats", "mytopic-rw", "mytopic-ro", "mytopic-wo"];
        for topic in s.words("topics") {
            ensure!(topic.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) && !reserved.contains(&topic.as_str()), "Invalid topic {topic}");
        }
        let (user, password) = (s.text("userName"), s.text("password"));
        ensure!(filled(&s.text("accessToken")).is_some() || filled(&user).is_some() == filled(&password).is_some(), "Enter both a username and a password");
        Ok(())
    },
    test: |s| ntfy(s, &trial()),
    send: ntfy,
    address: |s| Some(filled(&s.text("serverUrl")).unwrap_or(NTFY_URL).to_owned()),
    ..PLAIN
};
fn ntfy(s: &Settings, n: &Value) -> Result<()> {
    let (server, title, priority, click) = (s.text("serverUrl"), heading(n, Named::Mostly, false), s.number("priority").to_string(), s.text("clickUrl"));
    let server = filled(&server).unwrap_or(NTFY_URL).trim_end_matches('/');
    let tags = s.words("tags").join(",");
    let mut query = vec![("title", title.as_str()), ("message", message(n)), ("priority", &priority)];
    query.extend(filled(&tags).map(|t| ("tags", t)));
    query.extend(target(n).or(filled(&click)).map(|c| ("click", c)));
    let (token, user, password) = (s.text("accessToken"), s.text("userName"), s.text("password"));
    each(&s.words("topics"), |topic| {
        let mut request = Request::post(http::with_query(&format!("{server}/{}", http::segment(topic)), &query));
        if filled(&token).is_some() {
            request = request.header("Authorization", &format!("Bearer {token}"));
        } else if filled(&user).is_some() {
            request = request.basic(&user, &password);
        }
        for pair in s.get("headers").as_array().into_iter().flatten() {
            request = request.header(pair["key"].as_str().unwrap_or_default(), pair["value"].as_str().unwrap_or_default());
        }
        request.ok()?;
        Ok(())
    })
}

pub const PROWL: Kind = Kind {
    name: "Prowl",
    title: "Prowl",
    fields: &[
        field("apiKey", "API key", Input::Key).needed(),
        field("priority", "Priority", Input::Pick(&[(-2, "Very Low"), (-1, "Low"), (0, "Normal"), (1, "High"), (2, "Emergency")])).or("0"),
    ],
    test: |s| prowl(s, &trial()),
    send: prowl,
    address: |_| Some(PROWL_URL.into()),
    ..PLAIN
};
const PROWL_URL: &str = "https://api.prowlapp.com/publicapi/add";
fn prowl(s: &Settings, n: &Value) -> Result<()> {
    post(PROWL_URL, &[("apikey", &s.text("apiKey")), ("application", "Slayarr"), ("event", &heading(n, Named::Never, false)), ("description", message(n)), ("priority", &s.number("priority").to_string())])
}

pub const PUSHBULLET: Kind = Kind {
    name: "PushBullet",
    title: "Pushbullet",
    fields: &[
        field("apiKey", "Access token", Input::Key).needed(),
        field("deviceIds", "Device IDs", Input::Lookup("getDevices")).help("Leave blank to send to every device"),
        field("channelTags", "Channel tags", Input::Words).help("Channels to send to instead of devices"),
        field("senderId", "Sender ID", Input::Text).help("Device that the notification appears to come from. Leave blank to send it from yourself"),
    ],
    test: |s| pushbullet(s, &trial()),
    send: pushbullet,
    address: |_| Some(PUSHBULLET_URL.into()),
    action: |s, name, _| {
        if name != "getDevices" || filled(&s.text("apiKey")).is_none() {
            return Ok(json!({"options":[]}));
        }
        let found = Request::get(format!("{PUSHBULLET_URL}/devices")).basic(&s.text("apiKey"), "").ok()?.json()?;
        let mut all: Vec<_> = found["devices"].as_array().into_iter().flatten().filter_map(|d| Some((d["nickname"].as_str().filter(|n| !n.is_empty())?, d["iden"].as_str()?))).collect();
        all.sort_by_key(|d| d.0.to_lowercase());
        Ok(json!({"options":all.iter().map(|(name, id)| json!({"id":id,"name":name})).collect::<Vec<_>>()}))
    },
    ..PLAIN
};
const PUSHBULLET_URL: &str = "https://api.pushbullet.com/v2";
fn pushbullet(s: &Settings, n: &Value) -> Result<()> {
    let to = |key: &'static str, id: String| Some((key, id));
    let channels = s.words("channelTags");
    let mut places: Vec<Option<(&str, String)>> = if channels.is_empty() {
        s.words("deviceIds").into_iter().map(|id| to(if id.parse::<i64>().is_ok() { "device_id" } else { "device_iden" }, id)).collect()
    } else {
        channels.into_iter().map(|tag| to("channel_tag", tag)).collect()
    };
    if places.is_empty() {
        places.push(None);
    }
    let (title, sender) = (heading(n, Named::Mostly, false), s.text("senderId"));
    each(&places, |place| {
        let mut form: Vec<(&str, &str)> = place.iter().map(|(key, id)| (*key, id.as_str())).collect();
        form.extend([("type", "note"), ("title", &title), ("body", message(n))]);
        form.extend(filled(&sender).map(|id| ("source_device_iden", id)));
        Request::post(format!("{PUSHBULLET_URL}/pushes")).basic(&s.text("apiKey"), "").form(&form).ok()?;
        Ok(())
    })
}

pub const PUSHCUT: Kind = Kind {
    name: "Pushcut",
    title: "Pushcut",
    fields: &[
        field("notificationName", "Notification name", Input::Text).needed().help("As it is called in the Pushcut app"),
        field("apiKey", "API key", Input::Key).needed().help("Made in the account view of the Pushcut app"),
        field("timeSensitive", "Time sensitive", Input::Flag).help("Marks the notification as time sensitive"),
        field("includePoster", "Include poster", Input::Flag),
        field("metadataLinks", "Metadata links", Input::Several(FILM_LINKS)).films().help("Pages about the film to link to"),
        field("metadataLinks", "Metadata links", Input::Several(SERIES_LINKS)).tv().help("Pages about the series to link to"),
    ],
    test: |s| pushcut(s, &trial()),
    send: pushcut,
    address: |_| Some("https://api.pushcut.io".into()),
    ..PLAIN
};
fn pushcut(s: &Settings, n: &Value) -> Result<()> {
    let help = event(n) == "manual";
    // Radarr offers no Trakt button here.
    let links: Vec<_> = links(s, n).into_iter().filter(|l| !help && (is_tv(n) || l.0 != 2)).map(|(_, label, url)| json!({"name":label,"url":url})).collect();
    let text = if event(n) == "added" && is_tv(n) { format!("{} added to library", message(n)) } else { message(n).into() };
    let mut body = json!({"title":heading(n, Named::System, true),"text":text,"isTimeSensitive":s.flag("timeSensitive"),"actions":links});
    if let Some(poster) = picture(n, "poster").filter(|_| !help && s.flag("includePoster")) {
        body["image"] = json!(poster);
    }
    Request::post(format!("https://api.pushcut.io/v1/notifications/{}", http::segment(&s.text("notificationName"))))
        .header("API-Key", &s.text("apiKey"))
        .header("Accept", "application/json")
        .json(&body)
        .ok()?;
    Ok(())
}

pub const PUSHOVER: Kind = Kind {
    name: "Pushover",
    title: "Pushover",
    fields: &[
        field("apiKey", "API key", Input::Key),
        field("userKey", "User key", Input::User).needed(),
        field("devices", "Devices", Input::Words).help("Leave blank to send to every device"),
        field("priority", "Priority", Input::Pick(PRIORITIES)).or("0"),
        field("retry", "Retry", Input::Number).help("Seconds between repeats of an emergency message, at least 30"),
        field("expire", "Expire", Input::Number).help("Seconds after which an emergency message stops repeating, at most 86400"),
        field("ttl", "Time to live", Input::Number).help("Seconds after which the message is deleted from devices. 0 keeps it"),
        field("sound", "Sound", Input::Text).help("Leave blank to use the default"),
        field("encryptionKey", "Encryption key", Input::Key).tv().help("Optional. 64 hexadecimal digits that are also entered in the Pushover app"),
    ],
    check: |s| {
        if s.number("priority") == 2 {
            between(s, "retry", "Retry", 30..=86400)?;
        }
        ensure!(s.number("ttl") >= 0, "Time to live can't be negative");
        let key = s.text("sonarr.encryptionKey");
        ensure!(filled(&key).is_none() || digits(&key).is_some(), "The encryption key must have 64 hexadecimal digits");
        Ok(())
    },
    test: |s| pushover(s, &trial()),
    send: pushover,
    address: |_| Some(PUSHOVER_URL.into()),
    ..PLAIN
};
const PUSHOVER_URL: &str = "https://api.pushover.net/1/messages.json";
fn digits(key: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if key.len() != 64 || !key.is_ascii() {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&key[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}
fn pushover(s: &Settings, n: &Value) -> Result<()> {
    let mut title = heading(n, Named::Never, false);
    let mut text = message(n).to_owned();
    let key = digits(&s.text("sonarr.encryptionKey"));
    if let Some(key) = &key {
        title = cipher::seal(key, title.as_bytes())?;
        text = cipher::seal(key, text.as_bytes())?;
    }
    let number = |key: &str| s.number(key).to_string();
    let (priority, retry, expire, ttl, sound) = (number("priority"), number("retry"), number("expire"), number("ttl"), s.text("sound"));
    let (token, user, devices) = (s.text("apiKey"), s.text("userKey"), s.words("devices").join(","));
    let mut form = vec![("token", token.as_str()), ("user", &user), ("device", &devices), ("title", &title), ("message", &text), ("priority", &priority)];
    if priority == "2" {
        form.extend([("retry", retry.as_str()), ("expire", &expire)]);
    }
    if s.number("ttl") > 0 {
        form.push(("ttl", &ttl));
    }
    form.extend(filled(&sound).map(|v| ("sound", v)));
    if key.is_some() {
        form.push(("encrypted", "1"));
    } else if let Some(url) = target(n) {
        form.push(("url", url));
    }
    post(PUSHOVER_URL, &form)
}

pub const PUSHSAFER: Kind = Kind {
    name: "Pushsafer",
    title: "Pushsafer",
    app: "radarr",
    fields: &[
        field("apiKey", "API key", Input::Key).needed(),
        field("deviceIds", "Device IDs", Input::Words).help("Devices or a device group. Leave blank to send to every device"),
        field("priority", "Priority", Input::Pick(PRIORITIES)).or("0"),
        field("retry", "Retry", Input::Number).help("Seconds between repeats of an emergency message, at least 60"),
        field("expire", "Expire", Input::Number).help("Seconds after which an emergency message stops repeating, at most 10800"),
        field("sound", "Sound", Input::Text).help("0 to 62. Leave blank to use the default"),
        field("vibration", "Vibration", Input::Text).help("1 to 3. Leave blank to use the default of the device"),
        field("icon", "Icon", Input::Text).help("1 to 181. Leave blank to use the default"),
        field("iconColor", "Icon color", Input::Text).help("For example #ff0000. Leave blank to use the default"),
    ],
    check: |s| {
        if s.number("priority") == 2 {
            between(s, "retry", "Retry", 60..=10800)?;
            between(s, "expire", "Expire", 60..=10800)?;
        }
        for (key, label, range) in [("sound", "Sound", 0..=62), ("vibration", "Vibration", 1..=3), ("icon", "Icon", 1..=181)] {
            let text = s.text(key);
            ensure!(filled(&text).is_none() || text.trim().parse().is_ok_and(|n| range.contains(&n)), "{label} must be between {} and {}", range.start(), range.end());
        }
        let color = s.text("iconColor");
        ensure!(
            filled(&color).is_none() || color.strip_prefix('#').is_some_and(|c| matches!(c.len(), 3 | 6) && c.bytes().all(|b| b.is_ascii_hexdigit())),
            "Icon color must look like #ff0000"
        );
        Ok(())
    },
    test: |s| pushsafer(s, &trial()),
    // Films only, but a connection for everything also hears of series. Those are left out.
    send: |s, n| if is_tv(n) { Ok(()) } else { pushsafer(s, n) },
    address: |_| Some("https://pushsafer.com".into()),
    ..PLAIN
};
fn pushsafer(s: &Settings, n: &Value) -> Result<()> {
    let names = [("s", "sound"), ("v", "vibration"), ("i", "icon"), ("c", "iconColor")].map(|(short, key)| (short, s.text(key)));
    let (key, devices, title) = (s.text("apiKey"), s.words("deviceIds").join("|"), heading(n, Named::Never, false));
    let (priority, retry, expire) = (s.number("priority").to_string(), s.number("retry").to_string(), s.number("expire").to_string());
    let mut form = vec![("k", key.as_str()), ("d", &devices), ("t", &title), ("m", message(n)), ("pr", &priority)];
    if priority == "2" {
        form.extend([("re", retry.as_str()), ("ex", &expire)]);
    }
    form.extend(names.iter().filter_map(|(short, value)| Some((*short, filled(value)?))));
    // Pushsafer reports its own errors with unusual success codes.
    match Request::post("https://pushsafer.com/api").form(&form).ok()?.status {
        200 => Ok(()),
        250 => bail!("Pushsafer rejected the API key"),
        270 => bail!("Pushsafer doesn't know this device ID"),
        275 => bail!("Pushsafer doesn't know this device group"),
        code => bail!("Pushsafer did not accept the message ({code})"),
    }
}

pub const SENDGRID: Kind = Kind {
    name: "SendGrid",
    title: "SendGrid",
    fields: &[
        field("apiKey", "API key", Input::Key).needed().help("From your SendGrid account"),
        field("from", "From address", Input::Text).needed(),
        field("recipients", "Recipient addresses", Input::Words).needed(),
    ],
    check: |s| {
        for address in s.words("recipients").iter().chain([&s.text("from")]) {
            ensure!(address.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()), "{address} is not a valid email address");
        }
        Ok(())
    },
    test: |s| sendgrid(s, &trial()),
    send: sendgrid,
    address: |_| Some("https://api.sendgrid.com".into()),
    ..PLAIN
};
fn sendgrid(s: &Settings, n: &Value) -> Result<()> {
    let to: Vec<_> = s.words("recipients").iter().map(|a| json!({"email":a})).collect();
    Request::post("https://api.sendgrid.com/v3/mail/send")
        .header("Authorization", &format!("Bearer {}", s.text("apiKey")))
        .json(&json!({"content":[{"type":"text/plain","value":message(n)}],"from":{"email":s.text("from")},"personalizations":[{"to":to,"subject":heading(n, Named::Never, false)}]}))
        .ok()?;
    Ok(())
}

pub const SIGNAL: Kind = Kind {
    name: "Signal",
    title: "Signal",
    fields: &[
        field("host", "Host", Input::Text).needed().help("Where signal-cli-rest-api runs"),
        field("port", "Port", Input::Number).needed(),
        field("useSsl", "Use SSL", Input::Flag),
        field("senderNumber", "Sender number", Input::Key).needed().help("Phone number registered with signal-cli"),
        field("receiverId", "Group ID or phone number", Input::Text).needed(),
        field("authUsername", "Username", Input::User),
        field("authPassword", "Password", Input::Password),
    ],
    check: |s| fields::url("Host", &signal_url(s)),
    test: |s| signal(s, &trial()),
    send: signal,
    address: |s| Some(signal_url(s)),
    ..PLAIN
};
fn signal_url(s: &Settings) -> String {
    format!("{}://{}:{}/v2/send", if s.flag("useSsl") { "https" } else { "http" }, s.text("host"), s.number("port"))
}
fn signal(s: &Settings, n: &Value) -> Result<()> {
    let text = format!("{}\n{}\n", heading(n, Named::Never, false), message(n));
    let mut request = Request::post(signal_url(s)).json(&json!({"message":text,"number":s.text("senderNumber"),"recipients":[s.text("receiverId")]}));
    let (user, password) = (s.text("authUsername"), s.text("authPassword"));
    if filled(&user).is_some() && filled(&password).is_some() {
        request = request.basic(&user, &password);
    }
    request.ok()?;
    Ok(())
}

pub const SIMPLEPUSH: Kind = Kind {
    name: "Simplepush",
    title: "Simplepush",
    fields: &[
        field("key", "Key", Input::Key).needed(),
        field("event", "Event", Input::Text).help("Changes how the message behaves, as set up in the Simplepush app"),
    ],
    test: |s| simplepush(s, &trial()),
    send: simplepush,
    address: |_| Some(SIMPLEPUSH_URL.into()),
    ..PLAIN
};
const SIMPLEPUSH_URL: &str = "https://api.simplepush.io/send";
fn simplepush(s: &Settings, n: &Value) -> Result<()> {
    post(SIMPLEPUSH_URL, &[("key", &s.text("key")), ("event", &s.text("event")), ("title", &heading(n, Named::Never, false)), ("msg", message(n))])
}

pub const TELEGRAM: Kind = Kind {
    name: "Telegram",
    title: "Telegram",
    fields: &[
        field("botToken", "Bot token", Input::Key).needed(),
        field("chatId", "Chat ID", Input::Text).needed().help("Start a conversation with the bot or add it to your group first"),
        field("topicId", "Topic ID", Input::Text).help("Leave blank to use the general topic of a supergroup"),
        field("sendSilently", "Send silently", Input::Flag).help("Without a sound"),
        field("includeAppNameInTitle", "Include Slayarr in title", Input::Flag),
        field("includeInstanceNameInTitle", "Include instance name in title", Input::Flag),
        field("metadataLinks", "Metadata links", Input::Several(FILM_LINKS)).films().help("Pages about the film to link to"),
        field("metadataLinks", "Metadata links", Input::Several(SERIES_LINKS)).tv().help("Pages about the series to link to"),
        field("linkPreview", "Link preview", Input::Pick(&[(-1, "None"), (0, "IMDb"), (2, "TVMaze"), (3, "Trakt")])).tv().or("-1").help("Which link is shown as a preview"),
    ],
    check: |s| {
        let topic = s.text("topicId");
        ensure!(filled(&topic).is_none() || topic.parse::<i64>().is_ok_and(|n| n > 1), "Topic ID must be greater than 1 or empty");
        let preview = s.number("sonarr.linkPreview");
        ensure!(preview < 0 || s.numbers("sonarr.metadataLinks").contains(&preview), "The link preview must be one of the selected metadata links");
        Ok(())
    },
    test: |s| telegram(s, &trial()),
    send: telegram,
    address: |_| Some("https://api.telegram.org".into()),
    ..PLAIN
};
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}
fn telegram(s: &Settings, n: &Value) -> Result<()> {
    let named = if s.flag("includeAppNameInTitle") { Named::Always } else { Named::Never };
    let mut title = if event(n) == "complete" {
        let mut n = n.clone();
        n["event"] = json!("download");
        heading(&n, named, true)
    } else {
        heading(n, named, true)
    };
    if s.flag("includeInstanceNameInTitle") {
        title.push_str(" - Slayarr");
    }
    let links = if event(n) == "manual" && !is_tv(n) { vec![] } else { links(s, n) };
    let mut text = format!("<b>{}</b>\n{}\n", escaped(&title), escaped(message(n)));
    for (_, label, url) in &links {
        text.push_str(&format!("<a href=\"{url}\">{label}</a>\n"));
    }
    let mut body = json!({"chat_id":s.text("chatId"),"parse_mode":"HTML","text":text,"disable_notification":s.flag("sendSilently")});
    if let Ok(topic) = s.text("topicId").parse::<i64>() {
        body["message_thread_id"] = json!(topic);
    }
    if is_tv(n) {
        let preview = s.number("sonarr.linkPreview");
        body["link_preview_options"] = json!({"is_disabled":preview < 0});
        if let Some((_, _, url)) = links.iter().find(|l| l.0 == preview) {
            body["link_preview_options"]["url"] = json!(url);
        }
    }
    Request::post(format!("https://api.telegram.org/bot{}/sendmessage", s.text("botToken").trim())).header("Accept", "application/json").json(&body).ok()?;
    Ok(())
}

pub const SLACK: Kind = Kind {
    name: "Slack",
    title: "Slack",
    events: services::EVERYTHING,
    not_films: &["complete", "added"],
    fields: &[
        field("webHookUrl", "Webhook URL", Input::Url).needed().help("Address of an incoming webhook of your Slack channel"),
        field("username", "Username", Input::User).needed().help("Name to post as"),
        field("icon", "Icon", Input::Text).help("An emoji such as :ghost: or the address of a picture"),
        field("channel", "Channel", Input::Text).help("Replaces the default channel of the webhook, for example #other-channel"),
    ],
    test: |s| slack(s, "Test message from Slayarr", vec![]),
    send: |s, n| {
        let (title, text) = (n["media"]["title"].as_str().unwrap_or("Slayarr"), message(n));
        let tv = is_tv(n);
        let card = |color: &str| vec![json!({"title":title,"text":text,"color":color})];
        let own = |color: &str| vec![json!({"title":"Slayarr","text":text,"color":color})];
        let release = |color: &str| vec![json!({"fallback":text,"title":title,"text":text,"color":color})];
        let source = n["health"]["type"].as_str().unwrap_or_default();
        let (line, cards) = match event(n) {
            "grab" => (format!("Grabbed: {text}"), release("warning")),
            "download" => (format!("Imported: {text}"), release("good")),
            "complete" => (format!("Imported all expected episodes: {text}"), release("good")),
            "rename" if tv => ("Renamed".into(), vec![json!({"title":title})]),
            "rename" => ("Renamed".into(), renames(n).map(|text| json!({"title":title,"text":text})).collect()),
            // Radarr has no message for a new film here.
            "added" if tv => ("Series Added".into(), vec![json!({"title":title})]),
            "added" => return Ok(()),
            "deleted" => (heading(n, Named::Never, false), vec![json!({"title":title,"text":deleted_files(n)})]),
            "fileDeleted" if tv => ("Episode Deleted".into(), vec![json!({"title":episode_title(n)})]),
            "fileDeleted" => ("Movie File Deleted".into(), vec![json!({"title":title,"text":n["file"]["path"]})]),
            "health" => ("Health Issue".into(), vec![json!({"title":source,"text":text,"color":if n["health"]["level"] == "warning" { "warning" } else { "danger" }})]),
            "restored" => ("Health Issue Resolved".into(), vec![json!({"title":source,"text":text,"color":"good"})]),
            "update" => ("Application Updated".into(), own("good")),
            "manual" => ("Manual Interaction Required".into(), own("warning")),
            // The words are somebody else's, and Slack would call a whole channel for some.
            "request" => {
                let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                ("New Request".into(), vec![services::without_nulls(json!({"title":"Open requests","title_link":target(n),"text":text,"color":"good"}))])
            }
            _ => (text.into(), card("good")),
        };
        slack(s, &line, cards)
    },
    address: |s| Some(s.text("webHookUrl")),
    ..PLAIN
};
fn renames(n: &Value) -> impl Iterator<Item = String> + '_ {
    n["renamed"].as_array().into_iter().flatten().map(|f| format!("{} renamed to {}", f["previousRelativePath"].as_str().unwrap_or_default(), f["relativePath"].as_str().unwrap_or_default()))
}
/// The part of "Sintel - Movie removed, files were not deleted" after the title.
fn deleted_files(n: &Value) -> String {
    let title = n["media"]["title"].as_str().unwrap_or_default();
    message(n).strip_prefix(title).map_or(message(n), |t| t.trim_start_matches(" - ")).to_owned()
}
fn slack(s: &Settings, text: &str, cards: Vec<Value>) -> Result<()> {
    let mut body = json!({"text":text,"username":s.text("username")});
    if !cards.is_empty() {
        body["attachments"] = json!(cards);
    }
    let (icon, channel) = (s.text("icon"), s.text("channel"));
    if let Some(icon) = filled(&icon) {
        body[if icon.starts_with(':') && icon.ends_with(':') { "icon_emoji" } else { "icon_url" }] = json!(icon);
    }
    if let Some(channel) = filled(&channel) {
        body["channel"] = json!(channel);
    }
    Request::post(s.text("webHookUrl")).header("Accept", "application/json").json(&body).ok()?;
    Ok(())
}
/// "Series - 1x01x02 - Part 1 + Part 2", the series and its seasons, or the film with its year.
fn episode_title(n: &Value) -> String {
    let media = &n["media"];
    let title = media["title"].as_str().unwrap_or_default();
    if !is_tv(n) {
        return match media["year"].as_i64() {
            Some(year) if year > 0 => format!("{title} ({year})"),
            _ => title.into(),
        };
    }
    let rows = n["episodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let Some(first) = rows.first() else { return title.into() };
    if rows.iter().any(|r| r["seasonNumber"] != first["seasonNumber"]) {
        return format!("{title} - {}", notices::seasons(rows));
    }
    let name = |r: &Value| r["title"].as_str().unwrap_or_default().to_owned();
    if media["type"] == "daily" {
        return format!("{title} - {} - {}", first["airDate"].as_str().unwrap_or_default(), name(first));
    }
    let numbers: String = rows.iter().map(|r| format!("x{:02}", r["episodeNumber"].as_i64().unwrap_or(0))).collect();
    format!("{title} - {}{numbers} - {}", first["seasonNumber"], rows.iter().map(name).collect::<Vec<_>>().join(" + "))
}

const TWITTER_URL: &str = "https://api.twitter.com";
pub const TWITTER: Kind = Kind {
    name: "Twitter",
    title: "Twitter",
    fields: &[
        field("consumerKey", "Consumer key", Input::Key).needed().help("From your own Twitter application"),
        field("consumerSecret", "Consumer secret", Input::Key).needed().help("From your own Twitter application"),
        field("accessToken", "Access token", Input::Key).needed(),
        field("accessTokenSecret", "Access token secret", Input::Key).needed(),
        field("mention", "Mention", Input::Text).help("User to name in the message, or to send a direct message to"),
        field("directMessage", "Direct message", Input::Flag).or("true").help("Send a direct message instead of a public one"),
        field("authorizeNotification", "Connect to Twitter", Input::SignIn).or("\"startOAuth\""),
    ],
    check: |s| {
        ensure!(!s.flag("directMessage") || filled(&s.text("mention")).is_some(), "Mention should not be empty");
        Ok(())
    },
    test: |s| tweet(s, format!("Slayarr: Test Message @ {}", httpdate::fmt_http_date(std::time::SystemTime::now()))),
    send: |s, n| {
        let (tv, text) = (is_tv(n), message(n));
        let title = n["media"]["title"].as_str().unwrap_or_default();
        tweet(s, match event(n) {
            "grab" if tv => format!("Grabbed: {text}"),
            "grab" => format!("[Slayarr] Grabbed: {text}"),
            "download" | "complete" if tv => format!("Imported: {text}"),
            "download" => format!("[Slayarr] Imported: {text}"),
            "added" if !tv => format!("[Slayarr] Added: {title}"),
            "health" => format!("Health Issue: {text}"),
            "restored" => format!("Health Issue Resolved: {}", n["health"]["message"].as_str().unwrap_or_default()),
            "manual" => format!("Manual Interaction Required: {text}"),
            _ => format!("{}: {text}", heading(n, Named::Never, false)),
        })
    },
    address: |_| Some(TWITTER_URL.into()),
    action: |s, name, query| {
        let given = |key: &str| query.get(key).map(String::as_str).filter(|v| !v.trim().is_empty()).with_context(|| format!("QueryParam {key} invalid."));
        ensure!(filled(&s.text("consumerKey")).is_some() && filled(&s.text("consumerSecret")).is_some(), "Enter the consumer key and secret first");
        let ask = |path: &str, token: &str, more: (&str, &str)| -> Result<Fields> {
            let reply = signed(s, "GET", path, (token, ""), &[more], &[])?.ok()?;
            Ok(form_urlencoded::parse(&reply.body).into_owned().collect())
        };
        Ok(match name {
            "startOAuth" | "signIn" => {
                let found = ask("oauth/request_token", "", ("oauth_callback", given("callbackUrl")?))?;
                let token = found.get("oauth_token").context("Twitter sent no token")?;
                json!({"oauthUrl":format!("{TWITTER_URL}/oauth/authorize?oauth_token={}", http::segment(token))})
            }
            "getOAuthToken" => {
                let found = ask("oauth/access_token", given("oauth_token")?, ("oauth_verifier", given("oauth_verifier")?))?;
                json!({"accessToken":found.get("oauth_token"),"accessTokenSecret":found.get("oauth_token_secret")})
            }
            _ => json!({}),
        })
    },
    ..PLAIN
};
fn tweet(s: &Settings, mut text: String) -> Result<()> {
    let (token, secret, mention) = (s.text("accessToken"), s.text("accessTokenSecret"), s.text("mention"));
    let own = (token.as_str(), secret.as_str());
    let request = if s.flag("directMessage") {
        signed(s, "POST", "1.1/direct_messages/new.json", own, &[], &[("text", &text), ("screenname", &mention)])?
    } else {
        if filled(&mention).is_some() {
            text.push_str(&format!(" @{mention}"));
        }
        signed(s, "POST", "1.1/statuses/update.json", own, &[], &[("status", &text)])?
    };
    request.ok()?;
    Ok(())
}
/// A request with an OAuth 1.0a signature over its address, its own settings and its form.
fn signed(s: &Settings, method: &'static str, path: &str, (token, secret): (&str, &str), more: &[(&str, &str)], form: &[(&str, &str)]) -> Result<Request> {
    use ring::{hmac, rand::SecureRandom};
    let mut once = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut once).map_err(|_| anyhow::anyhow!("No random numbers available"))?;
    let once: String = once.iter().map(|b| format!("{b:02x}")).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs().to_string();
    let (key, url) = (s.text("consumerKey"), format!("{TWITTER_URL}/{path}"));
    let mut own = vec![("oauth_consumer_key", key.as_str()), ("oauth_nonce", &once), ("oauth_signature_method", "HMAC-SHA1"), ("oauth_timestamp", &now), ("oauth_version", "1.0")];
    if !token.is_empty() {
        own.push(("oauth_token", token));
    }
    own.extend(more);
    let mut pairs: Vec<_> = own.iter().chain(form).map(|(k, v)| (http::segment(k), http::segment(v))).collect();
    pairs.sort();
    let pairs = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let text = format!("{method}&{}&{}", http::segment(&url), http::segment(&pairs));
    let secret = format!("{}&{}", http::segment(&s.text("consumerSecret")), http::segment(secret));
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret.as_bytes()), text.as_bytes());
    let signature = http::base64(tag.as_ref());
    own.push(("oauth_signature", &signature));
    let header = own.iter().map(|(k, v)| format!("{k}=\"{}\"", http::segment(v))).collect::<Vec<_>>().join(", ");
    let request = Request::new(method, url).header("Authorization", &format!("OAuth {header}"));
    Ok(if form.is_empty() { request } else { request.form(form) })
}

const DANGER: i64 = 15749200;
const SUCCESS: i64 = 2605644;
const WARNING: i64 = 16753920;
const STANDARD: i64 = 16761392;
const UPGRADE: i64 = 4089856;
const GRAB_FILMS: Choices = &[(0, "Overview"), (1, "Rating"), (2, "Genres"), (3, "Quality"), (4, "Group"), (5, "Size"), (6, "Links"), (7, "Release"), (8, "Poster"), (9, "Fanart"), (10, "Indexer"), (11, "Custom Formats"), (12, "Custom Format Score"), (13, "Tags")];
const GRAB_TV: Choices = GRAB_FILMS.split_at(13).0;
const IMPORT_FILMS: Choices = &[(0, "Overview"), (1, "Rating"), (2, "Genres"), (3, "Quality"), (4, "Codecs"), (5, "Group"), (6, "Size"), (7, "Languages"), (8, "Subtitles"), (9, "Links"), (10, "Release"), (11, "Poster"), (12, "Fanart"), (13, "Tags"), (14, "Custom Formats"), (15, "Custom Format Score")];
const IMPORT_TV: Choices = &[(0, "Overview"), (1, "Rating"), (2, "Genres"), (3, "Quality"), (4, "Codecs"), (5, "Group"), (6, "Size"), (7, "Languages"), (8, "Subtitles"), (9, "Links"), (10, "Release"), (11, "Poster"), (12, "Fanart"), (13, "Custom Formats"), (14, "Custom Format Score")];
const HELP_FILMS: Choices = &[(0, "Overview"), (1, "Rating"), (2, "Genres"), (3, "Quality"), (4, "Group"), (5, "Size"), (6, "Links"), (7, "Download Title"), (8, "Poster"), (9, "Fanart"), (10, "Tags")];
const HELP_TV: Choices = HELP_FILMS.split_at(10).0;
const GRAB_HELP: &str = "What to show when a release is grabbed";
const IMPORT_HELP: &str = "What to show when files are imported";
const MANUAL_HELP: &str = "What to show when a download needs your help";
pub const DISCORD: Kind = Kind {
    name: "Discord",
    title: "Discord",
    events: services::EVERYTHING,
    fields: &[
        field("webHookUrl", "Webhook URL", Input::Text).needed().help("Address of a webhook of your Discord channel"),
        field("username", "Username", Input::User).help("Name to post as. Leave blank to use the webhook's own"),
        field("avatar", "Avatar", Input::Text).help("Address of a picture to use instead of the webhook's own"),
        field("author", "Author", Input::Text).help("Name shown in the card. Leave blank to use Slayarr"),
        field("grabFields", "On grab fields", Input::Several(GRAB_FILMS)).films().or("[0,1,2,3,4,5,6,7,8,9,10,11,12,13]").help(GRAB_HELP),
        field("grabFields", "On grab fields", Input::Several(GRAB_TV)).tv().or("[0,1,2,3,4,5,6,7,8,9,10,11,12]").help(GRAB_HELP),
        field("importFields", "On import fields", Input::Several(IMPORT_FILMS)).films().or("[0,1,2,3,4,5,6,7,8,9,10,11,12,13]").help(IMPORT_HELP),
        field("importFields", "On import fields", Input::Several(IMPORT_TV)).tv().or("[0,1,2,3,4,5,6,7,8,9,10,11,12]").help(IMPORT_HELP),
        field("manualInteractionFields", "On manual interaction fields", Input::Several(HELP_FILMS)).films().or("[0,1,2,3,4,5,6,7,8,9,10]").help(MANUAL_HELP),
        field("manualInteractionFields", "On manual interaction fields", Input::Several(HELP_TV)).tv().or("[0,1,2,3,4,5,6,7,8,9]").help(MANUAL_HELP),
    ],
    check: |s| fields::url("Webhook URL", &s.text("webHookUrl")),
    test: |s| discord(s, &json!({"content":"Test message from Slayarr"})),
    send: |s, n| discord(s, &card(s, n)),
    address: |s| Some(s.text("webHookUrl")),
    ..PLAIN
};
fn discord(s: &Settings, body: &Value) -> Result<()> {
    let mut body = body.clone();
    for (key, name) in [("username", "username"), ("avatar", "avatar_url")] {
        if let Some(value) = filled(&s.text(key)) {
            body[name] = json!(value);
        }
    }
    Request::post(s.text("webHookUrl")).header("Accept", "application/json").json(&body).ok()?;
    Ok(())
}
/// 900 MB, as upstream rounds sizes.
fn size(bytes: &Value) -> String {
    let mut n = bytes.as_f64().unwrap_or(0.0);
    let mut unit = 0;
    while n >= 1024.0 && unit < 6 {
        n /= 1024.0;
        unit += 1;
    }
    format!("{} {}", (n * 10.0).round() / 10.0, ["B", "KB", "MB", "GB", "TB", "PB", "EB"][unit])
}
fn pages(n: &Value) -> String {
    let media = &n["media"];
    let imdb = media["imdbId"].as_str().unwrap_or_default();
    let mut out = if is_tv(n) {
        vec![format!("[TheTVDB](https://thetvdb.com/?tab=series&id={0}) / [Trakt](https://trakt.tv/search/tvdb/{0}?id_type=show)", media["tvdbId"])]
    } else {
        vec![format!("[TMDb](https://themoviedb.org/movie/{})", media["tmdbId"])]
    };
    if !imdb.is_empty() {
        if !is_tv(n) {
            out.push(format!("[Trakt](https://trakt.tv/movies/{imdb})"));
        }
        out.push(format!("[{}](https://imdb.com/title/{imdb}/)", if is_tv(n) { "IMDB" } else { "IMDb" }));
    }
    out.join(" / ")
}
/// The name, text and width of one line of a card.
fn detail(n: &Value, label: &'static str) -> (&'static str, String, bool) {
    let media = &n["media"];
    let imported = matches!(event(n), "download" | "complete");
    let source = if imported && !(event(n) == "complete" && !n["release"].is_null()) { &n["file"] } else { &n["release"] };
    let text = |v: &Value| v.as_str().map(str::to_owned).unwrap_or_default();
    let list = |v: &Value, by: &str, most: usize| v.as_array().into_iter().flatten().filter_map(Value::as_str).take(most).collect::<Vec<_>>().join(by);
    let info = &n["file"]["mediaInfo"];
    let boxed = |v: &Value| v.as_str().map_or(String::new(), |v| format!("```{v}```"));
    let value = match label {
        "Overview" => {
            let words = text(if is_tv(n) { &n["episodes"][0]["overview"] } else { &media["overview"] });
            if words.chars().count() <= 300 { words } else { format!("{}...", words.chars().take(300).collect::<String>()) }
        }
        "Rating" => media["rating"].as_f64().map(|v| v.to_string()).unwrap_or_default(),
        "Genres" => list(&media["genres"], ", ", 5),
        "Quality" => text(&source["quality"]),
        "Codecs" if !info.is_null() => format!("{} / {} {}", text(&info["videoCodec"]), text(&info["audioCodec"]), info["audioChannels"]),
        "Group" => text(if imported && source == &n["file"] { &source["releaseGroup"] } else { &source["group"] }),
        "Size" => size(&source["size"]),
        "Languages" => list(&info["audioLanguages"], "/", 50),
        "Subtitles" => list(&info["subtitles"], "/", 50),
        "Links" => pages(n),
        "Release" if imported && source == &n["file"] => boxed(&source["sceneName"]),
        "Release" | "Download Title" => boxed(&n["release"]["title"]),
        "Indexer" => text(&n["release"]["indexer"]),
        "Custom Formats" => n["formats"]["customFormats"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str()).collect::<Vec<_>>().join("|"),
        "Custom Format Score" => n["formats"]["customFormatScore"].to_string(),
        "Tags" => list(&media["tags"], ", ", 5),
        _ => String::new(),
    };
    (if label == "Download Title" { "Download" } else { label }, value, matches!(label, "Quality" | "Codecs" | "Size"))
}
fn card(s: &Settings, n: &Value) -> Value {
    let (tv, media) = (is_tv(n), &n["media"]);
    let app = if tv { "sonarr" } else { "radarr" };
    let title = media["title"].as_str().unwrap_or_default();
    if event(n) == "rename" {
        let cards: Vec<_> = if tv { vec![json!({"title":title})] } else { renames(n).map(|text| json!({"title":title,"description":text})).collect() };
        return json!({"content":"Renamed","embeds":cards});
    }
    let author = s.text("author");
    let mut out = json!({"author":{"name":filled(&author).unwrap_or("Slayarr")},"timestamp":n["time"]});
    let mut lines = vec![];
    let mut line = |name: &str, value: String, inline: bool| {
        if !value.trim().is_empty() {
            lines.push(json!({"name":name,"value":value,"inline":inline}))
        }
    };
    if !media.is_null() {
        let id = &media[if tv { "tvdbId" } else { "tmdbId" }];
        if id.as_i64().is_some_and(|id| id > 0) {
            out["url"] = json!(if tv { format!("http://thetvdb.com/?tab=series&id={id}") } else { format!("https://www.themoviedb.org/movie/{id}") });
        }
        // Discord allows 256 characters, and a backtick would start code.
        let mut whole = episode_title(n).replace('`', "\\`");
        if whole.chars().count() > 256 {
            whole = format!("{}...", whole.chars().take(253).collect::<String>().trim_end_matches('\\'));
        }
        out["title"] = json!(whole);
    }
    let upgrade = n["replaced"].as_array().is_some_and(|a| !a.is_empty());
    let (description, color, shown, choices): (&str, i64, &str, Choices) = match event(n) {
        "grab" => (if tv { "Episode Grabbed" } else { "Movie Grabbed" }, STANDARD, "grabFields", if tv { GRAB_TV } else { GRAB_FILMS }),
        "download" => (
            match (tv, upgrade) {
                (true, true) => "Episode Upgraded",
                (true, false) => "Episode Imported",
                (false, true) => "Movie Upgraded",
                (false, false) => "Movie Imported",
            },
            if upgrade { UPGRADE } else { SUCCESS },
            "importFields",
            if tv { IMPORT_TV } else { IMPORT_FILMS },
        ),
        "complete" => ("Import Complete", SUCCESS, "importFields", IMPORT_TV),
        "added" => (if tv { "Series Added" } else { "Movie Added" }, SUCCESS, "importFields", &[]),
        "deleted" => ("", DANGER, "importFields", &[]),
        "fileDeleted" => (if tv { "Episode Deleted" } else { "Movie File Deleted" }, DANGER, "", &[]),
        "health" => ("", if n["health"]["level"] == "warning" { WARNING } else { DANGER }, "", &[]),
        "restored" => ("", SUCCESS, "", &[]),
        "update" | "request" => ("", STANDARD, "", &[]),
        _ => ("Manual interaction needed", STANDARD, "manualInteractionFields", if tv { HELP_TV } else { HELP_FILMS }),
    };
    out["color"] = json!(color);
    out["description"] = json!(description);
    let chosen = if shown.is_empty() { vec![] } else { s.numbers(&format!("{app}.{shown}")) };
    let pictures = match shown {
        "grabFields" => if tv { GRAB_TV } else { GRAB_FILMS },
        "importFields" => if tv { IMPORT_TV } else { IMPORT_FILMS },
        _ => if tv { HELP_TV } else { HELP_FILMS },
    };
    let has = |label: &str| pictures.iter().any(|c| c.1 == label && chosen.contains(&c.0));
    for (label, kind, place) in [("Poster", "poster", "thumbnail"), ("Fanart", "fanart", "image")] {
        if let Some(url) = picture(n, kind).filter(|_| has(label)) {
            out[place] = json!({"url":url});
        }
    }
    for number in &chosen {
        if let Some((_, label)) = choices.iter().find(|c| c.0 == *number) {
            let (name, value, inline) = detail(n, label);
            line(name, value, inline);
        }
    }
    match event(n) {
        "added" | "deleted" => {
            line("Links", pages(n), false);
            out["title"] = json!(title);
            if event(n) == "deleted" {
                out["description"] = json!(deleted_files(n));
            }
        }
        "fileDeleted" => {
            let reason = n["reason"].as_str().unwrap_or_default();
            line("Reason", reason.chars().take(1).flat_map(char::to_uppercase).chain(reason.chars().skip(1)).collect(), false);
            line("File name", format!("```{}```", n["file"]["path"].as_str().unwrap_or_default()), false);
        }
        "health" | "restored" => {
            let source = n["health"]["type"].as_str().unwrap_or_default();
            out["title"] = json!(if event(n) == "health" { source.to_owned() } else { format!("Health Issue Resolved: {source}") });
            out["description"] = json!(message(n));
        }
        "request" => {
            out["title"] = json!(heading(n, Named::Never, false));
            out["url"] = json!(target(n));
            out["description"] = json!(message(n));
        }
        "update" => {
            out["title"] = json!("Application Updated");
            out["description"] = Value::Null;
            line("Previous Version", n["previousVersion"].as_str().unwrap_or_default().into(), false);
            line("New Version", n["newVersion"].as_str().unwrap_or_default().into(), false);
        }
        _ => (),
    }
    out["fields"] = json!(lines);
    services::without_nulls(json!({"embeds":[out]}))
}

/// Pushover's end-to-end encryption: gzip, AES-256 in CBC mode, then HMAC-SHA256.
mod cipher {
    use super::*;
    use ring::{hmac, rand::SecureRandom};

    fn double(b: u8) -> u8 {
        b << 1 ^ if b & 0x80 != 0 { 0x1b } else { 0 }
    }
    fn substitutions() -> [u8; 256] {
        let mut table = [0x63; 256];
        let (mut p, mut q) = (1u8, 1u8);
        loop {
            // p runs through every value but zero by multiplying by 3, and q through its inverses.
            p ^= double(p);
            q ^= q << 1;
            q ^= q << 2;
            q ^= q << 4;
            if q & 0x80 != 0 {
                q ^= 0x09;
            }
            table[p as usize] = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
            if p == 1 {
                return table;
            }
        }
    }
    struct Aes {
        table: [u8; 256],
        keys: [[u8; 16]; 15],
    }
    impl Aes {
        fn new(key: &[u8; 32]) -> Self {
            let table = substitutions();
            let mut words: Vec<[u8; 4]> = key.chunks(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
            let mut round = 1u8;
            for i in 8..60 {
                let mut w = words[i - 1];
                if i % 8 == 0 {
                    w.rotate_left(1);
                    w = w.map(|b| table[b as usize]);
                    w[0] ^= round;
                    round = double(round);
                } else if i % 8 == 4 {
                    w = w.map(|b| table[b as usize]);
                }
                let before = words[i - 8];
                words.push(std::array::from_fn(|n| w[n] ^ before[n]));
            }
            Self { table, keys: std::array::from_fn(|r| std::array::from_fn(|n| words[4 * r + n / 4][n % 4])) }
        }
        fn block(&self, data: [u8; 16]) -> [u8; 16] {
            let add = |s: [u8; 16], r: usize| std::array::from_fn(|n| s[n] ^ self.keys[r][n]);
            let mut s: [u8; 16] = add(data, 0);
            for r in 1..15 {
                // Substitute bytes and shift rows in one step.
                let t: [u8; 16] = std::array::from_fn(|n| self.table[s[(n + 4 * (n % 4)) % 16] as usize]);
                s = if r == 14 {
                    t
                } else {
                    std::array::from_fn(|n| {
                        let at = |k: usize| t[n / 4 * 4 + (n + k) % 4];
                        double(at(0)) ^ double(at(1)) ^ at(1) ^ at(2) ^ at(3)
                    })
                };
                s = add(s, r);
            }
            s
        }
    }
    fn chain(key: &[u8; 32], iv: [u8; 16], plain: &[u8]) -> Vec<u8> {
        let aes = Aes::new(key);
        let pad = 16 - plain.len() % 16;
        let mut data = plain.to_vec();
        data.resize(plain.len() + pad, pad as u8);
        let (mut out, mut last) = (vec![], iv);
        for chunk in data.chunks(16) {
            last = aes.block(std::array::from_fn(|n| chunk[n] ^ last[n]));
            out.extend(last);
        }
        out
    }
    /// Gzip that stores the text as it is. Messages are too short to gain from packing.
    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
        let mut parts = data.chunks(65535).peekable();
        if data.is_empty() {
            out.extend([1, 0, 0, 0xff, 0xff]);
        }
        while let Some(part) = parts.next() {
            let n = part.len() as u16;
            out.push(parts.peek().is_none().into());
            out.extend(n.to_le_bytes());
            out.extend((!n).to_le_bytes());
            out.extend(part);
        }
        let crc = !data.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ u32::from(*b), |c, _| c >> 1 ^ if c & 1 != 0 { 0xedb8_8320 } else { 0 }));
        out.extend(crc.to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out
    }
    pub fn seal(key: &[u8; 32], text: &[u8]) -> Result<String> {
        let mut iv = [0; 16];
        ring::rand::SystemRandom::new().fill(&mut iv).map_err(|_| anyhow::anyhow!("No random numbers available"))?;
        let mut out = iv.to_vec();
        out.extend(chain(key, iv, &gzip(text)));
        let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), &out);
        out.extend(tag.as_ref());
        Ok(http::base64(&out))
    }

    #[test]
    fn blocks_match_the_published_example() {
        // FIPS 197, appendix C.3.
        let key: [u8; 32] = std::array::from_fn(|n| n as u8);
        let plain: [u8; 16] = std::array::from_fn(|n| n as u8 * 0x11);
        let coded = Aes::new(&key).block(plain);
        assert_eq!(coded.map(|b| format!("{b:02x}")).concat(), "8ea2b7ca516745bfeafc49904b496089");
        // The check value of CRC-32.
        assert_eq!(&gzip(b"123456789")[24..28], 0xcbf4_3926u32.to_le_bytes());
    }
}
