use std::{env, time::Duration};

use reqwest::Url;
use serde::Deserialize;

#[derive(Deserialize)]
struct ScanResult {
    scanned: i32,
    changed: i32,
    missing: i32,
    issues: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = env::var("APP_PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let token = env::var("APP_INDEX_TOKEN")?;
    let interval = env::var("APP_INDEX_INTERVAL_SECONDS")
        .ok()
        .map(|value| value.parse::<u64>())
        .transpose()?;
    if interval.is_some_and(|seconds| seconds < 60) {
        return Err("Scan interval must be at least 60 seconds".into());
    }
    let server = Url::parse(&format!("http://127.0.0.1:{port}"))?;
    let scan = server.join("/v1/documents/scan")?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1_800))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    loop {
        let result = scan_once(&client, scan.clone(), &token).await;
        match (result, interval) {
            (Err(error), None) => return Err(error.into()),
            (Err(error), Some(_)) => eprintln!("Index run failed: {error}"),
            (Ok(result), _) => println!(
                "scanned={} changed={} missing={} issues={}",
                result.scanned,
                result.changed,
                result.missing,
                result.issues.len()
            ),
        }
        let Some(seconds) = interval else {
            break;
        };
        tokio::time::sleep(Duration::from_secs(seconds)).await;
    }
    Ok(())
}

async fn scan_once(client: &reqwest::Client, url: Url, token: &str) -> reqwest::Result<ScanResult> {
    client
        .post(url)
        .bearer_auth(token)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}
