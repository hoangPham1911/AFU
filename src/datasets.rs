use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{auth::Actor, database_error, documents, ApiError, App};

#[derive(sqlx::FromRow)]
struct ReviewedSample {
    id: Uuid,
    question: String,
    decision: String,
    evidence: Value,
}

pub(crate) async fn export(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    actor.admin()?;
    let mut tx = app.db.begin().await.map_err(database_error)?;
    let rows: Vec<ReviewedSample> = sqlx::query_as(
        "SELECT r.id,t.question,r.decision,t.evidence
         FROM reviews r JOIN turns t ON t.id=r.turn_id
         WHERE r.workspace=$1 AND r.status='approved' AND r.training_allowed
         AND t.origin='local' AND r.decision IS NOT NULL ORDER BY r.id LIMIT 1001",
    )
    .bind(&actor.workspace)
    .fetch_all(&mut *tx)
    .await
    .map_err(database_error)?;
    if rows.is_empty() {
        return Err((
            StatusCode::CONFLICT,
            "Chưa có mẫu nội bộ được duyệt để huấn luyện",
        ));
    }
    if rows.len() > 1000 {
        return Err((
            StatusCode::CONFLICT,
            "Tập mẫu vượt giới hạn cho một bản xuất",
        ));
    }
    let mut files = BTreeMap::from([
        ("train.jsonl", String::new()),
        ("validation.jsonl", String::new()),
        ("test.jsonl", String::new()),
    ]);
    let mut exported = 0usize;
    let mut redacted = 0usize;
    for row in rows {
        // De-identify instead of dropping: contact details and long numbers
        // are replaced with placeholders, and the sample records that it was.
        let (question, question_changed) = redact(&row.question);
        let (answer, answer_changed) = redact(&row.decision);
        if question_changed || answer_changed {
            redacted += 1;
        }
        let codes = documents::error_codes(&question);
        let group = codes.first().map_or("unclassified", String::as_str);
        let document = has_kind(&row.evidence, "document");
        let catalog = has_kind(&row.evidence, "catalog");
        let label = match (catalog, document) {
            (true, true) => "mixed",
            (true, false) => "catalog",
            (false, true) => "documents",
            (false, false) => "clarify",
        };
        let sample = json!({
            "sample_id":row.id,"group_id":group, "question":question,
            "route":label, "answer":answer, "source":"reviewed_local",
            "deidentified":true, "redacted":question_changed || answer_changed,
        });
        if let Some(file) = files.get_mut(split(group)) {
            file.push_str(&sample.to_string());
            file.push('\n');
            exported += 1;
        }
    }
    if exported == 0 {
        return Err((StatusCode::CONFLICT, "Không có mẫu đạt kiểm tra sơ bộ"));
    }
    let id = Uuid::new_v4();
    let checksums: BTreeMap<_, _> = files.iter().map(|(name, file)| {
        (*name, json!({"sha256":format!("{:x}",Sha256::digest(file.as_bytes())), "rows":file.lines().count()}))
    }).collect();
    let manifest =
        json!({"id":id,"schema":2,"samples":exported,"redacted":redacted,"files":checksums});
    sqlx::query(
        "INSERT INTO dataset_versions(id,workspace,created_by,manifest,files) VALUES($1,$2,$3,$4,$5)",
    ).bind(id).bind(&actor.workspace).bind(&actor.id).bind(&manifest).bind(json!(files))
     .execute(&mut *tx).await.map_err(database_error)?;
    tx.commit().await.map_err(database_error)?;
    Ok((StatusCode::CREATED, Json(manifest)))
}

pub(crate) async fn download(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Path((id, name)): Path<(Uuid, String)>,
) -> Result<Response, ApiError> {
    actor.admin()?;
    let stored: Option<String> = sqlx::query_scalar(
        "SELECT CASE WHEN $3='manifest.json' THEN manifest::text ELSE files->>$3 END
         FROM dataset_versions WHERE id=$1 AND workspace=$2",
    )
    .bind(id)
    .bind(&actor.workspace)
    .bind(&name)
    .fetch_optional(&app.db)
    .await
    .map_err(database_error)?
    .flatten();
    let body = stored.ok_or((
        StatusCode::NOT_FOUND,
        "Không tìm thấy tệp của phiên bản dữ liệu",
    ))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, "attachment"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

fn has_kind(items: &Value, value: &str) -> bool {
    items
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item["kind"] == value))
}

/// Replaces e-mail addresses, links and long digit sequences (phone, account
/// or ID numbers) with placeholders. Error codes such as `ELT-0005` and
/// document numbers that contain letters are kept.
fn redact(input: &str) -> (String, bool) {
    let mut changed = false;
    let words: Vec<String> = input
        .split(' ')
        .map(|word| {
            let digits = word.chars().filter(char::is_ascii_digit).count();
            let numeric = word
                .chars()
                .all(|ch| ch.is_ascii_digit() || "+-.()/,:;".contains(ch));
            let replacement = if word.contains('@') && word.contains('.') {
                Some("[email]")
            } else if word.contains("://") || word.to_ascii_lowercase().starts_with("www.") {
                Some("[url]")
            } else if numeric && digits >= 8 {
                Some("[số]")
            } else {
                None
            };
            match replacement {
                Some(placeholder) => {
                    changed = true;
                    placeholder.to_owned()
                }
                None => word.to_owned(),
            }
        })
        .collect();
    (words.join(" "), changed)
}

fn split(group: &str) -> &'static str {
    match Sha256::digest(group.as_bytes())[0] % 10 {
        0 => "test.jsonl",
        1 => "validation.jsonl",
        _ => "train.jsonl",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_contacts_but_keeps_codes() {
        let (text, changed) = redact(
            "Gọi 0912.345.678 hoặc a.b@example.com, xem https://x.y lỗi ELT-0005 PX-2026-000005",
        );
        assert!(changed);
        assert_eq!(
            text,
            "Gọi [số] hoặc [email] xem [url] lỗi ELT-0005 PX-2026-000005"
        );
        assert_eq!(
            redact("Máy B lỗi ELT-0005"),
            ("Máy B lỗi ELT-0005".into(), false)
        );
    }
}
