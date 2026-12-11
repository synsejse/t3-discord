//! Effect RPC (JSON serialization) over the host WebSocket — just enough to
//! call `server.getConfig` and follow `orchestration.subscribeShell`.
//! See protocol doc §3.3, §4.1. Only read-only methods are ever sent.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
use tokio_util::sync::CancellationToken;

use crate::{
    ApiError,
    shell::{Applied, ProviderCatalog, ShellState},
};

const ID_CONFIG: u64 = 0;
const ID_SHELL: u64 = 1;
const PING_AFTER: Duration = Duration::from_secs(10);
const DEAD_AFTER: Duration = Duration::from_secs(45);
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug)]
pub enum SessionEnd {
    /// The access token is about to expire; reconnect with a fresh one.
    Renew,
    Cancelled,
}

pub struct ShellOptions {
    pub omit_older_settled: bool,
}

/// Called whenever the (synchronized) shell state changed.
pub trait ShellObserver: Send {
    fn on_change(&mut self, state: &ShellState, catalog: &ProviderCatalog);
    fn on_connected(&mut self);
}

fn request(id: u64, tag: &str, payload: Value) -> Message {
    Message::text(json!({"_tag": "Request", "id": id, "tag": tag, "payload": payload, "headers": []}).to_string())
}

fn request_id(v: &Value) -> Option<u64> {
    let r = &v["requestId"];
    r.as_u64().or_else(|| r.as_str().and_then(|s| s.parse().ok()))
}

fn describe_failure(exit: &Value) -> String {
    let cause = &exit["cause"];
    let first = cause.as_array().and_then(|a| a.first()).unwrap_or(cause);
    let err = &first["error"];
    err["message"]
        .as_str()
        .or_else(|| err["_tag"].as_str())
        .or_else(|| first["_tag"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| exit.to_string().chars().take(200).collect())
}

pub async fn run_shell_session(
    url: url::Url,
    opts: &ShellOptions,
    renew_at: Instant,
    cancel: &CancellationToken,
    observer: &mut dyn ShellObserver,
) -> Result<SessionEnd, ApiError> {
    let req = url.as_str().into_client_request()?;
    let (ws, resp) = timeout(OPEN_TIMEOUT, tokio_tungstenite::connect_async(req))
        .await
        .map_err(|_| ApiError::Protocol("timed out opening websocket".into()))?
        .map_err(|e| match e {
            tokio_tungstenite::tungstenite::Error::Http(r) if r.status().as_u16() == 426 => {
                ApiError::Incompatible("server requires a different orchestration protocol; update t3-discord or T3 Code".into())
            }
            e => ApiError::WebSocket(e),
        })?;
    tracing::debug!(status = %resp.status(), "websocket open");
    let (mut tx, mut rx) = ws.split();

    tx.send(request(ID_CONFIG, "server.getConfig", json!({}))).await?;
    let mut shell_payload = json!({ "requestCompletionMarker": true });
    if opts.omit_older_settled {
        shell_payload["omitOlderSettled"] = true.into();
    }
    tx.send(request(ID_SHELL, "orchestration.subscribeShell", shell_payload.clone())).await?;

    let mut state = ShellState::default();
    let mut catalog = ProviderCatalog::default();
    let mut last_rx = Instant::now();
    let mut next_ping = last_rx + PING_AFTER;
    let mut connected_reported = false;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = tx.send(Message::text(r#"{"_tag":"Eof"}"#)).await;
                let _ = tx.close().await;
                return Ok(SessionEnd::Cancelled);
            }
            _ = sleep_until(renew_at) => {
                let _ = tx.close().await;
                return Ok(SessionEnd::Renew);
            }
            _ = sleep_until(next_ping) => {
                if last_rx.elapsed() > DEAD_AFTER {
                    return Err(ApiError::Protocol("connection timed out (no data from server)".into()));
                }
                tx.send(Message::text(r#"{"_tag":"Ping"}"#)).await?;
                next_ping = Instant::now() + PING_AFTER;
            }
            msg = rx.next() => {
                let Some(msg) = msg else {
                    return Err(ApiError::Protocol("server closed the connection".into()));
                };
                let text = match msg? {
                    Message::Text(t) => t.to_string(),
                    Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                    Message::Close(frame) => {
                        let reason = frame.map(|f| format!("{} {}", f.code, f.reason)).unwrap_or_default();
                        return Err(ApiError::Protocol(format!("server closed the connection {reason}").trim().to_string()));
                    }
                    _ => continue,
                };
                last_rx = Instant::now();
                next_ping = last_rx + PING_AFTER;
                let parsed: Value = match serde_json::from_str(&text) {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::debug!("non-JSON frame ignored: {e}");
                        continue;
                    }
                };
                let frames = match parsed {
                    Value::Array(a) => a,
                    v => vec![v],
                };
                let mut changed = false;
                for f in frames {
                    match f["_tag"].as_str().unwrap_or("") {
                        "Chunk" => {
                            let id = request_id(&f);
                            if id == Some(ID_SHELL) {
                                for item in f["values"].as_array().into_iter().flatten() {
                                    match state.apply(item) {
                                        Applied::Changed => changed = true,
                                        Applied::Unchanged => {}
                                        Applied::SnapshotRequired => {
                                            tracing::info!("shell resync required; resubscribing");
                                            tx.send(Message::text(json!({"_tag": "Interrupt", "requestId": ID_SHELL}).to_string())).await?;
                                            return Err(ApiError::Protocol("shell resync required".into()));
                                        }
                                    }
                                }
                            }
                            if let Some(id) = id {
                                tx.send(Message::text(json!({"_tag": "Ack", "requestId": id}).to_string())).await?;
                            }
                        }
                        "Exit" => {
                            let exit = &f["exit"];
                            let ok = exit["_tag"] == "Success";
                            match request_id(&f) {
                                Some(ID_CONFIG) if ok => {
                                    catalog = ProviderCatalog::from_server_config(&exit["value"]);
                                    changed = true;
                                }
                                Some(ID_CONFIG) => tracing::warn!("server.getConfig failed: {}", describe_failure(exit)),
                                Some(ID_SHELL) => {
                                    return Err(if ok {
                                        ApiError::Protocol("shell stream ended".into())
                                    } else {
                                        ApiError::Protocol(format!("shell subscription failed: {}", describe_failure(exit)))
                                    });
                                }
                                _ => {}
                            }
                        }
                        "Ping" => tx.send(Message::text(r#"{"_tag":"Pong"}"#)).await?,
                        "Pong" => {}
                        "Defect" | "ClientProtocolError" => {
                            return Err(ApiError::Protocol(format!("server reported {}", f.to_string().chars().take(300).collect::<String>())));
                        }
                        other => tracing::trace!("ignoring frame {other:?}"),
                    }
                }
                if state.synchronized {
                    if !connected_reported {
                        connected_reported = true;
                        observer.on_connected();
                    }
                    if changed {
                        observer.on_change(&state, &catalog);
                    }
                }
            }
        }
    }
}
