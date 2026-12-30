//! Optional OpenID Connect authorization-code client for a single configured issuer and subject.
use super::*;
use account::credentials::sha256;
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct Provider {
    authority: String,
    client: String,
    secret: String,
    user: String,
    scopes: String,
    /// Set by hand for a provider without discovery, together with the token endpoint.
    authorization: Option<String>,
    exchange: Option<String>,
}
const NAMES: [&str; 10] = [
    "AUTHORITY", "ISSUER", "CLIENT_ID", "CLIENT_SECRET", "USER", "SUBJECT", "SCOPES", "PROVIDER_NAME",
    "AUTHORIZATION_URL", "TOKEN_URL",
];
fn setting(name: &str) -> Option<String> {
    std::env::var(format!("SLAYARR_OIDC_{name}")).ok().filter(|s| !s.trim().is_empty())
}
fn settings() -> Result<Provider> {
    let get = |name: &str, old: &str| {
        setting(name)
            .or_else(|| setting(old))
            .filter(|s| s.len() <= 2048 && !s.chars().any(char::is_control))
            .with_context(|| format!("Missing identity provider settings: SLAYARR_OIDC_{name}"))
    };
    let scopes = setting("SCOPES").unwrap_or_else(|| "openid profile email".into());
    let scopes: Vec<_> = scopes.split([' ', ',']).filter(|s| !s.is_empty()).collect();
    let provider = Provider {
        authority: get("AUTHORITY", "ISSUER")?.trim_end_matches('/').to_owned(),
        client: get("CLIENT_ID", "")?,
        secret: get("CLIENT_SECRET", "")?,
        user: get("USER", "SUBJECT")?,
        scopes: scopes.join(" "),
        authorization: setting("AUTHORIZATION_URL"),
        exchange: setting("TOKEN_URL"),
    };
    ensure!(
        [Some(&provider.authority), provider.authorization.as_ref(), provider.exchange.as_ref()]
            .into_iter()
            .flatten()
            .all(|s| s.starts_with("https://") && valid(s)),
        "Identity provider addresses must start with https://"
    );
    ensure!(scopes.contains(&"openid"), "SLAYARR_OIDC_SCOPES must include openid");
    Ok(provider)
}
pub fn validate_configuration() -> Result<()> {
    if NAMES.iter().any(|name| setting(name).is_some()) {
        settings()?;
    }
    Ok(())
}
/// What the sign-in button calls the provider. None when single sign-on is not set up.
pub fn provider_name() -> Option<String> {
    settings().ok().map(|_| setting("PROVIDER_NAME").unwrap_or_else(|| "OpenID Connect".into()))
}

