use std::{env, time::Duration};

use axum::{extract::State, http::StatusCode, Extension, Json};
use reqwest::{Method, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{auth::Actor, database_error, documents::Match, keywords, ApiError, App};

#[derive(Clone)]
pub(crate) struct Semantic {
    client: reqwest::Client,
    /// Main embedding service, for example Workers AI.
    primary: Endpoint,
    /// Same model served elsewhere, for example Ollama on this machine. Used
    /// when the primary fails, and first for questions with
    /// `APP_EMBEDDINGS_QUERY_FALLBACK_FIRST=1` (short input, no network hop).
    fallback: Option<Endpoint>,
    query_fallback_first: bool,
    qdrant: Url,
    token: Option<String>,
    /// Name of the vector space: `APP_EMBEDDINGS_PROFILE`, or the primary
    /// model. Both endpoints must produce vectors of this same space.
    model: String,
    dimensions: usize,
    profile: String,
    min_score: f32,
    /// Prepended to questions only, for instruction-tuned embedding models
    /// such as Qwen3-Embedding (`Instruct: ...\nQuery: `).
    query_prefix: String,
}

#[derive(Clone)]
struct Endpoint {
    url: Url,
    model: String,
    token: Option<String>,
}

impl Endpoint {
    fn from_env(prefix: &str) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Ok(raw) = env::var(format!("{prefix}_URL")) else {
            return Ok(None);
        };
        let model = env::var(format!("{prefix}_MODEL"))
            .map_err(|_| format!("{prefix}_MODEL is required with {prefix}_URL"))?;
        if model.trim().is_empty() {
            return Err(format!("{prefix}_MODEL is empty").into());
        }
        Ok(Some(Self {
            url: embeddings_url(&raw)?,
            model,
            token: env::var(format!("{prefix}_TOKEN"))
                .ok()
                .filter(|token| !token.trim().is_empty()),
        }))
    }
}

const DENSE: &str = "dense";
const KEYWORDS: &str = "keywords";

/// Search hits of one question, kept apart so the caller can fuse them and
/// apply its own confidence rules per list.
#[derive(Default)]
pub(crate) struct Candidates {
    pub dense: Vec<Match>,
    pub keywords: Vec<Match>,
}

#[derive(Deserialize)]
struct BatchResult {
    result: Vec<Points>,
}

#[derive(sqlx::FromRow)]
struct Chunk {
    version_id: Uuid,
    ordinal: i32,
    content: String,
}

#[derive(Deserialize)]
struct EmbeddingResult {
    data: Vec<Embedding>,
}

#[derive(Deserialize)]
struct Embedding {
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct Points {
    points: Vec<Point>,
}

#[derive(Deserialize)]
struct Point {
    payload: Reference,
}

#[derive(Deserialize)]
struct Reference {
    version_id: Uuid,
    ordinal: i32,
}

impl Semantic {
    pub(crate) fn profile(&self) -> &str {
        &self.profile
    }

