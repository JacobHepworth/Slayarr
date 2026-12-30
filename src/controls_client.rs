use super::*;
use std::io::{BufRead, Write};
use std::net::{SocketAddr, TcpStream};

fn call(entry: &Value, p: Value) -> Result<Value> {
    control::validate(&entry["inputSchema"], &p)?;
    let key = std::env::var("SLAYARR_CONTROL_KEY").context("Set SLAYARR_CONTROL_KEY")?;
    ensure!(
        key.len() >= 16 && key.bytes().all(|b| b.is_ascii_graphic()),
        "Invalid control key"
    );
    let port = std::env::var("SLAYARR_PORT")
        .unwrap_or_else(|_| "7879".into())
        .parse::<u16>()?;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let body = json!({"action":entry["action"],"params":p}).to_string();
    write!(
        stream,
        "POST {} HTTP/1.0\r\nHost: {addr}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        control::PATH,
        body.len()
    )?;
    let mut raw = String::new();
    stream.take(4194305).read_to_string(&mut raw)?;
    ensure!(raw.len() <= 4194304, "Response too large");
    let (head, data) = raw
        .split_once("\r\n\r\n")
        .context("Incomplete HTTP response")?;
    let response: Value = serde_json::from_str(data)?;
    ensure!(
        response["success"].is_boolean()
            && (response["success"] == false || head.split_whitespace().nth(1) == Some("200")),
        "Invalid response"
    );
    Ok(response)
}
fn parse(args: &[String]) -> Result<(String, Value)> {
    let mut it = args.iter().filter(|s| *s != "--json").map(String::as_str);
    let first = it.next().context("Missing action")?;
    let mut p = json!({});
    let action = match first {
        "movies" | "series" => {
            let kind = if first == "movies" { "movie" } else { "series" };
            match it.next() {
                Some("search") => {
                    p["kind"] = json!(kind);
                    p["query"] = json!(it.next().context("Provide a title")?);
                    "media.search".into()
                }
                Some("list") => format!("{kind}.list"),
                Some("add") => format!("{kind}.add"),
                _ => bail!("Use list, search or add"),
            }
        }
        "queue" | "library" | "backup" | "indexers" | "download" | "command" | "media" => format!(
            "{}.{}",
            if first == "indexers" {
                "indexer"
            } else {
                first
            },
            it.next().context("Missing verb")?
        ),
        other => other.to_string(),
    };
    let mut action = action;
    while let Some(flag) = it.next() {
        if flag == "--missing" && matches!(action.as_str(), "movie.list" | "series.list") {
            p["kind"] = json!(if action == "movie.list" {
                "movie"
            } else {
                "episode"
            });
            action = "missing.list".into();
            continue;
        }
        let k = match flag {
            "--tmdb" => "tmdbId",
            "--profile" => "qualityProfileId",
            "--job" => "jobId",
            "--command" => "commandId",
            "--media" => "mediaId",
            "--after-id" => "afterId",
            "--unmonitored" => "monitored",
            _ => flag.strip_prefix("--").context("Expected an option")?,
        };
        ensure!(p.get(k).is_none(), "Duplicate option");
        p[k] = match k {
            "search" => json!(true),
            "monitored" if flag == "--unmonitored" => json!(false),
            k if k.ends_with("Id") => {
                json!(it.next().context("Missing numeric ID")?.parse::<i64>()?)
            }
            _ => json!(it.next().context("Missing value")?),
        };
    }
    Ok((action, p))
}
fn visible(entry: &Value) -> bool {
    std::env::var("SLAYARR_MCP_SCOPES")
        .unwrap_or_else(|_| "read".into())
        .split(',')
        .any(|s| entry["scope"] == s.trim())
}
fn rpc(v: Value, state: &mut u8) -> Option<Value> {
    let id = &v["id"];
    let err = |code: i32, message: &str| {
        Some(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
    };
    if v["jsonrpc"] != "2.0"
        || !v["method"].is_string()
        || !(id.is_null() || id.is_number() || id.is_string())
    {
        return err(-32600, "Invalid request");
    }
    let method = v["method"].as_str()?;
    if v.get("id").is_none() {
        if method == "notifications/initialized" && *state == 1 {
            *state = 2;
        }
        return None;
    }
    let p = &v["params"];
    let result = match method {
        "initialize" if *state == 0 => {
            let version = match p["protocolVersion"].as_str() {
                Some(v @ ("2024-11-05" | "2025-03-26" | "2025-06-18")) => v,
                _ => "2025-06-18",
            };
            *state = 1;
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"slayarr","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if *state != 2 => return err(-32002, "Not initialized"),
        "tools/list" => {
            json!({"tools":control::SPECS.iter().filter(|e|visible(e)).map(|e|json!({"name":e["name"],"description":e["description"],"inputSchema":e["inputSchema"]})).collect::<Vec<_>>()})
        }
        "tools/call" => {
            let Some(entry) =
                control::spec(p["name"].as_str().unwrap_or(""), true).filter(|e| visible(e))
            else {
                return err(-32602, "Unknown or disabled tool");
            };
            let args = p.get("arguments").cloned().unwrap_or(json!({}));
            if args["search"] == true && !visible(control::spec("download.retry", false).unwrap()) {
                return err(-32602, "Download scope required");
            }
            let reply = call(entry, args).unwrap_or_else(|e| control::error(&e.to_string()));
            json!({"content":[{"type":"text","text":reply.to_string()}],"isError":reply["success"]!=true})
        }
        _ => return err(-32601, "Method not found"),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
pub fn start(args: &[String]) -> Result<()> {
    if args[0] == "mcp" {
        let mut state = 0;
        let mut input = std::io::stdin().lock();
        let mut out = std::io::stdout().lock();
        loop {
            let mut line = Vec::new();
            if input.by_ref().take(65538).read_until(b'\n', &mut line)? == 0 {
                return Ok(());
            }
            ensure!(line.len() <= 65537, "Request too large");
            let reply = match serde_json::from_slice(&line) {
                Ok(v) => rpc(v, &mut state),
                Err(_) => Some(
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
                ),
            };
            if let Some(msg) = reply {
                writeln!(out, "{msg}")?;
                out.flush()?;
            }
        }
    }
    if matches!(args[0].as_str(), "help" | "--help") {
        println!("{}", serde_json::to_string_pretty(&*control::SPECS)?);
        return Ok(());
    }
    let result = parse(args)
        .and_then(|(action, p)| {
            call(
                control::spec(&action, false).context("Unknown action. Use --help")?,
                p,
            )
        })
        .unwrap_or_else(|e| control::error(&e.to_string()));
    if args.iter().any(|s| s == "--json") {
        println!("{result}")
    } else {
        println!("{}", serde_json::to_string_pretty(&result)?)
    }
    if result["success"] != true {
        bail!("Command failed")
    }
    Ok(())
}

#[test]
fn controls_cli_and_stdio_contracts() -> Result<()> {
    let args = ["movies", "add", "--tmdb", "123", "--search", "--json"].map(str::to_string);
    let (action, p) = parse(&args)?;
    assert_eq!(action, "movie.add");
    assert_eq!(p, json!({"tmdbId":123,"search":true}));
    let mut state = 0;
    let list = json!({"jsonrpc":"2.0","id":3,"method":"tools/list"});
    assert_eq!(
        rpc(list.clone(), &mut state).unwrap()["error"]["code"],
        -32002
    );
    let init=rpc(json!({"jsonrpc":"2.0","id":"x","method":"initialize","params":{"protocolVersion":"2025-03-26"}}),&mut state).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(
        rpc(
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            &mut state
        )
        .is_none()
    );
    let tools = rpc(list, &mut state).unwrap();
    assert_eq!(
        tools["result"]["tools"].as_array().unwrap().len(),
        control::SPECS.iter().filter(|v| visible(v)).count()
    );
    let bad = rpc(
        json!({"jsonrpc":"2.0","id":0,"method":"tools/call","params":{"name":"arbitrary_exec"}}),
        &mut state,
    )
    .unwrap();
    assert_eq!(bad["error"]["code"], -32602);
    Ok(())
}
