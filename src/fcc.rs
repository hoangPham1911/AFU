use std::{
    env,
    time::{Duration, Instant},
};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::{ApiError, Turn};

const CONTEXT_BYTES: usize = 12_000;
const RESPONSE_BYTES: usize = 256 * 1024;
const MAX_ATTEMPTS: usize = 4;
const TOTAL_BUDGET: Duration = Duration::from_secs(45);
const DEFAULT_URL: &str = "http://127.0.0.1:8082/v1/chat/completions";

/// Model class chosen for a question. Light models answer lookups and short
/// questions; strong models (GPT, Claude, Gemini class) handle analysis,
/// comparison, calculation and long multi-part questions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    Light,
    Strong,
}

impl Tier {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Tier::Light => "light",
            Tier::Strong => "strong",
        }
    }

    fn other(self) -> Self {
        match self {
            Tier::Light => Tier::Strong,
            Tier::Strong => Tier::Light,
        }
    }
}

/// An OpenAI-compatible chat endpoint and the models to try on it, in order.
#[derive(Clone)]
struct Route {
    url: String,
    token: Option<String>,
    models: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct Fcc {
    client: reqwest::Client,
    light: Option<Route>,
    strong: Option<Route>,
    /// Daily token allowance for the strong tier; above it questions use the
    /// light tier.
    pub(crate) strong_daily_tokens: Option<i64>,
}

/// Result of one completed model call.
pub(crate) struct Completion {
    pub answer: String,
    pub model: Option<String>,
    pub usage: Option<Usage>,
    pub tier: Tier,
    /// Why this tier was used, shown with the answer.
    pub reason: String,
}

#[derive(Debug, PartialEq, Serialize)]
struct Message<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct Request<'a> {
    model: &'a str,
    messages: &'a [Message<'a>],
    max_tokens: u16,
}

