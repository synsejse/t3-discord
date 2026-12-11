//! T3 Connect client.
//!
//! * [`relay`]: control plane at `relay.t3.codes` (environment list, DPoP
//!   token exchange, connect grants).
//! * [`host`]: direct calls to a T3 server through its tunnel.
//! * [`rpc`]: Effect RPC over WebSocket (`orchestration.subscribeShell`).
//! * [`shell`]: shell-stream state and the agent-activity derivation.
//! * [`watcher`]: the reconnecting per-environment loop the service runs.
//!
//! The protocol is documented in `docs/t3-connect-protocol.md`.

mod error;
pub mod host;
pub mod relay;
pub mod rpc;
pub mod shell;
pub mod watcher;

pub use error::ApiError;
pub use relay::{DEFAULT_RELAY_URL, RelayClient, RelayEnvironment};
pub use watcher::{Backoff, LinkStatus, WatchEvent, WatchMsg, watch_environment};
