//! Runs an evaluation set against a running backend and reports, per check,
//! how many answers had the expected status, cited the expected source, used
//! the expected model tier and stayed within the latency limit (T33).
//!
//! Usage: ops-eval <cases.jsonl> [report.json]
//! Env: APP_EVAL_TOKEN (account token), APP_PORT (default 3000),
//!      APP_EVAL_MAX_MS (latency limit per answer, default 30000).
//! Each line: {"question": "...", "expect_status": "answered",
//!             "expect_source": "part of a file name", "expect_route": "strong",
//!             "expect_text": "phrase in the answer"} — all expect_* optional.

use std::{env, fs, time::Instant};

use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    question: String,
    expect_status: Option<String>,
    expect_source: Option<String>,
    expect_route: Option<String>,
    expect_text: Option<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (cases_path, report_path) = match args.as_slice() {
        [cases] => (cases, None),
        [cases, report] => (cases, Some(report)),
        _ => return Err("Usage: ops-eval <cases.jsonl> [report.json]".into()),
    };
    let cases: Vec<Case> = fs::read_to_string(cases_path)?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    if cases.is_empty() {
        return Err("The evaluation set is empty".into());
    }
    let token = env::var("APP_EVAL_TOKEN")?;
    let port: u16 = env::var("APP_PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse()?;
    let max_ms: u128 = env::var("APP_EVAL_MAX_MS")
        .unwrap_or_else(|_| "30000".into())
        .parse()?;
    let root = Url::parse(&format!("http://127.0.0.1:{port}"))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;

    let mut checks: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
    let mut latencies = Vec::new();
    let mut routes: std::collections::BTreeMap<String, usize> = Default::default();
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        // A new conversation per case, so earlier answers do not leak in.
        let conversation: Value = client
            .post(root.join("/v1/conversations")?)
            .bearer_auth(&token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let id = conversation["id"].as_str().ok_or("No conversation id")?;
        let started = Instant::now();
        let response = client
            .post(root.join(&format!("/v1/conversations/{id}/messages"))?)
            .bearer_auth(&token)
            .json(&json!({"content": case.question}))
            .send()
            .await?;
        let elapsed = started.elapsed().as_millis();
        latencies.push(elapsed);
        let http = response.status().as_u16();
        let turn: Value = response.json().await.unwrap_or(Value::Null);
        let route = turn["route"].as_str().unwrap_or("local").to_owned();
        *routes.entry(route.clone()).or_default() += 1;
        let mut record = |name: &'static str, ok: bool, detail: String| {
            let entry = checks.entry(name).or_default();
            entry.1 += 1;
            if ok {
                entry.0 += 1;
            } else {
                failures.push(json!({"case": index + 1, "check": name, "question": case.question, "detail": detail}));
            }
        };
        record("http_ok", http == 200, format!("HTTP {http}"));
        record("latency", elapsed <= max_ms, format!("{elapsed} ms"));
        if let Some(expected) = &case.expect_status {
            let actual = turn["status"].as_str().unwrap_or_default();
            record("status", actual == expected, format!("got {actual}"));
        }
        if let Some(expected) = &case.expect_source {
            let titles: Vec<&str> = turn["evidence"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item["title"].as_str())
                        .collect()
                })
                .unwrap_or_default();
            let found = titles
                .iter()
                .any(|title| title.to_lowercase().contains(&expected.to_lowercase()));
            record("source", found, format!("sources {titles:?}"));
        }
        if let Some(expected) = &case.expect_route {
            record("route", &route == expected, format!("got {route}"));
        }
        if let Some(expected) = &case.expect_text {
            let answer = turn["answer"].as_str().unwrap_or_default();
            let found = answer.to_lowercase().contains(&expected.to_lowercase());
            record("text", found, "phrase missing".into());
        }
    }
    latencies.sort_unstable();
    let percentile = |p: f64| latencies[((latencies.len() - 1) as f64 * p).round() as usize];
    let report = json!({
        "cases": cases.len(),
        "checks": checks.iter().map(|(name, (passed, total))| (name.to_string(), json!({
            "passed": passed, "total": total, "rate": *passed as f64 / *total as f64,
        }))).collect::<serde_json::Map<_, _>>(),
        "latency_ms": {"p50": percentile(0.5), "p95": percentile(0.95), "max": latencies.last()},
        "routes": routes,
        "failures": failures,
    });
    let text = serde_json::to_string_pretty(&report)?;
    if let Some(path) = report_path {
        fs::write(path, &text)?;
    }
    println!("{text}");
    let all_passed = checks.values().all(|(passed, total)| passed == total);
    if !all_passed {
        std::process::exit(1);
    }
    Ok(())
}
