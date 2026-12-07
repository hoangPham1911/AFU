use std::{env, time::Duration};

use axum::{extract::State, http::StatusCode, Extension, Json};
use reqwest::{Method, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{auth::Actor, database_error, documents::Match, ApiError, App};

#[derive(Clone)]
pub(crate) struct Semantic {
    client: reqwest::Client,
    embeddings: Url,
    qdrant: Url,
    token: Option<String>,
    embeddings_token: Option<String>,
    model: String,
    dimensions: usize,
    profile: String,
    min_score: f32,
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
struct QueryResult {
    result: Points,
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
        let Some(embedding_url) = env::var("APP_EMBEDDINGS_URL").ok() else {
            return Ok(None);
        };
        let embeddings = embeddings_url(&embedding_url)?;
        let model = env::var("APP_EMBEDDINGS_MODEL")?;
        let dimensions: usize = env::var("APP_EMBEDDINGS_DIM")?.parse()?;
        if model.trim().is_empty() || !(1..=8192).contains(&dimensions) {
            return Err("Invalid semantic search model or dimensions".into());
        }
        let qdrant = loopback(&env::var("APP_QDRANT_URL")?)?;
        let min_score: f32 = match env::var("APP_SEMANTIC_MIN_SCORE") {
            Ok(value) => value.parse()?,
            Err(_) => 0.5,
        };
        if !(0.0..=1.0).contains(&min_score) {
            return Err("APP_SEMANTIC_MIN_SCORE must be between 0 and 1".into());
        }
        let hash = format!("{:x}", Sha256::digest(format!("v1:{model}:{dimensions}")));
        Ok(Some(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
            embeddings,
            qdrant,
            token: env::var("APP_QDRANT_TOKEN").ok(),
            embeddings_token: env::var("APP_EMBEDDINGS_TOKEN")
                .ok()
                .filter(|token| !token.trim().is_empty()),
            model,
            dimensions,
            profile: format!("operations_{}", &hash[..20]),
            min_score,
        }))
    }

    async fn embed(&self, input: &[&str]) -> Result<Vec<Vec<f32>>, ApiError> {
        let mut request = self.client.post(self.embeddings.clone());
        if let Some(token) = &self.embeddings_token {
            request = request.bearer_auth(token);
        }
        let mut rows: EmbeddingResult = request
            .json(&json!({"model":self.model,"input":input}))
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
                "vectors":{"size":self.dimensions,"distance":"Cosine"}
            }))
            .send()
            .await
            .map_err(unavailable)?;
        if response.status() != StatusCode::CONFLICT {
            response.error_for_status().map_err(unavailable)?;
        }
        Ok(())
    }

    /// With `strict`, only points at or above the configured similarity score
    /// are returned, so unrelated questions do not pick up the nearest chunk.
    pub(crate) async fn search(
        &self,
        db: &PgPool,
        workspace: &str,
        question: &str,
        strict: bool,
    ) -> Result<Vec<Match>, ApiError> {
        let mut vectors = self.embed(&[question]).await?;
        let mut query = json!({
            "query":vectors.remove(0),"limit":8,"with_payload":true,
            "filter":{"must":[{"key":"workspace","match":{"value":workspace}}]}
        });
        if strict {
            query["score_threshold"] = json!(self.min_score);
        }
        let result: QueryResult = self
            .collection(Method::POST, "/points/query")
            .json(&query)
            .send()
            .await
            .map_err(unavailable)?
            .error_for_status()
            .map_err(unavailable)?
            .json()
            .await
            .map_err(unavailable)?;
        let mut matches = Vec::new();
        for point in result.result.points.into_iter().take(8) {
            let row = sqlx::query_as(
                "SELECT d.path,c.version_id AS version,c.page,c.content,v.index_mode
                 FROM document_chunks c JOIN documents d ON d.active_version=c.version_id
                 JOIN document_versions v ON v.id=c.version_id AND v.index_mode='content'
                 WHERE d.workspace=$1 AND NOT d.withdrawn AND c.version_id=$2 AND c.ordinal=$3",
            )
            .bind(workspace)
            .bind(point.payload.version_id)
            .bind(point.payload.ordinal)
            .fetch_optional(db)
            .await
            .map_err(database_error)?;
            if let Some(row) = row {
                matches.push(row);
            }
        }
        Ok(matches)
    }
}

/// Embeds active chunks that have no vector yet in this profile, in batches,
/// then reconciles Qdrant with the documents: points of withdrawn, replaced or
/// removed versions are deleted so they cannot be served (T19).
pub(crate) async fn refresh(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    const BATCH: i64 = 16;
    const TIME_BUDGET: Duration = Duration::from_secs(60);
    actor.admin()?;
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
        .bind(&actor.workspace)
        .bind(&semantic.profile)
        .bind(BATCH)
        .fetch_all(&app.db)
        .await
        .map_err(database_error)?;
        if chunks.is_empty() {
            break;
        }
        let inputs: Vec<_> = chunks.iter().map(|chunk| chunk.content.as_str()).collect();
        let vectors = semantic.embed(&inputs).await?;
        let points: Vec<_> = chunks.iter().zip(vectors).map(|(chunk, vector)| {
            let hash = Sha256::digest(format!("{}:{}", chunk.version_id, chunk.ordinal));
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&hash[..16]);
            json!({
                "id":Uuid::from_bytes(bytes), "vector":vector,
                "payload":{"workspace":actor.workspace,"version_id":chunk.version_id,"ordinal":chunk.ordinal}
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
        if started.elapsed() > TIME_BUDGET {
            break;
        }
    }
    // Reconcile: keep only points of active, published versions.
    let active: Vec<Uuid> = sqlx::query_scalar(
        "SELECT active_version FROM documents
         WHERE workspace=$1 AND NOT withdrawn AND active_version IS NOT NULL",
    )
    .bind(&actor.workspace)
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    let mut filter = json!({"must":[{"key":"workspace","match":{"value":actor.workspace}}]});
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
    .bind(&actor.workspace)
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
    .bind(&actor.workspace)
    .bind(&semantic.profile)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    sqlx::query("UPDATE vector_profiles SET last_sync=now() WHERE profile=$1")
        .bind(&semantic.profile)
        .execute(&app.db)
        .await
        .map_err(database_error)?;
    Ok(Json(json!({
        "profile": semantic.profile, "model": semantic.model, "dimensions": semantic.dimensions,
        "indexed": indexed, "removed": removed, "waiting": waiting,
    })))
}

/// Embeddings may come from a local service, or from a cloud API over HTTPS
/// when both `APP_ALLOW_CLOUD=1` and `APP_CLOUD_EMBEDDINGS=1` are set (document
/// chunks then leave this machine). Qdrant always stays local.
fn embeddings_url(raw: &str) -> Result<Url, Box<dyn std::error::Error>> {
    let cloud = matches!(env::var("APP_ALLOW_CLOUD").as_deref(), Ok("1"))
        && matches!(env::var("APP_CLOUD_EMBEDDINGS").as_deref(), Ok("1"));
    cloud_or_loopback(raw, cloud)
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
    use super::cloud_or_loopback;

    #[test]
    fn cloud_embeddings_need_opt_in_and_https() {
        let cloud = "https://api.openai.com/v1/embeddings";
        assert!(cloud_or_loopback(cloud, false).is_err());
        assert!(cloud_or_loopback(cloud, true).is_ok());
        assert!(cloud_or_loopback("http://api.example.com/v1/embeddings", true).is_err());
        assert!(cloud_or_loopback("http://127.0.0.1:8081/v1/embeddings", false).is_ok());
    }
}
