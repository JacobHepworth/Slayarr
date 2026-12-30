//! Signing in at a service through an app that the person registered there. Radarr and Sonarr use their own
//! apps, whose secrets live on a server of theirs. Here each list or connection holds the ID and secret of
//! the person's app, and Slayarr trades codes for tokens itself.
use super::*;
use fields::Input::{Hidden, Key};
use fields::{Field, Settings, field};
use http::Request;
use ring::{digest, rand::SecureRandom};
use std::sync::Mutex;

/// How the service checks that the app that asked for a code is the one that uses it.
#[derive(PartialEq)]
pub enum Proof {
    None,
    Hashed,
}
pub struct Service {
    pub name: &'static str,
    pub authorize: &'static str,
    pub token: &'static str,
    pub proof: Proof,
    /// Whether the token endpoint reads JSON instead of a form.
    pub json: bool,
    /// Whether every app there has a secret.
    pub secret: bool,
    /// The name of the account, from the app's ID and a new access token.
    pub who: Option<fn(&str, &str) -> Result<String>>,
}
pub const CLIENT_ID: Field = field("clientId", "Client ID", Key).needed().help("Of the app that you registered at this service. Its redirect address must be the address of this page followed by /oauth.html");
pub const CLIENT_SECRET: Field = field("clientSecret", "Client secret", Key).help("Leave empty if the service gave your app none");
pub const ACCESS: Field = field("accessToken", "Access token", Hidden);
pub const REFRESH: Field = field("refreshToken", "Refresh token", Hidden);
pub const EXPIRES: Field = field("expires", "Expires", Hidden);
pub const REDIRECT: Field = field("redirectUri", "Redirect address", Hidden);
pub const USER: Field = field("authUser", "Account", Hidden);

