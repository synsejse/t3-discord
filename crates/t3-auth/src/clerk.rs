//! Minimal Clerk Frontend API client in **native** mode (no cookies): the
//! client is identified by a "client JWT" sent as `Authorization: Bearer` and
//! rotated through the `Authorization` response header, exactly like
//! `@clerk/electron` in the T3 Code desktop app.

use std::sync::Mutex;

use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::Value;

use crate::AuthError;

/// Pinned to what the shipped T3 desktop app sends.
const CLERK_API_VERSION: &str = "2026-11-18";
const CLERK_JS_VERSION: &str = "6.50.1";

pub struct ClerkClient {
    http: reqwest::Client,
    base: url::Url,
    client_jwt: Mutex<Option<String>>,
}

/// A sign-in waiting for the emailed code.
#[derive(Debug, Clone)]
pub struct PendingSignIn {
    pub sign_in_id: String,
    pub email: String,
}

#[derive(Debug, Clone)]
pub struct SignedIn {
    pub session_id: String,
    pub user_id: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
}

#[derive(Deserialize)]
struct ClerkErrors {
    errors: Vec<ClerkErrorItem>,
}

#[derive(Deserialize)]
struct ClerkErrorItem {
    message: Option<String>,
    long_message: Option<String>,
    code: Option<String>,
}

impl ClerkClient {
    pub fn new(http: reqwest::Client, base: url::Url, client_jwt: Option<String>) -> Self {
        Self {
            http,
            base,
            client_jwt: Mutex::new(client_jwt),
        }
    }

    /// Current client JWT (persist it whenever it changes).
    pub fn client_jwt(&self) -> Option<String> {
        self.client_jwt.lock().unwrap().clone()
    }

    fn url(&self, path: &str) -> url::Url {
        let mut u = self.base.join(path.trim_start_matches('/')).expect("valid clerk path");
        u.query_pairs_mut()
            .append_pair("_is_native", "1")
            .append_pair("__clerk_api_version", CLERK_API_VERSION)
            .append_pair("_clerk_js_version", CLERK_JS_VERSION);
        u
    }

    async fn call(&self, method: Method, path: &str, form: &[(&str, &str)]) -> Result<Value, AuthError> {
        let mut req = self.http.request(method, self.url(path));
        if let Some(jwt) = self.client_jwt() {
            req = req.bearer_auth(jwt);
        }
        if !form.is_empty() {
            req = req.form(form);
        }
        let resp = req.send().await?;

        if let Some(h) = resp.headers().get(reqwest::header::AUTHORIZATION)
            && let Ok(v) = h.to_str()
        {
            let v = v.strip_prefix("Bearer ").unwrap_or(v).trim();
            if !v.is_empty() {
                *self.client_jwt.lock().unwrap() = Some(v.to_string());
            }
        }

        let status = resp.status();
        let body = resp.text().await?;
        if status.is_success() {
            return serde_json::from_str(&body).map_err(|e| AuthError::Protocol(format!("clerk {path}: {e}")));
        }
        let detail = serde_json::from_str::<ClerkErrors>(&body)
            .ok()
            .and_then(|e| e.errors.into_iter().next());
        let code = detail.as_ref().and_then(|d| d.code.clone()).unwrap_or_default();
        let message = detail
            .and_then(|d| d.long_message.or(d.message))
            .unwrap_or_else(|| format!("HTTP {status}"));
        tracing::debug!(%status, %code, "clerk {path} failed: {message}");
        Err(match (status, code.as_str()) {
            (StatusCode::UNAUTHORIZED, _) | (_, "authentication_invalid" | "session_not_found" | "resource_not_found")
                if path.contains("/sessions/") =>
            {
                AuthError::SessionExpired
            }
            (_, "form_code_incorrect" | "verification_failed") => AuthError::WrongCode(message),
            (_, "form_identifier_not_found") => AuthError::UnknownAccount,
            _ => AuthError::Clerk { status: status.as_u16(), code, message },
        })
    }