/// What a provider publishes about itself, kept for twelve hours.
#[derive(Clone)]
struct Published {
    authority: String,
    when: Instant,
    /// When an unknown key last made Slayarr ask again.
    renewed: Option<Instant>,
    issuer: String,
    authorization: String,
    exchange: String,
    details: Option<String>,
    end: Option<String>,
    keys: Vec<Value>,
}
static PUBLISHED: LazyLock<Mutex<Option<Published>>> = LazyLock::new(Default::default);
/// `fresh` asks again after a signature named an unknown key, at most once a minute.
fn published(config: &Provider, fresh: bool) -> Result<Published> {
    let mut kept = PUBLISHED.lock().map_err(|_| anyhow::anyhow!("Identity state unavailable"))?;
    if let Some(known) = kept.as_ref().filter(|p| p.authority == config.authority) {
        let wait = known.renewed.is_some_and(|t| t.elapsed().as_secs() < 60);
        if known.when.elapsed().as_secs() < 12 * 3600 && (!fresh || wait) {
            return Ok(known.clone());
        }
    }
    let mut found = Published {
        authority: config.authority.clone(),
        when: Instant::now(),
        renewed: fresh.then(Instant::now),
        issuer: config.authority.clone(),
        authorization: String::new(),
        exchange: String::new(),
        details: None,
        end: None,
        keys: vec![],
    };
    if let (Some(authorization), Some(exchange)) = (&config.authorization, &config.exchange) {
        (found.authorization, found.exchange) = (authorization.clone(), exchange.clone());
    } else {
        let address = format!("{}/.well-known/openid-configuration", config.authority);
        let document = http::Request::get(address).https_only().seconds(10).ok()?.json()?;
        let read = |key: &str| document[key].as_str().filter(|s| s.starts_with("https://") && valid(s)).map(str::to_owned);
        found.issuer = document["issuer"].as_str().context("The provider names no issuer")?.to_owned();
        found.authorization = read("authorization_endpoint").context("The provider has no authorization endpoint")?;
        found.exchange = read("token_endpoint").context("The provider has no token endpoint")?;
        found.details = read("userinfo_endpoint");
        found.end = read("end_session_endpoint");
        if let Some(address) = read("jwks_uri") {
            let keys = http::Request::get(address).https_only().seconds(10).ok()?.json()?;
            found.keys = keys["keys"].as_array().cloned().unwrap_or_default();
        }
    }
    *kept = Some(found.clone());
    Ok(found)
}
/// Whether the provider's key made this signature.
fn signed_by(key: &Value, algorithm: &str, text: &[u8], signature: &[u8]) -> bool {
    use ring::signature as s;
    let part = |name: &str| key[name].as_str().and_then(|v| decode(v).ok()).unwrap_or_default();
    if key["use"].as_str().is_some_and(|u| u != "sig") {
        return false;
    }
    let rsa: &s::RsaParameters = match (key["kty"].as_str(), algorithm) {
        (Some("RSA"), "RS256") => &s::RSA_PKCS1_2048_8192_SHA256,
        (Some("RSA"), "RS384") => &s::RSA_PKCS1_2048_8192_SHA384,
        (Some("RSA"), "RS512") => &s::RSA_PKCS1_2048_8192_SHA512,
        (Some("RSA"), "PS256") => &s::RSA_PSS_2048_8192_SHA256,
        (Some("RSA"), "PS384") => &s::RSA_PSS_2048_8192_SHA384,
        (Some("RSA"), "PS512") => &s::RSA_PSS_2048_8192_SHA512,
        (Some("EC"), "ES256" | "ES384") => {
            let curve: &dyn s::VerificationAlgorithm = match (algorithm, key["crv"].as_str()) {
                ("ES256", Some("P-256")) => &s::ECDSA_P256_SHA256_FIXED,
                ("ES384", Some("P-384")) => &s::ECDSA_P384_SHA384_FIXED,
                _ => return false,
            };
            let point = [vec![4], part("x"), part("y")].concat();
            return s::UnparsedPublicKey::new(curve, point).verify(text, signature).is_ok();
        }
        _ => return false,
    };
    s::RsaPublicKeyComponents { n: part("n"), e: part("e") }.verify(rsa, text, signature).is_ok()
}

const URL64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
fn encode(input: &[u8]) -> String {
    let (mut acc, mut bits) = (0u32, 0);
    let mut out = String::new();
    for &byte in input {
        acc = (acc << 8) | byte as u32;
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(URL64[((acc >> bits) & 63) as usize] as char)
        }
    }
    if bits != 0 {
        out.push(URL64[((acc << (6 - bits)) & 63) as usize] as char)
    }
    out
}
fn decode(input: &str) -> Result<Vec<u8>> {
    ensure!(input.len() <= 16384, "Oversized identity response");
    let (mut acc, mut bits) = (0u32, 0);
    let mut out = Vec::new();
    for byte in input.bytes() {
        acc = (acc << 6)
            | URL64
                .iter()
                .position(|b| *b == byte)
                .context("Invalid encoding")? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8)
        }
    }
    ensure!(encode(&out) == input, "Non-canonical encoding");
    Ok(out)
}

