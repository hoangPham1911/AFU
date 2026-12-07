use std::{env, time::Duration};

use axum::http::StatusCode;
use reqwest::Url;

use crate::{operations::ErrorRecord, ApiError};

#[derive(Clone)]
pub(crate) struct BusinessApi {
    client: reqwest::Client,
    endpoint: Url,
    token: Option<String>,
}

impl BusinessApi {
    pub fn from_env() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let Ok(raw) = env::var("APP_BUSINESS_API_URL") else {
            return Ok(None);
        };
        let endpoint = match crate::semantic::loopback(&raw) {
            Ok(endpoint) => endpoint,
            Err(error) => {
                let endpoint = Url::parse(&raw)?;
                if !matches!(env::var("APP_ALLOW_BUSINESS_NETWORK").as_deref(), Ok("1"))
                    || endpoint.scheme() != "https"
                    || !endpoint.username().is_empty()
                    || endpoint.password().is_some()
                    || endpoint.fragment().is_some()
                    || endpoint.query().is_some()
                {
                    return Err(error);
                }
                endpoint
            }
        };
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()?;
        Ok(Some(Self {
            client,
            endpoint,
            token: env::var("APP_BUSINESS_API_TOKEN").ok(),
        }))
    }

    pub async fn lookup(
        &self,
        workspace: &str,
        code: &str,
        machine: Option<&str>,
    ) -> Result<Vec<ErrorRecord>, ApiError> {
        const BAD_API: ApiError = (
            StatusCode::BAD_GATEWAY,
            "Nguồn API nghiệp vụ tạm thời không khả dụng",
        );
        let mut call = self
            .client
            .get(self.endpoint.clone())
            .query(&[("workspace", workspace), ("code", code)]);
        if let Some(machine) = machine {
            call = call.query(&[("machine", machine)]);
        }
        if let Some(token) = &self.token {
            call = call.bearer_auth(token);
        }
        let response = call
            .send()
            .await
            .map_err(|_| BAD_API)?
            .error_for_status()
            .map_err(|_| BAD_API)?;
        let records: Vec<ErrorRecord> = response.json().await.map_err(|_| BAD_API)?;
        if records.len() > 12
            || records.iter().any(|record| {
                record.workspace.as_deref() != Some(workspace)
                    || record.code != code
                    || machine.is_some_and(|machine| record.machine != machine)
                    || record.description.len() > 4000
                    || record.description.contains('\0')
            })
        {
            return Err(BAD_API);
        }
        Ok(records)
    }
}
