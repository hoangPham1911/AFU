use std::{
    collections::BTreeSet,
    path::{Path as FsPath, PathBuf},
    process::Stdio,
    time::Duration,
};

pub(crate) use ai_van_hanh::classifier::normalize;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    fs,
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};
use uuid::Uuid;

use crate::{auth::Actor, database_error, ApiError, App};

const FILE_BYTES: usize = 8 * 1024 * 1024;
/// Files found by a folder scan may be larger than uploads: Word and PDF
/// manuals with photos are often 10-30 MB, while their text stays small.
const SCAN_FILE_BYTES: usize = 64 * 1024 * 1024;
const TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_FILES: usize = 1_000;
const KEEP_INACTIVE_VERSIONS: i64 = 2;

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct Document {
    id: Uuid,
    path: String,
    active_version: Option<Uuid>,
    index_mode: Option<String>,
    withdrawn: bool,
}

#[derive(Serialize)]
pub(crate) struct Scan {
    id: Uuid,
    scanned: i32,
    changed: i32,
    missing: i32,
    pruned: i32,
    issues: Vec<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct Match {
    pub path: String,
    pub version: Uuid,
    pub page: Option<i32>,
    pub content: String,
    pub index_mode: String,
}

#[derive(Deserialize)]
pub(crate) struct Upload {
    name: String,
    relative_path: Option<String>,
    batch: Option<Uuid>,
}

fn folder_upload_path(upload: &Upload) -> Result<Option<String>, ApiError> {
    const INVALID: ApiError = (StatusCode::BAD_REQUEST, "Đường dẫn thư mục không hợp lệ");
    let (relative, batch) = match (&upload.relative_path, upload.batch) {
        (None, None) => return Ok(None),
        (Some(path), Some(batch)) => (path, batch),
        _ => return Err(INVALID),
    };
    let mut parts: Vec<_> = relative.split('/').collect();
    if relative.len() > 420
        || parts.len() < 2
        || parts.len() > 16
        || parts.last().copied() != Some(upload.name.as_str())
        || parts.iter().any(|part| {
            if part.is_empty()
                || part.len() > 160
                || part.starts_with(".incoming-")
                || part.trim() != *part
                || part.ends_with('.')
                || part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
                || part.chars().any(char::is_control)
            {
                return true;
            }
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) || ["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(*prefix).is_some_and(|suffix| {
                    matches!(
                        suffix,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            })
        })
    {
        return Err(INVALID);
    }
    let root = parts.remove(0);
    Ok(Some(format!("{root}-{batch}/{}", parts.join("/"))))
}

async fn folder_destination(root: &FsPath, relative: &str) -> std::io::Result<PathBuf> {
    let relative = FsPath::new(relative);
    let mut destination = root.to_path_buf();
    for component in relative
        .parent()
        .unwrap_or_else(|| FsPath::new(""))
        .components()
    {
        destination.push(component.as_os_str());
        match fs::create_dir(&destination).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let metadata = fs::symlink_metadata(&destination).await?;
        if !metadata.is_dir()
            || is_link(&metadata)
            || !fs::canonicalize(&destination).await?.starts_with(root)
        {
            return Err(std::io::Error::other("Invalid upload directory"));
        }
    }
    Ok(root.join(relative))
}

