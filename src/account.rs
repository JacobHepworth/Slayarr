//! Accounts, what they may do, and the sessions of everyone who signs in. Also the first account, and passwords that were
//! forgotten. Accounts that come from a media server are in household.rs.
use super::*;
use rusqlite::OptionalExtension;
use std::sync::{LazyLock, Mutex, OnceLock, atomic::AtomicUsize};
use std::time::Instant;

pub(super) mod credentials {
    use super::*;
    use ring::{
        digest, hmac, pbkdf2,
        rand::{SecureRandom, SystemRandom},
    };
    pub fn random() -> Result<[u8; 32]> {
        let mut bytes = [0; 32];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("System RNG unavailable"))?;
        Ok(bytes)
    }
    pub fn sha256(input: &[u8], key: Option<&[u8]>) -> Result<[u8; 32]> {
        let mut output = [0; 32];
        if let Some(secret) = key {
            let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
            output.copy_from_slice(hmac::sign(&key, input).as_ref());
        } else {
            output.copy_from_slice(digest::digest(&digest::SHA256, input).as_ref());
        }
        Ok(output)
    }
    pub fn derive(password: &str, salt: &[u8]) -> Result<[u8; 32]> {
        ensure!(
            salt.len() == 32 && password.len() <= 1024,
            "Invalid credential size"
        );
        let mut output = [0; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            std::num::NonZeroU32::new(600_000).unwrap(),
            salt,
            password.as_bytes(),
            &mut output,
        );
        Ok(output)
    }
}
pub fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut different = 0u8;
    for (a, b) in a.iter().zip(b) {
        different |= a ^ b
    }
    std::hint::black_box(different) == 0
}
pub fn token() -> Result<String> {
    Ok(credentials::random()?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}
/// A code that somebody copies from the container's log.
fn code() -> Result<String> {
    Ok(token()?[..20].to_owned())
}
#[derive(Default)]
struct BrowserState {
    /// Lets whoever can read the log set a password, once.
    recovery: Option<(String, Instant)>,
    /// The same for the first account of an installation that is in use already.
    first: Option<String>,
    failures: Vec<Failure>,
}
struct Failure {
    at: Instant,
    who: String,
    name: String,
}
static STATE: LazyLock<Mutex<BrowserState>> = LazyLock::new(|| Mutex::new(BrowserState::default()));
fn state() -> Result<std::sync::MutexGuard<'static, BrowserState>> {
    let mut guard = STATE
        .lock()
        .map_err(|_| anyhow::anyhow!("Sign-in unavailable"))?;
    guard
        .failures
        .retain(|f| f.at.elapsed() < Duration::from_secs(60));
    if guard
        .recovery
        .as_ref()
        .is_some_and(|(_, until)| *until <= Instant::now())
    {
        guard.recovery = None
    }
    Ok(guard)
}
pub fn clear() -> Result<()> {
    *state()? = BrowserState::default();
    Ok(())
}
/// One guess at a password or a code. After five wrong ones in a minute, whoever made them waits, and after twenty at one
/// account everyone does who tries that account. A guess counts from its start, so that many at once are no way around
/// this.
struct Guess(Instant);
/// Guesses at a time. Each one keeps a processor busy, and some workers have to stay free for everybody else.
static GUESSING: AtomicUsize = AtomicUsize::new(0);
impl Guess {
    /// `who` is the visitor, and `name` the account, if it is about one.
    fn new(who: &str, name: &str) -> Result<Self> {
        let name: String = name.chars().take(64).flat_map(char::to_lowercase).collect();
        let mut s = state()?;
        let count = |same: &dyn Fn(&Failure) -> bool| s.failures.iter().filter(|f| same(f)).count();
        ensure!(
            count(&|f| f.who == who) < 5 && (name.is_empty() || count(&|f| f.name == name) < 20) && s.failures.len() < 4096,
            "Wait a minute before trying again"
        );
        // Dropping this ends the guess, also when it is refused on the next line.
        let guess = Self(Instant::now());
        ensure!(GUESSING.fetch_add(1, Ordering::AcqRel) < 3, "Too many people are signing in. Try again in a moment");
        s.failures.push(Failure { at: guess.0, who: who.to_owned(), name });
        Ok(guess)
    }
    /// It was right, or it never was compared with anything.
    fn forgive(self) -> Result<()> {
        let mut s = state()?;
        if let Some(n) = s.failures.iter().position(|f| f.at == self.0) {
            s.failures.swap_remove(n);
        }
        Ok(())
    }
}

