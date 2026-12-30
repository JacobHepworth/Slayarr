//! Native controls. Only the server holds a database connection or grants permissions.
use super::*;
use std::sync::LazyLock;
pub const PATH: &str = "/api/slayarr/v1/command";
pub static SPECS: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("control.json")).expect("Control registry"));
pub fn spec(key: &str, by_tool: bool) -> Option<&'static Value> {
    SPECS
        .iter()
        .find(|item| item[if by_tool { "name" } else { "action" }] == key)
}
pub fn validate(schema: &Value, p: &Value) -> Result<()> {
    let fields = p.as_object().context("Expected a params object")?;
    for key in schema["required"].as_array().unwrap() {
        ensure!(
            fields.contains_key(key.as_str().unwrap()),
            "Missing required parameter {key}"
        );
    }
    for (k, v) in fields {
        let rule = schema["properties"].get(k).context("Unknown parameter")?;
        let ok = match rule["type"].as_str() {
            Some("boolean") => v.is_boolean(),
            Some("integer") => v.as_i64().is_some_and(|n| {
                n >= rule["minimum"].as_i64().unwrap() && n <= rule["maximum"].as_i64().unwrap()
            }),
            Some("string") => v.as_str().is_some_and(|s| {
                !s.trim().is_empty()
                    && s.chars().count() <= 512
                    && !s.chars().any(char::is_control)
                    && rule["enum"].as_array().is_none_or(|a| a.contains(v))
            }),
            _ => false,
        };
        ensure!(ok, "Invalid parameter {k}");
    }
    ensure!(
        p["search"] != true || p["monitored"] != false,
        "Search requires monitoring"
    );
    Ok(())
}
pub fn error(message: &str) -> Value {
    json!({"success":false,"error":message})
}
fn authorize(
    key: &str,
    provided: &str,
    scopes: &str,
    writes: bool,
    required: &str,
    search: bool,
) -> bool {
    let has = |s: &str| scopes.split(',').any(|item| item.trim() == s);
    key.len() >= 16
        && account::equal(key.as_bytes(), provided.as_bytes())
        && has(required)
        && (required == "read" || writes)
        && (!search || (writes && has("download")))
}
pub fn http(
    req: &mut server::Request,
    db: &mut Connection,
) -> Result<(String, &'static str, u16)> {
    let reply = |v: Value, status| Ok((v.to_string(), "application/json", status));
    if req.method() != &Method::Post {
        return reply(error("Use POST"), 405);
    }
    let headers = |key: &str| {
        req.headers()
            .iter()
            .filter(|h| h.field.as_str().as_str().eq_ignore_ascii_case(key))
            .map(|h| h.value.as_str())
            .collect::<Vec<_>>()
    };
    if !headers("origin").is_empty() {
        return reply(error("Browser origins are not accepted"), 403);
    }
    let env = std::env::var("SLAYARR_CONTROL_KEY").unwrap_or_default();
    let keys = headers("x-api-key");
    if keys.len() != 1 || env.len() < 16 || !account::equal(env.as_bytes(), keys[0].as_bytes()) {
        return reply(error("Control key required"), 401);
    }
    let supplied = keys[0].to_owned();
    let types = headers("content-type");
    if types.len() != 1
        || !types[0]
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("application/json")
    {
        return reply(error("Expected application/json"), 415);
    }
    let mut bytes = vec![];
    req.as_reader().take(65537).read_to_end(&mut bytes)?;
    if bytes.len() > 65536 {
        return reply(error("Request too large"), 413);
    }
    let Ok(Value::Object(mut fields)) = serde_json::from_slice(&bytes) else {
        return reply(error("Expected a JSON object"), 400);
    };
    let action = fields.remove("action").unwrap_or_default();
    let p = fields.remove("params").unwrap_or(json!({}));
    let Some(entry) = spec(action.as_str().unwrap_or(""), false) else {
        return reply(error("Unknown action"), 400);
    };
    if !fields.is_empty() {
        return reply(error("Unknown request field"), 400);
    }
    let scope = entry["scope"].as_str().unwrap();
    let scopes = std::env::var("SLAYARR_CONTROL_SCOPES").unwrap_or_else(|_| "read".into());
    if !authorize(
        &env,
        &supplied,
        &scopes,
        catalog::option(db, "api_write")? == "1",
        scope,
        p["search"] == true,
    ) {
        return reply(error("Missing scope or API writes disabled"), 403);
    }
    if let Err(e) = validate(&entry["inputSchema"], &p) {
        return reply(error(&e.to_string()), 400);
    }
    match execute(db, action.as_str().unwrap(), &p) {
        Ok(data) => reply(json!({"success":true,"data":data}), 200),
        Err(_) => reply(
            error(
                "Action failed. Check the target, provider availability and configuration before retrying.",
            ),
            422,
        ),
    }
}
fn page(mut data: Value, field: &str) -> Value {
    let a = data.as_array_mut().unwrap();
    let more = a.len() > 50;
    a.truncate(50);
    for row in a.iter_mut() {
        if let Some(obj) = row.as_object_mut() {
            obj.remove("path");
        }
    }
    let next = if more {
        a[49][field].clone()
    } else {
        Value::Null
    };
    json!({"items":data,"next":next})
}
fn search(db: &mut Connection, id: i64) -> Result<Value> {
    ensure!(
        db.prepare("SELECT 1 FROM wantable WHERE id=?")?
            .exists([id])?,
        "Not eligible"
    );
    let (queued, failed) =
        automation::search_for(db, &automation::Wish::Title(id), automation::How::Review)?;
    Ok(json!({"queued":queued,"failedProviders":failed}))
}
fn execute(db: &mut Connection, action: &str, p: &Value) -> Result<Value> {
    let text = |k: &str| p[k].as_str().unwrap_or("");
    let num = |k: &str| p[k].as_i64().unwrap_or(0);
    let rows = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Result<Value> {
        let mut st = db.prepare_cached(sql)?;
        let mut result = vec![];
        let mut it = st.query(args)?;
        while let Some(row) = it.next()? {
            result.push(serde_json::from_str::<Value>(&row.get::<_, String>(0)?)?)
        }
        Ok(Value::Array(result))
    };
    match action{
 "status"=>{
 let mut stats=overview::dashboard(db)?;
 stats.as_object_mut().unwrap().retain(|key,_|matches!(key.as_str(),"movies"|"movie_files"|"episodes"|"episode_files"|"series"|"missing"|"cutoff"|"queued"|"waiting"|"blocked"|"asof"|"scheduled"));
 Ok(json!({"statistics":stats,"health":compat::checks(db)?}))
 }
 "movie.list"|"series.list"=>{
 tmdb::expire(db)?;
 Ok(page(overview::browse(db,text("query"),text("after"),if action=="movie.list"{"movie"}else{"series"})?,"key"))
 }
 "media.search"=>tmdb::lookup(&tmdb::Tmdb::new(db)?,text("kind"),text("query")),
 "movie.add"|"series.add"=>{
 let movie=action=="movie.add";
 let (item,_)=tmdb::add_resource(db,&tmdb::Tmdb::new(db)?,if movie{"radarr"}else{"sonarr"},"v3",p)?;
 let mut result=json!({"status":"added","id":item["id"],"title":item["title"],"tmdbId":p["tmdbId"]});
 if movie && p["search"]==true {
 result["search"]=search(db,item["id"].as_i64().unwrap_or(0)).unwrap_or_else(|_|error("Added successfully. Search failed or title is not eligible."));
 }
 Ok(result)
 }
 "missing.list"|"cutoff.list"=>{
 let prefix=text("query").to_lowercase();
 let sql=if action=="missing.list"{
 "SELECT json_object('id',id,'title',title,'kind',kind,'key',key,'air',air,'target',target) FROM media WHERE monitored=1 AND quality=-1 AND (?1='' OR kind=?1) AND key>?2 AND key>=?3 AND key<?4 ORDER BY key LIMIT 51"
 }else{
 "SELECT json_object('id',id,'title',title,'kind',kind,'key',key,'quality',quality,'target',target) FROM media WHERE monitored=1 AND quality>=0 AND unmet=1 AND (?1='' OR kind=?1) AND key>?2 AND key>=?3 AND key<?4 ORDER BY key LIMIT 51"
 };
 Ok(page(rows(sql,&[&text("kind"),&text("after"),&prefix,&format!("{prefix}\u{10ffff}")])?,"key"))
 }
 "queue.list"=>Ok(page(rows("SELECT json_object('id',j.id,'mediaId',j.media_id,'title',j.title,'state',j.state,'client',t.client,'status',t.status,'progress',t.progress) FROM jobs j LEFT JOIN transfers t ON t.job=j.id WHERE j.id>? AND j.state IN ('Queued','Awaiting import','Blocked') ORDER BY j.id LIMIT 51",&[&num("afterId")])?,"id")),
 "media.explain"=>rows("SELECT json_object('id',m.id,'title',m.title,'monitored',m.monitored,'quality',m.quality,'target',m.target,'air',m.air,'activeJob',EXISTS(SELECT 1 FROM job_media g JOIN jobs j ON j.id=g.job WHERE g.media_id=m.id AND j.state IN ('Queued','Awaiting import')),'eligible',EXISTS(SELECT 1 FROM eligible WHERE id=m.id)) FROM media m WHERE m.id=?",&[&num("mediaId")])?.get(0).cloned().context("Unknown media"),
 "download.retry"=>{
 let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
 let mid:i64=tx.query_row("SELECT j.media_id FROM jobs j WHERE j.media_id IS NOT NULL AND j.id=? AND j.state='Blocked' AND NOT EXISTS(SELECT 1 FROM jobs later WHERE later.media_id=j.media_id AND later.id>j.id)",[num("jobId")],|r|r.get(0))?;
 tx.execute("DELETE FROM failed_searches WHERE media IN(SELECT media_id FROM job_media WHERE job=?)",[num("jobId")])?;
 ensure!(tx.prepare("SELECT 1 FROM wantable WHERE id=?")?.exists([mid])?,"Not eligible");
 tx.commit()?;
 Ok(json!({"search":search(db,mid).unwrap_or_else(|_|error("Replacement search failed"))}))
 }
 "library.scan"=>commands::enqueue(db,"RescanFolders","normal"),
 "backup.create"=>commands::enqueue(db,"Backup","normal"),
 "command.status"=>commands::rows(db,Some(num("commandId")))?.get(0).cloned().context("Unknown command"),
 "indexer.test"=>Ok(json!({"message":indexer::test(db,text("name"))?})),
 _=>bail!("Unknown operation"),
 }
}

