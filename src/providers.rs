//! Shared provider configuration. API reads never include endpoint values or credentials.
use super::*;
use catalog::option;
use rusqlite::OptionalExtension;
/// Help, unit and warning of a setting. The names are those of the originals, whatever provider has them.
fn help(field: &str) -> (&'static str, &'static str) {
    match field {
        "apiPath" => ("Path of the API below the URL, usually /api", ""),
        "categories" => ("Categories to search and read. None means that the indexer is not used for ordinary titles", ""),
        "animeCategories" => ("Categories for anime. None means that the indexer is not used for anime", ""),
        "animeStandardFormatSearch" => ("Search for anime by season and episode number as well", ""),
        "additionalParameters" => ("Added to every request as it is, for example to filter by category", ""),
        "removeYear" => ("Leave the year out when searching by title", ""),
        "cookie" => ("Needed when the feed is only for signed-in visitors. Copy it from a browser", ""),
        "allowZeroSize" => ("Accept releases whose size the feed doesn't give. Size limits can't be checked for them", ""),
        "minimumSeeders" => ("Releases with fewer seeders are rejected", ""),
        "seedCriteria.seedRatio" => ("Ratio to reach before a torrent stops. Empty leaves it to the download client", ""),
        "seedCriteria.seedTime" => ("How long to seed before a torrent stops. Empty leaves it to the download client", "minutes"),
        "seedCriteria.seasonPackSeedGoal" => ("Whether season packs have goals of their own", ""),
        "seedCriteria.seasonPackSeedRatio" => ("Ratio to reach before a season pack stops. Empty leaves it to the download client", ""),
        "seedCriteria.seasonPackSeedTime" => ("How long to seed a season pack. Empty leaves it to the download client", "minutes"),
        "rejectBlocklistedTorrentHashesWhileGrabbing" => ("Check the hash once more after fetching a torrent, for indexers that don't list it", ""),
        "rejectTorrentFilesWithBlockedExtensionsWhileGrabbing" => ("Reject a torrent that contains a file type chosen under Fail Downloads", ""),
        "multiLanguages" => ("Languages of a release that only says it has several", ""),
        "failDownloads" => ("File types that make a finished download count as failed", ""),
        "requiredFlags" => ("Only releases with all of these flags. None accepts every release", ""),
        "codecs" | "mediums" => ("None accepts all", ""),
        "useSsl" => ("Connect by HTTPS", ""),
        "urlBase" => ("Path before the client's own, for a client behind a reverse proxy", ""),
        "rpcPath" => ("Path of the RPC interface, usually /rpc", ""),
        "movieCategory" | "tvCategory" => ("Keeps these downloads apart from others in the client. Recommended", ""),
        "movieImportedCategory" | "tvImportedCategory" => ("Category to move a download to after its import. It is then left alone. Empty keeps the category", ""),
        "recentMoviePriority" => ("For films released in the last 21 days", ""),
        "olderMoviePriority" => ("For films released longer ago", ""),
        "recentTvPriority" => ("For episodes aired in the last 14 days", ""),
        "olderTvPriority" => ("For episodes aired longer ago", ""),
        "initialState" => ("State of a torrent when it is added. Forced torrents ignore seeding limits", ""),
        "sequentialOrder" => ("Download the pieces in order", ""),
        "contentLayout" => ("Whether the files of a torrent get a folder of their own", ""),
        "addPaused" => ("Add downloads without starting them", ""),
        "directory" => ("Where to download to. Empty uses the client's default", ""),
        _ => ("", ""),
    }
}
/// Give providers the properties that every provider has, and their settings those of every setting.
pub fn shown(mut rows: Value, app: &str, schema: bool) -> Value {
    for row in rows.as_array_mut().into_iter().flatten() {
        for (n, f) in row["fields"].as_array_mut().into_iter().flatten().enumerate() {
            let name = f["name"].as_str().unwrap_or_default().to_owned();
            let (text, unit) = help(&name);
            f["order"] = json!(n);
            let secret = f["type"] == "password";
            for (key, value) in [("label", json!(name)), ("type", json!("textbox")), ("value", Value::Null), ("advanced", json!(false)), ("isFloat", json!(false)), ("privacy", json!(if secret { "password" } else { "normal" }))] {
                if f.get(key).is_none() {
                    f[key] = value;
                }
            }
            for (key, value) in [("helpText", text), ("unit", unit)] {
                if !value.is_empty() {
                    f[key] = json!(value);
                }
            }
        }
        let kind = row["implementation"].as_str().unwrap_or_default().to_owned();
        for (key, value) in [("implementationName", json!(kind)), ("configContract", json!(format!("{kind}Settings"))), ("tags", json!([])), ("infoLink", json!(format!("https://wiki.servarr.com/{}/supported#{}", if app.is_empty() { "radarr" } else { app }, kind.to_lowercase())))] {
            if row.get(key).is_none() {
                row[key] = value;
            }
        }
        if schema && row.get("presets").is_none() {
            row["presets"] = json!([]);
        }
    }
    rows
}
/// How strict a save is: whether the provider has to answer first, and whether doubts count too.
#[derive(Clone, Copy, Default)]
pub struct Trial {
    pub ask: bool,
    pub warn: bool,
}
impl Trial {
    pub fn of(url: &str, version: &str, method: &Method) -> Self {
        let query: Fields = form_urlencoded::parse(url.split_once('?').map_or("", |v| v.1).as_bytes()).into_owned().map(|(k, v)| (k.to_lowercase(), v.to_lowercase())).collect();
        let on = |name: &str| query.get(name).is_some_and(|v| v == "true");
        if version == "v5" {
            let skip = query.get("skipvalidation").map_or("none", String::as_str);
            return Self { ask: !on("skiptesting") && skip != "all", warn: skip == "none" };
        }
        // A new provider has to answer in any case.
        let force = on("forcesave");
        Self { ask: !force || *method == Method::Post, warn: !force }
    }
    /// The web page saves the same settings again to insist.
    pub fn page(f: &Fields, create: bool) -> Self {
        match f.get("test").map(String::as_str) {
            None => Self::default(),
            Some("1") => Self { ask: true, warn: true },
            Some(_) => Self { ask: create, warn: false },
        }
    }
}
pub enum Check {
    Client(client::Probe),
    Indexer(Box<trackers::Settings>, Option<u16>),
}
impl Check {
    fn run(&self) -> Result<()> {
        match self {
            Self::Client(probe) => {
                probe.run()?;
            }
            Self::Indexer(settings, port) => {
                settings.saved()?;
                trackers::check(settings, *port)?;
            }
        }
        Ok(())
    }
}
/// Make a change after everything it needs has answered. Nothing is locked while waiting for that.
pub fn tried<T>(db: &mut Connection, change: impl Fn(&Connection) -> Result<(T, Vec<Check>)>) -> Result<T> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (out, checks) = change(&tx)?;
    if checks.is_empty() {
        tx.commit()?;
        return Ok(out);
    }
    tx.rollback()?;
    for check in checks {
        check.run()?;
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (out, _) = change(&tx)?;
    tx.commit()?;
    Ok(out)
}
fn set(db: &Connection, name: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO options(name,value) VALUES(?,?)",
        [name, value],
    )?;
    Ok(())
}
pub fn field<'a>(v: &'a Value, key: &str) -> Result<Option<&'a str>> {
    let Some(items) = v.get("fields") else {
        return Ok(None);
    };
    let mut found = None;
    for item in items.as_array().context("Expected provider fields")? {
        if item["name"] == key {
            let value = item["value"]
                .as_str()
                .context("Expected field value")?
                .trim();
            ensure!(!value.chars().any(char::is_control), "Invalid field value");
            if !value.is_empty() {
                found = Some(value);
            }
        }
    }
    Ok(found)
}
pub fn save_name(db: &Connection, k: &str, v: &Value) -> Result<()> {
    if let Some(n) = v.get("name") {
        let n = n
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty() && n.len() <= 120)
            .context("Invalid provider name")?;
        set(db, &format!("{k}_name"), n)?;
    }
    Ok(())
}
pub fn write(
    db: &mut Connection,
    method: &Method,
    app: &str,
    version: &str,
    tail: &[&str],
    v: &Value,
    trial: Trial,
) -> Result<(Value, u16)> {
    let modern = app == "radarr" || version == "v5";
    let create = method == &Method::Post && tail.is_empty();
    let delete = method == &Method::Delete;
    let bulk = tail == ["bulk"];
    let (result, ids) = tried(db, |tx| {
        let mut checks = vec![];
        let ids = if create {
            vec![clients::add(
                tx,
                v["implementation"].as_str().context("Unsupported client")?,
            )?]
        } else {
            ensure!(
                delete || method == &Method::Put,
                "Unsupported provider action"
            );
            if bulk {
                ensure!(
                    v.as_object()
                        .context("Expected bulk configuration")?
                        .keys()
                        .all(|k| matches!(k.as_str(), "ids"
                            | "enable"
                            | "priority"
                            | "tags"
                            | "applyTags"
                            | "removeCompletedDownloads"
                            | "removeFailedDownloads")),
                    "Unsupported bulk update"
                );
                v["ids"]
                    .as_array()
                    .filter(|a| !a.is_empty() && a.len() <= 100)
                    .context("Select 1 to 100 clients")?
                    .iter()
                    .map(|n| n.as_i64().context("Invalid ID"))
                    .collect::<Result<Vec<_>>>()?
            } else {
                ensure!(tail.len() == 1, "Expected provider ID");
                vec![tail[0].parse()?]
            }
        };
        for &id in &ids {
            let key = clients::key(tx, id)?;
            let before = clients::saved(tx, &key)?;
            let mut v = v.clone();
            if bulk && let Some(change) = v.as_object_mut().and_then(|v| v.remove("applyTags")).filter(|_| v["tags"].is_array()) {
                let given: Vec<i64> = v["tags"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
                v["tags"] = serde_json::from_str(&tags::changed(&clients::tags(tx, &key)?, change.as_str().unwrap_or("add"), &given)?)?;
            }
            clients::edit(tx, app, id, &v, create, delete)?;
            if !delete && !bulk {
                checks.extend(clients::check(tx, app, &key, &before, trial)?);
            }
        }
        let result = if delete {
            Value::Null
        } else {
            let values = clients::list(tx, false, app)?;
            if bulk && modern {
                Value::Array(
                    values
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|r| r["id"].as_i64().is_some_and(|id| ids.contains(&id)))
                        .cloned()
                        .collect(),
                )
            } else {
                values
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["id"] == ids[0])
                    .cloned()
                    .context("Unknown provider")?
            }
        };
        Ok(((result, ids), checks))
    })?;
    if !delete {
        for &id in &ids {
            outbound::settings_saved(&option(db, &clients::key(db, id)?)?)?;
        }
    }
    let code = if delete {
        if version == "v5" { 204 } else { 200 }
    } else if modern && !bulk {
        if create { 201 } else { 202 }
    } else {
        200
    };
    Ok((result, code))
}
pub fn testable(resource: &str, app: &str) -> bool {
    matches!(
        resource,
        "indexer" | "downloadclient"
    ) || app == "prowlarr" && resource == "applications"
        || app != "prowlarr" && resource == "metadata"
}
fn test_one(db: &Connection, app: &str, resource: &str, id: i64, row: &Value) -> Result<()> {
    match resource {
        "indexer" => {
            indexer::test(db, row["name"].as_str().context("No indexer name")?)?;
        }
        "downloadclient" => {
            let key = clients::key(db, id)?;
            ensure!(clients::enabled(db, &key)?, "Client disabled");
            client::probe(db, &key, app)?.run()?;
        }
        // Nothing outside is involved.
        "metadata" => (),
        "applications" => {
            let dangling=db.prepare_cached("SELECT 1 FROM target_selection s WHERE s.target=? AND NOT EXISTS(SELECT 1 FROM effective_sources p WHERE p.id=s.source)")?.exists([id])?;
            ensure!(!dangling, "Missing indexer selection");
            let library = if id == 1 { "series" } else { "movie" };
            let mut st = db.prepare_cached("SELECT source FROM target_sources WHERE target=?")?;
            for row in st.query_map([id], |r| r.get::<_, i64>(0))? {
                row?;
            }
            overview::browse(db, "", "", library)?;
        }
        _ => bail!("Unsupported provider type"),
    }
    Ok(())
}
pub fn test(
    db: &Connection,
    app: &str,
    version: &str,
    resource: &str,
    all: bool,
    body: &Value,
) -> Result<(Value, u16)> {
    let saved = compat::read(db, &format!("/{app}/api/{version}/{resource}"))?;
    let rows = saved.as_array().context("Invalid provider list")?;
    let modern = app == "radarr" || version == "v5";
    if !all
        && resource == "indexer"
        && app != "prowlarr"
        && let Some(kind) = trackers::asked(body, app == "sonarr")?
    {
        let id = body["id"].as_i64().filter(|n| *n > 0);
        trackers::test(db, id, kind, app == "sonarr", body)?;
        return Ok((Value::Null, if modern { 204 } else { 200 }));
    }
    if !all && resource == "downloadclient" && app != "prowlarr" && body["fields"].is_array() {
        // Settings that may not be saved. They are only written for as long as it takes to read them back.
        let tx = db.unchecked_transaction()?;
        let id = body["id"].as_i64().filter(|n| *n > 0);
        let slot = match id {
            Some(id) => id,
            None => clients::add(&tx, body["implementation"].as_str().context("Unsupported client")?)?,
        };
        clients::edit(&tx, app, slot, body, id.is_none(), false)?;
        let check = Check::Client(client::probe(&tx, &clients::key(&tx, slot)?, app)?);
        tx.rollback()?;
        check.run()?;
        return Ok((Value::Null, if modern { 204 } else { 200 }));
    }
    if !all {
        let id = body["id"]
            .as_i64()
            .context("Save the provider before testing it")?;
        let row = rows
            .iter()
            .find(|v| v["id"] == id)
            .context("Unknown provider")?;
        ensure!(
            body.get("fields").is_none_or(|v| v == &row["fields"]),
            "Save changes before testing the endpoint"
        );
        test_one(db, app, resource, id, row)?;
        return Ok((Value::Null, if modern { 204 } else { 200 }));
    }
    let mut data = vec![];
    let mut failed = false;
    for row in rows {
        let id = row["id"].as_i64().context("Missing provider ID")?;
        let result = test_one(db, app, resource, id, row);
        let mut errors = vec![];
        if let Err(err) = result {
            failed = true;
            errors.push(
                json!({"propertyName":"provider","errorMessage":logs::redact(&err.to_string())}),
            );
        }
        data.push(json!({"id":id,"isValid":errors.is_empty(),"validationFailures":errors}));
    }
    Ok((Value::Array(data), if failed && modern { 400 } else { 200 }))
}

