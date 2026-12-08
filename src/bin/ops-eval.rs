//! Runs an evaluation set against a running backend and reports, per check,
//! how many answers had the expected status, cited the expected source, used
//! the expected model tier and stayed within the latency limit (T33).
//!
//! Usage: ops-eval <cases.jsonl> [report.json]
//!        ops-eval --retrieval <questions.jsonl> [report.json]
//! Env: APP_EVAL_TOKEN (account token), APP_PORT (default 3000),
//!      APP_EVAL_MAX_MS (latency limit per answer, default 30000).
//! Each line: {"question": "...", "expect_status": "answered",
//!             "expect_source": "part of a file name", "expect_route": "strong",
//!             "expect_text": "phrase in the answer"} — all expect_* optional.
//!
//! `--retrieval` measures document search alone (hit@1/3/5 and MRR) for the
//! `lexical`, `semantic`, `vectors` and `hybrid` modes of `/v1/tools/documents`. Each line:
//! {"id": "ct01", "kind": "doc", "question": "...", "source": "folder/file.docx",
//!  "expect": ["phrase without accents"]}. An excerpt is correct when its path
//! ends with `source` and it contains one of the `expect` phrases (compared
//! without accents). Lines with another `kind` are skipped.
//! Env: APP_EVAL_MODES (default `lexical,semantic,vectors,hybrid`).

use std::{env, fs, time::Instant};

use ai_van_hanh::classifier::normalize;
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

#[derive(Deserialize)]
struct RetrievalCase {
    id: String,
    #[serde(default = "document_kind")]
    kind: String,
    question: String,
    source: String,
    #[serde(default)]
    expect: Vec<String>,
}

fn document_kind() -> String {
    "doc".into()
}

const DEPTH: usize = 5;

/// Rank (1-based) of the first correct excerpt within the first `DEPTH`.
fn rank_of(case: &RetrievalCase, hits: &[Value]) -> Option<usize> {
    let expect: Vec<String> = case.expect.iter().map(|e| normalize(e)).collect();
    let source = case.source.replace('\\', "/").to_lowercase();
    hits.iter()
        .take(DEPTH)
        .position(|hit| {
            let path = hit["path"]
                .as_str()
                .unwrap_or_default()
                .replace('\\', "/")
                .to_lowercase();
            let content = normalize(hit["content"].as_str().unwrap_or_default());
            path.ends_with(&source)
                && (expect.is_empty() || expect.iter().any(|phrase| content.contains(phrase)))
        })
        .map(|index| index + 1)
}

/// hit@1/3/5 and MRR of a list of ranks.
fn score(ranks: &[Option<usize>]) -> Value {
    let total = ranks.len().max(1) as f64;
    let hit = |k: usize| ranks.iter().filter(|r| r.is_some_and(|r| r <= k)).count() as f64 / total;
    let mrr = ranks
        .iter()
        .map(|r| r.map_or(0.0, |r| 1.0 / r as f64))
        .sum::<f64>()
        / total;
    let round = |x: f64| (x * 1000.0).round() / 1000.0;
    json!({"hit@1": round(hit(1)), "hit@3": round(hit(3)), "hit@5": round(hit(5)), "mrr": round(mrr)})
}

async fn retrieval(
    path: &str,
    report_path: Option<&String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let cases: Vec<RetrievalCase> = fs::read_to_string(path)?
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<Result<Vec<RetrievalCase>, _>>()?
        .into_iter()
        .filter(|case| case.kind == "doc")
        .collect();
    if cases.is_empty() {
        return Err("The evaluation set has no document questions".into());
    }
    let token = env::var("APP_EVAL_TOKEN")?;
    let port: u16 = env::var("APP_PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse()?;
    let modes =
        env::var("APP_EVAL_MODES").unwrap_or_else(|_| "lexical,semantic,vectors,hybrid".into());
    let url = Url::parse(&format!("http://127.0.0.1:{port}/v1/tools/documents"))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut summary = serde_json::Map::new();
    let mut details = serde_json::Map::new();
    for mode in modes.split(',').map(str::trim).filter(|m| !m.is_empty()) {
        let mut ranks = Vec::new();
        let mut misses = Vec::new();
        let mut latencies = Vec::new();
        for case in &cases {
            let started = Instant::now();
            let hits: Vec<Value> = client
                .post(url.clone())
                .bearer_auth(&token)
                .json(&json!({"query": case.question, "mode": mode, "limit": DEPTH}))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            latencies.push(started.elapsed().as_millis());
            let rank = rank_of(case, &hits);
            if rank != Some(1) {
                misses.push(json!({
                    "id": case.id, "question": case.question, "rank": rank,
                    "top": hits.first().and_then(|hit| hit["path"].as_str()),
                }));
            }
            ranks.push(rank);
        }
        latencies.sort_unstable();
        let mut result = score(&ranks);
        result["p95_ms"] = json!(latencies[((latencies.len() - 1) as f64 * 0.95).round() as usize]);
        println!("{mode:>9}: {result}");
        summary.insert(mode.into(), result);
        details.insert(mode.into(), Value::Array(misses));
    }
    let report = json!({"questions": cases.len(), "modes": summary, "not_first": details});
    let text = serde_json::to_string_pretty(&report)?;
    if let Some(path) = report_path {
        fs::write(path, &text)?;
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--retrieval") {
        return match &args[1..] {
            [cases] => retrieval(cases, None).await,
            [cases, report] => retrieval(cases, Some(report)).await,
            _ => Err("Usage: ops-eval --retrieval <questions.jsonl> [report.json]".into()),
        };
    }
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
