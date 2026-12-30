//! Signing in at plex.tv and what an account there offers. Used by the Plex connection and watchlists.
use super::*;
use fields::{Input, field};
use http::Request;
use list_kinds::{Item, Kind, PLAIN, Reach};
use ring::rand::SecureRandom;
use std::sync::Mutex;
use std::time::Instant;

const PLEX: &str = "https://plex.tv/api/v2";

/// The name under which this installation is known to Plex. Made up once.
fn client() -> Result<String> {
    let db = open()?;
    let known = catalog::option(&db, "plex_client")?;
    if !known.is_empty() {
        return Ok(known);
    }
    let mut b = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut b).map_err(|_| anyhow::anyhow!("No random numbers available"))?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    let id = format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]);
    db.execute("INSERT OR IGNORE INTO options(name,value) VALUES('plex_client',?)", [&id])?;
    catalog::option(&db, "plex_client")
}
/// `url` with what Plex wants to know about every client, and the token if there is one.
pub fn address(url: &str, token: &str, more: &[(&str, &str)]) -> Result<String> {
    let id = client()?;
    let mut pairs = vec![("X-Plex-Client-Identifier", id.as_str()), ("X-Plex-Product", "Slayarr"), ("X-Plex-Platform", "Linux"), ("X-Plex-Device-Name", "Slayarr"), ("X-Plex-Version", env!("CARGO_PKG_VERSION"))];
    if !token.trim().is_empty() {
        pairs.push(("X-Plex-Token", token));
    }
    pairs.extend(more);
    Ok(http::with_query(url, &pairs))
}
fn ask(path: &str, token: &str, more: &[(&str, &str)]) -> Result<Value> {
    Request::get(address(&format!("{PLEX}/{path}"), token, more)?)
        .header("Accept", "application/json")
        .ok()
        .and_then(|reply| reply.json())
        .context("Unable to connect to plex.tv")
}
/// The same for whoever is signing in to Slayarr. That Plex refuses one person says nothing about the others.
pub fn personal(path: &str, token: &str, more: &[(&str, &str)]) -> Result<Value> {
    let reply = Request::get(address(&format!("{PLEX}/{path}"), token, more)?).header("Accept", "application/json").personal().seconds(15).send().context("Unable to connect to plex.tv")?;
    ensure!(!matches!(reply.status, 401 | 403), "Plex no longer accepts this sign-in");
    ensure!(reply.good(), "Plex answered with HTTP {}", reply.status);
    reply.json()
}
/// Everyone the owner of this token shares something with, as XML.
pub fn people(token: &str) -> Result<String> {
    Ok(Request::get(address("https://plex.tv/api/users", token, &[])?).personal().ok()?.text())
}
/// Plex forgets tokens that nobody uses, so each is used once a day. Failing is no problem.
pub fn keep_alive(token: &str) {
    static LAST: Mutex<Vec<(String, Instant)>> = Mutex::new(vec![]);
    if token.trim().is_empty() {
        return;
    }
    {
        let Ok(mut all) = LAST.lock() else { return };
        all.retain(|(_, at)| at.elapsed().as_secs() < 86400);
        if all.iter().any(|(t, _)| t == token) {
            return;
        }
        all.push((token.to_owned(), Instant::now()));
    }
    if let Ok(url) = address(&format!("{PLEX}/ping"), token, &[]) {
        let _ = Request::get(url).header("Accept", "application/json").send();
    }
}
/// Begins a sign-in: the address to open, and the number and code of its PIN.
pub fn start(callback: &str) -> Result<(String, i64, String)> {
    let pin = Request::post(address(&format!("{PLEX}/pins"), "", &[("strong", "true")])?).header("Accept", "application/json").personal().ok()?.json()?;
    let (id, code) = (pin["id"].as_i64().context("Plex sent no PIN")?, pin["code"].as_str().unwrap_or_default());
    let url = sign_in(callback, id, code)?["oauthUrl"].as_str().unwrap_or_default().to_owned();
    Ok((url, id, code.to_owned()))
}
/// The token of whoever used this PIN.
pub fn claimed(pin: i64, code: &str) -> Result<String> {
    let found = personal(&format!("pins/{pin}"), "", &[("code", code)])?;
    Ok(found["authToken"].as_str().filter(|t| !t.is_empty()).context("Plex did not confirm this sign-in")?.to_owned())
}
fn sign_in(callback: &str, pin: i64, code: &str) -> Result<Value> {
    let pairs = [("clientID", client()?), ("forwardUrl", callback.into()), ("code", code.into()), ("context[device][product]", "Slayarr".into()), ("context[device][platform]", "Linux".into()), ("context[device][version]", env!("CARGO_PKG_VERSION").into())];
    let pairs: Vec<_> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    Ok(json!({"oauthUrl":format!("https://app.plex.tv/auth/#!?{}", http::query(&pairs)),"pinId":pin}))
}
/// The steps of signing in. Radarr and Sonarr's web pages ask Plex for the PIN themselves. Slayarr's
/// page leaves that to "signIn".
pub fn account(name: &str, token: &str, query: &Fields) -> Result<Value> {
    let given = |key: &str| query.get(key).map(String::as_str).filter(|v| !v.trim().is_empty()).with_context(|| format!("QueryParam {key} invalid."));
    let number = |key: &str| given(key)?.parse::<i64>().with_context(|| format!("QueryParam {key} invalid."));
    let signed = || Ok::<_, anyhow::Error>(ask(&format!("pins/{}", number("pinId")?), "", &[])?["authToken"].clone());
    Ok(match name {
        "startOAuth" => json!({"poll":true,"url":address(&format!("{PLEX}/pins"), "", &[("strong", "true")])?,"method":"POST","headers":{"Accept":"application/json"}}),
        "continueOAuth" => sign_in(given("callbackUrl")?, number("id")?, given("code")?)?,
        "signIn" => {
            let pin = Request::post(address(&format!("{PLEX}/pins"), "", &[("strong", "true")])?).header("Accept", "application/json").ok()?.json()?;
            sign_in(given("callbackUrl")?, pin["id"].as_i64().context("Plex sent no PIN")?, pin["code"].as_str().unwrap_or_default())?
        }
        "pollOAuth" => json!({"success":signed()?.as_str().is_some_and(|t| !t.is_empty())}),
        "getOAuthToken" => json!({"authToken":signed()?}),
        "servers" if !token.trim().is_empty() => json!({"options":servers(token)?}),
        _ => json!({}),
    })
}
/// Every address of the person's own servers, with the settings that belong to it.
fn servers(token: &str) -> Result<Vec<Value>> {
    keep_alive(token);
    let id = client()?;
    let found = ask("resources", token, &[("includeHttps", "1"), ("clientID", &id)])?;
    let mut out = vec![];
    for server in found.as_array().into_iter().flatten() {
        if server["owned"] != true || !server["provides"].as_str().unwrap_or_default().split(',').any(|p| p == "server") {
            continue;
        }
        let name = server["name"].as_str().unwrap_or_default();
        for c in server["connections"].as_array().into_iter().flatten() {
            let (address, uri, port) = (c["address"].as_str().unwrap_or_default(), c["uri"].as_str().unwrap_or_default(), &c["port"]);
            let host = uri.split_once("://").map(|(_, rest)| rest.split(['/', ':']).next().unwrap_or_default()).filter(|h| !h.is_empty()).unwrap_or(address);
            let (place, secure) = (if c["local"] == true { "Local" } else { "Remote" }, c["protocol"] == "https");
            let mut add = |value: String, host: &str, ssl: bool| {
                out.push(json!({"value":value,"name":format!("{name} ({host})"),"order":out.len(),"hint":if ssl {format!("{place}, Secure")} else {place.into()},"additionalProperties":{"host":host,"port":port,"useSsl":ssl}}));
            };
            add(uri.to_owned(), host, secure);
            if secure {
                add(format!("http://{address}:{port}"), address, false);
            }
        }
    }
    Ok(out)
}

