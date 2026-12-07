//! Request ids and structured access logs. Each request gets an id (or keeps a
//! valid `x-request-id` sent by the caller) that is returned in the response,
//! stored with the answer and review, and written in one JSON log line. Only
//! the method, path, status and duration are logged: never headers, query
//! strings or bodies, so tokens, file names and questions stay out of logs.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::{extract::Request, http::HeaderValue, middleware::Next, response::Response};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(crate) struct RequestId(pub Uuid);

pub(crate) async fn layer(mut request: Request, next: Next) -> Response {
    let id = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| Uuid::parse_str(value).ok())
        .unwrap_or_else(Uuid::new_v4);
    request.extensions_mut().insert(RequestId(id));
    let method = request.method().as_str().to_owned();
    let path = request.uri().path().to_owned();
    let started = Instant::now();
    let mut response = next.run(request).await;
    if let Ok(value) = HeaderValue::from_str(&id.to_string()) {
        response.headers_mut().insert("x-request-id", value);
    }
    if !path.starts_with("/health/") {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|time| time.as_millis())
            .unwrap_or_default();
        println!(
            "{}",
            serde_json::json!({
                "ts_ms": ts, "request_id": id, "method": method, "path": path,
                "status": response.status().as_u16(),
                "ms": started.elapsed().as_millis(),
            })
        );
    }
    response
}
