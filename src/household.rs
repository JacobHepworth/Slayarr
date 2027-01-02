//! Accounts from media servers: one Jellyfin, one Plex, or both. People sign in with what they use there, and the
//! administrators there can administer Slayarr. An account can be linked with both, one or none of them. Ferrofin speaks
//! Jellyfin's API and counts as one.
use super::*;
use account::Access;
use http::Request;
use rusqlite::OptionalExtension;
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Instant;

pub struct Server {
    kind: String,
    /// The server's own number. Its address may change.
    id: String,
    name: String,
    address: String,
    key: String,
    /// The number of its owner, at Plex.
    owner: String,
}
/// Somebody with an account on the media server.
pub struct Member {
    subject: String,
    name: String,
    admin: bool,
    /// Whether the server lets them in.
    present: bool,
}
const FIELDS: &str = "kind,server,name,address,key,owner";
fn server(r: &rusqlite::Row) -> rusqlite::Result<Server> {
    Ok(Server { kind: r.get(0)?, id: r.get(1)?, name: r.get(2)?, address: r.get(3)?, key: r.get(4)?, owner: r.get(5)? })
}
fn load(db: &Connection, kind: &str) -> Result<Option<Server>> {
    Ok(db.prepare_cached(&format!("SELECT {FIELDS} FROM media_server WHERE kind=?"))?.query_row([kind], server).optional()?)
}
fn all(db: &Connection) -> Result<Vec<Server>> {
    Ok(db.prepare_cached(&format!("SELECT {FIELDS} FROM media_server ORDER BY kind"))?.query_map([], server)?.collect::<rusqlite::Result<_>>()?)
}
/// The server that a request names. It need not say which while there is only one.
fn chosen(db: &Connection, f: &Fields) -> Result<Server> {
    let mut all = all(db)?;
    ensure!(!all.is_empty(), "Connect a media server first");
    match f.get("kind").map(String::as_str).filter(|k| !k.is_empty()) {
        Some(kind) => all.into_iter().find(|s| s.kind == kind).context("This media server is not connected"),
        None => {
            ensure!(all.len() == 1, "Choose Jellyfin or Plex");
            Ok(all.remove(0))
        }
    }
}
/// Connects a server in place of the one of the same kind before. What the administrator decided about newcomers and rights stays.
pub fn keep(db: &Connection, s: &Server) -> Result<()> {
    db.execute(
        "INSERT INTO media_server(kind,server,name,address,key,owner) VALUES(?,?,?,?,?,?)
         ON CONFLICT(kind) DO UPDATE SET server=excluded.server,name=excluded.name,address=excluded.address,key=excluded.key,owner=excluded.owner",
        params![s.kind, s.id, s.name, s.address, s.key, s.owner],
    )?;
    Ok(())
}
impl Server {
    fn host(&self) -> companion::Host<'_> {
        companion::Host { name: &self.name, address: &self.address, token: &self.key }
    }
}
/// What the sign-in page has to know. It names no server, because anyone can read it.
pub fn offer(db: &Connection) -> Result<Value> {
    Ok(json!(all(db)?.into_iter().map(|s| s.kind).collect::<Vec<_>>()))
}

