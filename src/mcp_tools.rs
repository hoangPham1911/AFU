use axum::{extract::State, http::StatusCode, Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{auth::Actor, database_error, documents, operations, retrieval, ApiError, App};

// Unknown fields are rejected, so callers cannot pass a workspace or other
// scope: it always comes from the authenticated account.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lookup {
    code: String,
    machine: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Search {
    query: String,
    /// `lexical`, `semantic`, `vectors` (default) or `hybrid`. Used by `ops-eval`.
    mode: Option<String>,
    /// Number of excerpts, 1 to 10 (default 4).
    limit: Option<usize>,
}

pub(crate) async fn lookup(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Json(input): Json<Lookup>,
) -> Result<Json<Value>, ApiError> {
    let codes = documents::error_codes(&input.code);
    let Some(code) = codes
        .first()
        .filter(|code| codes.len() == 1 && code.eq_ignore_ascii_case(input.code.trim()))
    else {
        return Err((StatusCode::BAD_REQUEST, "Invalid error code"));
    };
    let machine = input.machine.as_deref().map(str::to_ascii_uppercase);
    if machine
        .as_deref()
        .is_some_and(|m| !operations::machine_name(m))
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid machine"));
    }
    let machine = machine.as_deref();
    let rows = operations::lookup(
        &app.db,
        &actor.workspace,
        code,
        machine,
        app.business.as_ref(),
    )
    .await?;
    Ok(Json(json!(rows)))
}

pub(crate) async fn search(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Json(input): Json<Search>,
) -> Result<Json<Value>, ApiError> {
    let query = input.query.trim();
    if query.is_empty() || query.len() > 1024 || query.contains('\0') {
        return Err((StatusCode::BAD_REQUEST, "Invalid search query"));
    }
    let mode = match input.mode.as_deref() {
        None => retrieval::Mode::Vectors,
        Some(raw) => {
            retrieval::Mode::parse(raw).ok_or((StatusCode::BAD_REQUEST, "Invalid mode"))?
        }
    };
    let limit = input.limit.unwrap_or(4);
    if !(1..=10).contains(&limit) {
        return Err((StatusCode::BAD_REQUEST, "Invalid limit"));
    }
    let codes = documents::error_codes(query);
    let results = retrieval::retrieve(
        &app,
        &actor.workspace,
        query,
        codes.first().map(String::as_str),
        false,
        mode,
        limit,
    )
    .await?;
    Ok(Json(json!(results)))
}

pub(crate) async fn catalog(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM error_catalog WHERE workspace=$1")
        .bind(&actor.workspace)
        .fetch_one(&app.db)
        .await
        .map_err(database_error)?;
    Ok(Json(json!({"count":count,"unit":"records"})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    machine: Option<String>,
}

/// Catalog report for the caller's workspace, grouped by machine line, with
/// unit, filter and the time the figures were read (T22).
pub(crate) async fn report(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Json(input): Json<Report>,
) -> Result<Json<Value>, ApiError> {
    let machine = input.machine.as_deref().map(str::to_ascii_uppercase);
    if machine
        .as_deref()
        .is_some_and(|m| !operations::machine_name(m))
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid machine"));
    }
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT machine, count(*) FROM error_catalog
         WHERE workspace=$1 AND ($2::text IS NULL OR machine=$2)
         GROUP BY machine ORDER BY machine",
    )
    .bind(&actor.workspace)
    .bind(machine.as_deref())
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    let as_of: String = sqlx::query_scalar(
        "SELECT to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS') || ' UTC'",
    )
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    let total: i64 = rows.iter().map(|(_, count)| count).sum();
    Ok(Json(json!({
        "source": "error_catalog",
        "unit": "bản ghi mã lỗi",
        "period": "tại thời điểm truy xuất",
        "as_of": as_of,
        "filter": {"machine": machine},
        "rows": rows.into_iter().map(|(machine, count)| json!({"machine": machine, "count": count})).collect::<Vec<_>>(),
        "total": total,
    })))
}