fn random() -> Result<String> {
    let mut b = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut b).map_err(|_| anyhow::anyhow!("No random numbers available"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}
fn hashed(text: &str) -> String {
    http::base64(digest::digest(&digest::SHA256, text.as_bytes()).as_ref()).trim_end_matches('=').replace('+', "-").replace('/', "_")
}
/// Seconds since 1970 of a time as services and the settings write it.
pub fn epoch(time: &str) -> Option<i64> {
    Connection::open_in_memory().ok()?.query_row("SELECT unixepoch(?)", [time.trim()], |r| r.get(0)).ok()?
}
fn now() -> i64 {
    epoch("now").unwrap_or(0)
}
fn after(seconds: i64) -> Result<String> {
    Ok(Connection::open_in_memory()?.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ',?,'unixepoch')", [now() + seconds], |r| r.get(0))?)
}
impl Service {
    /// Whether the settings hold a sign-in.
    pub fn check(&self, s: &Settings) -> Result<()> {
        self.app(s)?;
        ensure!(!s.text("accessToken").trim().is_empty(), "Sign in at {} first", self.name);
        Ok(())
    }
    fn app(&self, s: &Settings) -> Result<()> {
        ensure!(!s.text("clientId").trim().is_empty(), "Client ID should not be empty. Register an app at {} to get one.", self.name);
        ensure!(!self.secret || !s.text("clientSecret").trim().is_empty(), "Client secret should not be empty");
        Ok(())
    }
    pub fn action(&self, s: &Settings, name: &str, query: &Fields) -> Result<Value> {
        let given = |key: &str| query.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()).with_context(|| format!("QueryParam {key} invalid."));
        match name {
            "startOAuth" | "signIn" => {
                self.app(s)?;
                let (id, back, state, verifier) = (s.text("clientId"), given("callbackUrl")?, random()?, random()?);
                let challenge = hashed(&verifier);
                let mut pairs = vec![("client_id", id.trim()), ("redirect_uri", back), ("response_type", "code"), ("state", &state)];
                if self.proof != Proof::None {
                    pairs.extend([("code_challenge", challenge.as_str()), ("code_challenge_method", "S256")]);
                }
                Ok(json!({"oauthUrl":http::with_query(self.authorize, &pairs),"redirectUri":back,"expectedState":state,"codeVerifier":verifier}))
            }
            "getOAuthToken" => {
                self.app(s)?;
                ensure!(given("expectedState")? == given("state")?, "This answer belongs to another sign-in. Try again.");
                if let Some(problem) = query.get("error").filter(|e| !e.is_empty()) {
                    bail!("{} refused the sign-in: {}", self.name, problem.chars().filter(|c| !c.is_control()).take(200).collect::<String>());
                }
                let back = given("redirectUri")?;
                let mut pairs = vec![("grant_type", "authorization_code"), ("code", given("code")?), ("redirect_uri", back)];
                if self.proof != Proof::None {
                    pairs.push(("code_verifier", given("codeVerifier")?));
                }
                // The person is waiting and may just have corrected the app's secret.
                outbound::settings_saved(self.token)?;
                let mut found = self.grant(s, &pairs)?;
                found["redirectUri"] = json!(back);
                if let Some(who) = self.who {
                    found["authUser"] = json!(who(s.text("clientId").trim(), found["accessToken"].as_str().unwrap_or_default())?);
                }
                Ok(found)
            }
            _ => Ok(json!({})),
        }
    }
    fn grant(&self, s: &Settings, pairs: &[(&str, &str)]) -> Result<Value> {
        let (id, secret) = (s.text("clientId"), s.text("clientSecret"));
        let mut pairs = pairs.to_vec();
        pairs.push(("client_id", id.trim()));
        if !secret.trim().is_empty() {
            pairs.push(("client_secret", secret.trim()));
        }
        let request = Request::post(self.token).https_only().header("Accept", "application/json");
        let reply = if self.json {
            request.json(&pairs.iter().map(|(k, v)| ((*k).to_owned(), json!(v))).collect::<serde_json::Map<_, _>>().into())
        } else {
            request.form(&pairs)
        }
        .send()?;
        if reply.status == 429 {
            return Err(outbound::Cooling(list_kinds::wait(&reply)).into());
        }
        let said = reply.json().unwrap_or_default();
        let Some(token) = said["access_token"].as_str().filter(|t| reply.good() && !t.is_empty()) else {
            let why = ["error_description", "message", "error"].iter().find_map(|key| said[key].as_str()).unwrap_or("check the client ID, the secret and the redirect address");
            bail!("{} refused the sign-in (HTTP {}): {}", self.name, reply.status, why.chars().filter(|c| !c.is_control()).take(200).collect::<String>());
        };
        let expires = said["expires_in"].as_i64().filter(|s| (1..=1 << 33).contains(s)).map(after).transpose()?;
        Ok(json!({"accessToken":token,"refreshToken":said["refresh_token"].as_str().unwrap_or_default(),"expires":expires.unwrap_or_default()}))
    }
    /// Renews a sign-in that ends within five minutes, in `stored` and in the row it came from. `table` is
    /// "lists" or "connections", and `id` is 0 for settings that aren't stored yet.
    pub fn renew(&self, db: &Connection, table: &str, id: i64, fields: &[Field], stored: &mut Value) -> Result<()> {
        // A service may accept each refresh token only once.
        static LOCK: Mutex<()> = Mutex::new(());
        const KEPT: [&str; 3] = ["accessToken", "refreshToken", "expires"];
        let left = |v: &Value| v["expires"].as_str().and_then(epoch).map_or(i64::MAX, |t| t - now());
        if left(stored) > 300 {
            return Ok(());
        }
        let _guard = LOCK.lock().map_err(|_| anyhow::anyhow!("Signing in was interrupted"))?;
        let row: Value = match id {
            0 => Value::Null,
            id => serde_json::from_str(&db.query_row(&format!("SELECT settings FROM {table} WHERE id=?"), [id], |r| r.get::<_, String>(0))?)?,
        };
        // Somebody else may have renewed it while this waited.
        if row["clientId"] == stored["clientId"] && row["authUser"] == stored["authUser"] && left(&row) > 300 && row["expires"].is_string() {
            for key in KEPT {
                stored[key] = row[key].clone();
            }
            return Ok(());
        }
        let s = Settings { fields, stored };
        let (refresh, back) = (s.text("refreshToken"), s.text("redirectUri"));
        let valid = left(stored) > 0;
        if refresh.trim().is_empty() {
            ensure!(valid, "The sign-in at {0} has ended. Sign in at {0} again.", self.name);
            return Ok(());
        }
        let mut pairs = vec![("grant_type", "refresh_token"), ("refresh_token", refresh.as_str())];
        if self.proof == Proof::None {
            pairs.push(("redirect_uri", &back));
        }
        let mut found = match self.grant(&s, &pairs) {
            Ok(found) => found,
            Err(_) if valid => return Ok(()),
            Err(e) => return Err(e.context(format!("Unable to renew the sign-in at {0}. If this stays, sign in at {0} again", self.name))),
        };
        if found["refreshToken"] == "" {
            found["refreshToken"] = json!(refresh);
        }
        for key in KEPT {
            stored[key] = found[key].clone();
        }
        // Only where the old sign-in is stored. Settings that are being tried are saved with the rest.
        db.execute(
            &format!("UPDATE {table} SET settings=json_set(settings,'$.accessToken',?1,'$.refreshToken',?2,'$.expires',?3) WHERE id=?4 AND json_extract(settings,'$.refreshToken')=?5"),
            params![found["accessToken"].as_str(), found["refreshToken"].as_str(), found["expires"].as_str(), id, refresh],
        )?;
        Ok(())
    }
}
#[test]
fn a_code_challenge_is_the_one_from_the_standard() {
    // The example of RFC 7636, appendix B.
    assert_eq!(hashed("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    assert_eq!(epoch("1970-01-02T00:00:00.000Z"), Some(86400));
    assert_eq!(epoch("soon"), None);
}
