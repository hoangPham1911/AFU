use axum::{
    extract::{Path, State},
    http::StatusCode,
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{auth::Actor, database_error, documents, ApiError, App};

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct ErrorRecord {
    pub workspace: Option<String>,
    pub code: String,
    pub machine: String,
    pub description: String,
}

pub(crate) struct Draft {
    pub text: String,
    pub evidence: Value,
    pub status: &'static str,
    pub review_reason: Option<&'static str>,
    /// Instructions and excerpts from a general document search; the caller
    /// may hand them to a model to write the answer.
    pub context: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct Review {
    id: Uuid,
    turn_id: i64,
    question: String,
    answer: String,
    evidence: Value,
    reason: String,
    status: String,
}

#[derive(Deserialize)]
pub(crate) struct Decision {
    action: String,
    answer: Option<String>,
    #[serde(default)]
    training_allowed: bool,
}

pub(crate) async fn demo_catalog(db: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO error_catalog(workspace,code,machine,description) VALUES
         ('demo','ELT-0005','A','Dữ liệu mẫu: chưa nhận được tín hiệu xác nhận từ cảm biến A.'),
         ('demo','ELT-0005','B','Dữ liệu mẫu: tín hiệu xác nhận của mô-đun B bị trễ.'),
         ('demo','ELT-0008','A','Dữ liệu mẫu: bộ điều khiển đang chờ cập nhật trạng thái.'),
         ('other','ELT-0005','A','Bản ghi giả lập của phạm vi khác.')
         ON CONFLICT DO NOTHING",
    )
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn answer(
    db: &PgPool,
    actor: &Actor,
    question: &str,
    turn_history: &[crate::Turn],
    app: &App,
) -> Result<Option<Draft>, ApiError> {
    let normalized = documents::normalize(question);
    let codes = documents::error_codes(question);
    let machine = machine_from(&normalized);
    if ["bao cao danh muc", "thong ke ma loi", "dem ma loi"]
        .iter()
        .any(|intent| normalized.contains(*intent))
    {
        let (count, at): (i64, String) = sqlx::query_as(
            "SELECT count(*),to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS') || ' UTC'
             FROM error_catalog WHERE workspace=$1 AND ($2::text IS NULL OR machine=$2)",
        )
        .bind(&actor.workspace)
        .bind(machine.as_deref())
        .fetch_one(db)
        .await
        .map_err(database_error)?;
        let scope = machine
            .as_deref()
            .map_or("tất cả dòng máy".into(), |machine| {
                format!("máy {machine}")
            });
        return Ok(Some(Draft {
            text: format!("Danh mục có {count} bản ghi mã lỗi cho {scope}. Truy xuất lúc {at}."),
            evidence: json!([{"kind":"catalog","title":"Báo cáo danh mục mã lỗi","excerpt":format!("{count} bản ghi · {scope} · {at}")}]),
            status: "answered",
            review_reason: None,
            context: None,
        }));
    }
    let mut guide_requested = [
        "huong dan",
        "tai lieu",
        "quy trinh",
        "cach sua",
        "tim tep",
        "tim file",
    ]
    .iter()
    .any(|text| normalized.contains(*text));
    if codes.is_empty() && !guide_requested {
        guide_requested = app.classifier.as_ref().is_some_and(|(workspace, model)| {
            workspace == &actor.workspace
                && model
                    .predict(question)
                    .is_some_and(|(label, score)| label == "documents" && score >= 0.85)
        });
    }
    let follow_up = normalized.starts_with("con ")
        || normalized.starts_with("huong dan")
        || normalized
            .trim_matches(|ch: char| !ch.is_ascii_alphanumeric())
            .strip_prefix("may ")
            .is_some_and(machine_name);
    let inferred = if codes.is_empty() && (machine.is_some() || guide_requested) && follow_up {
        turn_history.iter().take(5).find_map(|turn| {
            let codes = documents::error_codes(&turn.question);
            if codes.len() == 1 {
                codes.into_iter().next()
            } else {
                None
            }
        })
    } else {
        None
    };
    if codes.len() > 1 {
        return Ok(Some(draft(
            "Bạn muốn tra mã lỗi nào trước?",
            "needs_clarification",
        )));
    }
    let code = codes.first().map(String::as_str).or(inferred.as_deref());
    if let Some(inferred) = inferred.as_deref() {
        guide_requested |= turn_history.iter().take(5).any(|turn| {
            let question = documents::normalize(&turn.question);
            documents::error_codes(&turn.question)
                .iter()
                .any(|code| code == inferred)
                && ["huong dan", "tai lieu", "quy trinh", "cach sua"]
                    .iter()
                    .any(|text| question.contains(*text))
        });
    }
    // Questions without an error code or an explicit guide request still get a
    // document search, but only confident matches are used as an answer.
    let general = code.is_none() && !guide_requested;
    let terms = documents::query_terms(question);
    if general && terms.is_empty() {
        return Ok(None);
    }
    let mut text = String::new();
    let mut evidence = Vec::new();
    let mut selected_machine = machine.clone();
    // The catalog lookup and the document search do not depend on each other,
    // so both run at once.
    let catalog = async {
        match code {
            Some(code) => lookup(
                db,
                &actor.workspace,
                code,
                machine.as_deref(),
                app.business.as_ref(),
            )
            .await
            .map(Some),
            None => Ok(None),
        }
    };
    let lexical = async {
        if guide_requested || general {
            documents::search(db, &actor.workspace, question, code)
                .await
                .map(Some)
        } else {
            Ok(None)
        }
    };
    let (catalog, lexical) = tokio::join!(catalog, lexical);
    let (catalog, lexical) = (catalog?, lexical?);
    if let (Some(code), Some(rows)) = (code, catalog) {
        if rows.len() > 1 {
            return Ok(Some(draft(
                &format!(
                    "Mã {code} có bản ghi cho nhiều dòng máy. Bạn đang dùng máy {}?",
                    rows.iter()
                        .map(|row| row.machine.as_str())
                        .collect::<Vec<_>>()
                        .join(" hoặc ")
                ),
                "needs_clarification",
            )));
        }
        if let Some(row) = rows.first() {
            selected_machine = if machine_name(&row.machine) {
                Some(row.machine.to_ascii_uppercase())
            } else {
                machine.clone()
            };
            text = format!("{} · Máy {}\n{}", row.code, row.machine, row.description);
            evidence.push(json!({
                "kind": "catalog", "title": format!("Danh mục lỗi · {} · Máy {}", row.code, row.machine),
                "excerpt": row.description,
            }));
        }
    }
    let mut context = None;
    if let Some(mut matches) = lexical {
        if general {
            matches.retain(|item| documents::covers(item, &terms));
        }
        if let (None, Some(semantic)) = (code, app.semantic.as_ref()) {
            if let Ok(candidates) = semantic
                .search(db, &actor.workspace, question, general)
                .await
            {
                let mut lexical = matches.into_iter();
                let mut semantic = candidates.into_iter();
                matches = Vec::<documents::Match>::new();
                for item in (0..4)
                    .flat_map(|_| [lexical.next(), semantic.next()])
                    .flatten()
                {
                    if !matches
                        .iter()
                        .any(|old| old.version == item.version && old.content == item.content)
                    {
                        matches.push(item);
                    }
                }
                matches.truncate(4);
            }
        }
        let matching: Vec<_> = matches
            .into_iter()
            .filter(|item| {
                if code.is_none() && selected_machine.is_none() {
                    return true;
                }
                let declared_machine = machine_from(&documents::normalize(&format!(
                    "{} {}",
                    item.path, item.content
                )));
                selected_machine.is_some() && declared_machine == selected_machine
            })
            .collect();
        if general && matching.is_empty() {
            return Ok(None);
        }
        if !matching.is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(if matching[0].index_mode == "filename" {
                "Tệp tìm được\n"
            } else {
                "Đoạn tài liệu tìm được\n"
            });
            text.push_str(&matching[0].content);
        }
        for item in &matching {
            evidence.push(json!({
                "kind":"document", "title": item.path, "version":item.version,
                "page":item.page, "excerpt":item.content,
            }));
        }
        if general {
            context = Some(model_context(&matching));
        }
        if code.is_some()
            && matching
                .iter()
                .map(|item| item.version)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                > 1
        {
            return Ok(Some(Draft {
                text: "Đã tìm thấy nhiều tài liệu cho cùng mã lỗi và dòng máy. Yêu cầu đang chờ chuyên gia xác nhận nguồn.".into(),
                evidence: Value::Array(evidence),
                status: "pending_review",
                review_reason: Some("Nhiều tài liệu cùng phạm vi cho một mã lỗi"),
                context: None,
            }));
        }
        if matching.is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str("Chưa tìm được hướng dẫn có căn cứ phù hợp.");
            return Ok(Some(Draft {
                status: if evidence.is_empty() {
                    "needs_clarification"
                } else {
                    "partial"
                },
                text,
                evidence: Value::Array(evidence),
                review_reason: None,
                context: None,
            }));
        }
    }
    if text.is_empty() {
        return Ok(Some(draft("Chưa tìm thấy mã lỗi trong danh mục của phạm vi này. Bạn có thể kiểm tra lại mã hoặc dòng máy.", "needs_clarification")));
    }
    Ok(Some(Draft {
        text,
        evidence: Value::Array(evidence),
        status: "answered",
        review_reason: None,
        context,
    }))
}