struct Pending {
    verifier: String,
    nonce: String,
    binding: String,
    redirect: String,
    remember: bool,
    expires: Instant,
}
#[derive(Default)]
struct Flow {
    pending: HashMap<String, Pending>,
}
static FLOW: LazyLock<Mutex<Flow>> = LazyLock::new(|| Mutex::new(Flow::default()));
fn flow() -> Result<std::sync::MutexGuard<'static, Flow>> {
    let mut guard = FLOW
        .lock()
        .map_err(|_| anyhow::anyhow!("Identity state unavailable"))?;
    guard.pending.retain(|_, p| p.expires > Instant::now());
    Ok(guard)
}
pub fn clear() -> Result<()> {
    let mut guard = flow()?;
    guard.pending.clear();
    Ok(())
}
/// Forgets the cookie that ties a browser to its pending sign-in.
pub fn no_state(https: bool) -> String {
    format!("slayarr_login=; HttpOnly; SameSite=Lax; Path={}/signin-oidc; Max-Age=0{}", url_base(), account::secure(https))
}
fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

/// `address` is the validated one the browser used, which differs from the listening address in Docker.
pub fn begin(address: &str, remember: bool, https: bool) -> Result<(String, String)> {
    let config = settings()?;
    let provider = published(&config, false)?;
    let state = account::token()?;
    let nonce = account::token()?;
    let verifier = account::token()?;
    let binding = account::token()?;
    let redirect = format!("{address}/signin-oidc");
    let challenge = encode(&sha256(verifier.as_bytes(), None)?);
    let target = http::with_query(
        &provider.authorization,
        &[
            ("response_type", "code"),
            ("scope", &config.scopes),
            ("client_id", &config.client),
            ("redirect_uri", &redirect),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ],
    );
    let mut flow = flow()?;
    ensure!(flow.pending.len() < 64, "Too many pending sign-ins");
    flow.pending.insert(
        state,
        Pending {
            verifier,
            nonce,
            binding: binding.clone(),
            redirect,
            remember,
            expires: Instant::now() + Duration::from_secs(300),
        },
    );
    Ok((
        target,
        format!("slayarr_login={binding}; HttpOnly; SameSite=Lax; Path={}/signin-oidc; Max-Age=300{}", url_base(), account::secure(https)),
    ))
}