    pub(crate) fn from_env() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Some(primary) = Endpoint::from_env("APP_EMBEDDINGS")? else {
            return Ok(None);
        };
        let fallback = Endpoint::from_env("APP_EMBEDDINGS_FALLBACK")?;
        let query_fallback_first = matches!(
            env::var("APP_EMBEDDINGS_QUERY_FALLBACK_FIRST").as_deref(),
            Ok("1")
        );
        if query_fallback_first && fallback.is_none() {
            return Err(
                "APP_EMBEDDINGS_QUERY_FALLBACK_FIRST needs APP_EMBEDDINGS_FALLBACK_URL".into(),
            );
        }
        // The same model has different names per provider (`@cf/baai/bge-m3`
        // on Workers AI, `bge-m3` on Ollama), so the vector space is named
        // separately. Without a fallback the primary model name is enough.
        let model = match env::var("APP_EMBEDDINGS_PROFILE") {
            Ok(profile) if !profile.trim().is_empty() => profile.trim().to_owned(),
            _ if fallback.as_ref().is_some_and(|f| f.model != primary.model) => {
                return Err(
                    "Set APP_EMBEDDINGS_PROFILE when the fallback model has another name".into(),
                )
            }
            _ => primary.model.clone(),
        };
        let dimensions: usize = env::var("APP_EMBEDDINGS_DIM")?.parse()?;
        if !(1..=8192).contains(&dimensions) {
            return Err("Invalid semantic search dimensions".into());
        }
        let qdrant = loopback(&env::var("APP_QDRANT_URL")?)?;
        let min_score: f32 = match env::var("APP_SEMANTIC_MIN_SCORE") {
            Ok(value) => value.parse()?,
            Err(_) => 0.5,
        };
        if !(0.0..=1.0).contains(&min_score) {
            return Err("APP_SEMANTIC_MIN_SCORE must be between 0 and 1".into());
        }
        // v2: named `dense` vector plus `keywords` sparse vector (hybrid search).
        let hash = format!("{:x}", Sha256::digest(format!("v2:{model}:{dimensions}")));
        // `\n` in the .env value stands for a line break.
        let query_prefix = env::var("APP_EMBEDDINGS_QUERY_PREFIX")
            .unwrap_or_default()
            .replace("\\n", "\n");
        Ok(Some(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
            primary,
            fallback,
            query_fallback_first,
            qdrant,
            token: env::var("APP_QDRANT_TOKEN").ok(),
            model,
            dimensions,
            profile: format!("operations_{}", &hash[..20]),
            min_score,
            query_prefix,
        }))
    }

    /// Embeds with the primary service, then the fallback if it fails.
    /// Questions may try the fallback first (`query`).
    async fn embed(&self, input: &[&str], query: bool) -> Result<Vec<Vec<f32>>, ApiError> {
        let mut order = vec![&self.primary];
        if let Some(fallback) = &self.fallback {
            if query && self.query_fallback_first {
                order.insert(0, fallback);
            } else {
                order.push(fallback);
            }
        }
        let mut last = Err((StatusCode::BAD_GATEWAY, "Không có dịch vụ embedding"));
        for (attempt, endpoint) in order.into_iter().enumerate() {
            last = self.embed_with(endpoint, input).await;
            match &last {
                Ok(_) => {
                    if attempt > 0 {
                        eprintln!("Embeddings answered by fallback {}", endpoint.url);
                    }
                    break;
                }
                Err((_, message)) => eprintln!("Embeddings via {} failed: {message}", endpoint.url),
            }
        }
        last
    }

    async fn embed_with(
        &self,
        endpoint: &Endpoint,
        input: &[&str],
    ) -> Result<Vec<Vec<f32>>, ApiError> {
        let mut request = self.client.post(endpoint.url.clone());
        if let Some(token) = &endpoint.token {
            request = request.bearer_auth(token);
        }
        let mut rows: EmbeddingResult = request
            .json(&json!({"model":endpoint.model,"input":input}))
            .send()
            .await
            .map_err(unavailable)?
            .error_for_status()
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)?;
        rows.data.sort_by_key(|row| row.index);
        if rows.data.len() != input.len()
            || rows.data.iter().enumerate().any(|(index, row)| {
                row.index != index
                    || row.embedding.len() != self.dimensions
                    || row.embedding.iter().any(|x| !x.is_finite())
            })
        {
            return Err((
                StatusCode::BAD_GATEWAY,
                "Kích thước hoặc thứ tự vector không hợp lệ",
            ));
        }
        Ok(rows.data.into_iter().map(|row| row.embedding).collect())
    }

    /// Embeds sample sentences with both services and returns the lowest
    /// cosine similarity. Vectors of one collection must come from the same
    /// space; below about 0.98 the two services do not run the same model.
    pub(crate) async fn compare_endpoints(&self) -> Option<Result<f32, ApiError>> {
        const SAMPLES: [&str; 4] = [
            "Robot AMR dừng giữa đường và báo lỗi mất định vị",
            "Tải định mức của Q3-600D là 600 kg",
            "Công ty Modern System VN thành lập năm 2021",
            "How to reset the charging station after a power failure",
        ];
        let fallback = self.fallback.as_ref()?;
        Some(
            async {
                let a = self.embed_with(&self.primary, &SAMPLES).await?;
                let b = self.embed_with(fallback, &SAMPLES).await?;
                Ok(a.iter()
                    .zip(&b)
                    .map(|(x, y)| cosine(x, y))
                    .fold(1.0, f32::min))
            }
            .await,
        )
    }

    fn collection(&self, method: Method, tail: &str) -> reqwest::RequestBuilder {
        let mut url = self.qdrant.clone();
        url.set_path(&format!("/collections/{}{tail}", self.profile));
        let request = self.client.request(method, url);
        match &self.token {
            Some(token) => request.header("api-key", token),
            None => request,
        }
    }

    async fn ensure_collection(&self) -> Result<(), ApiError> {
        let response = self
            .collection(Method::GET, "")
            .send()
            .await
            .map_err(unavailable)?;
        if response.status() != StatusCode::NOT_FOUND {
            response.error_for_status().map_err(unavailable)?;
            return Ok(());
        }
        let response = self
            .collection(Method::PUT, "")
            .json(&json!({
                "vectors":{DENSE:{"size":self.dimensions,"distance":"Cosine"}},
                "sparse_vectors":{KEYWORDS:{"modifier":"idf"}}
            }))
            .send()
            .await
            .map_err(unavailable)?;
        if response.status() != StatusCode::CONFLICT {
            response.error_for_status().map_err(unavailable)?;
        }
        Ok(())
    }

    /// Dense and keyword hits for a question, in one Qdrant batch request.
    /// With `strict`, dense hits below the configured similarity score are
    /// dropped, so unrelated questions do not pick up the nearest chunk.
    pub(crate) async fn candidates(
        &self,
        db: &PgPool,
        workspace: &str,
        question: &str,
        strict: bool,
        limit: usize,
    ) -> Result<Candidates, ApiError> {
        let prefixed = format!("{}{question}", self.query_prefix);
        let mut vectors = self.embed(&[prefixed.as_str()], true).await?;
        let filter = json!({"must":[{"key":"workspace","match":{"value":workspace}}]});
        let mut dense = json!({
            "query":vectors.remove(0),"using":DENSE,"limit":limit,
            "with_payload":true,"filter":filter,
        });
        if strict {
            dense["score_threshold"] = json!(self.min_score);
        }
        let mut searches = vec![dense];
        if keywords::searchable(question) {
            searches.push(json!({
                "query":keywords::query(question),"using":KEYWORDS,"limit":limit,
                "with_payload":true,"filter":filter,
            }));
        }
        let result: BatchResult = self
            .collection(Method::POST, "/points/query/batch")
            .json(&json!({ "searches": searches }))
            .send()
            .await
            .map_err(unavailable)?
            .error_for_status()
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)?;
        let mut lists = result.result.into_iter();
        let dense = resolve(db, workspace, lists.next()).await?;
        let keywords = resolve(db, workspace, lists.next()).await?;
        Ok(Candidates { dense, keywords })
    }
}