pub(crate) async fn upload(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Query(upload): Query<Upload>,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    actor.admin()?;
    if !(1..=FILE_BYTES).contains(&body.len())
        || upload.name.trim().is_empty()
        || upload.name.len() > 160
        || upload.name.contains(['/', '\\', ':'])
        || upload.name.chars().any(char::is_control)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Tên hoặc kích thước tệp không hợp lệ",
        ));
    }
    let folder_path = folder_upload_path(&upload)?;
    let name = FsPath::new(&upload.name);
    let extension = name
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    let extension = extension
        .as_deref()
        .filter(|ext| {
            (1..=16).contains(&ext.len()) && ext.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        .unwrap_or("bin");
    source_text(&body, extension, app.ocr.as_ref())
        .await
        .map_err(|reason| (StatusCode::BAD_REQUEST, reason))?;
    let root = app.data_root.join(&actor.workspace);
    if is_link(&fs::symlink_metadata(&root).await.map_err(scan_error)?) {
        return Err((StatusCode::BAD_REQUEST, "Thư mục nguồn không hợp lệ"));
    }
    let root = fs::canonicalize(root).await.map_err(scan_error)?;
    let id = Uuid::new_v4();
    let stem: String = name
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let destination = folder_path
        .as_ref()
        .cloned()
        .unwrap_or_else(|| format!("{stem}-{id}.{extension}"));
    let staging = root.join(format!(".incoming-{id}"));
    let result = if folder_path.is_some() {
        async {
            let target = folder_destination(&root, &destination).await?;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staging)
                .await?;
            file.write_all(&body).await?;
            drop(file);
            fs::hard_link(&staging, target).await
        }
        .await
    } else {
        async {
            fs::write(&staging, body).await?;
            fs::rename(&staging, root.join(&destination)).await
        }
        .await
    };
    let _ = fs::remove_file(&staging).await;
    if let Err(err) = result {
        return Err(if err.kind() == std::io::ErrorKind::AlreadyExists {
            (StatusCode::CONFLICT, "Tệp đã có trong lượt tải thư mục này")
        } else {
            (
                StatusCode::BAD_REQUEST,
                "Không ghi được tệp vào thư mục nguồn",
            )
        });
    }
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({"path":destination,"status":"ready_for_scan"})),
    ))
}

pub(crate) async fn list(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Vec<Document>>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT d.id,d.path,d.active_version,d.withdrawn,v.index_mode
         FROM documents d LEFT JOIN document_versions v ON v.id=d.active_version WHERE d.workspace=$1
         AND ($2 OR (NOT d.withdrawn AND d.active_version IS NOT NULL)) ORDER BY d.path",
    )
    .bind(&actor.workspace)
    .bind(actor.role == crate::auth::Role::Admin)
    .fetch_all(&app.db)
    .await
    .map_err(database_error)?;
    Ok(Json(rows))
}

pub(crate) async fn source(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Path(version): Path<Uuid>,
) -> Result<Response, ApiError> {
    let bytes: Vec<u8> = sqlx::query_scalar(
        "SELECT v.bytes FROM document_versions v JOIN documents d ON d.id=v.document_id
         WHERE v.id=$1 AND d.workspace=$2 AND NOT d.withdrawn AND d.active_version=v.id",
    )
    .bind(version)
    .bind(&actor.workspace)
    .fetch_optional(&app.db)
    .await
    .map_err(database_error)?
    .ok_or((
        StatusCode::NOT_FOUND,
        "Không tìm thấy phiên bản đang có hiệu lực",
    ))?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, "attachment"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response())
}

