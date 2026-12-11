//! T3 Connect authentication.
//!
//! * [`clerk`]: Clerk native-mode email-code sign-in (T3 accounts have no
//!   passwords) and minting of `t3-relay` session JWTs.
//! * [`dpop`]: the per-install P-256 key every T3 Connect token is bound to.
//! * [`AuthSession`]: a signed-in account; hands out cached relay JWTs and the
//!   DPoP key to the API crate, and exposes [`StoredCredentials`] for
//!   persistence (the service keeps them in the Diesel DB).
//!
//! See `docs/t3-connect-protocol.md` §1 for the protocol background.

pub mod clerk;
pub mod dpop;

use std::sync::{Arc, Mutex};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};

pub use clerk::{ClerkClient, PendingSignIn, SignedIn};
pub use dpop::DpopKey;

pub const DEFAULT_CLERK_URL: &str = "https://clerk.t3.codes/";
pub const RELAY_JWT_TEMPLATE: &str = "t3-relay";

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("the T3 session has expired or was revoked; sign in again")]
    SessionExpired,
    #[error("that code is not correct: {0}")]
    WrongCode(String),
    #[error("no T3 account uses that email address")]
    UnknownAccount,
    #[error("email-code sign-in is not available for this account")]
    EmailCodeUnavailable,
    #[error("this account needs a second factor, which t3-discord does not support yet")]
    SecondFactorRequired,
    #[error("Clerk error {status} {code}: {message}")]
    Clerk { status: u16, code: String, message: String },
    #[error("unexpected response: {0}")]
    Protocol(String),
    #[error("credential storage: {0}")]
    Storage(String),
}

/// What gets persisted for a signed-in account. Contains secrets.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoredCredentials {
    pub client_jwt: String,
    pub session_id: String,
    /// base64url P-256 private scalar for DPoP.
    pub dpop_key: String,
}

impl std::fmt::Debug for StoredCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCredentials")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("t3-discord/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("build reqwest client")
}

/// A signed-in T3 account.
pub struct AuthSession {
    clerk: ClerkClient,
    session_id: String,
    key: Arc<DpopKey>,
    jwt_cache: Mutex<Option<(String, i64)>>,
}

impl AuthSession {
    pub fn restore(http: reqwest::Client, clerk_url: url::Url, creds: &StoredCredentials) -> Result<Self, AuthError> {
        Ok(Self {
            clerk: ClerkClient::new(http, clerk_url, Some(creds.client_jwt.clone())),
            session_id: creds.session_id.clone(),
            key: Arc::new(DpopKey::from_secret_b64(&creds.dpop_key)?),
            jwt_cache: Mutex::new(None),
        })
    }

    /// Turn a finished sign-in into a session, generating a fresh DPoP key.
    pub fn from_sign_in(clerk: ClerkClient, signed_in: &SignedIn) -> Self {
        Self {
            clerk,
            session_id: signed_in.session_id.clone(),
            key: Arc::new(DpopKey::generate()),
            jwt_cache: Mutex::new(None),
        }
    }

    pub fn credentials(&self) -> StoredCredentials {
        StoredCredentials {
            client_jwt: self.clerk.client_jwt().unwrap_or_default(),
            session_id: self.session_id.clone(),
            dpop_key: self.key.secret_b64(),
        }
    }

    pub fn dpop_key(&self) -> Arc<DpopKey> {
        self.key.clone()
    }

    /// A Clerk `t3-relay` session JWT, cached until shortly before it expires.
    pub async fn relay_jwt(&self) -> Result<String, AuthError> {
        let now = unix_now();
        if let Some((jwt, exp)) = self.jwt_cache.lock().unwrap().as_ref()
            && *exp - 10 > now
        {
            return Ok(jwt.clone());
        }
        let jwt = self.clerk.session_token(&self.session_id, RELAY_JWT_TEMPLATE).await?;
        let exp = jwt_exp(&jwt).unwrap_or(now + 30);
        tracing::debug!(ttl = exp - now, "minted t3-relay JWT");
        *self.jwt_cache.lock().unwrap() = Some((jwt.clone(), exp));
        Ok(jwt)
    }

    /// Drop the cached JWT (after the relay rejected it).
    pub fn invalidate_jwt(&self) {
        *self.jwt_cache.lock().unwrap() = None;
    }

    pub async fn sign_out(&self) {
        if let Err(e) = self.clerk.end_session(&self.session_id).await {
            tracing::debug!("ending Clerk session failed (ignored): {e}");
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Read the `exp` claim without verifying (only used for caching).
pub fn jwt_exp(jwt: &str) -> Option<i64> {
    let payload = jwt.split('.').nth(1)?;
    let bytes = B64.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<serde_json::Value>(&bytes).ok()?["exp"].as_i64()
}
