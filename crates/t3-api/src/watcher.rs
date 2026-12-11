//! Keeps one environment's thread list live: relay connect → host token →
//! WebSocket shell stream, reconnecting with backoff and renewing the
//! ~1 h environment token before it expires.

use std::{sync::Arc, time::Duration};

use t3_core::ThreadSummary;
use tokio::{sync::mpsc, time::Instant};
use tokio_util::sync::CancellationToken;

use crate::{
    ApiError,
    host::{HostClient, ORCHESTRATION_PROTOCOL_VERSION},
    relay::{RelayClient, RelayEnvironment},
    rpc::{SessionEnd, ShellObserver, ShellOptions, run_shell_session},
    shell::{ProviderCatalog, ShellState},
};

/// Finished threads stay visible (as "idle") this long.
const RECENT_WINDOW_HOURS: i64 = 6;
/// Renew the environment token this long before it expires.
const RENEW_SKEW: Duration = Duration::from_secs(90);
const APPROVAL_RETRY: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStatus {
    Connecting,
    Connected { server_version: Option<String> },
    ApprovalPending { code: String },
    Offline(Option<String>),
    Error(String),
}

#[derive(Debug, Clone)]
pub enum WatchEvent {
    Link(LinkStatus),
    /// Full replacement of this environment's visible threads.
    Threads(Vec<ThreadSummary>),
    /// The Clerk session is gone; the user must sign in again.
    AuthExpired,
}

#[derive(Debug, Clone)]
pub struct WatchMsg {
    pub environment_id: String,
    pub event: WatchEvent,
}

#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub min: Duration,
    pub max: Duration,
}

struct Observer {
    env_id: String,
    env_name: String,
    server_version: Option<String>,
    tx: mpsc::UnboundedSender<WatchMsg>,
    connected: bool,
}

impl Observer {
    fn send(&self, event: WatchEvent) {
        let _ = self.tx.send(WatchMsg { environment_id: self.env_id.clone(), event });
    }
}

impl ShellObserver for Observer {
    fn on_change(&mut self, state: &ShellState, catalog: &ProviderCatalog) {
        let threads = state.summaries(
            &self.env_id,
            Some(&self.env_name),
            catalog,
            chrono::Utc::now(),
            chrono::Duration::hours(RECENT_WINDOW_HOURS),
        );
        self.send(WatchEvent::Threads(threads));
    }

    fn on_connected(&mut self) {
        self.connected = true;
        self.send(WatchEvent::Link(LinkStatus::Connected {
            server_version: self.server_version.clone(),
        }));
    }
}

/// Run until `cancel` fires or the account's session expires.
pub async fn watch_environment(
    relay: Arc<RelayClient>,
    env: RelayEnvironment,
    backoff: Backoff,
    tx: mpsc::UnboundedSender<WatchMsg>,
    cancel: CancellationToken,
) {
    let mut delay = backoff.min;
    let mut obs = Observer {
        env_id: env.environment_id.clone(),
        env_name: env.display_name(),
        server_version: None,
        tx,
        connected: false,
    };

    loop {
        if cancel.is_cancelled() {
            return;
        }
        if !obs.connected {
            obs.send(WatchEvent::Link(LinkStatus::Connecting));
        }
        let result = connect_once(&relay, &env, &cancel, &mut obs).await;
        let was_connected = std::mem::replace(&mut obs.connected, false);
        let wait = match result {
            Ok(SessionEnd::Cancelled) => return,
            Ok(SessionEnd::Renew) => {
                tracing::debug!(env = %env.environment_id, "renewing environment session");
                // Keep showing threads; the next cycle replaces them.
                obs.connected = was_connected;
                delay = backoff.min;
                continue;
            }
            Err(e) if e.is_auth_fatal() => {
                obs.send(WatchEvent::Threads(Vec::new()));
                obs.send(WatchEvent::AuthExpired);
                return;
            }
            Err(e) => {
                if was_connected {
                    delay = backoff.min;
                }
                obs.send(WatchEvent::Threads(Vec::new()));
                let (status, wait) = match e {
                    ApiError::ApprovalPending { code } => (LinkStatus::ApprovalPending { code }, APPROVAL_RETRY),
                    ApiError::Offline(r) => (LinkStatus::Offline(r), delay.max(Duration::from_secs(30))),
                    e => {
                        tracing::warn!(env = %env.environment_id, "connection failed: {e}");
                        (LinkStatus::Error(e.to_string()), delay)
                    }
                };
                obs.send(WatchEvent::Link(status));
                delay = (delay * 2).min(backoff.max);
                wait
            }
        };
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

async fn connect_once(
    relay: &RelayClient,
    env: &RelayEnvironment,
    cancel: &CancellationToken,
    obs: &mut Observer,
) -> Result<SessionEnd, ApiError> {
    let id = &env.environment_id;

    let status = relay.environment_status(id).await?;
    if status.status != "online" {
        return Err(ApiError::Offline(status.offline_reason));
    }

    let grant = relay.connect(id).await?;
    let host = HostClient::new(relay.http().clone(), &grant.endpoint.http_base_url, relay.dpop_key().clone())?;

    let desc = host.descriptor().await?;
    if desc.environment_id != *id {
        return Err(ApiError::Protocol(format!(
            "endpoint answered as environment {} instead of {id}",
            desc.environment_id
        )));
    }
    match desc.orchestration_protocol_version {
        Some(ORCHESTRATION_PROTOCOL_VERSION) => {}
        v => {
            return Err(ApiError::Incompatible(format!(
                "T3 server {} speaks orchestration protocol {}; expected {ORCHESTRATION_PROTOCOL_VERSION}",
                desc.server_version.as_deref().unwrap_or("?"),
                v.map_or("1".to_string(), |v| v.to_string())
            )));
        }
    }
    obs.server_version = desc.server_version.clone();

    let token = host.exchange_bootstrap(&grant.credential).await?;
    tracing::debug!(env = %id, scope = ?token.scope, "environment token issued");
    let ticket = host.websocket_ticket(&token).await?;
    let url = host.socket_url(&grant.endpoint.ws_base_url, &ticket)?;

    let renew_at = Instant::from_std(token.expires_at.checked_sub(RENEW_SKEW).unwrap_or(token.expires_at));
    let opts = ShellOptions {
        omit_older_settled: desc.capability("shellOlderSettled"),
    };
    run_shell_session(url, &opts, renew_at, cancel, obs).await
}