pub fn action(db: &Connection, app: &str, resource: &str, name: &str, v: &Value) -> Result<Value> {
    let tv = app == "sonarr";
    if resource == "importlist" && app != "prowlarr" {
        let (data, label, key) = match name {
            "getProfiles" => (quality::list(db,false)?, "name", "id"),
            "getLanguageProfiles" if tv => (profiles::language_rows(db)?, "name", "id"),
            "getTags" => (
                catalog::json_rows(
                    db,
                    "SELECT json_object('id',id,'name',label) FROM api_ids WHERE domain='tag'",
                )?,
                "name",
                "id",
            ),
            "getRootFolders" => (
                roots::list(db, if tv { "series" } else { "movie" }, "v3")?,
                "path",
                "path",
            ),
            _ => return Ok(Value::Null),
        };
        let mut options = data
            .as_array()
            .context("Expected choices")?
            .iter()
            .map(|r| json!({"value":r[key],"name":r[label]}))
            .collect::<Vec<_>>();
        options.sort_by_cached_key(|o| o["name"].as_str().unwrap_or_default().to_lowercase());
        return Ok(json!({"options":options}));
    }
    ensure!(resource == "indexer", "Unsupported provider action");
    let id = v["id"].as_i64().filter(|n| *n > 0);
    if app == "prowlarr" && name == "getUrls" {
        let id = id.context("Select a saved indexer")?;
        let url: String =
            db.query_row("SELECT url FROM effective_sources WHERE id=?", [id], |r| {
                r.get(0)
            })?;
        let (scheme, tail) = url.split_once("://").context("Missing base URL")?;
        let host = tail.split(['/', '?', '#']).next().unwrap_or_default();
        ensure!(
            matches!(scheme, "http" | "https")
                && !host.is_empty()
                && host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric()
                        || matches!(c, b'.' | b'-' | b':' | b'[' | b']')),
            "Unsupported base address"
        );
        let origin = format!("{scheme}://{host}");
        return Ok(json!({"options":[{"value":origin,"name":origin}]}));
    }
    if app != "prowlarr" && name != "newznabCategories" {
        return Ok(Value::Null);
    }
    ensure!(name == "newznabCategories", "Unsupported indexer action");
    let mut options = vec![];
    if let Some(id) = id {
        let source:String=db.query_row("SELECT p.name FROM effective_sources p WHERE p.id=?1 AND (?2=0 OR EXISTS (SELECT 1 FROM target_sources t WHERE t.source=p.id AND t.target=?2))",params![id,if tv{1}else if app=="radarr"{2}else{0}],|r|r.get(0)).context("Unknown indexer for this library")?;
        let cached = db
            .query_row(
                "SELECT body FROM capabilities WHERE source=?",
                [&source],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let caps = if let Some(body) = cached {
            serde_json::from_str(&body)?
        } else {
            indexer::caps(db, &source)?
        };
        let mut seen = std::collections::HashSet::new();
        for row in caps["categories"].as_array().into_iter().flatten() {
            if let Some(n) = row["id"].as_u64()
                && seen.insert(n)
            {
                options.push(json!({"value":n,"name":row["name"]}));
            }
        }
    }
    if options.is_empty() {
        let defaults = if tv {
            [
                (5000, "TV"),
                (5030, "TV SD"),
                (5040, "TV HD"),
                (5045, "TV UHD"),
            ]
        } else {
            [
                (2000, "Movies"),
                (2030, "Movies SD"),
                (2040, "Movies HD"),
                (2045, "Movies UHD"),
            ]
        };
        options.extend(
            defaults
                .into_iter()
                .map(|(n, label)| json!({"value":n,"name":label})),
        );
    }
    Ok(json!({"options":options}))
}