    /// Ensure a native client exists (creates one on first use).
    async fn ensure_client(&self) -> Result<(), AuthError> {
        if self.client_jwt().is_none() {
            self.call(Method::POST, "v1/client", &[]).await?;
        }
        Ok(())
    }

    /// Step 1: start an email-code sign-in; Clerk emails a 6-digit code.
    pub async fn begin_email_sign_in(&self, email: &str) -> Result<PendingSignIn, AuthError> {
        self.ensure_client().await?;
        let v = self
            .call(Method::POST, "v1/client/sign_ins", &[("identifier", email)])
            .await?;
        let sign_in = &v["response"];
        let sign_in_id = sign_in["id"]
            .as_str()
            .ok_or_else(|| AuthError::Protocol("sign-in id missing".into()))?
            .to_string();
        let email_address_id = sign_in["supported_first_factors"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["strategy"] == "email_code")
            .and_then(|f| f["email_address_id"].as_str())
            .ok_or(AuthError::EmailCodeUnavailable)?
            .to_string();

        self.call(
            Method::POST,
            &format!("v1/client/sign_ins/{sign_in_id}/prepare_first_factor"),
            &[("strategy", "email_code"), ("email_address_id", &email_address_id)],
        )
        .await?;

        Ok(PendingSignIn { sign_in_id, email: email.to_string() })
    }

    /// Step 2: submit the code. On success the client holds an active session.
    pub async fn complete_email_sign_in(&self, pending: &PendingSignIn, code: &str) -> Result<SignedIn, AuthError> {
        let v = self
            .call(
                Method::POST,
                &format!("v1/client/sign_ins/{}/attempt_first_factor", pending.sign_in_id),
                &[("strategy", "email_code"), ("code", code.trim())],
            )
            .await?;
        let sign_in = &v["response"];
        match sign_in["status"].as_str() {
            Some("complete") => {}
            Some("needs_second_factor") => return Err(AuthError::SecondFactorRequired),
            other => {
                return Err(AuthError::Protocol(format!(
                    "unexpected sign-in status {}",
                    other.unwrap_or("<none>")
                )));
            }
        }
        let session_id = sign_in["created_session_id"]
            .as_str()
            .ok_or_else(|| AuthError::Protocol("created_session_id missing".into()))?
            .to_string();

        let user = v["client"]["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["id"] == session_id.as_str())
            .map(|s| s["user"].clone())
            .unwrap_or(Value::Null);
        Ok(signed_in_from_user(session_id, &user, &pending.email))
    }

    /// Mint a session JWT from a JWT template (T3 uses `t3-relay`).
    pub async fn session_token(&self, session_id: &str, template: &str) -> Result<String, AuthError> {
        let v = self
            .call(
                Method::POST,
                &format!("v1/client/sessions/{session_id}/tokens/{template}"),
                &[],
            )
            .await?;
        v["jwt"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| AuthError::Protocol("token response without jwt".into()))
    }

    /// End the session on Clerk's side (best effort).
    pub async fn end_session(&self, session_id: &str) -> Result<(), AuthError> {
        self.call(Method::POST, &format!("v1/client/sessions/{session_id}/end"), &[])
            .await
            .map(drop)
    }
}

fn signed_in_from_user(session_id: String, user: &Value, fallback_email: &str) -> SignedIn {
    let first = user["first_name"].as_str().unwrap_or_default();
    let last = user["last_name"].as_str().unwrap_or_default();
    let full = format!("{first} {last}").trim().to_string();
    let display_name = if !full.is_empty() {
        Some(full)
    } else {
        user["username"].as_str().map(str::to_string)
    };
    let primary = user["primary_email_address_id"].as_str();
    let email = user["email_addresses"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| primary.is_none() || e["id"].as_str() == primary)
        .and_then(|e| e["email_address"].as_str())
        .map(str::to_string)
        .or_else(|| Some(fallback_email.to_string()));
    SignedIn {
        session_id,
        user_id: user["id"].as_str().unwrap_or("unknown").to_string(),
        display_name,
        email,
    }
}