#[derive(Deserialize)]
struct Response {
    model: Option<String>,
    choices: Vec<Choice>,
    usage: Option<Usage>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub(crate) struct Usage {
    #[serde(alias = "input_tokens")]
    pub(crate) prompt_tokens: Option<i64>,
    #[serde(alias = "output_tokens")]
    pub(crate) completion_tokens: Option<i64>,
}

#[derive(Deserialize)]
struct Choice {
    message: Reply,
}

#[derive(Deserialize)]
struct Reply {
    content: Option<String>,
}

fn list(name: &str) -> Vec<String> {
    let mut models: Vec<String> = Vec::new();
    for model in env::var(name).unwrap_or_default().split(',') {
        let model = model.trim();
        if !model.is_empty() && !models.iter().any(|old| old == model) {
            models.push(model.to_owned());
        }
    }
    models
}

fn route(prefix: &str, models: Vec<String>) -> Option<Route> {
    if models.is_empty() {
        return None;
    }
    let value = |name: &str| {
        env::var(name)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    Some(Route {
        url: value(&format!("FCC_{prefix}_URL"))
            .or_else(|| value("FCC_CHAT_URL"))
            .unwrap_or_else(|| DEFAULT_URL.into()),
        token: value(&format!("FCC_{prefix}_TOKEN")).or_else(|| value("FCC_PROXY_TOKEN")),
        models,
    })
}

/// Picks the tier for a question. Hard questions need reasoning or exact
/// figures: analysis, comparison, causes, calculations and aggregates, plans,
/// several questions at once, or long input.
pub(crate) fn assess(question: &str, has_documents: bool) -> (Tier, &'static str) {
    const REASONING: &[&str] = &[
        "phan tich",
        "so sanh",
        "doi chieu",
        "danh gia",
        "tai sao",
        "vi sao",
        "giai thich",
        "nguyen nhan",
        "suy luan",
        "chung minh",
        "de xuat",
        "ke hoach",
        "chien luoc",
        "toi uu",
        "du bao",
        "xu huong",
        "rui ro",
        "uu nhuoc",
        "compare",
        "analy",
        "explain",
        "why",
        "evaluate",
        "reason",
        "strategy",
        "forecast",
    ];
    const FIGURES: &[&str] = &[
        "tinh toan",
        "tinh tong",
        "tong cong",
        "trung binh",
        "ty le",
        "phan tram",
        "lon nhat",
        "nho nhat",
        "cao nhat",
        "thap nhat",
        "chenh lech",
        "tang truong",
        "bao nhieu",
        "calculate",
        "average",
        "percent",
        "total",
    ];
    let normalized = crate::documents::normalize(question);
    let contains = |words: &[&str]| words.iter().any(|word| normalized.contains(word));
    if question.chars().count() >= 600 {
        return (Tier::Strong, "câu hỏi dài");
    }
    if contains(REASONING) {
        return (Tier::Strong, "cần phân tích, suy luận");
    }
    if contains(FIGURES) {
        return (
            Tier::Strong,
            if has_documents {
                "cần tính toán chính xác trên tài liệu"
            } else {
                "cần tính toán chính xác"
            },
        );
    }
    if question.matches('?').count() >= 2 {
        return (Tier::Strong, "nhiều câu hỏi trong một lượt");
    }
    let numbers = question
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .count();
    if numbers >= 3 {
        return (Tier::Strong, "nhiều số liệu cần xử lý");
    }
    (Tier::Light, "câu hỏi đơn giản")
}

impl Fcc {
    pub(crate) fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        // FCC_MODEL / FCC_FALLBACK_MODELS / FCC_STRONG_MODEL remain accepted.
        let mut light = list("FCC_LIGHT_MODELS");
        if light.is_empty() {
            light = list("FCC_MODEL");
            for model in list("FCC_FALLBACK_MODELS") {
                if !light.contains(&model) {
                    light.push(model);
                }
            }
        }
        let mut strong = list("FCC_STRONG_MODELS");
        if strong.is_empty() {
            strong = list("FCC_STRONG_MODEL");
        }
        if light.is_empty() && strong.is_empty() {
            return Err(
                "Set FCC_LIGHT_MODELS and/or FCC_STRONG_MODELS (or FCC_MODEL) to model ids configured in FCC"
                    .into(),
            );
        }
        let strong_daily_tokens = match env::var("APP_STRONG_DAILY_TOKENS") {
            Ok(value) if !value.trim().is_empty() => Some(value.trim().parse::<i64>()?),
            _ => None,
        };
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(40))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            light: route("LIGHT", light),
            strong: route("STRONG", strong),
            strong_daily_tokens,
        })
    }

    /// Model ids per tier, for the status page.
    pub(crate) fn models(&self, tier: Tier) -> Vec<String> {
        self.route(tier)
            .map(|route| route.models.clone())
            .unwrap_or_default()
    }

    fn route(&self, tier: Tier) -> Option<&Route> {
        match tier {
            Tier::Light => self.light.as_ref(),
            Tier::Strong => self.strong.as_ref(),
        }
    }

    /// Calls the models of `tier` in order, then the other tier, moving on
    /// after rate limits, outages and timeouts within the attempt and time
    /// budget. `strong_allowed` is false once the strong tier's daily budget
    /// is spent.
    pub(crate) async fn complete<'a>(
        &self,
        history: impl IntoIterator<Item = &'a Turn>,
        question: &'a str,
        context: Option<&'a str>,
        strong_allowed: bool,
    ) -> Result<Completion, ApiError> {
        let messages = build_messages(history, question, context);
        let (wanted, mut reason) = assess(question, context.is_some());
        let mut first = wanted;
        if wanted == Tier::Strong && !strong_allowed && self.light.is_some() {
            first = Tier::Light;
            reason = "đã hết ngân sách model mạnh trong ngày";
        }
        let mut candidates: Vec<(Tier, &Route, &str)> = Vec::new();
        for tier in [first, first.other()] {
            // The strong tier is skipped entirely once its budget is spent.
            if tier == Tier::Strong && !strong_allowed {
                continue;
            }
            if let Some(route) = self.route(tier) {
                for model in &route.models {
                    if candidates.len() < MAX_ATTEMPTS {
                        candidates.push((tier, route, model));
                    }
                }
            }
        }
        if candidates.is_empty() {
            return Err(if strong_allowed {
                (StatusCode::SERVICE_UNAVAILABLE, "Chưa cấu hình model FCC")
            } else {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    "Đã hết ngân sách model trong ngày",
                )
            });
        }
        let started = Instant::now();
        let mut last = Err((StatusCode::SERVICE_UNAVAILABLE, "Chưa cấu hình model FCC"));
        for (index, (tier, route, model)) in candidates.iter().enumerate() {
            let remaining = TOTAL_BUDGET.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            let per_call = if candidates.len() == 1 {
                Duration::from_secs(25)
            } else if *tier == Tier::Strong {
                Duration::from_secs(20)
            } else {
                Duration::from_secs(10)
            };
            last = self
                .call(route, model, &messages, per_call.min(remaining))
                .await
                .map(|(answer, reported, usage)| Completion {
                    answer,
                    model: reported.or_else(|| Some((*model).to_owned())),
                    usage,
                    tier: *tier,
                    reason: if index == 0 {
                        reason.to_owned()
                    } else if *tier == first {
                        format!("{reason}; chuyển sang model dự phòng")
                    } else {
                        format!("{reason}; chuyển sang model dự phòng ở tầng khác")
                    },
                });
            match &last {
                Err((status, _))
                    if index + 1 < candidates.len()
                        && matches!(
                            *status,
                            StatusCode::TOO_MANY_REQUESTS
                                | StatusCode::SERVICE_UNAVAILABLE
                                | StatusCode::GATEWAY_TIMEOUT
                        ) => {}
                _ => return last,
            }
        }
        last
    }

    async fn call<'a>(
        &self,
        route: &Route,
        model: &'a str,
        messages: &'a [Message<'a>],
        timeout: Duration,
    ) -> Result<(String, Option<String>, Option<Usage>), ApiError> {
        let mut request = self
            .client
            .post(&route.url)
            .timeout(timeout)
            .json(&Request {
                model,
                messages,
                max_tokens: 1_024,
            });
        if let Some(token) = &route.token {
            request = request.bearer_auth(token);
        }
        let mut response = request.send().await.map_err(transport_error)?;
        match response.status() {
            StatusCode::TOO_MANY_REQUESTS => {
                return Err((StatusCode::TOO_MANY_REQUESTS, "FCC rate limit"));
            }
            status if status.is_server_error() => {
                return Err((StatusCode::SERVICE_UNAVAILABLE, "FCC route unavailable"));
            }
            status if !status.is_success() => {
                return Err((StatusCode::BAD_GATEWAY, "FCC rejected the request"));
            }
            _ => {}
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            if body.len() + chunk.len() > RESPONSE_BYTES {
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "FCC response exceeds the size limit",
                ));
            }
            body.extend_from_slice(&chunk);
        }
        let response: Response = serde_json::from_slice(&body)
            .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid FCC response"))?;
        let answer = response
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.message.content)
            .filter(|content| !content.trim().is_empty() && !content.contains('\0'))
            .ok_or((StatusCode::BAD_GATEWAY, "Empty or invalid FCC answer"))?;
        let model = response.model.filter(|value| !value.contains('\0'));
        Ok((answer, model, response.usage))
    }
}

