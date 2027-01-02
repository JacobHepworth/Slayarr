//! The request page's work for other programs, such as a plugin of Jellyfin: JSON at `/api/slayarr/v1/requests`, with
//! a key that opens nothing else.
use super::*;
use account::Access;
use rusqlite::OptionalExtension;
use std::io::Cursor;

const PATH: &str = "/api/slayarr/v1/requests";
const LONGEST: u64 = 16384;
/// What a new request may name.
const NAMES: [&str; 13] = ["user", "action", "kind", "id", "tmdb", "imdb", "tvdb", "seasons", "season", "episode", "problem", "note", "profile"];

enum Reply {
    Json(u16, Value),
    Image(Vec<u8>, &'static str),
}
fn fault<T>(code: u16, text: impl Into<String>) -> Result<T> {
    Err(Status(code, text.into()).into())
}
/// Whether an address belongs to this API.
pub fn takes(url: &str) -> bool {
    url.split('?').next().and_then(|p| p.strip_prefix(PATH)).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn digest(key: &str) -> Result<String> {
    Ok(account::credentials::sha256(key.as_bytes(), None)?.iter().map(|b| format!("{b:02x}")).collect())
}
/// Whether this is the key for other programs, or the one that the plugin of the media server got.
pub fn opens(db: &Connection, key: &str) -> Result<bool> {
    let given = digest(key)?;
    let mut found = false;
    for name in ["request_key", companion::KEY] {
        let stored = catalog::option(db, name)?;
        found |= !stored.is_empty() && account::equal(given.as_bytes(), stored.as_bytes());
    }
    Ok(found)
}
pub fn active(db: &Connection) -> Result<bool> {
    Ok(!catalog::option(db, "request_key")?.is_empty())
}
/// Makes a new key, which ends the one before, or takes it away. Only its digest is kept.
pub fn renew(db: &Connection, action: &str) -> Result<Value> {
    match action {
        "new" => {
            ensure!(account::guarded(db)?, "Create the administrator's account first");
            let key = account::token()?;
            db.execute("INSERT OR REPLACE INTO options(name,value) VALUES('request_key',?)", [digest(&key)?])?;
            logs::add(db, "Created a new request key")?;
            Ok(json!({"key":key}))
        }
        "off" => {
            db.execute("DELETE FROM options WHERE name='request_key'", [])?;
            logs::add(db, "Switched off the request key")?;
            Ok(json!({"message":"The request key no longer works"}))
        }
        _ => bail!("Choose new or off"),
    }
}

pub fn http(req: &mut server::Request, db: &mut Connection, url: &str, base: &str) -> Response<Cursor<Vec<u8>>> {
    let (code, bytes, mime, wait) = match answer(req, db, url) {
        Ok(Reply::Image(bytes, mime)) => (200, bytes, mime, None),
        Ok(Reply::Json(code, mut v)) => {
            pictures(&mut v, base);
            (code, v.to_string().into_bytes(), "application/json", None)
        }
        Err(e) => {
            let (code, text, wait) = failure(&e);
            // A wrong key was noted with its address.
            if !matches!(code, 401 | 404) {
                logs::request(db, "a request of another program", &e, false);
            }
            (code, json!({"error":text}).to_string().into_bytes(), "application/json", wait)
        }
    };
    let mut response = Response::from_data(bytes).with_status_code(code);
    let cache = if mime == "application/json" { "no-store" } else { "private, max-age=300" };
    for (name, value) in [("Content-Type", mime), ("Cache-Control", cache), ("X-Content-Type-Options", "nosniff")] {
        response.add_header(Header::from_bytes(name, value).unwrap());
    }
    if let Some(seconds) = wait {
        response.add_header(Header::from_bytes("Retry-After", seconds.to_string()).unwrap());
    }
    response
}
/// The status code of an error, its text, and how many seconds to wait before another try.
fn failure(e: &anyhow::Error) -> (u16, String, Option<i64>) {
    let text = e.to_string();
    if let Some(s) = e.downcast_ref::<Status>() {
        return (s.0, text, None);
    }
    if e.downcast_ref::<outbound::Gone>().is_some() {
        return (404, "This title was not found".into(), None);
    }
    if e.downcast_ref::<rusqlite::Error>().is_some() || e.downcast_ref::<std::io::Error>().is_some() || e.downcast_ref::<serde_json::Error>().is_some() {
        return (500, "Slayarr could not carry this out".into(), None);
    }
    // This person has used up what they may do, or TMDB is paused or over its limit.
    if let Some((text, wait)) = outbound::patience(e) {
        return (if e.is::<outbound::Limited>() { 429 } else { 503 }, text, wait);
    }
    if text.starts_with("Save a TMDB") {
        return (503, text, None);
    }
    if text.starts_with("Provider") { (502, text, None) } else { (400, text, None) }
}
/// Posters are fetched here, with the same key.
fn pictures(v: &mut Value, base: &str) {
    match v {
        Value::Array(all) => all.iter_mut().for_each(|v| pictures(v, base)),
        Value::Object(row) => {
            for (key, v) in row.iter_mut() {
                match v.as_str().filter(|leaf| key == "poster" && leaf.starts_with('/')) {
                    Some(leaf) => *v = json!(format!("{base}{PATH}/poster{leaf}")),
                    None => pictures(v, base),
                }
            }
        }
        _ => {}
    }
}

fn answer(req: &mut server::Request, db: &mut Connection, url: &str) -> Result<Reply> {
    let headers = |name: &str| req.headers().iter().filter(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str()).collect::<Vec<_>>();
    if !headers("origin").is_empty() {
        return fault(403, "Browsers are not accepted. Send this from a server.");
    }
    let given = headers("x-api-key");
    if given.len() != 1 || !opens(db, given[0])? {
        logs::trouble(db, &format!("Refused a request for titles from {} without a valid request key", req.peer()));
        return fault(401, "A request key is required");
    }
    let json = headers("content-type").iter().any(|t| t.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("application/json"));
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut f: Fields = form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    let path = path.strip_prefix(PATH).unwrap_or_default().trim_matches('/').to_owned();
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let method = req.method().clone();
    let allowed: &[Method] = match parts[..] {
        [] => &[Method::Get, Method::Post],
        ["status" | "search" | "discover" | "library" | "title" | "downloads"] | ["poster", _] => &[Method::Get],
        ["users", _] => &[Method::Get, Method::Put],
        [id] if id.bytes().all(|b| b.is_ascii_digit()) => &[Method::Delete],
        _ => return fault(404, "Unknown address"),
    };
    if !allowed.contains(&method) {
        return fault(405, "This address does not take this method");
    }
    let mut body = Value::Null;
    if matches!(method, Method::Post | Method::Put) {
        if !json {
            return fault(415, "Send application/json");
        }
        let mut data = vec![];
        req.as_reader().take(LONGEST + 1).read_to_end(&mut data)?;
        if data.len() as u64 > LONGEST {
            return fault(413, "Too large");
        }
        body = serde_json::from_slice(&data).ok().filter(Value::is_object).context("Send a JSON object")?;
    }
    // What needs no user is the same for everyone. With one, lookups at TMDB count for them.
    let ask = |db: &mut Connection, person: Option<i64>, route: &str, f: &Fields| requests::portal(db, person.map_or(Access::Admin(0), Access::Person), route, f, "");
    let v = match (&method, &parts[..]) {
        (Method::Get, ["status"]) => {
            let me = ask(db, None, "me", &f)?;
            json!({"version":env!("CARGO_PKG_VERSION"),"lookup":me["lookup"],"profiles":me["profiles"]})
        }
        (Method::Get, ["poster", leaf]) => return poster(db, leaf),
        (Method::Get, ["title"]) => {
            let person = asker(db, &f)?;
            identify(db, person, &mut f)?;
            ask(db, person, "title", &f)?
        }
        (Method::Get, [route @ ("search" | "discover")]) => {
            let person = asker(db, &f)?;
            ask(db, person, route, &f)?
        }
        (Method::Get, [route]) => ask(db, None, route, &f)?,
        (Method::Get, ["users", id]) => shown(db, &requests::guid(id)?)?.1,
        (Method::Put, ["users", id]) => {
            let id = requests::guid(id)?;
            let new = requests::join(db, &id, body["name"].as_str().context("Send the name of this user")?)?;
            return Ok(Reply::Json(if new { 201 } else { 200 }, shown(db, &id)?.1));
        }
        (Method::Get, _) => {
            let person = user(db, &f)?;
            ask(db, Some(person), "mine", &f)?
        }
        (Method::Delete, [id]) => {
            let person = user(db, &f)?;
            f.insert("id".into(), (*id).to_owned());
            ask(db, Some(person), "withdraw", &f)?
        }
        _ => {
            let mut f = fields(&body)?;
            let person = user(db, &f)?;
            identify(db, Some(person), &mut f)?;
            return Ok(Reply::Json(201, ask(db, Some(person), "request", &f)?["request"].take()));
        }
    };
    Ok(Reply::Json(200, v))
}
fn poster(db: &Connection, leaf: &str) -> Result<Reply> {
    match covers::thumbnail(db, leaf) {
        Ok((bytes, mime)) => Ok(Reply::Image(bytes, mime)),
        Err(e) if outbound::remaining().unwrap_or(60) > 0 => Err(e),
        Err(_) => fault(404, "Poster unavailable"),
    }
}
/// A person by the media server's ID, as (number, whether the account is open) and as this API shows them.
fn shown(db: &Connection, id: &str) -> Result<((i64, bool), Value)> {
    let found = db
        .prepare_cached(&format!("SELECT p.id,p.enabled=1 AND (p.here=0 OR p.present=1),p.name,p.auto OR p.admin,{} FROM accounts p LEFT JOIN person_details d ON d.person=p.id WHERE p.id=?", tags::labels("d.tags")))?
        .query_row([requests::holder(db, id)?], |r| {
            let (number, enabled, tags): (i64, bool, String) = (r.get(0)?, r.get(1)?, r.get(4)?);
            let tags: Vec<&str> = tags.split(", ").filter(|s| !s.is_empty()).collect();
            Ok(((number, enabled), json!({"user":id,"name":r.get::<_, String>(2)?,"enabled":enabled,"autoApprove":r.get::<_, bool>(3)?,"tags":tags})))
        })
        .optional()?;
    found.map_or_else(|| fault(404, "This user is not known yet"), Ok)
}
/// The number of the person that a call is for.
fn user(db: &Connection, f: &Fields) -> Result<i64> {
    let ((id, enabled), _) = shown(db, &requests::guid(f.get("user").context("Name the user")?)?)?;
    if enabled { Ok(id) } else { fault(403, "This account is closed") }
}
/// The person that a lookup is for, if the call names one.
fn asker(db: &Connection, f: &Fields) -> Result<Option<i64>> {
    if f.contains_key("user") { user(db, f).map(Some) } else { Ok(None) }
}
fn fields(body: &Value) -> Result<Fields> {
    let mut f = Fields::new();
    for (key, v) in body.as_object().context("Send a JSON object")? {
        ensure!(NAMES.contains(&key.as_str()), "Unknown field {key}");
        let text = match v {
            Value::Null => continue,
            Value::String(s) if key != "seasons" => s.clone(),
            Value::Number(n) if n.is_i64() && key != "seasons" => n.to_string(),
            Value::Array(all) if key == "seasons" && all.iter().all(Value::is_i64) => all.iter().map(Value::to_string).collect::<Vec<_>>().join(","),
            _ => bail!("Invalid {key}"),
        };
        f.insert(key.clone(), text);
    }
    Ok(f)
}
/// Finds the TMDB number of a title that is named by its ID at IMDb or TheTVDB, first in the library. With several IDs,
/// the first one that leads somewhere counts.
fn identify(db: &Connection, person: Option<i64>, f: &mut Fields) -> Result<()> {
    let given = |k: &str| f.get(k).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    if given("id").is_some() || given("tmdb").is_some() {
        return Ok(());
    }
    let tv = match f.get("kind").map(String::as_str) {
        Some("movie") => false,
        Some("series") => true,
        _ => bail!("Choose a movie or series"),
    };
    let _counting = person.map_or(Ok(None), |id| requests::lookups(db, id))?;
    let mut asked = false;
    // TMDB finds films by TheTVDB's IDs only by chance, because the two count films differently.
    for site in ["tvdb", "imdb"].into_iter().filter(|site| tv || *site == "imdb") {
        let Some(id) = given(site) else { continue };
        let digits = if site == "imdb" { id.strip_prefix("tt").unwrap_or_default() } else { &id };
        ensure!((1..=12).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()), "Invalid {site}");
        asked = true;
        let found = match requests::known(db, if tv { "series" } else { "movie" }, site, &id)? {
            Some(n) => Some(n),
            None => tmdb::elsewhere(&tmdb::Tmdb::new(db)?, site, &id, tv)?,
        };
        if let Some(n) = found {
            f.insert("tmdb".into(), n.to_string());
            return Ok(());
        }
    }
    if asked { fault(404, "No title with this ID was found") } else { bail!("Name the title by its tmdb, imdb or tvdb ID") }
}
