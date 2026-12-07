use std::{env, time::Duration};

use reqwest::Url;
use serde::Deserialize;

#[derive(Clone)]
pub(crate) struct Ocr {
    client: reqwest::Client,
    endpoint: Url,
}

#[derive(Deserialize)]
struct Page {
    page: usize,
    text: String,
    confidence: f32,
}

impl Ocr {
    pub fn from_env() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Ok(raw) = env::var("APP_OCR_URL") else {
            return Ok(None);
        };
        Ok(Some(Self {
            endpoint: crate::semantic::loopback(&raw)?,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(45))
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
        }))
    }

    pub async fn extract(&self, bytes: &[u8], format: &str) -> Result<String, &'static str> {
        const ERROR: &str = "Dịch vụ OCR local không trả kết quả hợp lệ";
        let media = match format {
            "pdf" => "application/pdf",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            _ => return Err("Định dạng OCR chưa hỗ trợ"),
        };
        let pages: Vec<Page> = self
            .client
            .post(self.endpoint.clone())
            .header(reqwest::header::CONTENT_TYPE, media)
            .body(bytes.to_vec())
            .send()
            .await
            .map_err(|_| ERROR)?
            .error_for_status()
            .map_err(|_| ERROR)?
            .json()
            .await
            .map_err(|_| ERROR)?;
        if pages.is_empty() || pages.len() > 200 {
            return Err(ERROR);
        }
        let mut text = Vec::new();
        let mut bytes = 0;
        for (index, page) in pages.into_iter().enumerate() {
            if page.page != index + 1 || !page.confidence.is_finite() || page.confidence > 1.0 {
                return Err(ERROR);
            }
            if page.confidence < 0.70 {
                return Err("OCR có độ tin cậy thấp. Cần rà tệp trước khi lập chỉ mục.");
            }
            bytes += page.text.len();
            if bytes > 2 * 1024 * 1024 || page.text.contains(['\0', '\u{c}']) {
                return Err(ERROR);
            }
            text.push(page.text);
        }
        Ok(text.join("\u{c}"))
    }
}