/// `context` (instructions and document excerpts) is sent first as a system
/// message and counts against the same byte budget as the history.
fn build_messages<'a>(
    history: impl IntoIterator<Item = &'a Turn>,
    question: &'a str,
    context: Option<&'a str>,
) -> Vec<Message<'a>> {
    let mut bytes = question.len() + context.map_or(0, str::len);
    let mut selected = Vec::new();
    for turn in history {
        bytes += turn.question.len() + turn.answer.len();
        if bytes > CONTEXT_BYTES {
            break;
        }
        selected.push(turn);
    }
    let mut messages = Vec::with_capacity(selected.len() * 2 + 2);
    if let Some(context) = context {
        messages.push(Message {
            role: "system",
            content: context,
        });
    }
    for turn in selected.into_iter().rev() {
        messages.push(Message {
            role: "user",
            content: &turn.question,
        });
        messages.push(Message {
            role: "assistant",
            content: &turn.answer,
        });
    }
    messages.push(Message {
        role: "user",
        content: question,
    });
    messages
}

fn transport_error(error: reqwest::Error) -> ApiError {
    if error.is_timeout() {
        (StatusCode::GATEWAY_TIMEOUT, "FCC timed out")
    } else {
        (StatusCode::BAD_GATEWAY, "Cannot call FCC")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(question: &str, answer: &str) -> Turn {
        Turn {
            id: 0,
            question: question.into(),
            answer: answer.into(),
            model: None,
            input_tokens: None,
            output_tokens: None,
            evidence: serde_json::json!([]),
            status: "answered".into(),
            route: None,
            route_reason: None,
            origin: "cloud".into(),
        }
    }

    #[test]
    fn history_is_sent_oldest_first() {
        let history = [turn("Dòng máy A", "Hướng dẫn A"), turn("ELT-0005", "Lỗi E")];
        let messages = build_messages(&history, "Còn máy B?", None);
        let contents: Vec<_> = messages.iter().map(|msg| msg.content).collect();
        assert_eq!(
            contents,
            [
                "ELT-0005",
                "Lỗi E",
                "Dòng máy A",
                "Hướng dẫn A",
                "Còn máy B?"
            ]
        );
    }

    #[test]
    fn context_is_sent_first_as_system_message() {
        let history = [turn("ELT-0005", "Lỗi E")];
        let messages = build_messages(&history, "Doanh thu?", Some("Tài liệu: 42"));
        let roles: Vec<_> = messages.iter().map(|msg| msg.role).collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(messages[0].content, "Tài liệu: 42");
    }

    #[test]
    fn budget_drops_whole_older_turns() {
        let history = [
            turn("ELT-0005", "Lỗi E"),
            turn("Cũ", &"ậ".repeat(CONTEXT_BYTES)),
        ];
        let messages = build_messages(&history, "Còn máy B?", None);
        assert_eq!(messages.len(), 3);
        assert_eq!(
            (messages[0].role, messages[1].role, messages[2].role),
            ("user", "assistant", "user")
        );
    }

    #[tokio::test]
    async fn sends_history_and_accepts_reported_fallback_model() {
        use axum::{http::HeaderMap, routing::post, Json, Router};
        use serde_json::{json, Value};

        let router = Router::new().route(
            "/v1/chat/completions",
            post(
                |headers: HeaderMap, Json(request): Json<Value>| async move {
                    let authorized = headers
                        .get("authorization")
                        .and_then(|value| value.to_str().ok())
                        == Some("Bearer test-token");
                    if !authorized
                        || request["model"] != "primary"
                        || request["messages"]
                            != json!([
                                {"role": "user", "content": "ELT-0005"},
                                {"role": "assistant", "content": "Lỗi E"},
                                {"role": "user", "content": "Còn máy B?"}
                            ])
                    {
                        return (StatusCode::BAD_REQUEST, Json(json!({})));
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                        "model": "fallback",
                        "usage": {"prompt_tokens": 32, "completion_tokens": 9},
                                "choices": [{"message": {"content": "Hướng dẫn B"}}]
                            })),
                    )
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let url = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let fcc = Fcc {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap(),
            light: Some(Route {
                url,
                token: Some("test-token".into()),
                models: vec!["primary".into()],
            }),
            strong: None,
            strong_daily_tokens: None,
        };
        let result = fcc
            .complete(&[turn("ELT-0005", "Lỗi E")], "Còn máy B?", None, true)
            .await
            .unwrap();
        server.abort();
        assert_eq!(
            (result.answer.as_str(), result.model.as_deref(), result.tier),
            ("Hướng dẫn B", Some("fallback"), Tier::Light)
        );
        assert_eq!(
            result.usage,
            Some(Usage {
                prompt_tokens: Some(32),
                completion_tokens: Some(9)
            })
        );
    }

    #[test]
    fn hard_questions_go_to_strong_models() {
        assert_eq!(assess("ELT-0005 là gì?", false).0, Tier::Light);
        assert_eq!(assess("tra cứu báo cáo doanh thu", true).0, Tier::Light);
        assert_eq!(
            assess("So sánh doanh thu quý 1 và quý 2", true).0,
            Tier::Strong
        );
        assert_eq!(
            assess("Tổng doanh thu tháng 3 là bao nhiêu?", true).0,
            Tier::Strong
        );
        assert_eq!(assess("Vì sao máy B hay báo lỗi?", false).0, Tier::Strong);
        assert_eq!(assess("Lỗi gì? Sửa sao?", false).0, Tier::Strong);
        assert_eq!(assess(&"chữ ".repeat(200), false).0, Tier::Strong);
    }

    #[tokio::test]
    async fn strong_tier_falls_back_to_light_and_respects_budget() {
        use axum::{routing::post, Json, Router};
        use serde_json::{json, Value};

        let router = Router::new().route(
            "/v1/chat/completions",
            post(|Json(request): Json<Value>| async move {
                let model = request["model"].as_str().unwrap_or_default().to_owned();
                if model == "strong-busy" {
                    return (StatusCode::TOO_MANY_REQUESTS, Json(json!({})));
                }
                (
                    StatusCode::OK,
                    Json(json!({"choices": [{"message": {"content": format!("from {model}")}}]})),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let url = format!(
            "http://{}/v1/chat/completions",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let route = |models: &[&str]| {
            Some(Route {
                url: url.clone(),
                token: None,
                models: models.iter().map(|m| (*m).to_owned()).collect(),
            })
        };
        let fcc = Fcc {
            client: reqwest::Client::new(),
            light: route(&["light-a"]),
            strong: route(&["strong-busy", "strong-b"]),
            strong_daily_tokens: None,
        };
        let hard = "Phân tích nguyên nhân lỗi";
        let strong = fcc.complete([], hard, None, true).await.unwrap();
        assert_eq!(
            (strong.model.as_deref(), strong.tier),
            (Some("strong-b"), Tier::Strong)
        );
        let easy = fcc.complete([], "Xin chào", None, true).await.unwrap();
        assert_eq!(
            (easy.model.as_deref(), easy.tier),
            (Some("light-a"), Tier::Light)
        );
        let capped = fcc.complete([], hard, None, false).await.unwrap();
        assert_eq!(
            (capped.model.as_deref(), capped.tier),
            (Some("light-a"), Tier::Light)
        );
        assert!(capped.reason.contains("ngân sách"));
        server.abort();
    }
}