/// Instructions plus numbered excerpts for a model that writes the final answer.
fn model_context(matches: &[documents::Match]) -> String {
    const CONTEXT_BYTES: usize = 8_000;
    let mut context = String::from(
        "Bạn là trợ lý vận hành. Chỉ trả lời dựa trên các đoạn tài liệu nội bộ dưới đây, \
         bằng tiếng Việt, ngắn gọn và nêu tên tệp đã dùng. Nếu tài liệu không đủ để trả lời, \
         hãy nói rõ là chưa tìm thấy thông tin.\n",
    );
    for (index, item) in matches.iter().enumerate() {
        let page = item
            .page
            .map(|page| format!(" · trang {page}"))
            .unwrap_or_default();
        let block = format!("\n[{}] {}{page}\n{}\n", index + 1, item.path, item.content);
        if context.len() + block.len() > CONTEXT_BYTES {
            break;
        }
        context.push_str(&block);
    }
    context
}

pub(crate) async fn lookup<'a>(
    connection: impl sqlx::PgExecutor<'a>,
    workspace: &str,
    code: &str,
    machine: Option<&str>,
    api: Option<&crate::business::BusinessApi>,
) -> Result<Vec<ErrorRecord>, ApiError> {
    if let Some(api) = api {
        return api.lookup(workspace, code, machine).await;
    }
    sqlx::query_as(
        "SELECT workspace,code,machine,description FROM error_catalog
         WHERE workspace=$1 AND code=$2 AND ($3::text IS NULL OR machine=$3)
         ORDER BY machine LIMIT 12",
    )
    .bind(workspace)
    .bind(code)
    .bind(machine)
    .fetch_all(connection)
    .await
    .map_err(database_error)
}

