use std::{env, time::Duration};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use reqwest::{
    multipart::{Form, Part},
    Url,
};
use serde::{Deserialize, Serialize};

use crate::{ApiError, App};

#[derive(Clone)]
pub(crate) struct Audio {
    client: reqwest::Client,
    endpoint: Url,
    model: String,
}

#[derive(Deserialize)]
pub(crate) struct Upload {
    format: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Transcript {
    text: String,
}

impl Audio {
    pub fn from_env() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Ok(raw) = env::var("APP_TRANSCRIBE_URL") else {
            return Ok(None);
        };
        Ok(Some(Self {
            endpoint: crate::semantic::loopback(&raw)?,
            model: env::var("APP_TRANSCRIBE_MODEL").unwrap_or_else(|_| "whisper-1".into()),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(45))
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
        }))
    }
}

pub(crate) async fn transcribe(
    State(app): State<App>,
    Query(upload): Query<Upload>,
    bytes: Bytes,
) -> Result<Json<Transcript>, ApiError> {
    let audio = app.audio.as_ref().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "Chưa cấu hình dịch vụ giọng nói local",
    ))?;
    if bytes.is_empty() || bytes.len() > 12 * 1024 * 1024 {
        return Err((StatusCode::BAD_REQUEST, "Tệp âm thanh trống hoặc quá lớn"));
    }
    let mime = match upload.format.as_str() {
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "webm" => "audio/webm",
        _ => return Err((StatusCode::BAD_REQUEST, "Định dạng âm thanh chưa hỗ trợ")),
    };
    let part = Part::bytes(bytes.to_vec())
        .file_name(format!("input.{}", upload.format))
        .mime_str(mime)
        .map_err(unavailable)?;
    let mut transcript: Transcript = audio
        .client
        .post(audio.endpoint.clone())
        .multipart(
            Form::new()
                .text("model", audio.model.clone())
                .part("file", part),
        )
        .send()
        .await
        .map_err(unavailable)?
        .error_for_status()
        .map_err(unavailable)?
        .json()
        .await
        .map_err(unavailable)?;
    transcript.text = transcript.text.trim().to_owned();
    if transcript.text.is_empty() || transcript.text.len() > 4096 || transcript.text.contains('\0')
    {
        return Err((
            StatusCode::BAD_GATEWAY,
            "Bản chép âm thanh trống hoặc quá dài",
        ));
    }
    Ok(Json(transcript))
}

fn unavailable(_: reqwest::Error) -> ApiError {
    (
        StatusCode::BAD_GATEWAY,
        "Dịch vụ giọng nói local không trả kết quả",
    )
}