pub fn provider_action(
    db: &Connection,
    app: &str,
    version: &str,
    resource: &str,
    name: &str,
    v: &Value,
) -> Result<Value> {
    let pr = app == "prowlarr";
    ensure!(
        match resource {
            "downloadclient" => true,
            "applications" | "indexerproxy" => pr,
            "metadata" => !pr,
            _ => false,
        },
        "Unsupported provider mount"
    );
    ensure!(
        !name.is_empty()
            && name.len() <= 100
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
        "Invalid action name"
    );
    let base = format!("/{app}/api/{version}/{resource}");
    let id = v
        .get("id")
        .map(|s| {
            s.as_i64()
                .filter(|id| *id >= 0)
                .context("Invalid provider ID")
        })
        .transpose()?
        .unwrap_or_default();
    let provider = if id > 0 {
        compat::read(db, &format!("{base}/{id}"))?
    } else {
        let kind = v["implementation"].as_str().context("Select a provider")?;
        compat::read(db, &format!("{base}/schema"))?
            .as_array()
            .context("Missing provider schema")?
            .iter()
            .find(|p| p["implementation"] == kind)
            .cloned()
            .context("Unsupported provider implementation")?
    };
    ensure!(
        v.get("implementation")
            .is_none_or(|i| i == &provider["implementation"])
            && v.get("configContract")
                .is_none_or(|c| c == &provider["configContract"]),
        "Provider type mismatch"
    );
    if let Some(fields) = v.get("fields") {
        for field in fields.as_array().context("Expected provider fields")? {
            let key = field["name"]
                .as_str()
                .context("Missing provider field name")?;
            ensure!(
                provider["fields"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|f| f["name"] == key)),
                "Unknown provider field"
            );
        }
    }
    let options = match (resource, name) {
        ("applications", "getIndexers") => catalog::json_rows(
            db,
            "SELECT json_object('value',id,'name',name) FROM effective_sources ORDER BY name COLLATE NOCASE",
        )?,
        ("indexerproxy", "getTags") => catalog::json_rows(
            db,
            "SELECT json_object('value',id,'name',label) FROM api_ids WHERE domain='tag' ORDER BY label COLLATE NOCASE",
        )?,
        ("downloadclient", "getProtocol") => return Ok(json!({"protocol":provider["protocol"]})),
        // Base implementations with no specialized action return JSON null.
        _ => return Ok(Value::Null),
    };
    Ok(json!({"options":options}))
}
