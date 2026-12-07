//! Operations status for administrators: index health, recent scans, vector
//! sync lag, model usage per tier and the review queue (T23).

use axum::{extract::State, Extension, Json};
use serde_json::{json, Value};

use crate::{auth::Actor, database_error, fcc::Tier, ApiError, App};

/// Route, model, answers, input tokens, output tokens.
type UsageRow = (Option<String>, Option<String>, i64, i64, i64);

pub(crate) async fn overview(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    actor.admin()?;
    let workspace = &actor.workspace;
    let scans: Vec<(String, i32, i32, i32, i32)> = sqlx::query_as(
        "SELECT to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') || ' UTC',
                scanned, changed, missing, jsonb_array_length(issues)
         FROM scan_runs WHERE workspace=$1 ORDER BY created_at DESC LIMIT 5",
    )
    .bind(workspace)
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    let (active, content, filename, withdrawn, missing): (i64, i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT
                 count(*) FILTER (WHERE NOT d.withdrawn AND d.active_version IS NOT NULL),
                 count(*) FILTER (WHERE NOT d.withdrawn AND v.index_mode='content'),
                 count(*) FILTER (WHERE NOT d.withdrawn AND v.index_mode='filename'),
                 count(*) FILTER (WHERE d.withdrawn),
                 count(*) FILTER (WHERE d.missing_since IS NOT NULL)
             FROM documents d LEFT JOIN document_versions v ON v.id=d.active_version
             WHERE d.workspace=$1",
        )
        .bind(workspace)
        .fetch_one(&app.db)
        .await
        .map_err(database_error)?;
    let vectors = match &app.semantic {
        Some(semantic) => {
            let pending: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM documents d
                 JOIN document_versions v ON v.id=d.active_version AND v.index_mode='content'
                 JOIN document_chunks c ON c.version_id=v.id
                 WHERE d.workspace=$1 AND NOT d.withdrawn AND NOT EXISTS (
                     SELECT 1 FROM vector_builds b
                     WHERE b.profile=$2 AND b.version_id=c.version_id AND b.ordinal=c.ordinal)",
            )
            .bind(workspace)
            .bind(semantic.profile())
            .fetch_one(&app.db)
            .await
            .map_err(database_error)?;
            json!({"profile": semantic.profile(), "chunks_waiting": pending})
        }
        None => Value::Null,
    };
    let usage: Vec<UsageRow> = sqlx::query_as(
        "SELECT t.route, t.model, count(*),
                COALESCE(sum(t.input_tokens),0)::bigint, COALESCE(sum(t.output_tokens),0)::bigint
         FROM turns t JOIN conversations c ON c.id=t.conversation_id
         WHERE c.workspace=$1 AND t.origin='cloud' AND t.created_at >= date_trunc('day', now())
         GROUP BY 1,2 ORDER BY 1,2",
    )
    .bind(workspace)
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    let fallbacks: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM turns t JOIN conversations c ON c.id=t.conversation_id
         WHERE c.workspace=$1 AND t.created_at >= date_trunc('day', now())
         AND t.route_reason LIKE '%dự phòng%'",
    )
    .bind(workspace)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    let strong_used: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(COALESCE(input_tokens,0)+COALESCE(output_tokens,0)),0)::bigint
         FROM turns WHERE route='strong' AND created_at >= date_trunc('day', now())",
    )
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    let (pending, oldest_minutes): (i64, Option<i64>) = sqlx::query_as(
        "SELECT count(*), (extract(epoch FROM now()-min(created_at))/60)::bigint
         FROM reviews WHERE workspace=$1 AND status='pending'",
    )
    .bind(workspace)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    let models = app.fcc.as_ref().map(|fcc| {
        json!({
            "light": fcc.models(Tier::Light),
            "strong": fcc.models(Tier::Strong),
            "strong_daily_tokens": fcc.strong_daily_tokens,
            "strong_tokens_today": strong_used,
            "document_context": app.cloud_context,
        })
    });
    Ok(Json(json!({
        "documents": {
            "active": active, "content_indexed": content, "filename_only": filename,
            "withdrawn": withdrawn, "missing": missing,
        },
        "scans": scans.into_iter().map(|(at, scanned, changed, missing, issues)| json!({
            "at": at, "scanned": scanned, "changed": changed, "missing": missing, "issues": issues,
        })).collect::<Vec<_>>(),
        "vectors": vectors,
        "models": models,
        "usage_today": usage.into_iter().map(|(route, model, answers, input, output)| json!({
            "route": route, "model": model, "answers": answers,
            "input_tokens": input, "output_tokens": output,
        })).collect::<Vec<_>>(),
        "fallbacks_today": fallbacks,
        "reviews": {"pending": pending, "oldest_minutes": oldest_minutes},
        "services": {
            "semantic": app.semantic.is_some(), "ocr": app.ocr.is_some(),
            "transcription": app.audio.is_some(), "business_api": app.business.is_some(),
        },
    })))
}