pub(crate) async fn withdraw(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    actor.admin()?;
    let result = sqlx::query("UPDATE documents SET withdrawn=true WHERE workspace=$1 AND id=$2")
        .bind(&actor.workspace)
        .bind(id)
        .execute(&app.db)
        .await
        .map_err(database_error)?;
    if result.rows_affected() == 0 {
        return Err((StatusCode::NOT_FOUND, "Không tìm thấy tài liệu"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn scan(
    State(app): State<App>,
    Extension(actor): Extension<Actor>,
) -> Result<Json<Scan>, ApiError> {
    actor.admin()?;
    // Held in memory for the whole scan. Each file is written in its own short
    // transaction, so slow PDF or OCR extraction never keeps a pooled
    // connection open, and work already stored survives an interrupted scan.
    let _claim = app
        .scans
        .claim(actor.workspace.clone())
        .ok_or((StatusCode::CONFLICT, "Không gian này đang được quét"))?;
    let root = app.data_root.join(&actor.workspace);
    let root_meta = fs::symlink_metadata(&root).await.map_err(scan_error)?;
    if !root_meta.is_dir() || is_link(&root_meta) {
        return Err((StatusCode::BAD_REQUEST, "Thư mục nguồn không hợp lệ"));
    }
    let root = fs::canonicalize(root).await.map_err(scan_error)?;
    let files = collect_files(&root).await.map_err(scan_error)?;
    let mut seen = Vec::with_capacity(files.len());
    let mut scan = Scan {
        id: Uuid::new_v4(),
        scanned: 0,
        changed: 0,
        missing: 0,
        pruned: 0,
        issues: vec![],
    };
    for file in files {
        scan.scanned += 1;
        let Some(relative) = relative_utf8(&root, &file) else {
            let shown = file
                .strip_prefix(&root)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
            scan.issues
                .push(format!("{shown} — Tên tệp phải dùng Unicode hợp lệ"));
            continue;
        };
        seen.push(relative.clone());
        let (bytes, checksum) = match read_source(&root, &file).await {
            Ok(snapshot) => snapshot,
            Err(reason) => {
                scan.issues.push(format!("{relative} — {reason}"));
                continue;
            }
        };
        let format = file
            .extension()
            .and_then(|part| part.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let checksum =
            if app.ocr.is_some() && matches!(format.as_str(), "pdf" | "png" | "jpeg" | "jpg") {
                format!("ocr:{checksum}")
            } else {
                checksum
            };
        let ready: Option<(Uuid, String, String)> = sqlx::query_as(
            "SELECT v.id,v.index_mode,v.chunker FROM document_versions v JOIN documents d ON d.id=v.document_id
             WHERE d.workspace=$1 AND d.path=$2 AND v.checksum=$3",
        )
        .bind(&actor.workspace)
        .bind(&relative)
        .bind(&checksum)
        .fetch_optional(&app.db)
        .await
        .map_err(database_error)?;
        let version = if let Some((id, mode, chunker)) = ready {
            // A PDF stored by name only may have text now that extraction
            // works; retry it instead of keeping the name-only index forever.
            // Content split by an older chunker is split again.
            let retry = (mode == "filename" && format == "pdf")
                || (mode == "content" && chunker != current_chunker(&format));
            if retry {
                if let Ok(Some(parsed)) = source_text(&bytes, &format, app.ocr.as_ref()).await {
                    if mode == "filename" || parsed.chunker != chunker {
                        upgrade_version(&app.db, id, &relative, &parsed).await?;
                        scan.changed += 1;
                    }
                }
            }
            id
        } else {
            let parsed = match source_text(&bytes, &format, app.ocr.as_ref()).await {
                Ok(parsed) => parsed,
                Err(reason) => {
                    scan.issues.push(format!("{relative} — {reason}"));
                    continue;
                }
            };
            store_version(
                &app.db,
                &actor.workspace,
                &relative,
                checksum,
                bytes,
                parsed,
            )
            .await?
        };
        let activated = sqlx::query(
            "UPDATE documents SET active_version=$3,missing_since=NULL
             WHERE workspace=$1 AND path=$2 AND NOT withdrawn AND active_version IS DISTINCT FROM $3
             AND (active_version IS NULL
                  OR (SELECT index_mode FROM document_versions WHERE id=active_version)='filename'
                  OR (SELECT index_mode FROM document_versions WHERE id=$3)='content')",
        )
        .bind(&actor.workspace)
        .bind(&relative)
        .bind(version)
        .execute(&app.db)
        .await
        .map_err(database_error)?;
        scan.changed += activated.rows_affected() as i32;
    }
    let mut tx = app.db.begin().await.map_err(database_error)?;
    sqlx::query("UPDATE documents SET missing_since=NULL WHERE workspace=$1 AND path=ANY($2)")
        .bind(&actor.workspace)
        .bind(&seen)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    let removed = sqlx::query(
        "UPDATE documents SET active_version=NULL WHERE workspace=$1 AND NOT(path=ANY($2))
         AND active_version IS NOT NULL AND missing_since <= now() - interval '10 minutes'",
    )
    .bind(&actor.workspace)
    .bind(&seen)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;
    scan.missing = removed.rows_affected() as i32;
    sqlx::query(
        "UPDATE documents SET missing_since=now() WHERE workspace=$1 AND NOT(path=ANY($2))
         AND missing_since IS NULL AND active_version IS NOT NULL",
    )
    .bind(&actor.workspace)
    .bind(&seen)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;
    // Keep the newest inactive versions of each file for quick restore and
    // drop older ones, whose stored bytes would otherwise grow without limit.
    let stale: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM (
             SELECT v.id, row_number() OVER (
                 PARTITION BY v.document_id ORDER BY v.created_at DESC, v.id) AS rank
             FROM document_versions v JOIN documents d ON d.id=v.document_id
             WHERE d.workspace=$1 AND v.id IS DISTINCT FROM d.active_version
         ) inactive WHERE rank > $2",
    )
    .bind(&actor.workspace)
    .bind(KEEP_INACTIVE_VERSIONS)
    .fetch_all(&mut *tx)
    .await
    .map_err(database_error)?;
    if !stale.is_empty() {
        for statement in [
            "DELETE FROM vector_builds WHERE version_id=ANY($1)",
            "DELETE FROM document_chunks WHERE version_id=ANY($1)",
            "DELETE FROM document_versions WHERE id=ANY($1)",
        ] {
            sqlx::query(statement)
                .bind(&stale)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
        }
        scan.pruned = stale.len() as i32;
    }
    sqlx::query("INSERT INTO scan_runs(id,workspace,scanned,changed,missing,issues) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(scan.id).bind(&actor.workspace).bind(scan.scanned).bind(scan.changed).bind(scan.missing)
        .bind(sqlx::types::Json(&scan.issues)).execute(&mut *tx).await.map_err(database_error)?;
    tx.commit().await.map_err(database_error)?;
    // New chunks become searchable by meaning once embedded in the background.
    crate::semantic::spawn_sync(app.clone(), actor.workspace.clone());
    Ok(Json(scan))
}

/// Stores one new file version and its search chunks in a single short transaction.
async fn store_version(
    db: &sqlx::PgPool,
    workspace: &str,
    relative: &str,
    checksum: String,
    bytes: Vec<u8>,
    parsed: Option<Parsed>,
) -> Result<Uuid, ApiError> {
    let index_mode = if parsed.is_some() {
        "content"
    } else {
        "filename"
    };
    let parsed = parsed.unwrap_or_else(|| Parsed {
        chunks: vec![(
            None,
            format!("Tệp {relative}. Chỉ lập chỉ mục tên tệp. Nội dung chưa được trích xuất."),
        )],
        chunker: PLAIN_CHUNKER,
    });
    let mut tx = db.begin().await.map_err(database_error)?;
    let doc: Uuid = sqlx::query_scalar(
        "INSERT INTO documents(id,workspace,path) VALUES($1,$2,$3)
         ON CONFLICT(workspace,path) DO UPDATE SET path=excluded.path RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(workspace)
    .bind(relative)
    .fetch_one(&mut *tx)
    .await
    .map_err(database_error)?;
    let version = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO document_versions(id,document_id,checksum,bytes,index_mode,chunker)
         VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(version)
    .bind(doc)
    .bind(checksum)
    .bind(bytes)
    .bind(index_mode)
    .bind(parsed.chunker)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;
    insert_chunks(&mut tx, version, relative, &parsed.chunks, index_mode).await?;
    tx.commit().await.map_err(database_error)?;
    Ok(version)
}

/// Replaces the chunks of a version that was indexed by file name only, once
/// its content can be extracted (for example after `pdftotext` was installed),
/// or that was split by an older chunker. Its vectors are rebuilt afterwards.
async fn upgrade_version(
    db: &sqlx::PgPool,
    version: Uuid,
    relative: &str,
    parsed: &Parsed,
) -> Result<(), ApiError> {
    let mut tx = db.begin().await.map_err(database_error)?;
    for statement in [
        "DELETE FROM vector_builds WHERE version_id=$1",
        "DELETE FROM document_chunks WHERE version_id=$1",
    ] {
        sqlx::query(statement)
            .bind(version)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
    }
    sqlx::query("UPDATE document_versions SET index_mode='content',chunker=$2 WHERE id=$1")
        .bind(version)
        .bind(parsed.chunker)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    insert_chunks(&mut tx, version, relative, &parsed.chunks, "content").await?;
    tx.commit().await.map_err(database_error)
}

async fn insert_chunks(
    tx: &mut sqlx::PgConnection,
    version: Uuid,
    relative: &str,
    parts: &[(Option<i32>, String)],
    index_mode: &str,
) -> Result<(), ApiError> {
    let names = path_terms(relative);
    for (batch_index, batch) in parts.chunks(256).enumerate() {
        let rows: Vec<_> = batch
            .iter()
            .enumerate()
            .map(|(offset, (page, chunk))| {
                let (codes, terms) = if index_mode == "content" {
                    (
                        error_codes(chunk),
                        format!("{chunk} {} {names}", normalize(chunk)),
                    )
                } else {
                    (Vec::new(), names.clone())
                };
                serde_json::json!({
                    "ordinal":batch_index * 256 + offset, "page":page,
                    "content":chunk, "codes":codes, "terms":terms
                })
            })
            .collect();
        sqlx::query(
            "INSERT INTO document_chunks(version_id,ordinal,page,content,codes,terms)
             SELECT $1,ordinal,page,content,codes,to_tsvector('simple',terms)
             FROM jsonb_to_recordset($2::jsonb)
               AS part(ordinal integer,page integer,content text,codes text[],terms text)",
        )
        .bind(version)
        .bind(sqlx::types::Json(rows))
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

pub(crate) async fn search<'a>(
    executor: impl sqlx::PgExecutor<'a>,
    workspace: &str,
    question: &str,
    code: Option<&str>,
    limit: i64,
) -> Result<Vec<Match>, ApiError> {
    let terms = query_terms(question).join(" OR ");
    sqlx::query_as(
        "SELECT d.path,v.id AS version,c.page,c.content,v.index_mode
         FROM documents d JOIN document_versions v ON v.id=d.active_version
         JOIN document_chunks c ON c.version_id=v.id
         WHERE d.workspace=$1 AND NOT d.withdrawn
         AND (($3::text IS NOT NULL AND c.codes @> ARRAY[$3]) OR
              ($3::text IS NULL AND c.terms @@ websearch_to_tsquery('simple',$2)))
         ORDER BY ts_rank(c.terms,websearch_to_tsquery('simple',$2)) DESC, d.path,c.ordinal LIMIT $4",
    ).bind(workspace).bind(terms).bind(code).bind(limit)
     .fetch_all(executor).await.map_err(database_error)
}

/// Normalized search words of a question, without short words and common
/// Vietnamese question words that would match almost every document.
pub(crate) fn query_terms(question: &str) -> Vec<String> {
    const STOPWORDS: &[&str] = &[
        "huong", "cach", "khong", "cho", "tai", "liet", "tra", "cuu", "xem", "giup", "toi", "minh",
        "nao", "the", "nhu", "duoc", "cua", "cac", "nhung", "mot", "hay", "voi", "trong", "hoi",
        "biet", "muon", "lay", "dau", "nay", "kia", "gium", "dum", "vay",
    ];
    let mut terms: Vec<String> = Vec::new();
    for term in normalize(question).split(|ch: char| !ch.is_alphanumeric()) {
        if term.len() >= 3 && !STOPWORDS.contains(&term) && !terms.iter().any(|old| old == term) {
            terms.push(term.to_owned());
        }
        if terms.len() == 16 {
            break;
        }
    }
    terms
}

/// True when the path and excerpt of a match contain most of the search words.
pub(crate) fn covers(item: &Match, terms: &[String]) -> bool {
    let words: std::collections::HashSet<String> =
        normalize(&format!("{} {}", item.path, item.content))
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
    let found = terms
        .iter()
        .filter(|term| words.contains(term.as_str()))
        .count();
    found > 0 && found * 5 >= terms.len() * 3
}

/// Words of a relative path, so a file can be found by its name even when its
/// content is indexed.
fn path_terms(relative: &str) -> String {
    normalize(relative)
        .chars()
        .map(|ch| if ch.is_alphanumeric() { ch } else { ' ' })
        .collect()
}

pub(crate) fn error_codes(input: &str) -> Vec<String> {
    input
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'))
        .filter(|candidate| {
            candidate.split_once('-').is_some_and(|(prefix, number)| {
                (2..=8).contains(&prefix.len())
                    && prefix.bytes().all(|c| c.is_ascii_alphabetic())
                    && (3..=8).contains(&number.len())
                    && number.bytes().all(|c| c.is_ascii_digit())
            })
        })
        .map(str::to_ascii_uppercase)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn scan_error(_: std::io::Error) -> ApiError {
    (
        StatusCode::CONFLICT,
        "Không đọc được toàn bộ thư mục nguồn. Chỉ mục cũ vẫn còn hiệu lực.",
    )
}

async fn collect_files(root: &FsPath) -> std::io::Result<Vec<PathBuf>> {
    let mut pending = vec![root.to_path_buf()];
    let mut files = Vec::new();
    let mut entries = 0;
    while let Some(directory) = pending.pop() {
        let mut reader = fs::read_dir(directory).await?;
        while let Some(entry) = reader.next_entry().await? {
            entries += 1;
            if entries > MAX_FILES {
                return Err(std::io::Error::other("Too many source entries"));
            }
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).await?;
            if is_link(&metadata) {
                continue;
            }
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file()
                && !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".incoming-")
            {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 || meta.is_symlink()
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn relative_utf8(root: &FsPath, file: &FsPath) -> Option<String> {
    file.strip_prefix(root)
        .ok()?
        .components()
        .map(|segment| segment.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .map(|segments| segments.join("/"))
}

async fn read_source(root: &FsPath, file: &FsPath) -> Result<(Vec<u8>, String), &'static str> {
    let io = |_| "Không đọc được tệp";
    let actual = fs::canonicalize(file).await.map_err(io)?;
    let before = fs::symlink_metadata(file).await.map_err(io)?;
    if actual != file
        || !actual.starts_with(root)
        || is_link(&before)
        || before.len() > SCAN_FILE_BYTES as u64
    {
        return Err("Tệp vượt giới hạn hoặc đường dẫn không hợp lệ");
    }
    let mut bytes = Vec::new();
    fs::File::open(file)
        .await
        .map_err(io)?
        .take(SCAN_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(io)?;
    let after = fs::symlink_metadata(file).await.map_err(io)?;
    if bytes.len() > SCAN_FILE_BYTES
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
        || is_link(&after)
        || fs::canonicalize(file).await.map_err(io)? != actual
    {
        return Err("Tệp đang được cập nhật");
    }
    let digest = format!("v1:{:x}", Sha256::digest(&bytes));
    Ok((bytes, digest))
}

/// Chunks of a file and the chunker that made them.
pub(crate) struct Parsed {
    chunks: Vec<(Option<i32>, String)>,
    chunker: &'static str,
}

/// Plain chunker: lines kept whole up to about 2 000 characters (v1 cut every
/// 1 200 bytes regardless of lines).
const PLAIN_CHUNKER: &str = "plain-2";

/// The chunker a file of this format gets now.
fn current_chunker(format: &str) -> &'static str {
    if crate::structured::handles(format) {
        crate::structured::CHUNKER
    } else if format == "pdf" {
        crate::pdf_sections::CHUNKER
    } else {
        PLAIN_CHUNKER
    }
}

async fn source_text(
    bytes: &[u8],
    format: &str,
    ocr: Option<&crate::ocr::Ocr>,
) -> Result<Option<Parsed>, &'static str> {
    let plain = |text: String, paged: bool| Parsed {
        chunks: chunks(&text, paged),
        chunker: PLAIN_CHUNKER,
    };
    if let Some(chunks) = structured_chunks(bytes, format).await {
        return Ok(Some(Parsed {
            chunks,
            chunker: crate::structured::CHUNKER,
        }));
    }
    Ok(plain_text(bytes, format, ocr).await?.map(|(text, paged)| {
        if format != "pdf" {
            return plain(text, paged);
        }
        // PDFs are split by section; without headings, by page after
        // the same clean-up (running headers, contents, Korean lines).
        let parts = match crate::pdf_sections::chunk(&text) {
            Ok(parts) if !parts.is_empty() => parts,
            Err(pages) if pages.chars().any(char::is_alphabetic) => chunks(&pages, true),
            _ => chunks(&text, true),
        };
        Parsed {
            chunks: parts,
            chunker: crate::pdf_sections::CHUNKER,
        }
    }))
}

/// Structured chunks for Word and PowerPoint; any failure falls back to the
/// plain extractor so the file stays searchable.
async fn structured_chunks(bytes: &[u8], format: &str) -> Option<Vec<(Option<i32>, String)>> {
    if !crate::structured::handles(format) {
        return None;
    }
    let (bytes, name, kind) = (
        bytes.to_vec(),
        format!("document.{format}"),
        format.to_owned(),
    );
    let task = tokio::task::spawn_blocking(move || crate::structured::chunk(bytes, &name, &kind));
    match tokio::time::timeout(Duration::from_secs(120), task).await {
        Ok(Ok(Ok(chunks))) => Some(chunks),
        Ok(Ok(Err(error))) => {
            eprintln!("Structured chunking failed, using plain chunks: {error}");
            None
        }
        _ => {
            eprintln!("Structured chunking timed out or panicked, using plain chunks");
            None
        }
    }
}

async fn plain_text(
    bytes: &[u8],
    format: &str,
    ocr: Option<&crate::ocr::Ocr>,
) -> Result<Option<(String, bool)>, &'static str> {
    if crate::office::supports(format) {
        let bytes = bytes.to_vec();
        let format = format.to_owned();
        let (text, paged) =
            tokio::task::spawn_blocking(move || crate::office::extract(&bytes, &format))
                .await
                .map_err(|_| "Không đọc được tệp Office")??;
        return Ok((!text.trim().is_empty()).then_some((text, paged)));
    }
    let result = match format {
        "txt" | "md" | "csv" | "tsv" | "log" | "json" | "xml" | "yaml" | "yml" | "ini" => {
            return extract_text(bytes, false)
                .await
                .map(|text| Some((text, false)))
        }
        "pdf" if bytes.starts_with(b"%PDF-") => extract_text(bytes, true).await,
        "png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Err("Ảnh cần dịch vụ OCR local"),
        "jpg" | "jpeg" if bytes.starts_with(b"\xff\xd8\xff") => Err("Ảnh cần dịch vụ OCR local"),
        "pdf" | "png" | "jpg" | "jpeg" => return Err("Nội dung khác với định dạng được khai báo"),
        _ => return Ok(None),
    };
    match (result, ocr) {
        (Err(_), Some(ocr)) => {
            let text = ocr.extract(bytes, format).await?;
            if text.trim().is_empty() {
                return Err("OCR không tìm thấy văn bản");
            }
            Ok(Some((text, true)))
        }
        (Ok(text), _) => Ok(Some((text, true))),
        (Err(_), None) => Ok(None),
    }
}

async fn extract_text(bytes: &[u8], pdf: bool) -> Result<String, &'static str> {
    let text = if pdf {
        tokio::time::timeout(Duration::from_secs(12), pdf_text(bytes))
            .await
            .map_err(|_| "Hết thời gian đọc PDF")??
    } else {
        if bytes.len() > TEXT_BYTES {
            return Err("Văn bản vượt giới hạn trích xuất");
        }
        String::from_utf8(bytes.to_vec()).map_err(|_| "Tệp văn bản phải dùng UTF-8")?
    };
    if text.trim().is_empty() {
        return Err(if pdf {
            "PDF chưa có lớp chữ, cần OCR"
        } else {
            "Tệp không có nội dung"
        });
    }
    Ok(text
        .replace('\0', "")
        .trim_start_matches('\u{feff}')
        .to_owned())
}

/// Removes a temporary file when dropped, including when extraction times out.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn pdf_text(bytes: &[u8]) -> Result<String, &'static str> {
    let io = |_| "Không trích xuất được PDF bằng pdftotext";
    // The PDF is passed as a file: Xpdf's pdftotext (bundled with Git for
    // Windows) cannot read a PDF from stdin, only Poppler's can.
    let input = TempFile(std::env::temp_dir().join(format!("ops-pdf-{}.pdf", Uuid::new_v4())));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&input.0)
        .await
        .map_err(io)?;
    file.write_all(bytes).await.map_err(io)?;
    file.flush().await.map_err(io)?;
    drop(file);
    let mut child = Command::new("pdftotext")
        .args(["-enc", "UTF-8"])
        .arg(&input.0)
        .arg("-")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(io)?;
    let mut output = child
        .stdout
        .take()
        .ok_or("Thiếu đầu ra PDF")?
        .take(TEXT_BYTES as u64 + 1);
    let mut text = Vec::new();
    output.read_to_end(&mut text).await.map_err(io)?;
    drop(output);
    if text.len() > TEXT_BYTES || !child.wait().await.map_err(io)?.success() {
        return Err("PDF lỗi hoặc vượt giới hạn trích xuất");
    }
    // Xpdf writes characters outside the BMP (emoji) as UTF-16 surrogates
    // encoded one by one, which is not valid UTF-8; drop them instead of
    // rejecting the whole PDF.
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// Splits text into chunks of whole lines (paragraphs for Office files, text
/// lines for PDFs) up to `CHUNK_CHARS` characters. A line longer than that is
/// split at sentence ends, then at words. PDF pages (form feeds) never share a
/// chunk, so each chunk keeps its page number.
fn chunks(text: &str, pdf: bool) -> Vec<(Option<i32>, String)> {
    const CHUNK_CHARS: usize = 2_000;
    let mut chunks = Vec::new();
    for (index, page) in text.split('\u{c}').enumerate() {
        let location = pdf.then_some(index as i32 + 1);
        let mut block = String::new();
        let mut size = 0;
        for line in page.lines() {
            // Collapse spaces and cut absurdly long "words" (base64, dumps).
            let words: Vec<&str> = line
                .split_whitespace()
                .map(|word| {
                    let end = word.char_indices().nth(300).map_or(word.len(), |(i, _)| i);
                    &word[..end]
                })
                .collect();
            if words.is_empty() {
                continue;
            }
            for piece in pieces(&words.join(" "), CHUNK_CHARS) {
                let length = piece.chars().count();
                if size + length + 1 > CHUNK_CHARS && !block.is_empty() {
                    chunks.push((location, std::mem::take(&mut block)));
                    size = 0;
                }
                if !block.is_empty() {
                    block.push('\n');
                    size += 1;
                }
                block.push_str(&piece);
                size += length;
            }
        }
        if !block.is_empty() {
            chunks.push((location, block));
        }
    }
    chunks
}

/// A line split into pieces of at most `limit` characters, at sentence ends
/// when possible, otherwise between words.
pub(crate) fn pieces(line: &str, limit: usize) -> Vec<String> {
    if line.chars().count() <= limit {
        return vec![line.to_owned()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut size = 0;
    for word in line.split(' ') {
        let length = word.chars().count();
        let sentence_end = current.ends_with(['.', '!', '?', ';', ':']);
        if (size + length + 1 > limit || (sentence_end && size > limit * 3 / 4))
            && !current.is_empty()
        {
            out.push(std::mem::take(&mut current));
            size = 0;
        }
        if !current.is_empty() {
            current.push(' ');
            size += 1;
        }
        current.push_str(word);
        size += length;
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_upload_preserves_nested_names_and_rejects_unsafe_paths() {
        let upload = |path: &str| Upload {
            name: "bản ghi.txt".into(),
            relative_path: Some(path.into()),
            batch: Some(Uuid::nil()),
        };
        assert_eq!(
            folder_upload_path(&upload("Kho/Tháng 12/bản ghi.txt"))
                .unwrap()
                .unwrap(),
            "Kho-00000000-0000-0000-0000-000000000000/Tháng 12/bản ghi.txt"
        );
        for path in [
            "../bản ghi.txt",
            "Kho/../bản ghi.txt",
            "/Kho/bản ghi.txt",
            "Kho/C:\\dir/bản ghi.txt",
            "Kho/NUL/bản ghi.txt",
            "Kho/.incoming-fake/bản ghi.txt",
            "Kho/khác.txt",
        ] {
            assert!(folder_upload_path(&upload(path)).is_err(), "{path}");
        }
    }

    #[test]
    fn normalizes_vietnamese_and_extracts_only_complete_error_codes() {
        assert_eq!(normalize("ĐIỀU ÁP"), "dieu ap");
        assert_eq!(
            error_codes("elt-0005; ELT-0005, ELT-0005-B, ZZ-123"),
            ["ELT-0005", "ZZ-123"]
        );
    }

    #[test]
    fn general_question_matches_a_file_by_its_name() {
        let terms = query_terms("tra cứu báo cáo doanh thu");
        assert_eq!(terms, ["bao", "cao", "doanh", "thu"]);
        let item = |path: &str, content: &str| Match {
            path: path.into(),
            version: Uuid::nil(),
            page: None,
            content: content.into(),
            index_mode: "content".into(),
        };
        assert!(covers(
            &item("Bao-Cao-Doanh-Thu-2026.xlsx", "A1=Tháng | B1=Tổng"),
            &terms
        ));
        assert!(!covers(&item("kho-hang.xlsx", "Báo giá thu mua"), &terms));
        assert!(query_terms("tra cứu giúp tôi").is_empty());
        assert_eq!(path_terms("Kho/Báo-Cáo.xlsx"), "kho bao cao xlsx");
    }

    #[test]
    fn plain_chunks_keep_lines_whole() {
        let first = "aaaaaaaaa ".repeat(150).trim_end().to_owned();
        let second = "bbbbbbbbb ".repeat(80).trim_end().to_owned();
        let parts = chunks(&format!("{first}\n{second}\nNgắn"), false);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].1, first);
        assert_eq!(parts[1].1, format!("{second}\nNgắn"));
        let long = "Câu một dài. ".repeat(300);
        for (_, part) in chunks(&long, false) {
            assert!(part.chars().count() <= 2_000);
            assert!(part.ends_with('.'), "{part}");
        }
    }

    #[test]
    fn pdf_chunks_keep_the_page_and_unicode() {
        assert_eq!(
            chunks("Máy A\u{c}Máy B\u{c}", true),
            [(Some(1), "Máy A".into()), (Some(2), "Máy B".into())]
        );
    }
}