impl Drop for Guess {
    fn drop(&mut self) {
        GUESSING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Whether others than this computer can reach Slayarr.
static PUBLIC: OnceLock<bool> = OnceLock::new();
pub fn listening(bind: &str) {
    let _ = PUBLIC.set(!local(bind));
}
fn local(bind: &str) -> bool {
    let address = bind.trim_matches(['[', ']']);
    address.eq_ignore_ascii_case("localhost") || address.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}
/// "new" until the first visitor of a new installation creates the administrator, then "ready". Empty in one that was in
/// use before there were accounts.
pub const STAGE: &str = "accounts";
/// Whether an administrator has an account.
pub fn ready(db: &Connection) -> Result<bool> {
    Ok(catalog::option(db, STAGE)? == "ready")
}
/// The access token of earlier versions. All it still does is show whose installation this is, until there is an account.
fn old_token() -> Option<String> {
    std::env::var("SLAYARR_ACCESS_TOKEN").ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}
/// Whether people have to sign in. Without an account, Slayarr is only open to the computer it runs on.
pub fn guarded(db: &Connection) -> Result<bool> {
    Ok(ready(db)? || PUBLIC.get().copied().unwrap_or(true) || identity::provider_name().is_some() || old_token().is_some())
}
/// Whether the first account takes more than being the first to come. SLAYARR_SETUP_CODE asks for that everywhere.
fn needs_code(db: &Connection) -> Result<bool> {
    Ok(catalog::option(db, STAGE)? != "new" || switched("SLAYARR_SETUP_CODE") || identity::provider_name().is_some() || old_token().is_some())
}
/// Says in the container's log how to get in while nobody has an account.
pub fn announce(db: &Connection) -> Result<()> {
    if ready(db)? || !guarded(db)? {
        return Ok(());
    }
    if needs_code(db)? {
        let code = code()?;
        println!("Open Slayarr to create the administrator's account. It asks for this code: {code}");
        state()?.first = Some(code);
    } else {
        println!("Open Slayarr to create the administrator's account.");
    }
    Ok(())
}
/// What somebody who is not signed in learns: how to sign in, or that the first account is still to be made.
pub fn welcome(db: &Connection) -> Result<Value> {
    let ready = ready(db)?;
    let first = if ready { Value::Null } else { json!({"code":needs_code(db)?}) };
    let account = ready || db.prepare_cached("SELECT 1 FROM people LIMIT 1")?.exists([])?;
    Ok(json!({"error":"Sign in first","account":account,"first":first,"sso":identity::provider_name(),"servers":household::offer(db)?}))
}

/// Without "Remember me" a session ends with the browser, or after a week without use. It is renewed in the second half.
const WEEK: i64 = 7 * 86400;
/// With it, people stay signed in until they log out. Browsers keep no cookie for longer than this, so use renews it daily.
const KEPT: i64 = 400 * 86400;
const COOKIE: &str = "SlayarrAuth";
/// Where cookies count: not for other services on the same host, if Slayarr has a path of its own there.
pub fn path() -> &'static str {
    Some(url_base()).filter(|b| !b.is_empty()).unwrap_or("/")
}
pub fn secure(https: bool) -> &'static str {
    if https { "; Secure" } else { "" }
}
pub fn signed_out(https: bool) -> String {
    format!("{COOKIE}=; HttpOnly; SameSite=Lax; Path={}; Max-Age=0{}", path(), secure(https))
}
fn cookie(id: &str, remember: bool, https: bool) -> String {
    let lasting = if remember { format!("; Max-Age={KEPT}") } else { String::new() };
    format!("{COOKIE}={id}; HttpOnly; SameSite=Lax; Path={}{lasting}{}", path(), secure(https))
}
/// Only this digest is stored, so a copied database can't sign in. What it is made of is random and long.
fn digest(id: &str) -> Result<[u8; 32]> {
    credentials::sha256(id.as_bytes(), None)
}
fn session_id(cookies: &str) -> Option<&str> {
    cookies
        .split(';')
        .find_map(|part| part.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .filter(|id| id.len() == 64)
}
/// Who signed in. The other fields come from an identity provider: its session, the person and their ID token.
#[derive(Default)]
pub struct Person<'a> {
    pub owner: &'a str,
    pub sid: &'a str,
    pub subject: &'a str,
    pub id_token: &'a str,
}
/// Starts a session and returns its cookie.
pub fn begin(db: &Connection, who: &Person, remember: bool, https: bool) -> Result<String> {
    let id = token()?;
    db.execute("DELETE FROM sessions WHERE expires<=unixepoch()", [])?;
    db.execute(
        "INSERT INTO sessions(id,owner,sid,subject,id_token,remember,expires) VALUES(?,?,?,?,?,?,unixepoch()+?)",
        params![digest(&id)?.as_slice(), who.owner, who.sid, who.subject, who.id_token, remember, if remember { KEPT } else { WEEK }],
    )?;
    Ok(cookie(&id, remember, https))
}
/// Starts the session of an account.
pub fn enter(db: &Connection, id: i64, remember: bool, https: bool) -> Result<String> {
    begin(db, &Person { owner: &format!("person:{id}"), ..Default::default() }, remember, https)
}
/// What a request may do. Whoever is not an administrator reaches the request page and nothing else. The number is that of
/// the account, and 0 without one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Nobody,
    Person(i64),
    Admin(i64),
}
impl Access {
    pub fn admin(self) -> bool {
        matches!(self, Self::Admin(_))
    }
}
/// What an account may do now.
pub fn standing(db: &Connection, id: i64) -> Result<Access> {
    let admin = db.prepare_cached("SELECT admin FROM accounts WHERE id=? AND able=1")?.query_row([id], |r| r.get(0)).optional()?;
    Ok(match admin {
        Some(true) => Access::Admin(id),
        Some(false) => Access::Person(id),
        None => Access::Nobody,
    })
}
/// The salt and the digest that are kept for a password.
pub type Seal = ([u8; 32], [u8; 32]);
pub fn seal(password: &str) -> Result<Seal> {
    ensure!(!password.is_empty(), "Enter a password");
    ensure!(password.len() <= 1024, "Choose a shorter password");
    let salt = credentials::random()?;
    Ok((salt, credentials::derive(password, &salt)?))
}
/// Names are short and unique, whatever their capitals.
pub fn check_name(db: &Connection, name: &str, id: Option<i64>) -> Result<()> {
    ensure!((1..=50).contains(&name.chars().count()) && !name.chars().any(char::is_control), "Enter a name of up to 50 characters");
    let taken = db.prepare_cached("SELECT 1 FROM people WHERE name=? AND id IS NOT ?")?.exists(params![name, id])?;
    ensure!(!taken, "This name is taken");
    Ok(())
}
/// A new account. Without a password, it can only sign in at the media server.
pub fn create(db: &Connection, name: &str, seal: Option<&Seal>, auto: bool, enabled: bool) -> Result<i64> {
    check_name(db, name, None)?;
    let (salt, hash) = seal.map_or((&[][..], &[][..]), |(salt, hash)| (&salt[..], &hash[..]));
    db.execute("INSERT INTO people(name,salt,verifier,auto,enabled) VALUES(?,?,?,?,?)", params![name, salt, hash, auto, enabled])?;
    Ok(db.last_insert_rowid())
}
pub fn set_password(db: &Connection, id: i64, seal: Option<&Seal>) -> Result<()> {
    let (salt, hash) = seal.map_or((&[][..], &[][..]), |(salt, hash)| (&salt[..], &hash[..]));
    db.execute("UPDATE people SET salt=?,verifier=? WHERE id=?", params![salt, hash, id])?;
    Ok(())
}
/// Whether an account administers Slayarr. None leaves that to its media server.
pub fn set_role(db: &Connection, id: i64, admin: Option<bool>) -> Result<()> {
    match admin {
        Some(admin) => db.execute("INSERT OR REPLACE INTO account_roles(person,admin) VALUES(?,?)", params![id, admin])?,
        None => db.execute("DELETE FROM account_roles WHERE person=?", [id])?,
    };
    Ok(())
}
/// Ends the sessions of those who can't sign in any more. Says whether an administrator is left who can.
pub fn expel(db: &Connection) -> Result<bool> {
    db.execute("DELETE FROM sessions WHERE owner IN(SELECT 'person:'||id FROM accounts WHERE able=0)", [])?;
    Ok(db.prepare_cached("SELECT 1 FROM accounts WHERE admin=1 AND able=1 LIMIT 1")?.exists([])?)
}
/// After every change of accounts: somebody has to be left who can administer Slayarr. From the first such account on,
/// everyone signs in.
pub fn settle(db: &Connection) -> Result<()> {
    let ready = ready(db)?;
    if !expel(db)? {
        ensure!(
            !ready || identity::provider_name().is_some(),
            "Slayarr needs an administrator who can sign in. First give somebody else that permission, or this account a password."
        );
    } else if !ready {
        db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,'ready')", [STAGE])?;
        // What was asked for before there were accounts belongs to the first administrator.
        db.execute("UPDATE requests SET person=(SELECT min(id) FROM accounts WHERE admin=1 AND able=1) WHERE person=0", [])?;
    }
    Ok(())
}
/// Sign a person out everywhere, or everywhere but in the browser that has these cookies.
pub fn sign_out(db: &Connection, id: i64, except: Option<&str>) -> Result<()> {
    let kept = match except.and_then(session_id) {
        Some(id) => digest(id)?.to_vec(),
        None => vec![],
    };
    db.execute("DELETE FROM sessions WHERE owner=? AND id<>?", params![format!("person:{id}"), kept])?;
    Ok(())
}
/// Change one's own password. Wrong guesses count like those at the sign-in.
pub fn change_password(db: &Connection, id: i64, given: &str, new: &str) -> Result<()> {
    let (salt, expected): (Vec<u8>, Vec<u8>) =
        db.query_row("SELECT salt,verifier FROM people WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    ensure!(expected.len() == 32, "Your password is kept by the media server. Change it there.");
    let guess = Guess::new(&format!("person:{id}"), "")?;
    ensure!(equal(&credentials::derive(given, &salt)?, &expected), "The current password is wrong");
    guess.forgive()?;
    set_password(db, id, Some(&seal(new)?))
}
/// What this request may do, and the cookie to send back when its session was renewed.
pub fn authorized(db: &Connection, cookies: &str, https: bool) -> Result<(Access, Option<String>)> {
    if !guarded(db)? {
        return Ok((Access::Admin(0), None));
    }
    let Some(id) = session_id(cookies) else {
        return Ok((Access::Nobody, None));
    };
    let key = digest(id)?;
    let found = db
        .prepare_cached("SELECT owner,remember,expires-unixepoch() FROM sessions WHERE id=?")?
        .query_row([key.as_slice()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, i64>(2)?))
        })
        .optional()?;
    let Some((owner, remember, left)) = found.filter(|(_, _, left)| *left > 0) else {
        return Ok((Access::Nobody, None));
    };
    let access = match owner.split_once(':') {
        Some(("person", id)) => standing(db, id.parse()?)?,
        Some(("oidc", subject)) if identity::permits(subject) => Access::Admin(0),
        _ => Access::Nobody,
    };
    let (whole, enough) = if remember { (KEPT, KEPT - 86400) } else { (WEEK, WEEK / 2) };
    if access == Access::Nobody || left > enough {
        return Ok((access, None));
    }
    db.execute(
        "UPDATE sessions SET expires=unixepoch()+? WHERE id=?",
        params![whole, key.as_slice()],
    )?;
    Ok((access, Some(cookie(id, remember, https))))
}
/// Ends the session of this cookie. Returns the ID token it was started with, if any.
pub fn end(db: &Connection, cookies: &str, who: &str) -> Result<Option<String>> {
    let Some(id) = session_id(cookies) else {
        return Ok(None);
    };
    let name = db
        .prepare_cached("SELECT coalesce(p.name,substr(s.owner,instr(s.owner,':')+1)) FROM sessions s LEFT JOIN people p ON s.owner='person:'||p.id WHERE s.id=?")?
        .query_row([digest(id)?.as_slice()], |r| r.get::<_, String>(0))
        .optional()?;
    if let Some(name) = name {
        logs::add(db, &format!("{name} signed out from {who}"))?;
    }
    let token = db
        .query_row("DELETE FROM sessions WHERE id=? RETURNING id_token", [digest(id)?.as_slice()], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
    Ok(token.filter(|t| !t.is_empty()))
}
/// The administrator that the container's settings used to name becomes an account like any other, with the same password.
pub fn convert(db: &Connection) -> Result<()> {
    let old = db
        .query_row("SELECT username,salt,verifier FROM local_account WHERE id=1", [], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, Vec<u8>>(2)?))
        })
        .optional()?;
    let Some((name, salt, hash)) = old else { return Ok(()) };
    db.execute("DELETE FROM local_account", [])?;
    // This password only counted together with the name in the settings.
    let named = std::env::var("SLAYARR_USERNAME").ok().filter(|s| !s.trim().is_empty());
    if ready(db)? || named.is_some_and(|n| n != name) {
        return Ok(());
    }
    let name = name.trim();
    db.execute("INSERT INTO people(name,salt,verifier,auto,enabled) VALUES(?,?,?,1,1) ON CONFLICT(name) DO UPDATE SET salt=excluded.salt,verifier=excluded.verifier,enabled=1", params![name, salt, hash])?;
    set_role(db, db.query_row("SELECT id FROM people WHERE name=?", [name], |r| r.get(0))?, Some(true))?;
    settle(db)
}
/// Whether this is the code from the log, or the old access token.
fn owns(given: &str) -> Result<bool> {
    let known = [state()?.first.clone(), old_token()];
    Ok(known.iter().flatten().any(|k| equal(k.as_bytes(), given.trim().as_bytes())))
}
/// The first account, which administers Slayarr: one of its own, or that of a media server's administrator.
fn first(db: &Connection, f: &Fields, cookies: &str, access: Access, who: &str) -> Result<i64> {
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    const LATE: &str = "There is an administrator already. Sign in instead.";
    ensure!(!ready(db)?, LATE);
    if !access.admin() && needs_code(db)? {
        let guess = Guess::new(who, "")?;
        if !owns(get("code"))? {
            logs::trouble(db, &format!("Creating the administrator failed with a wrong code from {who}"));
            bail!("This is not the code from the container's log");
        }
        guess.forgive()?;
    }
    let own = get("kind").is_empty();
    ensure!(!own || get("password") == get("again"), "The passwords must match");
    let seal = own.then(|| seal(get("password"))).transpose()?;
    let theirs = (!own).then(|| household::meet(f, cookies)).transpose()?;
    let tx = writing(db)?;
    ensure!(!ready(&tx)?, LATE);
    let id = match &theirs {
        Some((server, member)) => {
            household::keep(&tx, server)?;
            household::admit(&tx, server, member)?
        }
        None => create(&tx, get("username").trim(), seal.as_ref(), true, true)?,
    };
    set_role(&tx, id, Some(true))?;
    settle(&tx)?;
    tx.execute("INSERT INTO events(note) VALUES('Created the first administrator. Everyone signs in from now on.')", [])?;
    tx.commit()?;
    state()?.first = None;
    household::forget(cookies);
    Ok(id)
}
/// Signs in with a name and a password: those of an account here, or else those at the media server.
fn sign_in(db: &Connection, name: &str, password: &str, who: &str) -> Result<i64> {
    let guess = Guess::new(who, name).inspect_err(|_| logs::trouble(db, &format!("Sign-in failed too often from {who}")))?;
    sign_in_as(db, name, password, guess).inspect_err(|e| {
        let short: String = name.chars().take(64).collect();
        let why = if e.to_string() == REFUSED { String::new() } else { format!(". {e}") };
        logs::trouble(db, &format!("Sign-in failed for {short} from {who}{why}"));
    })
}
const REFUSED: &str = "Sign-in failed";
fn sign_in_as(db: &Connection, name: &str, password: &str, guess: Guess) -> Result<i64> {
    struct Known {
        id: i64,
        salt: Vec<u8>,
        hash: Vec<u8>,
        there: bool,
    }
    // Somebody without a password here can only mean the one at Jellyfin: also whom only Plex or the request API knows so far.
    let known = db
        .prepare_cached("SELECT p.id,p.salt,p.verifier,EXISTS(SELECT 1 FROM account_links l JOIN media_server s ON s.server=l.server WHERE l.person=p.id AND s.kind='jellyfin') OR a.own=0 AND (a.here OR EXISTS(SELECT 1 FROM person_details d WHERE d.person=p.id AND d.jellyfin IS NOT NULL)) FROM people p JOIN accounts a ON a.id=p.id WHERE p.name=?")?
        .query_row([name], |r| Ok(Known { id: r.get(0)?, salt: r.get(1)?, hash: r.get(2)?, there: r.get(3)? }))
        .optional()?;
    let own = known.as_ref().filter(|k| k.hash.len() == 32);
    // This takes as long for a name that nobody has.
    let hash = credentials::derive(password, own.map_or(&[0; 32], |k| &k.salt))?;
    let id = match own {
        Some(k) if equal(&hash, &k.hash) => k.id,
        // A password for an account of Slayarr's own never leaves it.
        _ if known.as_ref().is_some_and(|k| !k.there) => bail!(REFUSED),
        _ => match household::password(db, name, password) {
            Ok(id) => id.context(REFUSED)?,
            Err(e) => {
                if own.is_none() {
                    guess.forgive()?;
                }
                return Err(e);
            }
        },
    };
    guess.forgive()?;
    Ok(id)
}
/// The forms that people use before they are signed in.
pub fn route(web: &str) -> bool {
    matches!(web, "login" | "setup" | "plex-servers" | "connect-media-server" | "reset-password/request" | "reset-password" | "session-end")
}
/// The result of such a form, and the cookie that goes with it. `who` is the visitor, for counting wrong guesses.
pub fn process(db: &Connection, route: &str, fields: &Fields, access: Access, cookies: &str, https: bool, who: &str) -> Result<(Value, Option<String>)> {
    let get = |k: &str| fields.get(k).map_or("", String::as_str);
    match route {
        "session-end" => {
            end(db, cookies, who)?;
            Ok((json!({"signedOut":true}), Some(signed_out(https))))
        }
        "setup" => {
            let id = first(db, fields, cookies, access, who)?;
            let setup = catalog::option(db, "setup")? == "open";
            Ok((json!({"authenticated":true,"portal":false,"setup":setup}), Some(enter(db, id, remembered(fields), https)?)))
        }
        "plex-servers" => Ok((household::own_servers(cookies)?, None)),
        "connect-media-server" => Ok((household::connect(db, fields, cookies, access)?, None)),
        "login" => {
            let id = sign_in(db, get("username").trim(), get("password"), who)?;
            let access = standing(db, id)?;
            ensure!(access != Access::Nobody, "Sign-in failed");
            // Someone who may only ask could otherwise go on guessing at an administrator's password.
            if access.admin() {
                state()?.failures.retain(|f| f.who != who);
            }
            Ok((json!({"authenticated":true,"portal":!access.admin()}), Some(enter(db, id, remembered(fields), https)?)))
        }
        // As Sonarr does it: the code goes to the log, which only the owner can read.
        "reset-password/request" => {
            ensure!(ready(db)?, "Create the administrator's account first");
            let mut s = state()?;
            if s.recovery.is_none() {
                let code = code()?;
                println!("Somebody asked to set a new password. This code allows it once, within 15 minutes: {code}");
                logs::add(db, &format!("Somebody at {who} asked to set a new password"))?;
                s.recovery = Some((code, Instant::now() + Duration::from_secs(900)));
            }
            Ok((json!({"expiresIn":900}), None))
        }
        "reset-password" => {
            ensure!(get("password") == get("passwordConfirmation"), "The passwords must match");
            let guess = Guess::new(who, "")?;
            let right = state()?.recovery.as_ref().is_some_and(|(code, _)| equal(code.as_bytes(), get("token").trim().as_bytes()));
            if !right {
                logs::trouble(db, &format!("Setting a new password failed with a wrong code from {who}"));
                bail!("This code is wrong or no longer valid");
            }
            guess.forgive()?;
            let (name, seal) = (get("username").trim(), seal(get("password"))?);
            let tx = writing(db)?;
            let known = tx
                .prepare("SELECT id,enabled FROM people WHERE name=?")?
                .query_row([name], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)))
                .optional()?;
            match known {
                Some((id, enabled)) => {
                    ensure!(enabled, "This account is closed. A name that nobody has creates a new administrator.");
                    set_password(&tx, id, Some(&seal))?;
                    sign_out(&tx, id, None)?;
                }
                // Also the way back in when no administrator is left.
                None => set_role(&tx, create(&tx, name, Some(&seal), true, true)?, Some(true))?,
            }
            tx.execute("INSERT INTO events(note) VALUES('Set a password with a code from the log')", [])?;
            tx.commit()?;
            let mut s = state()?;
            s.recovery = None;
            s.failures.retain(|f| f.who != who);
            Ok((json!({"updated":true}), None))
        }
        _ => bail!("Unsupported account action"),
    }
}