/// Reads the chunks behind Qdrant points, keeping Qdrant's order. Points of
/// withdrawn or replaced versions are skipped: PostgreSQL decides what is live.
async fn resolve(
    db: &PgPool,
    workspace: &str,
    points: Option<Points>,
) -> Result<Vec<Match>, ApiError> {
    let Some(points) = points else {
        return Ok(Vec::new());
    };
    if points.points.is_empty() {
        return Ok(Vec::new());
    }
    let versions: Vec<Uuid> = points.points.iter().map(|p| p.payload.version_id).collect();
    let ordinals: Vec<i32> = points.points.iter().map(|p| p.payload.ordinal).collect();
    sqlx::query_as(
        "SELECT d.path,c.version_id AS version,c.page,c.content,v.index_mode
         FROM unnest($2::uuid[],$3::int[]) WITH ORDINALITY AS p(version_id,ordinal,rank)
         JOIN document_chunks c ON c.version_id=p.version_id AND c.ordinal=p.ordinal
         JOIN documents d ON d.active_version=c.version_id
         JOIN document_versions v ON v.id=c.version_id AND v.index_mode='content'
         WHERE d.workspace=$1 AND NOT d.withdrawn ORDER BY p.rank",
    )
    .bind(workspace)
    .bind(versions)
    .bind(ordinals)
    .fetch_all(db)
    .await
    .map_err(database_error)
}

/// Embeds active chunks that have no vector yet in this profile, in batches,
/// then reconciles Qdrant with the documents: points of withdrawn, replaced or
/// removed versions are deleted so they cannot be served (T19).
pub(crate) async fn refresh(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    actor.admin()?;
    let _claim = app
        .embeddings
        .claim(actor.workspace.clone())
        .ok_or((StatusCode::CONFLICT, "Đang tạo vector cho không gian này"))?;
    sync(&app, &actor.workspace, Duration::from_secs(60))
        .await
        .map(Json)
}

/// Embeds new chunks of a workspace in the background until none are waiting,
/// so documents become searchable by meaning right after a scan. Does nothing
/// when semantic search is not configured or a sync is already running.
pub(crate) fn spawn_sync(app: App, workspace: String) {
    if app.semantic.is_none() {
        return;
    }
    tokio::spawn(async move {
        let Some(_claim) = app.embeddings.claim(workspace.clone()) else {
            return;
        };
        loop {
            match sync(&app, &workspace, Duration::from_secs(300)).await {
                Ok(result) => {
                    println!("Embeddings {workspace}: {result}");
                    if result["waiting"].as_i64() == Some(0)
                        || result["indexed"].as_u64() == Some(0)
                    {
                        break;
                    }
                }
                Err((_, message)) => {
                    eprintln!("Embeddings {workspace} failed: {message}");
                    break;
                }
            }
        }
    });
}

