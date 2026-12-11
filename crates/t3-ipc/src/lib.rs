//! Local control protocol between the tray service (server) and the GUI (client).
//!
//! Transport: a Unix domain socket in `$XDG_RUNTIME_DIR`, one JSON object per
//! line. Every [`Request`] gets exactly one [`Response`]. The GUI polls
//! [`Request::Status`] about once a second, which keeps the protocol stateless.

mod client;
#[cfg(feature = "server")]
pub mod server;

pub use client::IpcClient;
pub use discord_presence::{DiscordStatus, PresenceView};
pub use t3_core::{ActivityKind, ThreadSummary};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("service is not running ({0})")]
    NotRunning(std::io::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(#[from] serde_json::Error),
    #[error("service error: {0}")]
    Remote(String),
    #[error("unexpected response")]
    Unexpected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Status,
    /// Re-read the config file (the GUI sends this after saving).
    ReloadConfig,
    /// Stop/resume publishing to Discord without disconnecting from T3.
    SetPaused { paused: bool },
    /// Drop and re-establish T3 Connect connections.
    Reconnect,
    /// Start a T3 (Clerk) email-code sign-in; T3 emails a 6-digit code.
    SignInStart { email: String },
    /// Submit the emailed code.
    SignInCode { code: String },
    CancelSignIn,
    SignOut,
    RecentSessions { limit: u32 },
    Quit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Pong { version: String },
    Status(Box<ServiceStatus>),
    Sessions { sessions: Vec<SessionRecord> },
    Error { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AuthState {
    #[default]
    SignedOut,
    /// Talking to the auth server.
    Working { message: String },
    /// A code was emailed to `email`; waiting for `Request::SignInCode`.
    AwaitingCode { email: String },
    SignedIn {
        user_id: String,
        display_name: Option<String>,
        email: Option<String>,
    },
    Error { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkState {
    Disconnected,
    Connecting,
    Connected,
    Offline,
    /// The host requires approving this device in T3 Code; shows `code` there.
    ApprovalPending { code: String },
    Error { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentStatus {
    pub id: String,
    pub name: String,
    pub watched: bool,
    pub link: LinkState,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ServiceStatus {
    pub version: String,
    pub auth: AuthState,
    pub environments: Vec<EnvironmentStatus>,
    /// Signed in, but the relay has not answered with the list of machines yet.
    #[serde(default)]
    pub listing_machines: bool,
    pub discord: Option<DiscordStatus>,
    pub paused: bool,
    pub presence: Option<PresenceView>,
    pub threads: Vec<ThreadSummary>,
    pub seconds_today: i64,
    #[serde(default)]
    pub seconds_week: i64,
    pub config_error: Option<String>,
    /// Transient problem (failed sign-in attempt, listing error...).
    pub notice: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRecord {
    pub environment_id: String,
    pub thread_id: String,
    pub project: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub status: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}
