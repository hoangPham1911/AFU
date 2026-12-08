use std::{env, path::PathBuf, time::Duration};

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header, StatusCode},
    middleware,
    response::Html,
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgExecutor, PgPool};
use uuid::Uuid;

mod audio;
mod auth;
mod business;
mod busy;
mod datasets;
mod documents;
mod fcc;
mod keywords;
mod mcp_tools;
mod ocr;
mod office;
mod operations;
mod pdf_sections;
mod retrieval;
mod semantic;
mod status;
mod structured;
mod trace;
mod verify;
use auth::{Actor, Auth};
use fcc::Fcc;

const INPUT_BYTES: usize = 4_096;
const HISTORY_TURNS: i64 = 40;
type ApiError = (StatusCode, &'static str);

#[derive(Clone)]
struct App {
    db: PgPool,
    fcc: Option<Fcc>,
    data_root: PathBuf,
    semantic: Option<semantic::Semantic>,
    audio: Option<audio::Audio>,
    ocr: Option<ocr::Ocr>,
    business: Option<business::BusinessApi>,
    classifier: Option<(String, ai_van_hanh::classifier::Model)>,
    /// Send excerpts of matching internal documents to the cloud model so it
    /// can write the answer (`APP_CLOUD_DOCUMENT_CONTEXT=1`). Off by default
    /// because document content then leaves this machine.
    cloud_context: bool,
    conversations: busy::Claims<Uuid>,
    scans: busy::Claims<String>,
    /// Workspaces whose chunks are being embedded.
    embeddings: busy::Claims<String>,
}

/// The stored result of one question.
struct Reply {
    answer: String,
    model: Option<String>,
    evidence: Value,
    status: &'static str,
    origin: &'static str,
    review: Option<&'static str>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    route: Option<&'static str>,
    route_reason: Option<String>,
}

impl Reply {
    fn no_match(notice: Option<&str>) -> Self {
        let hint = "Chưa tìm thấy mã lỗi hoặc tài liệu phù hợp. Hãy dùng từ khóa có trong tên tệp hoặc nội dung tài liệu. Sau khi tải tệp lên, cần quét thư mục để lập chỉ mục trước khi tra cứu.";
        Reply {
            answer: match notice {
                Some(notice) => format!("{notice} {hint}"),
                None => hint.into(),
            },
            model: None,
            evidence: json!([]),
            status: "needs_clarification",
            origin: "local",
            review: None,
            input_tokens: Some(0),
            output_tokens: Some(0),
            route: None,
            route_reason: None,
        }
    }

    fn local(draft: operations::Draft) -> Self {
        Self {
            answer: draft.text,
            model: None,
            evidence: draft.evidence,
            status: draft.status,
            origin: "local",
            review: draft.review_reason,
            input_tokens: Some(0),
            output_tokens: Some(0),
            route: None,
            route_reason: None,
        }
    }

    fn cloud(done: fcc::Completion, evidence: Value) -> Self {
        let input_tokens = done
            .usage
            .as_ref()
            .and_then(|u| u.prompt_tokens.filter(|count| *count >= 0));
        let output_tokens = done
            .usage
            .and_then(|u| u.completion_tokens.filter(|count| *count >= 0));
        Self {
            answer: done.answer,
            model: done.model,
            evidence,
            status: "answered",
            origin: "cloud",
            review: None,
            input_tokens,
            output_tokens,
            route: Some(done.tier.as_str()),
            route_reason: Some(done.reason),
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
struct Conversation {
    id: Uuid,
    title: String,
}

#[derive(Deserialize)]
struct Question {
    content: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct Turn {
    id: i64,
    question: String,
    answer: String,
    model: Option<String>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    evidence: Value,
    status: String,
    route: Option<String>,
    route_reason: Option<String>,
    #[serde(skip)]
    origin: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let auth = Auth::from_env()?;
    let fcc = if matches!(env::var("APP_ALLOW_CLOUD").as_deref(), Ok("1")) {
        Some(Fcc::from_env()?)
    } else {
        None
    };
    let cloud_context = matches!(env::var("APP_CLOUD_DOCUMENT_CONTEXT").as_deref(), Ok("1"));
    let data_root = PathBuf::from(env::var_os("DATA_ROOT").unwrap_or_else(|| "data".into()));
    let semantic = semantic::Semantic::from_env()?;
    if let Some(semantic) = semantic.clone() {
        // Both embedding services write into one collection, so check once
        // at startup that they produce the same vectors.
        tokio::spawn(async move {
            match semantic.compare_endpoints().await {
                Some(Ok(similarity)) if similarity >= 0.98 => {
                    println!("Embedding fallback matches the primary (cosine {similarity:.4})")
                }
                Some(Ok(similarity)) => eprintln!(
                    "WARNING: embedding fallback differs from the primary (cosine {similarity:.4});                      they are probably not the same model, remove the fallback"
                ),
                Some(Err((_, message))) => eprintln!("Embedding comparison skipped: {message}"),
                None => {}
            }
        });
    }
    let audio = audio::Audio::from_env()?;
    let ocr = ocr::Ocr::from_env()?;
    let business = business::BusinessApi::from_env()?;
    let classifier = match env::var_os("APP_ROUTER_MODEL_PATH") {
        Some(path) => {
            let workspace = env::var("APP_ROUTER_WORKSPACE")?;
            if !auth::slug(&workspace) {
                return Err("APP_ROUTER_WORKSPACE must be a valid workspace".into());
            }
            Some((workspace, serde_json::from_slice(&std::fs::read(path)?)?))
        }
        None => None,
    };
    let port = env::var("APP_PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let db = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(Duration::from_secs(3))
        .connect(&env::var("APP_DATABASE_URL")?)
        .await?;
    sqlx::migrate!().run(&db).await?;
    if matches!(env::var("APP_DEMO").as_deref(), Ok("1")) {
        operations::demo_catalog(&db).await?;
    }
    let protected = Router::new()
        .route(
            "/v1/session",
            get(|Extension(actor): Extension<Actor>| async { Json(actor) }),
        )
        .route("/v1/overview", get(operations::overview))
        .route("/v1/tools/lookup", post(mcp_tools::lookup))
        .route("/v1/tools/documents", post(mcp_tools::search))
        .route("/v1/tools/catalog", get(mcp_tools::catalog))
        .route(
            "/v1/transcribe",
            post(audio::transcribe).layer(DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route(
            "/v1/conversations",
            get(list_conversations).post(create_conversation),
        )
        .route(
            "/v1/conversations/{id}/messages",
            get(history).post(send_message),
        )
        .route("/v1/documents", get(documents::list))
        .route("/v1/documents/scan", post(documents::scan))
        .route("/v1/documents/semantic", post(semantic::refresh))
        .route(
            "/v1/documents/upload",
            post(documents::upload).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/v1/documents/{id}/withdraw", post(documents::withdraw))
        .route("/v1/sources/{version}", get(documents::source))
        .route("/v1/answers/{id}/feedback", post(operations::feedback))
        .route("/v1/reviews", get(operations::list_reviews))
        .route("/v1/reviews/{id}/decision", post(operations::decide))
        .route("/v1/status", get(status::overview))
        .route("/v1/tools/report", post(mcp_tools::report))
        .route("/v1/datasets", post(datasets::export))
        .route("/v1/datasets/{id}/{name}", get(datasets::download))
        .route_layer(middleware::from_fn_with_state(auth, auth::authorize));
    let app = Router::new()
        .route("/", get(|| async { (
            [(header::CONTENT_SECURITY_POLICY, "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'")],
            Html(include_str!("../web/index.html")),
        ) }))
        .route("/styles.css", get(|| async {
            ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], include_str!("../web/styles.css"))
        }))
        .route("/app.js", get(|| async {
            ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../web/app.js"))
        }))
        .route("/health/live", get(|| async { StatusCode::NO_CONTENT }))
        .route("/health/ready", get(ready))
        .merge(protected)
        .layer(DefaultBodyLimit::max(32_768))
        .layer(middleware::from_fn(trace::layer))
        .with_state(App {
            db,
            fcc,
            data_root,
            semantic,
            audio,
            ocr,
            business,
            classifier,
            cloud_context,
            conversations: busy::Claims::default(),
            scans: busy::Claims::default(),
            embeddings: busy::Claims::default(),
        });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listening on http://{}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn create_conversation(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<(StatusCode, Json<Conversation>), ApiError> {
    let id = Uuid::new_v4();
    let conversation = sqlx::query_as(
        "INSERT INTO conversations (id,workspace,owner_id) VALUES ($1,$2,$3) RETURNING id,title",
    )
    .bind(id)
    .bind(&actor.workspace)
    .bind(&actor.id)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    Ok((StatusCode::CREATED, Json(conversation)))
}

async fn list_conversations(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Vec<Conversation>>, ApiError> {
    let history = sqlx::query_as(
        "SELECT id,title FROM conversations WHERE workspace=$1 AND owner_id=$2 ORDER BY created_at DESC LIMIT 50",
    ).bind(&actor.workspace).bind(&actor.id).fetch_all(&app.db).await.map_err(database_error)?;
    Ok(Json(history))
}

async fn ready(State(app): State<App>) -> StatusCode {
    match sqlx::query("SELECT 1").execute(&app.db).await {
        Ok(_) => StatusCode::NO_CONTENT,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn history(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Turn>>, ApiError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM conversations WHERE id=$1 AND workspace=$2 AND owner_id=$3)",
    )
    .bind(id)
    .bind(&actor.workspace)
    .bind(&actor.id)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    if !exists {
        return Err((StatusCode::NOT_FOUND, "Unknown conversation"));
    }
    let mut turns = recent_turns(&app.db, id).await?;
    turns.reverse();
    Ok(Json(turns))
}

async fn send_message(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Extension(request): Extension<trace::RequestId>,
    Path(id): Path<Uuid>,
    Json(question): Json<Question>,
) -> Result<Json<Turn>, ApiError> {
    let content = question.content.trim();
    if content.is_empty() || content.len() > INPUT_BYTES || content.contains('\0') {
        return Err((StatusCode::BAD_REQUEST, "Invalid message content"));
    }
    let owned: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM conversations WHERE id=$1 AND workspace=$2 AND owner_id=$3)",
    )
    .bind(id)
    .bind(&actor.workspace)
    .bind(&actor.id)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    if !owned {
        return Err((StatusCode::NOT_FOUND, "Unknown conversation"));
    }
    // One message at a time per conversation. The claim is held in memory, so
    // catalog, document, embedding and model calls below run without keeping a
    // database transaction or pooled connection open.
    let _claim = app.conversations.claim(id).ok_or((
        StatusCode::CONFLICT,
        "Conversation already processing a message",
    ))?;
    let history = recent_turns(&app.db, id).await?;
    let local = operations::answer(&app.db, &actor, content, &history, &app).await?;
    let cloud_history = || history.iter().take_while(|turn| turn.origin == "cloud");
    let strong_allowed = match app.fcc.as_ref().and_then(|fcc| fcc.strong_daily_tokens) {
        Some(limit) => strong_tokens_today(&app.db).await? < limit,
        None => true,
    };
    let reply = match (local, &app.fcc) {
        (Some(draft), Some(fcc)) if app.cloud_context && draft.context.is_some() => {
            let context = draft.context.as_deref().unwrap_or_default();
            match fcc
                .complete(cloud_history(), content, Some(context), strong_allowed)
                .await
            {
                Ok(done) => {
                    let sources = draft.evidence.as_array().map_or(0, Vec::len);
                    let concern = verify::check(&done.answer, context, sources);
                    let mut reply = Reply::cloud(done, draft.evidence);
                    if let Some(reason) = concern {
                        reply.status = "pending_review";
                        reply.review = Some(reason);
                    }
                    reply
                }
                // The documents were found locally, so a model outage still
                // leaves a useful answer with its sources.
                Err(_) => Reply::local(draft),
            }
        }
        (Some(draft), _) => Reply::local(draft),
        (None, Some(fcc)) => {
            match fcc
                .complete(cloud_history(), content, None, strong_allowed)
                .await
            {
                Ok(done) => Reply::cloud(done, json!([])),
                Err(error) if error.0 == StatusCode::TOO_MANY_REQUESTS => return Err(error),
                // The AI service is down or misconfigured: still answer, and say so.
                Err(_) => Reply::no_match(Some(
                    "Dịch vụ AI (FCC) đang không phản hồi hoặc chưa cấu hình nhà cung cấp model, nên chưa trả lời được câu này.",
                )),
            }
        }
        (None, None) => Reply::no_match(None),
    };
    let mut tx = app.db.begin().await.map_err(database_error)?;
    let turn: Turn = sqlx::query_as(
        "INSERT INTO turns (conversation_id,question,answer,model,evidence,status,origin,input_tokens,output_tokens,route,route_reason,request_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
         RETURNING id,question,answer,model,evidence,status,origin,input_tokens,output_tokens,route,route_reason",
    )
    .bind(id)
    .bind(content)
    .bind(reply.answer)
    .bind(reply.model)
    .bind(reply.evidence)
    .bind(reply.status)
    .bind(reply.origin)
    .bind(reply.input_tokens)
    .bind(reply.output_tokens)
    .bind(reply.route)
    .bind(reply.route_reason)
    .bind(request.0)
    .fetch_one(&mut *tx)
    .await
    .map_err(database_error)?;
    if let Some(reason) = reply.review {
        sqlx::query(
            "INSERT INTO reviews(id,workspace,turn_id,reason,request_id) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(Uuid::new_v4())
        .bind(&actor.workspace)
        .bind(turn.id)
        .bind(reason)
        .bind(request.0)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    }
    if history.is_empty() {
        let title: String = content.chars().take(70).collect();
        sqlx::query("UPDATE conversations SET title=$2 WHERE id=$1")
            .bind(id)
            .bind(title)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
    }
    tx.commit().await.map_err(database_error)?;
    Ok(Json(turn))
}

async fn recent_turns<'a>(executor: impl PgExecutor<'a>, id: Uuid) -> Result<Vec<Turn>, ApiError> {
    sqlx::query_as(
        "SELECT id,question,answer,model,evidence,status,origin,input_tokens,output_tokens,route,route_reason FROM turns
         WHERE conversation_id = $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(id)
    .bind(HISTORY_TURNS)
    .fetch_all(executor)
    .await
    .map_err(database_error)
}

/// Tokens used by strong-tier answers since midnight (server time zone).
async fn strong_tokens_today(db: &PgPool) -> Result<i64, ApiError> {
    sqlx::query_scalar(
        "SELECT COALESCE(sum(COALESCE(input_tokens,0)+COALESCE(output_tokens,0)),0)::bigint
         FROM turns WHERE route='strong' AND created_at >= date_trunc('day', now())",
    )
    .fetch_one(db)
    .await
    .map_err(database_error)
}

fn database_error(error: sqlx::Error) -> ApiError {
    if matches!(error, sqlx::Error::PoolTimedOut) {
        return (StatusCode::SERVICE_UNAVAILABLE, "Database busy");
    }
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Database operation failed",
    )
}
