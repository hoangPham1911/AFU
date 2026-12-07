use std::{collections::HashSet, env, sync::Arc};

use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ApiError;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Operator,
    Reviewer,
    Admin,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Actor {
    pub id: String,
    pub workspace: String,
    pub role: Role,
}

impl Actor {
    pub fn admin(&self) -> Result<(), ApiError> {
        if self.role == Role::Admin {
            Ok(())
        } else {
            Err(forbidden())
        }
    }

    pub fn reviewer(&self) -> Result<(), ApiError> {
        if self.role != Role::Operator {
            Ok(())
        } else {
            Err(forbidden())
        }
    }
}

#[derive(Deserialize)]
struct Account {
    #[serde(flatten)]
    actor: Actor,
    token: String,
}

#[derive(Clone)]
pub(crate) struct Auth(Arc<Vec<([u8; 32], Actor)>>);

impl Auth {
    pub fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        let accounts: Vec<Account> = match env::var("APP_ACCOUNTS_JSON") {
            Ok(json) => serde_json::from_str(&json)
                .map_err(|_| "APP_ACCOUNTS_JSON must contain a valid account list")?,
            Err(env::VarError::NotPresent) if env::var("APP_DEMO").as_deref() == Ok("1") => [
                ("operator", "demo-operator", Role::Operator),
                ("reviewer", "demo-reviewer", Role::Reviewer),
                ("admin", "demo-admin", Role::Admin),
                ("operator", "demo-other", Role::Operator),
            ]
            .into_iter()
            .map(|(id, token, role)| Account {
                actor: Actor {
                    id: id.into(),
                    workspace: if token == "demo-other" {
                        "other"
                    } else {
                        "demo"
                    }
                    .into(),
                    role,
                },
                token: token.into(),
            })
            .collect(),
            Err(_) => {
                return Err("Set APP_ACCOUNTS_JSON or enable APP_DEMO for a local demo".into())
            }
        };
        let mut identities = HashSet::new();
        let mut tokens = HashSet::new();
        let mut records = Vec::new();
        if accounts.is_empty() {
            return Err("At least one account is required".into());
        }
        for account in accounts {
            let actor = account.actor;
            let digest: [u8; 32] = Sha256::digest(account.token.as_bytes()).into();
            if !slug(&actor.id)
                || !slug(&actor.workspace)
                || account.token.len() < 10
                || !account.token.bytes().all(|byte| byte.is_ascii_graphic())
                || !identities.insert((actor.workspace.clone(), actor.id.clone()))
                || !tokens.insert(digest)
            {
                return Err("Check account IDs, workspace names and unique tokens".into());
            }
            records.push((digest, actor));
        }
        Ok(Self(Arc::new(records)))
    }
}

pub(crate) async fn authorize(
    State(auth): State<Auth>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let token = request
        .headers()
        .get("authorization")
        .and_then(|header| header.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or((StatusCode::UNAUTHORIZED, "Hãy nhập mã truy cập"))?;
    let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let actor = auth
        .0
        .iter()
        .find(|(expected, _)| {
            expected
                .iter()
                .zip(digest)
                .fold(0u8, |difference, (a, b)| difference | (*a ^ b))
                == 0
        })
        .map(|(_, actor)| actor.clone())
        .ok_or((StatusCode::UNAUTHORIZED, "Mã truy cập không hợp lệ"))?;
    request.extensions_mut().insert(actor);
    Ok(next.run(request).await)
}

pub(crate) fn slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn forbidden() -> ApiError {
    (
        StatusCode::FORBIDDEN,
        "Tài khoản không có quyền thực hiện thao tác này",
    )
}