#[test]
fn control_request_validation_and_permissions() -> Result<()> {
    let key = "generated-key-0001";
    let schema = &spec("movie.add", false).unwrap()["inputSchema"];
    validate(schema, &json!({"tmdbId":123,"monitored":true}))?;
    for v in [
        json!({"tmdbId":0}),
        json!({"tmdbId":"4"}),
        json!({"tmdbId":4,"path":"unexpected"}),
        json!({"tmdbId":4,"monitored":false,"search":true}),
    ] {
        assert!(validate(schema, &v).is_err());
    }
    assert!(!authorize(key, "invalid", "read", true, "read", false));
    assert!(!authorize(key, key, "manage", false, "manage", false));
    assert!(!authorize(key, key, "manage", true, "manage", true));
    assert!(authorize(key, key, "manage,download", true, "manage", true));
    assert!(!authorize(key, key, "read", true, "admin", false));
    Ok(())
}
#[test]
fn control_generated_library() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    upgrade::install(&db)?;
    db.execute_batch(
        "INSERT INTO media(id,kind,key,title,path) VALUES(1,'movie','test','Test','private');",
    )?;
    for act in ["movie.list", "missing.list"] {
        let value = execute(&mut db, act, &json!({}))?;
        assert_eq!(value["items"][0]["id"], 1);
        assert!(value["items"][0].get("path").is_none());
    }
    let scan = execute(&mut db, "library.scan", &json!({}))?;
    let status = execute(&mut db, "command.status", &json!({"commandId":scan["id"]}))?;
    assert_eq!(status["status"], "queued");
    Ok(())
}