/// The clock of a provider may differ from this one by up to five minutes.
const SKEW: u64 = 300;
/// The claims of a token that this provider signed for this application.
fn verified(config: &Provider, provider: &Published, jwt: &str, logout: bool) -> Result<Value> {
    ensure!(jwt.len() <= 24000, "Oversized token");
    let (signed, signature) = jwt.rsplit_once('.').context("Missing signature")?;
    let (head, payload) = signed.split_once('.').context("Missing claims")?;
    let header: Value = serde_json::from_slice(&decode(head)?)?;
    let algorithm = header["alg"].as_str().unwrap_or_default();
    ensure!(header.get("crit").is_none() && header.get("b64").is_none(), "Unsupported signature");
    let signature = decode(signature)?;
    let good = if algorithm == "HS256" {
        config.secret.len() >= 32
            && account::equal(&sha256(signed.as_bytes(), Some(config.secret.as_bytes()))?, &signature)
    } else {
        provider
            .keys
            .iter()
            .filter(|key| header["kid"].is_null() || key["kid"].is_null() || key["kid"] == header["kid"])
            .any(|key| signed_by(key, algorithm, signed.as_bytes(), &signature))
    };
    ensure!(good, "Invalid signature");
    let claims: Value = serde_json::from_slice(&decode(payload)?)?;
    let now = now()?;
    ensure!(claims["iat"].is_number(), "Missing issued time");
    ensure!(
        match claims["exp"].as_f64() {
            Some(expires) => expires as u64 + SKEW > now,
            None => logout && claims.get("exp").is_none(),
        },
        "Expired token"
    );
    ensure!(
        claims.get("nbf").is_none_or(|x| x.as_f64().is_some_and(|t| t as u64 <= now + SKEW)),
        "Token not valid yet"
    );
    let audience = match &claims["aud"] {
        Value::Array(all) => all.iter().any(|a| a == &config.client),
        one => one == &config.client,
    };
    ensure!(
        claims["iss"] == provider.issuer
            && audience
            && claims.get("azp").is_none_or(|v| v == &config.client),
        "Wrong issuer or audience"
    );
    let event = claims["events"]["http://schemas.openid.net/event/backchannel-logout"].is_object();
    if logout {
        ensure!(event && claims.get("nonce").is_none(), "Invalid logout event");
    } else {
        ensure!(!event && claims["sub"].as_str().is_some_and(|s| !s.is_empty()), "Wrong sign-in identity");
    }
    Ok(claims)
}
/// Checks a token, asking the provider for its keys again when none of the known ones fits.
fn checked(config: &Provider, jwt: &str, logout: bool) -> Result<Value> {
    let known = verified(config, &published(config, false)?, jwt, logout);
    match known {
        Err(e) if e.to_string() == "Invalid signature" => {
            verified(config, &published(config, true)?, jwt, logout)
        }
        known => known,
    }
}
/// The person's verified address and subject. Details from the provider replace the token's.
fn permitted(config: &Provider, claims: &Value, details: Option<&Value>) -> bool {
    let truthy = |v: &Value| v == true || v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"));
    let source = details.filter(|d| d["email"].is_string()).unwrap_or(claims);
    let email = source["email"].as_str().filter(|_| truthy(&source["email_verified"]));
    [email, claims["sub"].as_str()].into_iter().flatten().any(|id| id.to_lowercase() == config.user.to_lowercase())
}
/// Checks the provider's answer and starts a session. Returns its cookie.
pub fn finish(db: &Connection, query: &str, cookies: &str, https: bool) -> Result<String> {
    let config = settings()?;
    let provider = published(&config, false)?;
    let mut params = Fields::new();
    for (k, v) in form_urlencoded::parse(query.as_bytes()).into_owned() {
        ensure!(params.insert(k, v).is_none(), "Repeated callback parameter")
    }
    let state = params.get("state").context("Missing sign-in state")?;
    let code = params
        .get("code")
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .context("Missing authorization code")?;
    ensure!(
        params.get("iss").is_none_or(|s| s == &provider.issuer),
        "Unexpected issuer"
    );
    let binding = cookies
        .split(';')
        .find_map(|x| x.trim().strip_prefix("slayarr_login="))
        .context("Missing login cookie")?;
    let pending = {
        let mut guard = flow()?;
        ensure!(
            guard
                .pending
                .get(state)
                .is_some_and(|p| account::equal(binding.as_bytes(), p.binding.as_bytes())),
            "Sign-in state expired"
        );
        guard.pending.remove(state).unwrap()
    };
    let body = http::Request::post(&provider.exchange)
        .https_only()
        .header("Accept", "application/json")
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &config.client),
            ("client_secret", &config.secret),
            ("redirect_uri", &pending.redirect),
            ("code_verifier", &pending.verifier),
        ])
        .ok()?
        .json()?;
    let id_token = body["id_token"].as_str().context("Missing ID token")?;
    let claims = checked(&config, id_token, false)?;
    ensure!(
        claims["nonce"] == pending.nonce && pending.expires > Instant::now(),
        "Invalid sign-in nonce"
    );
    let details = match (&provider.details, body["access_token"].as_str()) {
        (Some(address), Some(token)) => {
            let details = http::Request::get(address)
                .https_only()
                .header("Authorization", &format!("Bearer {token}"))
                .ok()?
                .json()?;
            ensure!(details["sub"] == claims["sub"], "The provider described another person");
            Some(details)
        }
        _ => None,
    };
    ensure!(
        permitted(&config, &claims, details.as_ref()),
        "This person is not the one in SLAYARR_OIDC_USER"
    );
    let sid = claims["sid"].as_str().unwrap_or_default();
    ensure!(
        sid.is_empty() || !db.prepare("SELECT 1 FROM signed_out WHERE sid=?")?.exists([sid])?,
        "The provider has already ended this session"
    );
    let who = account::Person {
        owner: &format!("oidc:{}", config.user),
        sid,
        subject: claims["sub"].as_str().unwrap_or_default(),
        id_token,
    };
    account::begin(db, &who, pending.remember, https)
}
/// Where to send the browser to sign out at the provider as well, if it offers that.
pub fn end_session(id_token: &str, address: &str) -> Option<String> {
    let provider = published(&settings().ok()?, false).ok()?;
    let back = format!("{address}/signout-callback-oidc");
    Some(http::with_query(
        &provider.end?,
        &[("id_token_hint", id_token), ("post_logout_redirect_uri", &back)],
    ))
}
/// Whether this person may still sign in. Changing the setting ends their sessions.
pub fn permits(user: &str) -> bool {
    settings().is_ok_and(|s| s.user.eq_ignore_ascii_case(user))
}
pub fn logout(db: &Connection, bytes: &[u8]) -> Result<()> {
    let config = settings()?;
    let mut tokens = form_urlencoded::parse(bytes).filter(|(k, _)| k == "logout_token");
    let (_, token) = tokens.next().context("Missing logout token")?;
    ensure!(tokens.next().is_none(), "Repeated token");
    let claims = checked(&config, &token, true)?;
    let read = |key: &str| claims[key].as_str().filter(|s| !s.is_empty() && s.len() <= 512);
    match (read("sid"), read("sub")) {
        (Some(sid), _) => {
            db.execute("DELETE FROM signed_out WHERE stamp<unixepoch()-7*86400", [])?;
            db.execute("INSERT OR REPLACE INTO signed_out(sid,stamp) VALUES(?,unixepoch())", [sid])?;
            db.execute("DELETE FROM sessions WHERE sid=?", [sid])?;
        }
        (None, Some(subject)) => {
            db.execute("DELETE FROM sessions WHERE subject=?", [subject])?;
        }
        _ => bail!("The logout names neither a session nor a person"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encoding_is_canonical() {
        for n in 0..=255 {
            let bytes: Vec<u8> = (0..=n).collect();
            assert_eq!(decode(&encode(&bytes)).unwrap(), bytes);
        }
        for invalid in ["AA==", "AB", "A", "A/", "A+"] {
            assert!(decode(invalid).is_err());
        }
    }

    #[test]
    fn signed_identity_and_logout_are_distinct() -> Result<()> {
        let config = Provider {
            authority: "https://example.invalid".into(),
            authorization: None,
            exchange: None,
            client: "fixture".into(),
            user: "alice".into(),
            scopes: "openid".into(),
            secret: "x".repeat(32),
        };
        let known = Published {
            authority: String::new(),
            when: Instant::now(),
            renewed: None,
            issuer: config.authority.clone(),
            authorization: String::new(),
            exchange: String::new(),
            details: None,
            end: None,
            keys: vec![],
        };
        let verified = |jwt: &str, logout: bool| super::verified(&config, &known, jwt, logout);
        let sign = |claims: &Value, kind: &str| -> Result<String> {
            let header = json!({"alg":"HS256","typ":kind});
            let msg = format!(
                "{}.{}",
                encode(header.to_string().as_bytes()),
                encode(claims.to_string().as_bytes())
            );
            Ok(format!(
                "{msg}.{}",
                encode(&sha256(msg.as_bytes(), Some(config.secret.as_bytes()))?)
            ))
        };
        let t = now()?;
        let mut claims = json!({"iss":config.authority,"aud":config.client,"iat":t,"exp":t+300,"sub":"alice","nonce":"fixture"});
        let token = sign(&claims, "JWT")?;
        assert!(verified(&token, false).is_ok());
        assert!(verified(&token, true).is_err());
        assert!(verified(&format!("{token}a"), false).is_err());
        for (field, value) in [
            ("iss", json!("other")),
            ("aud", json!("other")),
            ("exp", json!(t - 301)),
            ("nbf", json!(t + 500)),
        ] {
            let mut bad = claims.clone();
            bad[field] = value;
            assert!(verified(&sign(&bad, "JWT")?, false).is_err());
        }
        claims["events"] = json!({"http://schemas.openid.net/event/backchannel-logout":{}});
        claims["jti"] = json!("event");
        assert!(verified(&sign(&claims, "logout+jwt")?, true).is_err());
        claims.as_object_mut().unwrap().remove("nonce");
        let logout = sign(&claims, "logout+jwt")?;
        assert!(verified(&logout, true).is_ok());
        assert!(verified(&logout, false).is_err());
        Ok(())
    }
}