/// One embedding run for a workspace within a time budget.
pub(crate) async fn sync(app: &App, workspace: &str, budget: Duration) -> Result<Value, ApiError> {
    const BATCH: i64 = 16;
    let semantic = app.semantic.as_ref().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "Chưa cấu hình tìm kiếm ngữ nghĩa",
    ))?;
    semantic.ensure_collection().await?;
    sqlx::query(
        "INSERT INTO vector_profiles(profile,model,dimensions,distance,chunk_bytes)
         VALUES($1,$2,$3,'Cosine',1200) ON CONFLICT (profile) DO NOTHING",
    )
    .bind(&semantic.profile)
    .bind(&semantic.model)
    .bind(semantic.dimensions as i32)
    .execute(&app.db)
    .await
    .map_err(database_error)?;
    let started = std::time::Instant::now();
    let mut indexed = 0usize;
    loop {
        let chunks: Vec<Chunk> = sqlx::query_as(
            "SELECT c.version_id,c.ordinal,c.content
             FROM documents d JOIN document_chunks c ON c.version_id=d.active_version
             JOIN document_versions v ON v.id=c.version_id AND v.index_mode='content'
             WHERE d.workspace=$1 AND NOT d.withdrawn AND NOT EXISTS (
                 SELECT 1 FROM vector_builds b WHERE b.profile=$2 AND b.version_id=c.version_id AND b.ordinal=c.ordinal
             ) ORDER BY d.path,c.ordinal LIMIT $3",
        )
        .bind(workspace)
        .bind(&semantic.profile)
        .bind(BATCH)
        .fetch_all(&app.db)
        .await
        .map_err(database_error)?;
        if chunks.is_empty() {
            break;
        }
        let inputs: Vec<_> = chunks.iter().map(|chunk| chunk.content.as_str()).collect();
        let vectors = semantic.embed(&inputs, false).await?;
        let points: Vec<_> = chunks.iter().zip(vectors).map(|(chunk, vector)| {
            let hash = Sha256::digest(format!("{}:{}", chunk.version_id, chunk.ordinal));
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&hash[..16]);
            json!({
                "id":Uuid::from_bytes(bytes),
                "vector":{DENSE:vector, KEYWORDS:keywords::document(&chunk.content)},
                "payload":{"workspace":workspace,"version_id":chunk.version_id,"ordinal":chunk.ordinal}
            })
        }).collect();
        semantic
            .collection(Method::PUT, "/points")
            .query(&[("wait", true)])
            .json(&json!({"points":points}))
            .send()
            .await
            .map_err(unavailable)?
            .error_for_status()
            .map_err(unavailable)?;
        let mut tx = app.db.begin().await.map_err(database_error)?;
        for chunk in &chunks {
            sqlx::query("INSERT INTO vector_builds(profile,version_id,ordinal) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
                .bind(&semantic.profile).bind(chunk.version_id).bind(chunk.ordinal)
                .execute(&mut *tx).await.map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        indexed += chunks.len();
        if started.elapsed() > budget {
            break;
        }
    }
    // Reconcile: keep only points of active, published versions.
    let active: Vec<Uuid> = sqlx::query_scalar(
        "SELECT active_version FROM documents
         WHERE workspace=$1 AND NOT withdrawn AND active_version IS NOT NULL",
    )
    .bind(workspace)
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    let mut filter = json!({"must":[{"key":"workspace","match":{"value":workspace}}]});
    if !active.is_empty() {
        filter["must_not"] = json!([{"key":"version_id","match":{"any":active}}]);
    }
    semantic
        .collection(Method::POST, "/points/delete")
        .query(&[("wait", true)])
        .json(&json!({"filter": filter}))
        .send()
        .await
        .map_err(unavailable)?
        .error_for_status()
        .map_err(unavailable)?;
    let removed = sqlx::query(
        "DELETE FROM vector_builds b USING document_versions v JOIN documents d ON d.id=v.document_id
         WHERE b.version_id=v.id AND b.profile=$2 AND d.workspace=$1
         AND (d.withdrawn OR d.active_version IS DISTINCT FROM v.id)",
    )
    .bind(workspace)
    .bind(&semantic.profile)
    .execute(&app.db)
    .await
    .map_err(database_error)?
    .rows_affected();
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM documents d JOIN document_chunks c ON c.version_id=d.active_version
         JOIN document_versions v ON v.id=c.version_id AND v.index_mode='content'
         WHERE d.workspace=$1 AND NOT d.withdrawn AND NOT EXISTS (
             SELECT 1 FROM vector_builds b WHERE b.profile=$2 AND b.version_id=c.version_id AND b.ordinal=c.ordinal)",
    )
    .bind(workspace)
    .bind(&semantic.profile)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    sqlx::query("UPDATE vector_profiles SET last_sync=now() WHERE profile=$1")
        .bind(&semantic.profile)
        .execute(&app.db)
        .await
        .map_err(database_error)?;
    Ok(json!({
        "profile": semantic.profile, "model": semantic.model, "dimensions": semantic.dimensions,
        "indexed": indexed, "removed": removed, "waiting": waiting,
    }))
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    dot / (norm(a) * norm(b)).max(f32::EPSILON)
}