/// A request to Jellyfin.
pub fn jellyfin(method: &'static str, address: &str, path: &str, token: &str) -> Request {
    let token = if token.is_empty() { String::new() } else { format!(", Token=\"{token}\"") };
    Request::new(method, format!("{address}{path}"))
        .header("Authorization", &format!("MediaBrowser Client=\"Slayarr\", Device=\"Slayarr\", DeviceId=\"slayarr\", Version=\"{}\"{token}", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/json")
        .seconds(10)
        .personal()
}
fn text(v: &Value) -> Result<String> {
    Ok(v.as_str().filter(|s| !s.is_empty() && s.len() <= 256).context("The media server sent an incomplete answer")?.to_owned())
}
/// A user as Jellyfin describes them. The other server's numbers mean somebody else.
fn user(v: &Value, server: &str) -> Result<Member> {
    ensure!(v["ServerId"].as_str().is_none_or(|id| id == server), "Another media server answers at this address now. Connect it again under Settings.");
    Ok(Member {
        subject: text(&v["Id"])?,
        name: text(&v["Name"])?,
        admin: v["Policy"]["IsAdministrator"] == true,
        present: v["Policy"]["IsDisabled"] != true,
    })
}
/// Signs somebody in and out again. None when the server refuses the name or the password.
fn vouch(address: &str, server: &str, name: &str, password: &str) -> Result<Option<(Member, String)>> {
    // The server may let people in without a password at home, and Slayarr always asks from there.
    if name.is_empty() || password.is_empty() {
        return Ok(None);
    }
    let reply = jellyfin("POST", address, "/Users/AuthenticateByName", "")
        .json(&json!({"Username":name,"Pw":password}))
        .send()
        .context("The media server does not answer")?;
    if matches!(reply.status, 400 | 401 | 403) {
        return Ok(None);
    }
    ensure!(reply.good(), "The media server answered with HTTP {}", reply.status);
    let v = reply.json()?;
    Ok(Some((user(&v["User"], server)?, text(&v["AccessToken"])?)))
}
fn leave(address: &str, token: &str) {
    let _ = jellyfin("POST", address, "/Sessions/Logout", token).send();
}
/// Slayarr's own API key there, made when there is none yet.
fn own_key(address: &str, token: &str) -> Result<String> {
    let known = || -> Result<Option<String>> {
        let all = jellyfin("GET", address, "/Auth/Keys", token).ok()?.json()?;
        Ok(all["Items"].as_array().into_iter().flatten().find(|k| k["AppName"] == "Slayarr").and_then(|k| k["AccessToken"].as_str()).map(str::to_owned))
    };
    if let Some(key) = known()? {
        return Ok(key);
    }
    jellyfin("POST", address, "/Auth/Keys?app=Slayarr", token).ok()?;
    known()?.context("The media server made no API key for Slayarr")
}
fn meet_jellyfin(address: &str, name: &str, password: &str) -> Result<(Server, Member)> {
    let address = address.trim().trim_end_matches('/').trim_end_matches("/web");
    ensure!(
        ["http://", "https://"].iter().any(|p| address.starts_with(p)) && valid(address) && !address.contains(['?', '#', '@']),
        "Use an address that starts with http:// or https://"
    );
    let about = jellyfin("GET", address, "/System/Info/Public", "").ok().and_then(|r| r.json()).context("No Jellyfin server answers at this address")?;
    let id = text(&about["Id"]).context("No Jellyfin server answers at this address")?;
    let (member, token) = vouch(address, &id, name.trim(), password)?.context("The media server refused this name or password")?;
    let key = if member.admin { own_key(address, &token) } else { Err(anyhow::anyhow!("This account does not administer the media server")) };
    leave(address, &token);
    let name = about["ServerName"].as_str().filter(|n| !n.is_empty()).unwrap_or("Media server").to_owned();
    Ok((Server { kind: "jellyfin".into(), id, name, address: address.into(), key: key?, owner: String::new() }, member))
}

/// Who a token at plex.tv belongs to.
fn plex_user(token: &str) -> Result<Member> {
    let v = plex::personal("user", token, &[])?;
    let name = ["username", "title"].iter().find_map(|k| v[k].as_str().filter(|s| !s.is_empty())).unwrap_or("Plex");
    let subject = v["id"].as_i64().context("Plex named no account")?.to_string();
    Ok(Member { subject, name: name.to_owned(), admin: false, present: true })
}
/// The servers this person can use: number, name, and whether they own it.
fn plex_servers(token: &str) -> Result<Vec<(String, String, bool)>> {
    let all = plex::personal("resources", token, &[("includeHttps", "1")])?;
    Ok(all
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["provides"].as_str().unwrap_or_default().split(',').any(|p| p == "server"))
        .filter_map(|s| Some((s["clientIdentifier"].as_str()?.to_owned(), s["name"].as_str().unwrap_or("Plex").to_owned(), s["owned"] == true)))
        .collect())
}
/// Everyone the owner shares this server with, as plex.tv lists them.
fn shared(xml: &str, server: &str) -> Result<Vec<Member>> {
    let doc = roxmltree::Document::parse(xml).context("Plex sent no list of people")?;
    ensure!(doc.root_element().has_tag_name("MediaContainer"), "Plex sent no list of people");
    let mut out = vec![];
    for u in doc.root_element().children().filter(|n| n.has_tag_name("User")) {
        let name = ["username", "title"].iter().find_map(|k| u.attribute(*k).filter(|s| !s.is_empty()));
        let here = u.children().any(|s| s.has_tag_name("Server") && s.attribute("machineIdentifier") == Some(server));
        if let (Some(id), Some(name), true) = (u.attribute("id"), name, here) {
            out.push(Member { subject: id.to_owned(), name: name.to_owned(), admin: false, present: true });
        }
    }
    Ok(out)
}
fn members(s: &Server) -> Result<Vec<Member>> {
    if s.kind == "plex" {
        let owner = plex_user(&s.key)?;
        ensure!(owner.subject == s.owner, "Plex knows this sign-in as somebody else. Connect the server again under Settings.");
        let mut all = vec![Member { admin: true, ..owner }];
        all.extend(shared(&plex::people(&s.key)?, &s.id)?);
        return Ok(all);
    }
    let reply = jellyfin("GET", &s.address, "/Users", &s.key).send().context("The media server does not answer")?;
    ensure!(!matches!(reply.status, 401 | 403), "The media server no longer accepts Slayarr's API key. Connect it again under Settings.");
    ensure!(reply.good(), "The media server answered with HTTP {}", reply.status);
    let all = reply.json()?.as_array().into_iter().flatten().map(|v| user(v, &s.id)).collect::<Result<Vec<_>>>()?;
    // There is always somebody. An empty answer must not shut everyone out.
    ensure!(!all.is_empty(), "The media server named no users");
    Ok(all)
}

/// Ties an account to somebody on the server, instead of whoever it was tied to there. Its links with servers that are
/// no longer connected end, and the one with the other server stays.
fn link(db: &Connection, person: i64, server: &Server, m: &Member) -> Result<()> {
    db.execute("DELETE FROM account_links WHERE person=? AND server NOT IN(SELECT server FROM media_server)", [person])?;
    db.execute(
        "INSERT OR REPLACE INTO account_links(person,server,subject,admin,present) VALUES(?,?,?,?,?)",
        params![person, server.id, m.subject, m.admin, m.present],
    )?;
    Ok(())
}
fn linked(db: &Connection, server: &Server, subject: &str) -> Result<Option<i64>> {
    Ok(db.prepare_cached("SELECT person FROM account_links WHERE server=? AND subject=?")?.query_row([&server.id, subject], |r| r.get(0)).optional()?)
}
/// Ends the link of an account with a server, also the one that only the request API knows, because that would bring it back.
fn unlink(db: &Connection, person: i64, server: &Server) -> Result<()> {
    db.execute("DELETE FROM account_links WHERE person=? AND server=?", params![person, server.id])?;
    if server.kind != "plex" {
        db.execute("UPDATE person_details SET jellyfin=NULL WHERE person=?", [person])?;
    }
    Ok(())
}
/// Whether an account is linked with one of the connected servers.
fn here(db: &Connection, person: i64) -> Result<bool> {
    Ok(db.prepare_cached("SELECT 1 FROM accounts WHERE id=? AND here=1")?.exists([person])?)
}
/// From an account's first link on, the server decides who gets in. An administrator keeps a password for the day it does
/// not answer.
pub fn hand_over(db: &Connection, person: i64) -> Result<()> {
    if db.prepare_cached("SELECT 1 FROM accounts WHERE id=? AND own=1 AND role IS NOT 1")?.exists([person])? {
        account::set_password(db, person, None)?;
        account::sign_out(db, person, None)?;
    }
    Ok(())
}
/// The account that the request API made for somebody on this server before they signed in here.
fn joined(db: &Connection, server: &Server, subject: &str) -> Result<Option<i64>> {
    if server.kind == "plex" {
        return Ok(None);
    }
    Ok(db
        .prepare_cached("SELECT person FROM person_details WHERE jellyfin=lower(replace(?1,'-','')) AND person NOT IN(SELECT person FROM account_links WHERE server=?2)")?
        .query_row([subject, &server.id], |r| r.get(0))
        .optional()?)
}
/// The account of somebody who has just signed in at the server. An account with the same name may belong to somebody
/// else, so only an administrator can say that it is theirs.
pub fn admit(db: &Connection, server: &Server, m: &Member) -> Result<i64> {
    let id = match linked(db, server, &m.subject)? {
        Some(id) => id,
        None => {
            let open: bool = db.query_row("SELECT newcomers FROM media_server WHERE kind=?", [&server.kind], |r| r.get(0))?;
            ensure!(open, "Ask the administrator to let you in");
            if let Some(id) = joined(db, server, &m.subject)? {
                id
            } else {
                let taken = db.prepare_cached("SELECT 1 FROM people WHERE name=?")?.exists([&m.name])?;
                ensure!(!taken, "An account with the name {} exists already. If it is yours, an administrator can link it with the media server.", m.name);
                account::create(db, &m.name, None, false, true)?
            }
        }
    };
    link(db, id, server, m)?;
    Ok(id)
}
/// Whose name and password these are at Jellyfin. Plex has no such sign-in.
pub fn password(db: &Connection, name: &str, password: &str) -> Result<Option<i64>> {
    let Some(server) = load(db, "jellyfin")? else { return Ok(None) };
    let Some((member, token)) = vouch(&server.address, &server.id, name, password)? else { return Ok(None) };
    leave(&server.address, &token);
    let tx = writing(db)?;
    let id = admit(&tx, &server, &member)?;
    tx.commit()?;
    Ok(Some(id))
}

/// Why somebody was sent to Plex.
#[derive(Clone, Copy, PartialEq)]
pub enum Purpose {
    Enter,
    Setup,
    Connect,
}
/// A sign-in at Plex that is under way in one browser. That browser alone knows its key.
#[derive(Clone)]
struct Visit {
    pin: i64,
    code: String,
    purpose: Purpose,
    remember: bool,
    until: Instant,
    token: String,
}
static VISITS: LazyLock<Mutex<HashMap<String, Visit>>> = LazyLock::new(Default::default);
const VISIT: &str = "slayarr_plex";
fn visits() -> Result<MutexGuard<'static, HashMap<String, Visit>>> {
    let mut all = VISITS.lock().map_err(|_| anyhow::anyhow!("Sign-in unavailable"))?;
    all.retain(|_, v| v.until > Instant::now());
    Ok(all)
}
pub fn clear() -> Result<()> {
    visits()?.clear();
    Ok(())
}
fn visit(cookies: &str) -> Result<(&str, Visit)> {
    let key = cookies.split(';').find_map(|c| c.trim().strip_prefix(VISIT)?.strip_prefix('=')).context("Sign in with Plex first")?;
    let found = visits()?.get(key).cloned().context("Sign in with Plex again")?;
    Ok((key, found))
}
pub fn forget(cookies: &str) {
    if let (Ok((key, _)), Ok(mut all)) = (visit(cookies), visits()) {
        all.remove(key);
    }
}
/// The address at Plex to sign in at, and the cookie that ties the answer to this browser.
pub fn go(db: &Connection, address: &str, query: &Fields, access: Access, https: bool) -> Result<(String, String)> {
    let purpose = match query.get("for").map(String::as_str) {
        Some("setup") => Purpose::Setup,
        Some("connect") => Purpose::Connect,
        _ => Purpose::Enter,
    };
    match purpose {
        Purpose::Enter => ensure!(load(db, "plex")?.is_some(), "Plex is not connected"),
        Purpose::Setup => ensure!(!account::ready(db)?, "There is an administrator already"),
        Purpose::Connect => ensure!(access.admin(), "Sign in first"),
    }
    ensure!(visits()?.len() < 64, "Too many pending sign-ins");
    let (url, pin, code) = plex::start(&format!("{address}/signin-plex"))?;
    let key = account::token()?;
    let remember = account::remembered(query);
    visits()?.insert(key.clone(), Visit { pin, code, purpose, remember, until: Instant::now() + Duration::from_secs(900), token: String::new() });
    // The page asks for the servers later, so the cookie counts for all of Slayarr.
    Ok((url, format!("{VISIT}={key}; HttpOnly; SameSite=Lax; Path={}; Max-Age=900{}", account::path(), account::secure(https))))
}
/// Back from Plex: where to go next, and the cookie of the session if one started.
pub fn come_back(db: &Connection, cookies: &str, https: bool) -> Result<(&'static str, Option<String>)> {
    let (key, v) = visit(cookies)?;
    let token = plex::claimed(v.pin, &v.code)?;
    if v.purpose != Purpose::Enter {
        if let Some(v) = visits()?.get_mut(key) {
            v.token = token;
        }
        return Ok((if v.purpose == Purpose::Setup { "/login?plex=signed" } else { "/settings/mediaserver?plex=signed" }, None));
    }
    visits()?.remove(key);
    let server = load(db, "plex")?.context("Plex is not connected")?;
    let mut member = plex_user(&token)?;
    let (.., owned) = plex_servers(&token)?.into_iter().find(|(id, ..)| *id == server.id).with_context(|| format!("{} has no access to {}", member.name, server.name))?;
    member.admin = owned;
    let tx = writing(db)?;
    let id = admit(&tx, &server, &member)?;
    tx.commit()?;
    let access = account::standing(db, id)?;
    ensure!(access != Access::Nobody, "The account of {} is closed", member.name);
    Ok((if access.admin() { "/" } else { "/requests" }, Some(account::enter(db, id, v.remember, https)?)))
}
fn signed(cookies: &str) -> Result<String> {
    let (_, v) = visit(cookies)?;
    ensure!(!v.token.is_empty(), "Sign in with Plex first");
    Ok(v.token)
}
/// The servers that whoever has just signed in at Plex may connect.
pub fn own_servers(cookies: &str) -> Result<Value> {
    let token = signed(cookies)?;
    let own: Vec<Value> = plex_servers(&token)?.into_iter().filter(|(.., owned)| *owned).map(|(id, name, _)| json!([id, name])).collect();
    ensure!(!own.is_empty(), "This Plex account owns no server");
    Ok(json!({"name":plex_user(&token)?.name,"servers":own}))
}
/// The server that somebody wants to connect, and who they are there. Only its administrators can.
pub fn meet(f: &Fields, cookies: &str) -> Result<(Server, Member)> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    match get("kind") {
        "plex" => {
            let key = signed(cookies)?;
            let (id, name, _) = plex_servers(&key)?.into_iter().find(|(id, _, owned)| *owned && id == get("server")).context("Choose one of your own servers")?;
            let member = Member { admin: true, ..plex_user(&key)? };
            Ok((Server { kind: "plex".into(), id, name, address: String::new(), key, owner: member.subject.clone() }, member))
        }
        "jellyfin" => meet_jellyfin(get("address"), get("username"), get("password")),
        _ => bail!("Choose Jellyfin or Plex"),
    }
}
/// Connects a media server, beside one of the other kind or in place of one of its own. Whoever does this has shown who they are there, so their account is linked.
pub fn connect(db: &Connection, f: &Fields, cookies: &str, access: Access) -> Result<Value> {
    let Access::Admin(me) = access else { bail!("Sign in first") };
    ensure!(account::guarded(db)?, "Create the administrator's account first");
    let (server, member) = meet(f, cookies)?;
    let old = load(db, &server.kind)?.filter(|old| old.kind != "plex" && old.id != server.id);
    let tx = writing(db)?;
    keep(&tx, &server)?;
    let tied = tx.prepare("SELECT 1 FROM account_links WHERE server=? AND (person=? OR subject=?)")?.exists(params![server.id, me, member.subject])?;
    if me > 0 && !tied {
        link(&tx, me, &server, &member)?;
    }
    account::settle(&tx)?;
    tx.commit()?;
    forget(cookies);
    if let Some(old) = old {
        companion::release(db, &old.host())?;
    }
    Ok(json!({"message":format!("Connected {}", server.name)}))
}

