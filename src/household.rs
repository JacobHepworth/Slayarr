//! Accounts from a media server: Jellyfin or Plex. People sign in with what they use there, and its
//! administrators can administer Slayarr. Ferrofin speaks Jellyfin's API and counts as one.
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
/// Earlier versions kept Ferrofin as a kind of its own.
const KIND: &str = "replace(kind,'ferrofin','jellyfin')";
fn load(db: &Connection) -> Result<Option<Server>> {
    Ok(db
        .prepare_cached(&format!("SELECT {KIND},server,name,address,key,owner FROM media_server"))?
        .query_row([], |r| Ok(Server { kind: r.get(0)?, id: r.get(1)?, name: r.get(2)?, address: r.get(3)?, key: r.get(4)?, owner: r.get(5)? }))
        .optional()?)
}
/// Connects a server in place of the one before. What the administrator decided about newcomers and rights stays.
pub fn keep(db: &Connection, s: &Server) -> Result<()> {
    db.execute(
        "INSERT INTO media_server(id,kind,server,name,address,key,owner) VALUES(1,?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET kind=excluded.kind,server=excluded.server,name=excluded.name,address=excluded.address,key=excluded.key,owner=excluded.owner",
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
    Ok(load(db)?.map_or(Value::Null, |s| json!({"kind":s.kind})))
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

/// Ties an account to somebody on the server, instead of whoever it was tied to.
fn link(db: &Connection, person: i64, server: &Server, m: &Member) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO account_links(person,server,subject,admin,present) VALUES(?,?,?,?,?)",
        params![person, server.id, m.subject, m.admin, m.present],
    )?;
    Ok(())
}
fn linked(db: &Connection, server: &Server, subject: &str) -> Result<Option<i64>> {
    Ok(db.prepare_cached("SELECT person FROM account_links WHERE server=? AND subject=?")?.query_row([&server.id, subject], |r| r.get(0)).optional()?)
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
            let open: bool = db.query_row("SELECT newcomers FROM media_server", [], |r| r.get(0))?;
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
/// Whose name and password these are at the media server. Plex has no such sign-in.
pub fn password(db: &Connection, name: &str, password: &str) -> Result<Option<i64>> {
    let Some(server) = load(db)?.filter(|s| s.kind != "plex") else { return Ok(None) };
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
        Purpose::Enter => ensure!(load(db)?.is_some_and(|s| s.kind == "plex"), "Plex is not connected"),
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
    let server = load(db)?.filter(|s| s.kind == "plex").context("Plex is not connected")?;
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
/// Connects a media server, or another one. Whoever does this has shown who they are there, so their account is linked.
pub fn connect(db: &Connection, f: &Fields, cookies: &str, access: Access) -> Result<Value> {
    let Access::Admin(me) = access else { bail!("Sign in first") };
    ensure!(account::guarded(db)?, "Create the administrator's account first");
    let (server, member) = meet(f, cookies)?;
    let old = load(db)?.filter(|old| old.kind != "plex" && old.id != server.id);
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

/// Takes over who may still sign in at the server and who administers it. When it can't be asked, nothing changes.
pub fn refresh(db: &Connection) -> Result<Vec<Member>> {
    let Some(server) = load(db)? else { return Ok(vec![]) };
    let all = members(&server)?;
    let tx = writing(db)?;
    ensure!(load(&tx)?.is_some_and(|s| s.id == server.id), "The media server was changed meanwhile");
    let gone: Vec<&str> = all.iter().filter(|m| m.present).map(|m| m.subject.as_str()).collect();
    tx.execute("UPDATE account_links SET present=0 WHERE server=? AND present=1 AND subject NOT IN(SELECT value FROM json_each(?))", params![server.id, json!(gone).to_string()])?;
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
fn people(db: &Connection) -> Result<Value> {
    let server = load(db)?.context("Connect a media server first")?;
    let all = refresh(db)?;
    let accounts = db
        .prepare("SELECT id,name,here FROM accounts ORDER BY name")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = vec![];
    for m in all {
        let account = linked(db, &server, &m.subject)?;
        let like = joined(db, &server, &m.subject)?.or_else(|| accounts.iter().find(|(_, name, here)| !here && name.to_lowercase() == m.name.to_lowercase()).map(|(id, ..)| *id));
        rows.push(json!({"subject":m.subject,"name":m.name,"admin":m.admin,"present":m.present,"account":account,"suggested":like.filter(|_| account.is_none())}));
    }
    let accounts: Vec<Value> = accounts.into_iter().map(|(id, name, here)| json!({"id":id,"name":name,"linked":here})).collect();
    Ok(json!({"members":rows,"accounts":accounts}))
}
/// Moves accounts to the server, or away from it. An account keeps its requests and permissions.
fn assign(db: &Connection, choices: &str) -> Result<usize> {
    let choices: BTreeMap<String, String> = serde_json::from_str(choices).context("Invalid choices")?;
    let server = load(db)?.context("Connect a media server first")?;
    let all = members(&server)?;
    let tx = writing(db)?;
    let mut used = std::collections::BTreeSet::new();
    for subject in choices.keys() {
        tx.execute("DELETE FROM account_links WHERE server=? AND subject=?", params![server.id, subject])?;
    }
    // Existing accounts first, because a new one may not take their names.
    for (subject, choice) in choices.iter().filter(|(_, c)| c.parse::<i64>().is_ok()).chain(choices.iter().filter(|(_, c)| *c == "new")) {
        let member = all.iter().find(|m| m.subject == *subject).context("The media server no longer knows one of these people")?;
        let Ok(id) = choice.parse::<i64>() else {
            let id = account::create(&tx, &member.name, None, false, true).with_context(|| format!("{} can't get a new account, because this name is taken or too long", member.name))?;
            link(&tx, id, &server, member)?;
            continue;
        };
        ensure!(used.insert(id), "Link each account with one person only");
        let role: Option<bool> = tx.query_row("SELECT role FROM accounts WHERE id=?", [id], |r| r.get(0)).optional()?.context("This account is gone")?;
        link(&tx, id, &server, member)?;
        // From now on the server decides who gets in. An administrator keeps a password for the day it does not answer.
        if role != Some(true) {
            account::set_password(&tx, id, None)?;
            account::sign_out(&tx, id, None)?;
        }
    }
    account::settle(&tx)?;
    tx.commit()?;
    Ok(choices.len())
}
/// The settings of the media server, for administrators.
pub fn manage(db: &Connection, path: &str, f: &Fields) -> Result<Value> {
    let on = |k: &str| f.get(k).is_some_and(|v| v == "1" || v == "true");
    let message = match path {
        "media-server" => {
            let server = db
                .prepare_cached(&format!("SELECT {KIND},name,address,newcomers,inherit,(SELECT count(*) FROM accounts WHERE here=1) FROM media_server"))?
                .query_row([], |r| {
                    Ok(json!({"kind":r.get::<_, String>(0)?,"name":r.get::<_, String>(1)?,"address":r.get::<_, String>(2)?,"newcomers":r.get::<_, bool>(3)?,"inherit":r.get::<_, bool>(4)?,"linked":r.get::<_, i64>(5)?}))
                })
                .optional()?;
            return Ok(json!({"server":server,"ready":account::guarded(db)?}));
        }
        "media-server-tab" => {
            let server = load(db)?.filter(|s| s.kind != "plex").context("Connect Jellyfin first")?;
            return companion::arrange(db, &server.host(), f);
        }
        "media-server-people" => return people(db),
        "save-media-server" => {
            let tx = writing(db)?;
            ensure!(tx.execute("UPDATE media_server SET newcomers=?,inherit=?", params![on("newcomers"), on("inherit")])? == 1, "Connect a media server first");
            account::settle(&tx)?;
            tx.commit()?;
            "Media server saved".to_owned()
        }
        "link-accounts" => {
            let n = assign(db, f.get("choices").map_or("", String::as_str))?;
            format!("Saved {n} account{}", if n == 1 { "" } else { "s" })
        }
        "disconnect-media-server" => {
            let old = load(db)?.filter(|s| s.kind != "plex");
            let tx = writing(db)?;
            ensure!(tx.execute("DELETE FROM media_server", [])? == 1, "No media server is connected");
            account::settle(&tx)?;
            tx.commit()?;
            if let Some(old) = old {
                companion::release(db, &old.host())?;
            }
            "Media server disconnected".to_owned()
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
