use t3_auth::AuthError;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("websocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
    #[error("{what} failed with HTTP {status}{}: {message}", tag.as_deref().map(|t| format!(" ({t})")).unwrap_or_default())]
    Http {
        what: &'static str,
        status: u16,
        tag: Option<String>,
        code: Option<String>,
        message: String,
    },
    /// The host requires approving this device; show `code` to the user.
    #[error("approve this device in T3 Code (code {code})")]
    ApprovalPending { code: String },
    #[error("environment is offline{}", .0.as_deref().map(|r| format!(" ({r})")).unwrap_or_default())]
    Offline(Option<String>),
    #[error("incompatible T3 server: {0}")]
    Incompatible(String),
    #[error("protocol error: {0}")]
    Protocol(String),
}

impl ApiError {
    /// Errors that need the user to sign in again (no point retrying).
    pub fn is_auth_fatal(&self) -> bool {
        matches!(self, ApiError::Auth(AuthError::SessionExpired))
    }

    pub(crate) async fn from_response(what: &'static str, resp: reqwest::Response) -> Self {
        let status = resp.status().as_u16();
        let body = resp.text().await.unwrap_or_default();
        let json: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        let s = |k: &str| json[k].as_str().map(str::to_string);
        let tag = s("_tag");
        let code = s("code").or_else(|| s("error"));
        let message = s("message")
            .or_else(|| s("error_description"))
            .or_else(|| s("reason"))
            .or_else(|| {
                let b = body.trim();
                (!b.is_empty() && b.len() < 300).then(|| b.to_string())
            })
            .unwrap_or_else(|| "no details".into());
        ApiError::Http { what, status, tag, code, message }
    }

    pub(crate) fn http_code(&self) -> Option<&str> {
        match self {
            ApiError::Http { code, .. } => code.as_deref(),
            _ => None,
        }
    }
}