/// Embeddings may come from a local service, or from a cloud API over HTTPS
/// when both `APP_ALLOW_CLOUD=1` and `APP_CLOUD_EMBEDDINGS=1` are set (document
/// chunks then leave this machine). Qdrant always stays local.
fn embeddings_url(raw: &str) -> Result<Url, Box<dyn std::error::Error>> {
    let cloud = matches!(env::var("APP_ALLOW_CLOUD").as_deref(), Ok("1"))
        && matches!(env::var("APP_CLOUD_EMBEDDINGS").as_deref(), Ok("1"));
    let private = matches!(env::var("APP_PRIVATE_EMBEDDINGS").as_deref(), Ok("1"));
    if private {
        if let Ok(url) = private_network(raw) {
            return Ok(url);
        }
    }
    cloud_or_loopback(raw, cloud)
}

/// A self-hosted embedding server (for example Qwen3-Embedding on a GPU box)
/// reached over plain HTTP inside the company network or Tailscale:
/// 10/8, 172.16/12, 192.168/16 and 100.64/10. Allowed only with
/// `APP_PRIVATE_EMBEDDINGS=1`; chunks then leave this machine but stay in the
/// private network.
fn private_network(raw: &str) -> Result<Url, Box<dyn std::error::Error>> {
    let url = Url::parse(raw)?;
    let ip = url
        .host_str()
        .and_then(|host| host.parse::<std::net::Ipv4Addr>().ok());
    let private = match ip {
        Some(ip) => {
            let [a, b, ..] = ip.octets();
            a == 10
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 100 && (64..=127).contains(&b))
        }
        _ => false,
    };
    if !matches!(url.scheme(), "http" | "https")
        || !private
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Private embeddings need an http(s) URL with a private IPv4 address".into());
    }
    Ok(url)
}

fn cloud_or_loopback(raw: &str, cloud: bool) -> Result<Url, Box<dyn std::error::Error>> {
    let url = Url::parse(raw)?;
    if cloud
        && url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
    {
        return Ok(url);
    }
    loopback(raw)
}

pub(crate) fn loopback(raw: &str) -> Result<Url, Box<dyn std::error::Error>> {
    let url = Url::parse(raw)?;
    if url.scheme() != "http"
        || !matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Embeddings and Qdrant require a local loopback URL".into());
    }
    Ok(url)
}

fn unavailable(_: reqwest::Error) -> ApiError {
    (
        StatusCode::BAD_GATEWAY,
        "Dịch vụ embedding hoặc Qdrant chưa sẵn sàng",
    )
}

#[cfg(test)]
mod tests {
    use super::{cloud_or_loopback, cosine, private_network};

    #[test]
    fn cosine_ignores_vector_length() {
        assert!((cosine(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 3.0]).abs() < 1e-6);
    }

    #[test]
    fn private_embeddings_accept_only_private_addresses() {
        assert!(private_network("http://192.168.1.20:8000/v1/embeddings").is_ok());
        assert!(private_network("http://100.101.2.3:8000/v1/embeddings").is_ok());
        assert!(private_network("http://10.0.0.5/v1/embeddings").is_ok());
        assert!(private_network("http://8.8.8.8/v1/embeddings").is_err());
        assert!(private_network("http://172.32.0.1/v1/embeddings").is_err());
        assert!(private_network("http://gpu.local/v1/embeddings").is_err());
    }

    #[test]
    fn cloud_embeddings_need_opt_in_and_https() {
        let cloud = "https://api.openai.com/v1/embeddings";
        assert!(cloud_or_loopback(cloud, false).is_err());
        assert!(cloud_or_loopback(cloud, true).is_ok());
        assert!(cloud_or_loopback("http://api.example.com/v1/embeddings", true).is_err());
        assert!(cloud_or_loopback("http://127.0.0.1:8081/v1/embeddings", false).is_ok());
    }
}