/// A machine line name such as `A`, `B` or `X200`: one letter, or up to six
/// letters and digits containing at least one digit, so ordinary words after
/// "máy" (máy bơm, máy nén) are not taken as a line name.
pub(crate) fn machine_name(name: &str) -> bool {
    (1..=6).contains(&name.len())
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && (name.len() == 1 || name.bytes().any(|byte| byte.is_ascii_digit()))
}

fn machine_from(normalized: &str) -> Option<String> {
    let words: Vec<_> = normalized
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|x| !x.is_empty())
        .collect();
    let mut machines = words.windows(2).filter_map(|part| match part {
        ["may", name] if machine_name(name) => Some(name.to_ascii_uppercase()),
        _ => None,
    });
    let first = machines.next()?;
    if machines.any(|next| next != first) {
        None
    } else {
        Some(first)
    }
}

fn draft(text: &str, status: &'static str) -> Draft {
    Draft {
        text: text.into(),
        evidence: json!([]),
        status,
        review_reason: None,
        context: None,
    }
}

pub(crate) async fn list_reviews(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Vec<Review>>, ApiError> {
    actor.reviewer()?;
    let records = sqlx::query_as(
        "SELECT r.id,r.turn_id,t.question,t.answer,t.evidence,r.reason,r.status
         FROM reviews r JOIN turns t ON t.id=r.turn_id WHERE r.workspace=$1
         ORDER BY (r.status='pending') DESC,r.created_at DESC LIMIT 100",
    )
    .bind(&actor.workspace)
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    Ok(Json(records))
}

pub(crate) async fn feedback(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Path(turn): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM turns t JOIN conversations c ON c.id=t.conversation_id
         WHERE t.id=$1 AND c.workspace=$2 AND c.owner_id=$3)",
    )
    .bind(turn)
    .bind(&actor.workspace)
    .bind(&actor.id)
    .fetch_one(&app.db)
    .await
    .map_err(database_error)?;
    if !found {
        return Err((StatusCode::NOT_FOUND, "Không tìm thấy câu trả lời"));
    }
    sqlx::query(
        "INSERT INTO reviews(id,workspace,turn_id,reason)
         VALUES($1,$2,$3,'Người vận hành báo cần kiểm tra') ON CONFLICT(turn_id) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(&actor.workspace)
    .bind(turn)
    .execute(&app.db)
    .await
    .map_err(database_error)?;
    Ok(StatusCode::ACCEPTED)
}

