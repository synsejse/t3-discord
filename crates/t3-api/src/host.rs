//! Direct HTTPS calls to a T3 server through its Cloudflare tunnel:
//! descriptor, bootstrap → environment token exchange, WebSocket tickets.
//! See protocol doc §1.8, §2.4, §3.1.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use serde::Deserialize;
use t3_auth::DpopKey;

use crate::ApiError;

pub const ORCHESTRATION_PROTOCOL_VERSION: u64 = 2;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Descriptor {
    pub environment_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub server_version: Option<String>,
    #[serde(default)]
    pub orchestration_protocol_version: Option<u64>,
    #[serde(default)]
    pub capabilities: serde_json::Value,
}

impl Descriptor {
    pub fn capability(&self, name: &str) -> bool {
        self.capabilities[name].as_bool().unwrap_or(false)
    }
}

pub struct EnvironmentToken {
    pub access_token: String,
    pub expires_at: Instant,
    pub scope: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Deserialize)]
struct TicketResponse {
    ticket: String,
}

pub struct HostClient {
    http: reqwest::Client,
    base: url::Url,
    key: Arc<DpopKey>,
}

impl HostClient {
    pub fn new(http: reqwest::Client, http_base_url: &str, key: Arc<DpopKey>) -> Result<Self, ApiError> {
        let mut s = http_base_url.to_string();
        if !s.ends_with('/') {
            s.push('/');
        }
        let base = url::Url::parse(&s).map_err(|e| ApiError::Protocol(format!("bad endpoint URL: {e}")))?;
        Ok(Self { http, base, key })
    }

    pub fn url(&self, path: &str) -> url::Url {
        self.base.join(path.trim_start_matches('/')).expect("valid host path")
    }

    pub async fn descriptor(&self) -> Result<Descriptor, ApiError> {
        let resp = self.http.get(self.url(".well-known/t3/environment")).send().await?;
        if !resp.status().is_success() {
            return Err(ApiError::from_response("environment descriptor", resp).await);
        }
        Ok(resp.json().await?)
    }

    /// Exchange the relay-issued bootstrap credential for an environment DPoP
    /// access token (~1 h; never renewed on the host).
    pub async fn exchange_bootstrap(&self, credential: &str) -> Result<EnvironmentToken, ApiError> {
        let url = self.url("oauth/token");
        let resp = self
            .http
            .post(url.clone())
            .header("dpop", self.key.proof("POST", url.as_str(), None))
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:token-exchange"),
                ("subject_token", credential),
                ("subject_token_type", "urn:t3:params:oauth:token-type:environment-bootstrap"),
                ("requested_token_type", "urn:ietf:params:oauth:token-type:access_token"),
                ("client_label", "Discord Presence (t3-discord)"),
                ("client_device_type", "desktop"),
                ("client_os", "Linux"),
            ])
            .send()
            .await?;
        if !resp.status().is_success() {
            let err = ApiError::from_response("environment token exchange", resp).await;
            if err.http_code() == Some("connect_approval_pending") {
                return Err(ApiError::ApprovalPending {
                    code: crate::relay::device_verification_code(self.key.thumbprint()),
                });
            }
            return Err(err);
        }
        let t: TokenResponse = resp.json().await?;
        Ok(EnvironmentToken {
            access_token: t.access_token,
            expires_at: Instant::now() + Duration::from_secs(t.expires_in.unwrap_or(3600)),
            scope: t.scope,
        })
    }

    /// One-shot WebSocket ticket (5 min). Falls back to the pre-audience path on 404.
    pub async fn websocket_ticket(&self, token: &EnvironmentToken) -> Result<String, ApiError> {
        for path in ["api/auth/websocket-ticket/rpc", "api/auth/websocket-ticket"] {
            let url = self.url(path);
            let resp = self
                .http
                .post(url.clone())
                .header(reqwest::header::AUTHORIZATION, format!("DPoP {}", token.access_token))
                .header("dpop", self.key.proof("POST", url.as_str(), Some(&token.access_token)))
                .send()
                .await?;
            if resp.status() == reqwest::StatusCode::NOT_FOUND {
                continue;
            }
            if !resp.status().is_success() {
                return Err(ApiError::from_response("websocket ticket", resp).await);
            }
            return Ok(resp.json::<TicketResponse>().await?.ticket);
        }
        Err(ApiError::Incompatible("server has no websocket-ticket endpoint".into()))
    }

    /// Build the `/ws` URL (with ticket + DPoP proof) for `ws_base_url`.
    pub fn socket_url(&self, ws_base_url: &str, ticket: &str) -> Result<url::Url, ApiError> {
        let mut u = url::Url::parse(ws_base_url).map_err(|e| ApiError::Protocol(format!("bad ws URL: {e}")))?;
        if u.path().is_empty() || u.path() == "/" {
            u.set_path("/ws");
        }
        let proof = self.key.proof("GET", u.as_str(), Some(ticket));
        u.query_pairs_mut()
            .append_pair("orchestrationProtocol", &ORCHESTRATION_PROTOCOL_VERSION.to_string())
            .append_pair("wsTicket", ticket)
            .append_pair("dpop", &proof)
            .append_pair("clientSurface", "desktop")
            .append_pair("clientDeviceType", "desktop")
            .append_pair("clientOs", "Linux")
            .append_pair("connectionMethod", "relay");
        Ok(u)
    }
}
