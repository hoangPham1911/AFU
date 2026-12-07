use std::{
    env,
    io::{self, BufRead, Write},
    time::Duration,
};

use reqwest::Url;
use serde_json::{json, Value};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = env::var("APP_PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let root = Url::parse(&format!("http://127.0.0.1:{port}"))?;
    let token = env::var("APP_MCP_TOKEN")?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let request: Value = match (line.len() <= 65_536)
            .then(|| serde_json::from_str(&line))
            .transpose()
        {
            Ok(Some(request)) => request,
            _ => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}})
                )?;
                stdout.flush()?;
                continue;
            }
        };
        let Some(id) = request.get("id") else {
            continue;
        };
        let response = handle(&client, &root, &token, &request).await;
        let envelope = match response {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err((code, message)) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
            }
        };
        writeln!(stdout, "{envelope}")?;
        stdout.flush()?;
    }
    Ok(())
}

async fn handle(
    client: &reqwest::Client,
    root: &Url,
    token: &str,
    request: &Value,
) -> Result<Value, (i32, &'static str)> {
    match request["method"].as_str() {
        Some("initialize") => Ok(json!({
            "protocolVersion":"2025-11-25","capabilities":{"tools":{}},
            "serverInfo":{"name":"operations-desk","version":"0.1.0"}
        })),
        Some("ping") => Ok(json!({})),
        Some("tools/list") => Ok(json!({"tools":[
            {"name":"lookup_error","description":"Read the local error catalog",
             "inputSchema":{"type":"object","properties":{"code":{"type":"string"},"machine":{"type":"string","pattern":"^[A-Za-z0-9]{1,6}$"}},"required":["code"],"additionalProperties":false}},
            {"name":"search_docs","description":"Search active documents available to the account",
             "inputSchema":{"type":"object","properties":{"query":{"type":"string"}},"required":["query"],"additionalProperties":false}},
            {"name":"catalog_totals","description":"Read the number of catalog records for this workspace",
             "inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
            {"name":"catalog_report","description":"Catalog records per machine line with unit and time of reading",
             "inputSchema":{"type":"object","properties":{"machine":{"type":"string","pattern":"^[A-Za-z0-9]{1,6}$"}},"additionalProperties":false}}
        ]})),
        Some("tools/call") => {
            let arguments = &request["params"]["arguments"];
            let (path, verb, has_args) = match request["params"]["name"].as_str() {
                Some("lookup_error") => ("/v1/tools/lookup", reqwest::Method::POST, true),
                Some("search_docs") => ("/v1/tools/documents", reqwest::Method::POST, true),
                Some("catalog_totals") => ("/v1/tools/catalog", reqwest::Method::GET, false),
                Some("catalog_report") => ("/v1/tools/report", reqwest::Method::POST, true),
                _ => return Err((-32602, "Unknown tool")),
            };
            let url = root
                .join(path)
                .map_err(|_| (-32603, "Invalid server URL"))?;
            let mut call = client.request(verb, url).bearer_auth(token);
            if has_args {
                if !arguments.is_object() {
                    return Err((-32602, "Missing tool arguments"));
                }
                call = call.json(arguments);
            }
            let response = call
                .send()
                .await
                .map_err(|_| (-32603, "Operations Desk unavailable"))?;
            let failed = !response.status().is_success();
            let content = response
                .text()
                .await
                .map_err(|_| (-32603, "Could not read tool response"))?;
            Ok(json!({"content":[{"type":"text","text":content}],"isError":failed}))
        }
        _ => Err((-32601, "Method not found")),
    }
}