pub(crate) async fn decide(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Path(id): Path<Uuid>,
    Json(decision): Json<Decision>,
) -> Result<StatusCode, ApiError> {
    actor.reviewer()?;
    let answer = decision.answer.as_deref().unwrap_or_default().trim();
    let status = match decision.action.as_str() {
        "approve" if !answer.is_empty() && answer.len() <= 8_192 && !answer.contains('\0') => {
            "approved"
        }
        "dismiss" => "dismissed",
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                "Cần nhập câu trả lời đã sửa hoặc chọn đóng phiếu",
            ))
        }
    };
    let mut tx = app.db.begin().await.map_err(database_error)?;
    let turn: Option<i64> = sqlx::query_scalar(
        "UPDATE reviews r SET status=$3,reviewer=$4,decision=$5,original_answer=t.answer,
         training_allowed=$6 AND t.origin='local'
         FROM turns t WHERE r.id=$1 AND r.workspace=$2 AND r.status='pending' AND r.turn_id=t.id
         RETURNING r.turn_id",
    )
    .bind(id)
    .bind(&actor.workspace)
    .bind(status)
    .bind(&actor.id)
    .bind((status == "approved").then_some(answer))
    .bind(status == "approved" && decision.training_allowed)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database_error)?;
    let turn = turn.ok_or((
        StatusCode::NOT_FOUND,
        "Phiếu đã đóng hoặc không có trong phạm vi này",
    ))?;
    if status == "approved" {
        sqlx::query("UPDATE turns SET answer=$2,status='answered' WHERE id=$1")
            .bind(turn)
            .bind(answer)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
    } else {
        sqlx::query("UPDATE turns SET status='partial' WHERE id=$1 AND status='pending_review'")
            .bind(turn)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
    }
    tx.commit().await.map_err(database_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn overview(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Value>, ApiError> {
    let (docs, reports, pending): (i64, i64, i64) = sqlx::query_as(
        "SELECT
             (SELECT count(*) FROM documents WHERE workspace=$1 AND NOT withdrawn AND active_version IS NOT NULL),
             (SELECT count(*) FROM error_catalog WHERE workspace=$1),
             (SELECT count(*) FROM reviews WHERE workspace=$1 AND status='pending')",
    ).bind(&actor.workspace).fetch_one(&app.db).await.map_err(database_error)?;
    Ok(Json(
        json!({"documents":docs,"catalog_entries":reports,"pending_reviews":pending,"semantic":app.semantic.is_some(),"transcription":app.audio.is_some()}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_lines_accept_codes_but_not_ordinary_words() {
        assert_eq!(machine_from("loi tren may b"), Some("B".into()));
        assert_eq!(machine_from("may x200 bao loi"), Some("X200".into()));
        assert_eq!(machine_from("may bom bi nong"), None);
        assert_eq!(machine_from("may a va may b"), None);
    }
}