/// Takes over who may still sign in at every server and who administers it. One that can't be asked changes nothing.
pub fn refresh(db: &Connection) -> Result<()> {
    let failed: Vec<String> = all(db)?.iter().filter_map(|s| update(db, s).err().map(|e| format!("{}: {e}", s.name))).collect();
    ensure!(failed.is_empty(), "{}", failed.join(" • "));
    Ok(())
}
fn update(db: &Connection, server: &Server) -> Result<Vec<Member>> {
    let all = members(server)?;
    let tx = writing(db)?;
    ensure!(load(&tx, &server.kind)?.is_some_and(|s| s.id == server.id), "The media server was changed meanwhile");
    let here: Vec<&str> = all.iter().filter(|m| m.present).map(|m| m.subject.as_str()).collect();
    tx.execute("UPDATE account_links SET present=0 WHERE server=? AND present=1 AND subject NOT IN(SELECT value FROM json_each(?))", params![server.id, json!(here).to_string()])?;
    {
        let mut st = tx.prepare("UPDATE account_links SET admin=?1,present=?2 WHERE server=?3 AND subject=?4 AND (admin<>?1 OR present<>?2)")?;
        for m in &all {
            st.execute(params![m.admin, m.present, server.id, m.subject])?;
        }
    }
    if !account::expel(&tx)? && account::ready(&tx)? {
        println!("No administrator can sign in any more. \"Forgot password\" on the sign-in page creates one with a code that appears here.");
        logs::trouble(&tx, "No administrator can sign in any more. \"Forgot password\" on the sign-in page creates one with a code from the container's output.");
    }
    tx.commit()?;
    Ok(all)
}
/// Everyone on the server, with the account each of them has here or could have.
fn people(db: &Connection, server: &Server) -> Result<Value> {
    let all = update(db, server)?;
    let accounts = db
        .prepare("SELECT id,name,EXISTS(SELECT 1 FROM account_links l WHERE l.person=p.id AND l.server=?) FROM people p ORDER BY name")?
        .query_map([&server.id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = vec![];
    for m in all {
        let account = linked(db, server, &m.subject)?;
        let like = joined(db, server, &m.subject)?.or_else(|| accounts.iter().find(|(_, name, here)| !here && name.to_lowercase() == m.name.to_lowercase()).map(|(id, ..)| *id));
        rows.push(json!({"subject":m.subject,"name":m.name,"admin":m.admin,"present":m.present,"account":account,"suggested":like.filter(|_| account.is_none())}));
    }
    let accounts: Vec<Value> = accounts.into_iter().map(|(id, name, here)| json!({"id":id,"name":name,"linked":here})).collect();
    Ok(json!({"members":rows,"accounts":accounts}))
}
/// Moves accounts to the server, or away from it. An account keeps its requests and permissions.
fn assign(db: &Connection, server: &Server, choices: &str, browser: Option<&str>) -> Result<usize> {
    let choices: BTreeMap<String, String> = serde_json::from_str(choices).context("Invalid choices")?;
    let all = members(server)?;
    let tx = writing(db)?;
    let mut used = std::collections::BTreeSet::new();
    let before = tx.prepare("SELECT id FROM accounts WHERE here=1")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<std::collections::BTreeSet<i64>>>()?;
    for (subject, choice) in &choices {
        let Some(id) = linked(&tx, server, subject)? else { continue };
        if *choice != id.to_string() {
            unlink(&tx, id, server)?;
            account::sign_out(&tx, id, browser)?;
        }
    }
    // Existing accounts first, because a new one may not take their names.
    for (subject, choice) in choices.iter().filter(|(_, c)| c.parse::<i64>().is_ok()).chain(choices.iter().filter(|(_, c)| *c == "new")) {
        let member = all.iter().find(|m| m.subject == *subject).context("The media server no longer knows one of these people")?;
        let Ok(id) = choice.parse::<i64>() else {
            let id = account::create(&tx, &member.name, None, false, true).with_context(|| format!("{} can't get a new account, because this name is taken or too long", member.name))?;
            link(&tx, id, server, member)?;
            continue;
        };
        ensure!(used.insert(id), "Link each account with one person only");
        ensure!(tx.prepare_cached("SELECT 1 FROM people WHERE id=?")?.exists([id])?, "This account is gone");
        link(&tx, id, server, member)?;
        if !before.contains(&id) {
            hand_over(&tx, id)?;
        }
    }
    account::settle(&tx)?;
    tx.commit()?;
    Ok(choices.len())
}
/// What the window of a user says about one server: who they are there from now on, or nobody.
pub struct Choice {
    server: Server,
    member: Option<Member>,
}
/// Reads those choices, before anything is written. A server is only asked about somebody new.
pub fn choices(db: &Connection, person: Option<i64>, f: &Fields) -> Result<Vec<Choice>> {
    let mut out = vec![];
    for kind in ["jellyfin", "plex"] {
        let Some(subject) = f.get(&format!("link_{kind}")).map(|s| s.trim()) else { continue };
        let Some(server) = load(db, kind)? else {
            ensure!(subject.is_empty(), "This media server is not connected");
            continue;
        };
        let member = if subject.is_empty() {
            None
        } else if person.is_some() && linked(db, &server, subject)? == person {
            continue;
        } else {
            Some(members(&server)?.into_iter().find(|m| m.subject == subject).context("The media server no longer knows this person")?)
        };
        out.push(Choice { server, member });
    }
    Ok(out)
}
/// Carries those choices out. Says whether these are the account's first links.
pub fn relink(db: &Connection, person: i64, choices: &[Choice], browser: Option<&str>) -> Result<bool> {
    let before = here(db, person)?;
    let mut ended = false;
    for Choice { server, member } in choices {
        if let Some(m) = member {
            let holder = match linked(db, server, &m.subject)? {
                None => joined(db, server, &m.subject)?,
                found => found,
            };
            if let Some(other) = holder.filter(|id| *id != person) {
                let name: String = db.query_row("SELECT name FROM people WHERE id=?", [other], |r| r.get(0))?;
                bail!("{} on {} belongs to {name}", m.name, server.name);
            }
        }
        let had = db.prepare_cached("SELECT 1 FROM account_links WHERE person=? AND server=?")?.exists(params![person, server.id])?;
        let joined = server.kind != "plex" && db.prepare_cached("SELECT 1 FROM person_details WHERE person=? AND jellyfin IS NOT NULL")?.exists([person])?;
        ended |= had || joined && member.is_none();
        unlink(db, person, server)?;
        if let Some(m) = member {
            link(db, person, server, m)?;
        }
    }
    if ended {
        // Whoever had the old link may be signed in with it.
        account::sign_out(db, person, browser)?;
        let stuck = db.prepare_cached("SELECT 1 FROM accounts a WHERE id=? AND enabled=1 AND own=0 AND here=0 AND NOT EXISTS(SELECT 1 FROM person_details d WHERE d.person=a.id AND d.jellyfin IS NOT NULL)")?.exists([person])?;
        ensure!(!stuck, "Without a link, this person needs a password at Slayarr. Enter one, or switch off \"May sign in\".");
    }
    Ok(!before && here(db, person)?)
}
/// The settings of the media servers, for administrators.
pub fn manage(db: &Connection, path: &str, f: &Fields) -> Result<Value> {
    let on = |k: &str| f.get(k).is_some_and(|v| v == "1" || v == "true");
    let message = match path {
        "media-server" => {
            let servers = db
                .prepare_cached("SELECT kind,name,address,newcomers,inherit,(SELECT count(*) FROM account_links l WHERE l.server=s.server) FROM media_server s ORDER BY kind")?
                .query_map([], |r| {
                    Ok(json!({"kind":r.get::<_, String>(0)?,"name":r.get::<_, String>(1)?,"address":r.get::<_, String>(2)?,"newcomers":r.get::<_, bool>(3)?,"inherit":r.get::<_, bool>(4)?,"linked":r.get::<_, i64>(5)?}))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(json!({"servers":servers,"ready":account::guarded(db)?}));
        }
        "media-server-tab" => {
            let server = load(db, "jellyfin")?.context("Connect Jellyfin first")?;
            return companion::arrange(db, &server.host(), f);
        }
        "media-server-people" => return people(db, &chosen(db, f)?),
        "save-media-server" => {
            let server = chosen(db, f)?;
            let tx = writing(db)?;
            ensure!(tx.execute("UPDATE media_server SET newcomers=?,inherit=? WHERE server=?", params![on("newcomers"), on("inherit"), server.id])? == 1, "Connect a media server first");
            account::settle(&tx)?;
            tx.commit()?;
            "Media server saved".to_owned()
        }
        "link-accounts" => {
            let n = assign(db, &chosen(db, f)?, f.get("choices").map_or("", String::as_str), f.get(requests::BROWSER).map(String::as_str))?;
            format!("Saved {n} account{}", if n == 1 { "" } else { "s" })
        }
        "disconnect-media-server" => {
            let old = chosen(db, f)?;
            let tx = writing(db)?;
            ensure!(tx.execute("DELETE FROM media_server WHERE server=?", [&old.id])? == 1, "No media server is connected");
            account::settle(&tx)?;
            tx.commit()?;
            if old.kind != "plex" {
                companion::release(db, &old.host())?;
            }
            format!("{} disconnected", old.name)
        }
        _ => bail!("Unknown request"),
    };
    Ok(json!({"message":message}))
}

#[test]
fn plex_lists_only_people_of_this_server() {
    let xml = r#"<MediaContainer><User id="7" title="Rex" username="rex" email=""><Server id="1" machineIdentifier="here" owned="1"/></User>
        <User id="8" title="Bunny" username=""><Server machineIdentifier="there"/><Server machineIdentifier="here"/></User>
        <User id="9" title="Gimera" username="gimera"><Server machineIdentifier="there"/></User></MediaContainer>"#;
    let names: Vec<_> = shared(xml, "here").unwrap().into_iter().map(|m| (m.subject, m.name, m.admin)).collect();
    assert_eq!(names, [("7".into(), "rex".into(), false), ("8".into(), "Bunny".into(), false)]);
    assert!(shared("<html/>", "here").is_err());
    assert!(shared("no", "here").is_err());
}