pub fn remembered(fields: &Fields) -> bool {
    fields.get("rememberMe").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

// Only small UTF-8 text fields are accepted on account routes.
pub fn form(content_type: &str, data: &[u8]) -> Result<Fields> {
    ensure!(data.len() <= 8192, "Invalid request size");
    let mut fields = Fields::new();
    let mut parts = content_type.split(';').map(str::trim);
    let kind = parts.next().unwrap_or_default();
    if data.is_empty() {
        return Ok(fields);
    }
    if kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        for (k, v) in form_urlencoded::parse(data).into_owned() {
            ensure!(
                fields.len() < 12 && fields.insert(k, v).is_none(),
                "Invalid account fields"
            );
        }
        return Ok(fields);
    }
    ensure!(
        kind.eq_ignore_ascii_case("multipart/form-data"),
        "Unsupported account form"
    );
    let mut boundaries = parts
        .filter_map(|p| p.split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("boundary"));
    let raw = boundaries.next().context("Missing form boundary")?.1.trim();
    let boundary = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    ensure!(
        boundaries.next().is_none()
            && (1..=70).contains(&boundary.len())
            && boundary
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"'-_+.()".contains(&b)),
        "Invalid form boundary"
    );
    let body = std::str::from_utf8(data).context("Expected UTF-8")?;
    let mut rest = body
        .strip_prefix(&format!("--{boundary}\r\n"))
        .context("Invalid form start")?;
    let marker = format!("\r\n--{boundary}");
    let disposition =
        regex::Regex::new(r#"(?i)^content-disposition:\s*form-data;\s*name="([a-zA-Z0-9_]+)"$"#)?;
    loop {
        let (headers, after) = rest
            .split_once("\r\n\r\n")
            .context("Missing field headers")?;
        ensure!(
            !headers.contains(['\r', '\n']) && headers.len() <= 256,
            "Unsupported form headers"
        );
        let name = disposition
            .captures(headers)
            .context("Expected a text field")?;
        let (value, next) = after
            .split_once(&marker)
            .context("Missing form terminator")?;
        ensure!(
            fields.len() < 12
                && fields
                    .insert(name[1].to_owned(), value.to_owned())
                    .is_none(),
            "Invalid account fields"
        );
        if next == "--" || next == "--\r\n" {
            break;
        }
        rest = next
            .strip_prefix("\r\n")
            .context("Invalid form separator")?;
    }
    Ok(fields)
}

#[test]
fn account_forms_preserve_text_and_reject_ambiguous_fields() {
    let ct = "multipart/form-data; boundary=\"fixture\"";
    let part = "--fixture\r\nContent-Disposition: form-data; name=\"password\"\r\n\r\n +a%b \r\n";
    let data = format!("{part}--fixture--\r\n");
    assert_eq!(form(ct, data.as_bytes()).unwrap()["password"], " +a%b ");
    assert!(form(ct, part.as_bytes()).is_err());
    assert!(form(ct, format!("{part}{data}").as_bytes()).is_err());
    assert!(form(ct, data.replace("name=", "filename=").as_bytes()).is_err());
    let url = "application/x-www-form-urlencoded;charset=UTF-8";
    assert_eq!(
        form(url, b"password=+%2Ba%25b+").unwrap()["password"],
        " +a%b "
    );
    assert!(form(url, b"username=a&username=b").is_err());
}
#[test]
fn only_this_computer_is_local() {
    for bind in ["127.0.0.1", "localhost", "::1", "[::1]"] {
        assert!(local(bind), "{bind}");
    }
    for bind in ["0.0.0.0", "::", "192.0.2.4", "nas"] {
        assert!(!local(bind), "{bind}");
    }
}