const WATCHLIST: Kind = Kind {
    name: "PlexImport",
    title: "Plex Watchlist",
    group: ("plex", 3),
    minutes: 360,
    fields: &[field("accessToken", "Access token", Input::Hidden), field("signIn", "Sign in with plex.tv", Input::SignIn).or("\"startOAuth\"")],
    check: |s| {
        ensure!(!s.text("accessToken").trim().is_empty(), "Sign in with Plex first");
        Ok(())
    },
    address: |_| Some(DISCOVER.into()),
    action: |s, name, query, _| {
        let mut found = account(name, &s.text("accessToken"), query)?;
        if let Some(token) = found.as_object_mut().and_then(|f| f.remove("authToken")) {
            found["accessToken"] = token;
        }
        Ok(found)
    },
    ..PLAIN
};
pub const LISTS: &[Kind] = &[
    Kind { app: "radarr", fetch: |s, reach| watchlist(&s.text("accessToken"), false, reach), ..WATCHLIST },
    Kind { app: "sonarr", group: ("plex", 1), fetch: |s, reach| watchlist(&s.text("accessToken"), true, reach), ..WATCHLIST },
];
const DISCOVER: &str = "https://discover.provider.plex.tv/library/sections/watchlist/all";
/// At most ten pages of a hundred titles, five seconds apart, as upstream asks for them.
fn watchlist(token: &str, tv: bool, reach: &Reach) -> Result<Vec<Item>> {
    keep_alive(token);
    let id = client()?;
    reach.pages(5, |page| {
        let start = ((page - 1) * 100).to_string();
        let query = [
            ("clientID", id.as_str()), ("context[device][product]", "Slayarr"), ("context[device][platform]", "Linux"), ("context[device][version]", env!("CARGO_PKG_VERSION")),
            ("includeFields", "title,type,year,ratingKey"), ("excludeElements", "Image"), ("includeGuids", "1"), ("sort", "watchlistedAt:desc"), ("type", if tv { "2" } else { "1" }),
            ("X-Plex-Container-Size", "100"), ("X-Plex-Container-Start", &start), ("X-Plex-Token", token),
        ];
        let reply = reach.send(Request::get(http::with_query(DISCOVER, &query)).header("Accept", "application/json"))?;
        ensure!(reply.status != 401, "Plex no longer accepts this sign-in. Sign in again.");
        ensure!(reply.good(), "Plex answered with HTTP {}", reply.status);
        let data = reply.json()?;
        let container = data["MediaContainer"].as_object().context("Plex sent no watchlist")?;
        let rows = container.get("Metadata").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let items = rows
            .iter()
            .map(|row| {
                let id = |scheme: &str| row["Guid"].as_array().into_iter().flatten().filter_map(|g| g["id"].as_str()?.strip_prefix(scheme)).next().unwrap_or_default();
                Item {
                    title: row["title"].as_str().unwrap_or_default().to_owned(),
                    year: row["year"].as_i64().unwrap_or(0),
                    tmdb: id("tmdb://").parse().unwrap_or(0),
                    tvdb: if tv { id("tvdb://").parse().unwrap_or(0) } else { 0 },
                    imdb: id("imdb://").to_owned(),
                    ..Item::default()
                }
            })
            .collect();
        Ok((items, rows.len() == 100 && page < 10))
    })
}
