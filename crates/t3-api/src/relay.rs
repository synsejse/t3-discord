//! T3 Connect relay (control plane): environment discovery, relay DPoP token
//! exchange and per-environment connect grants. See protocol doc §1.6, §2.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::Deserialize;
use t3_auth::{AuthSession, DpopKey};
use tokio::sync::Mutex as AsyncMutex;

use crate::ApiError;

pub const DEFAULT_RELAY_URL: &str = "https://relay.t3.codes/";
/// The relay only knows the official client ids; `t3-web` is the one with the
/// least privileges that can connect (`environment:connect environment:status`).
const RELAY_CLIENT_ID: &str = "t3-web";
const RELAY_SCOPES: &str = "environment:connect environment:status";

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub http_base_url: String,
    pub ws_base_url: String,
    #[serde(default)]
    pub provider_kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayEnvironment {
    pub environment_id: String,
    #[serde(default)]
    pub label: Option<String>,
    pub endpoint: Endpoint,
    #[serde(default)]
    pub linked_at: Option<String>,
}

impl RelayEnvironment {
    pub fn display_name(&self) -> String {
        self.label.clone().unwrap_or_else(|| self.environment_id.clone())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentStatus {
    pub status: String,
    #[serde(default)]
    pub offline_reason: Option<String>,
    #[serde(default)]
    pub error: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectGrant {
    pub environment_id: String,
    pub endpoint: Endpoint,
    pub credential: String,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Deserialize)]
struct EnvironmentList {
    environments: Vec<RelayEnvironment>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

pub struct RelayClient {
    http: reqwest::Client,
    base: url::Url,
    auth: Arc<AuthSession>,
    key: Arc<DpopKey>,
    token: Mutex<Option<(String, Instant)>>,
    exchange_lock: AsyncMutex<()>,
}

impl RelayClient {
    pub fn new(http: reqwest::Client, base: url::Url, auth: Arc<AuthSession>) -> Self {
        let key = auth.dpop_key();
        Self {
            http,
            base,
            auth,
            key,
            token: Mutex::new(None),
            exchange_lock: AsyncMutex::new(()),
        }
    }

    pub fn dpop_key(&self) -> &Arc<DpopKey> {
        &self.key
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    fn url(&self, path: &str) -> url::Url {
        self.base.join(path.trim_start_matches('/')).expect("valid relay path")
    }

    /// `GET /v1/environments` with a fresh Clerk relay JWT.
    pub async fn list_environments(&self) -> Result<Vec<RelayEnvironment>, ApiError> {
        for attempt in 0..2 {
            let jwt = self.auth.relay_jwt().await?;
            let resp = self.http.get(self.url("v1/environments")).bearer_auth(jwt).send().await?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                self.auth.invalidate_jwt();
                continue;
            }
            if !resp.status().is_success() {
                return Err(ApiError::from_response("listing environments", resp).await);
            }
            return Ok(resp.json::<EnvironmentList>().await?.environments);
        }
        unreachable!()
    }

    /// Cached relay DPoP access token (30 min), exchanged from a Clerk JWT.
    pub async fn access_token(&self) -> Result<String, ApiError> {
        if let Some(t) = self.cached_token() {
            return Ok(t);
        }
        let _guard = self.exchange_lock.lock().await;
        if let Some(t) = self.cached_token() {
            return Ok(t);
        }
        let url = self.url("v1/client/dpop-token");
        let mut last_err = None;
        for attempt in 0..2 {
            let jwt = self.auth.relay_jwt().await?;
            let resource = self.base.as_str().trim_end_matches('/').to_string();
            let resp = self
                .http
                .post(url.clone())
                .header("dpop", self.key.proof("POST", url.as_str(), None))
                .form(&[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:token-exchange"),
                    ("subject_token", jwt.as_str()),
                    ("subject_token_type", "urn:ietf:params:oauth:token-type:jwt"),
                    ("requested_token_type", "urn:ietf:params:oauth:token-type:access_token"),
                    ("resource", resource.as_str()),
                    ("scope", RELAY_SCOPES),
                    ("client_id", RELAY_CLIENT_ID),
                ])
                .send()
                .await?;
            if resp.status().is_success() {
                let t: TokenResponse = resp.json().await?;
                let ttl = Duration::from_secs(t.expires_in.unwrap_or(1800));
                // Refresh a little early.
                let valid_until = Instant::now() + ttl.saturating_sub(Duration::from_secs(30));
                *self.token.lock().unwrap() = Some((t.access_token.clone(), valid_until));
                return Ok(t.access_token);
            }
            let err = ApiError::from_response("relay token exchange", resp).await;
            if attempt == 0 && matches!(err, ApiError::Http { status: 401, .. }) {
                self.auth.invalidate_jwt();
                last_err = Some(err);
                continue;
            }
            return Err(err);
        }
        Err(last_err.expect("loop sets error"))
    }

    fn cached_token(&self) -> Option<String> {
        let g = self.token.lock().unwrap();
        g.as_ref().filter(|(_, until)| Instant::now() < *until).map(|(t, _)| t.clone())
    }

    pub fn invalidate_token(&self) {
        *self.token.lock().unwrap() = None;
    }

    async fn dpop_post(
        &self,
        what: &'static str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<reqwest::Response, ApiError> {
        let url = self.url(path);
        for attempt in 0..2 {
            let token = self.access_token().await?;
            let mut req = self
                .http
                .post(url.clone())
                .header(reqwest::header::AUTHORIZATION, format!("DPoP {token}"))
                .header("dpop", self.key.proof("POST", url.as_str(), Some(&token)));
            if let Some(b) = &body {
                req = req.json(b);
            }
            let resp = req.send().await?;
            if resp.status().is_success() {
                return Ok(resp);
            }
            let err = ApiError::from_response(what, resp).await;
            if attempt == 0 && matches!(err, ApiError::Http { status: 401, .. }) {
                self.invalidate_token();
                continue;
            }
            if err.http_code() == Some("connect_approval_pending") {
                return Err(ApiError::ApprovalPending {
                    code: device_verification_code(self.key.thumbprint()),
                });
            }
            return Err(err);
        }
        unreachable!()
    }

    /// `POST /v1/environments/{id}/status` (cheap online check).
    pub async fn environment_status(&self, environment_id: &str) -> Result<EnvironmentStatus, ApiError> {
        let resp = self
            .dpop_post("environment status", &format!("v1/environments/{environment_id}/status"), None)
            .await?;
        Ok(resp.json().await?)
    }

    /// `POST /v1/environments/{id}/connect`: the relay asks the host for a
    /// short-lived bootstrap credential bound to our key.
    pub async fn connect(&self, environment_id: &str) -> Result<ConnectGrant, ApiError> {
        let body = serde_json::json!({ "clientKeyThumbprint": self.key.thumbprint() });
        let resp = self
            .dpop_post("environment connect", &format!("v1/environments/{environment_id}/connect"), Some(body))
            .await?;
        Ok(resp.json().await?)
    }
}

/// The `XXXX-XXXX` code T3 shows when approving a new device
/// (`connectDeviceVerificationCode` in `packages/contracts/src/auth.ts`).
pub fn device_verification_code(thumbprint: &str) -> String {
    const B64URL: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    const OUT: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
    let chars: String = thumbprint
        .chars()
        .take(8)
        .map(|c| OUT[B64URL.find(c).unwrap_or(0) % 32] as char)
        .collect();
    if chars.len() == 8 {
        format!("{}-{}", &chars[..4], &chars[4..])
    } else {
        chars
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_code_shape() {
        let c = device_verification_code("AbCd-_09xyz");
        assert_eq!(c.len(), 9);
        assert_eq!(&c[4..5], "-");
        // 'A' -> index 0 -> '2'
        assert!(c.starts_with('2'));
    }
}
