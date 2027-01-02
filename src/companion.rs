//! The Slayarr Requests plugin on the connected media server, which shows the Requests tab there. Slayarr gives it an
//! address and a key of its own, so that nobody has to copy them. Jellyfin and Ferrofin have the same plugin.
use super::*;
use std::sync::Mutex;

const PLUGIN: &str = "5b0f6c1e-3d4a-4c57-9a52-7f1e2d9c8b30";
/// The option with the digest of the plugin's key. The key that a person makes for other programs is another one.
pub const KEY: &str = "plugin_key";

/// The media server, as somebody who administers it.
pub struct Host<'a> {
    pub name: &'a str,
    pub address: &'a str,
    pub token: &'a str,
}
impl Host<'_> {
    fn call(&self, method: &'static str, path: &str) -> http::Request {
        household::jellyfin(method, self.address, path, self.token)
    }
    fn installed(&self) -> Result<bool> {
        let plain = |id: &str| id.replace('-', "").to_ascii_lowercase();
        let all = self.call("GET", "/Plugins").ok()?.json()?;
        Ok(all.as_array().into_iter().flatten().filter_map(|p| p["Id"].as_str()).any(|id| plain(id) == plain(PLUGIN)))
    }
    fn settings(&self) -> Result<Value> {
        let v = self.call("GET", &format!("/Plugins/{PLUGIN}/Configuration")).ok()?.json()?;
        ensure!(v.is_object(), "The plugin sent no settings");
        Ok(v)
    }
    fn save(&self, settings: &Value) -> Result<()> {
        self.call("POST", &format!("/Plugins/{PLUGIN}/Configuration")).json(settings).ok().map(|_| ())
    }
    /// Lets the plugin itself ask Slayarr, because only that shows whether it can. Returns why not.
    fn trial(&self, address: &str, key: &str) -> Result<Option<String>> {
        let reply = self.call("POST", &format!("/Plugins/{PLUGIN}/web/test")).json(&json!({"address":address,"key":key})).seconds(30).relayed().send()?;
        let said = reply.json().unwrap_or_default();
        if reply.good() && said["version"].is_string() {
            return Ok(None);
        }
        let why: String = said["error"].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(400).collect();
        Ok(Some(if why.is_empty() { format!("The plugin answered with HTTP {}", reply.status) } else { why }))
    }
    /// Slayarr's accounts get the names that people have here. The plugin learns them by itself later, too.
    fn introduce(&self) -> Result<()> {
        let all = self.call("GET", "/Users").ok()?.json()?;
        let users: Vec<Value> = all.as_array().into_iter().flatten().map(|u| json!({"id":u["Id"],"name":u["Name"]})).collect();
        self.call("POST", &format!("/Plugins/{PLUGIN}/web/names")).json(&json!({"users":users})).relayed().ok().map(|_| ())
    }
}
fn text(v: &Value, name: &str) -> String {
    v[name].as_str().unwrap_or_default().trim().trim_end_matches('/').to_owned()
}
fn store(db: &Connection, digest: &str) -> Result<()> {
    if digest.is_empty() {
        db.execute("DELETE FROM options WHERE name=?", [KEY])?;
    } else {
        db.execute("INSERT OR REPLACE INTO options(name,value) VALUES(?,?)", [KEY, digest])?;
    }
    Ok(())
}

/// Sets the plugin up where that is needed, and says how it stands. `own` is the address that the person uses for
/// Slayarr. Settings that lead elsewhere are only replaced with `force`, or when they hold nothing yet.
pub fn arrange(db: &Connection, host: &Host, f: &Fields) -> Result<Value> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().map_err(|_| anyhow::anyhow!("Setting up the plugin is unavailable"))?;
    let answer = |state: &str, text: String| Ok(json!({"state":state,"text":text}));
    let ready = || answer("ready", format!("{} shows the Requests tab.", host.name));
    if !host.installed()? {
        return answer("missing", format!("The Slayarr Requests plugin is not installed on {}. With it, people can ask for titles there.", host.name));
    }
    let given = |k: &str| f.get(k).map(|s| s.trim().trim_end_matches('/').to_owned()).filter(|s| !s.is_empty());
    let ways: Vec<String> = match given("address") {
        Some(address) => vec![address],
        None => {
            let home = preferences::text(db, "application_url")?.trim().trim_end_matches('/').to_owned();
            let mut all = vec![home, given("own").unwrap_or_default()];
            all.retain(|a| a.starts_with("http") && valid(a));
            all.dedup();
            all
        }
    };
    ensure!(ways.iter().all(|a| a.starts_with("http") && valid(a)), "Use an address that starts with http:// or https://");
    let mut settings = host.settings()?;
    let (address, key) = (text(&settings, "SlayarrUrl"), text(&settings, "RequestKey"));
    if !address.is_empty() && !key.is_empty() && f.get("force").is_none_or(|v| v != "1") {
        match host.trial(&address, &key)? {
            None if request_api::opens(db, &key)? => return ready(),
            None => return answer("other", format!("The Requests tab on {} belongs to another Slayarr, at {address}.", host.name)),
            Some(why) if !ways.contains(&address) => return answer("failed", why),
            Some(_) => (),
        }
    }
    // The plugin tries the new key before it is told to use it, so the key has to count already.
    let (before, new) = (catalog::option(db, KEY)?, account::token()?);
    store(db, &request_api::digest(&new)?)?;
    let mut attempt = || -> Result<Option<String>> {
        let mut why = "Enter the address at which the media server reaches Slayarr.".to_owned();
        for way in &ways {
            match host.trial(way, &new)? {
                None => {
                    settings["SlayarrUrl"] = json!(way);
                    settings["RequestKey"] = json!(new);
                    host.save(&settings)?;
                    return Ok(None);
                }
                Some(no) => why = no,
            }
        }
        Ok(Some(why))
    };
    let done = attempt();
    if !matches!(done, Ok(None)) {
        store(db, &before)?;
    }
    if let Some(why) = done? {
        return answer("failed", why);
    }
    if let Err(e) = host.introduce() {
        logs::trouble(db, &format!("The Requests plugin failed to take the names of users. {e}"));
    }
    db.execute("INSERT INTO events(note) VALUES(?)", [format!("Set up the Requests tab on {}", host.name)])?;
    ready()
}
/// Ends the plugin's key when its server is no longer connected. A server that does not answer keeps a key that opens nothing.
pub fn release(db: &Connection, host: &Host) -> Result<()> {
    let digest = catalog::option(db, KEY)?;
    if digest.is_empty() {
        return Ok(());
    }
    store(db, "")?;
    let clear = || -> Result<()> {
        let mut settings = host.settings()?;
        if request_api::digest(&text(&settings, "RequestKey"))? == digest {
            settings["RequestKey"] = json!("");
            host.save(&settings)?;
        }
        Ok(())
    };
    if let Err(e) = clear() {
        logs::trouble(db, &format!("The Requests plugin kept its old settings, because changing them failed. {e}"));
    }
    Ok(())
}
