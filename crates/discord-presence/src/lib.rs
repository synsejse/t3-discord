//! Discord Rich Presence driver.
//!
//! Discord's IPC socket is blocking, so the client lives on a dedicated OS
//! thread. The rest of the app talks to it through a cheap, cloneable
//! [`PresenceHandle`]: it declares the *desired* presence and the worker takes
//! care of connecting, reconnecting when Discord restarts, de-duplicating and
//! rate limiting updates.

pub mod template;

use std::{
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use discord_rich_presence::{
    DiscordIpc, DiscordIpcClient,
    activity::{Activity, ActivityType, Assets, Button, Timestamps},
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Everything shown in a presence. Empty strings are omitted.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PresenceView {
    pub details: String,
    pub state: String,
    pub large_image: String,
    pub large_text: String,
    pub small_image: String,
    pub small_text: String,
    /// Unix epoch milliseconds the timer counts up from.
    pub start_timestamp_ms: Option<i64>,
    /// At most two `(label, url)` buttons.
    pub buttons: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
pub enum DiscordStatus {
    /// No application id configured.
    NotConfigured,
    /// Nothing to show, socket closed.
    Idle,
    /// Trying to reach the Discord client.
    Connecting,
    Connected,
    /// Last attempt failed (Discord not running, socket error...).
    Unavailable(String),
}

enum Command {
    Set(Option<PresenceView>),
    ApplicationId(String),
    MinInterval(Duration),
    Shutdown,
}

/// Cloneable handle to the presence worker thread.
#[derive(Clone)]
pub struct PresenceHandle {
    tx: mpsc::Sender<Command>,
    status: watch::Receiver<DiscordStatus>,
}

impl PresenceHandle {
    /// Spawn the worker. `application_id` may be empty (presence disabled until set).
    pub fn spawn(application_id: impl Into<String>, min_interval: Duration) -> Self {
        let (tx, rx) = mpsc::channel();
        let (status_tx, status) = watch::channel(DiscordStatus::Idle);
        let app_id = application_id.into();
        thread::Builder::new()
            .name("discord-presence".into())
            .spawn(move || Worker::new(app_id, min_interval, status_tx).run(rx))
            .expect("spawn discord-presence thread");
        Self { tx, status }
    }

    /// Set (Some) or clear (None) the desired presence.
    pub fn set(&self, view: Option<PresenceView>) {
        let _ = self.tx.send(Command::Set(view));
    }

    pub fn set_application_id(&self, id: impl Into<String>) {
        let _ = self.tx.send(Command::ApplicationId(id.into()));
    }

    pub fn set_min_interval(&self, interval: Duration) {
        let _ = self.tx.send(Command::MinInterval(interval));
    }

    pub fn status(&self) -> watch::Receiver<DiscordStatus> {
        self.status.clone()
    }

    /// Clear the presence and stop the worker.
    pub fn shutdown(&self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

const RECONNECT_EVERY: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_millis(500);

struct Worker {
    app_id: String,
    min_interval: Duration,
    status: watch::Sender<DiscordStatus>,
    client: Option<DiscordIpcClient>,
    desired: Option<PresenceView>,
    applied: Option<Option<PresenceView>>,
    last_update: Option<Instant>,
    last_connect_attempt: Option<Instant>,
}

impl Worker {
    fn new(app_id: String, min_interval: Duration, status: watch::Sender<DiscordStatus>) -> Self {
        let w = Self {
            app_id,
            min_interval,
            status,
            client: None,
            desired: None,
            applied: None,
            last_update: None,
            last_connect_attempt: None,
        };
        w.publish_status(if w.app_id.trim().is_empty() {
            DiscordStatus::NotConfigured
        } else {
            DiscordStatus::Idle
        });
        w
    }

    fn publish_status(&self, s: DiscordStatus) {
        self.status.send_if_modified(|cur| {
            if *cur != s {
                *cur = s;
                true
            } else {
                false
            }
        });
    }

    fn run(mut self, rx: mpsc::Receiver<Command>) {
        loop {
            match rx.recv_timeout(TICK) {
                Ok(Command::Set(v)) => self.desired = v,
                Ok(Command::ApplicationId(id)) => {
                    if id != self.app_id {
                        self.disconnect(true);
                        self.app_id = id;
                        self.last_connect_attempt = None;
                        self.publish_status(if self.app_id.trim().is_empty() {
                            DiscordStatus::NotConfigured
                        } else {
                            DiscordStatus::Idle
                        });
                    }
                }
                Ok(Command::MinInterval(d)) => self.min_interval = d,
                Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    self.disconnect(true);
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            // Coalesce bursts of commands before touching the socket.
            self.sync();
        }
    }

    fn sync(&mut self) {
        if self.app_id.trim().is_empty() {
            return;
        }
        if self.applied.as_ref() == Some(&self.desired) {
            return;
        }
        // Nothing to show and not connected: stay disconnected.
        if self.desired.is_none() && self.client.is_none() {
            self.applied = Some(None);
            return;
        }
        if let Some(t) = self.last_update
            && t.elapsed() < self.min_interval
        {
            return;
        }
        if self.client.is_none() && !self.connect() {
            return;
        }

        let desired = self.desired.clone();
        let result = {
            let client = self.client.as_mut().expect("connected");
            match &desired {
                Some(view) => client.set_activity(build_activity(view)),
                None => client.clear_activity(),
            }
            // Discord answers every command; drain it so the socket never backs up.
            .and_then(|_| client.recv().map(drop))
        };
        self.last_update = Some(Instant::now());
        match result {
            Ok(()) => {
                tracing::debug!(?desired, "discord presence updated");
                self.applied = Some(desired);
                if self.desired.is_none() {
                    // Idle: release the socket.
                    self.disconnect(false);
                }
            }
            Err(e) => {
                tracing::warn!("discord presence update failed: {e}");
                self.publish_status(DiscordStatus::Unavailable(e.to_string()));
                self.client = None;
                self.applied = None;
            }
        }
    }

    fn connect(&mut self) -> bool {
        if let Some(t) = self.last_connect_attempt
            && t.elapsed() < RECONNECT_EVERY
        {
            return false;
        }
        self.last_connect_attempt = Some(Instant::now());
        self.publish_status(DiscordStatus::Connecting);
        let mut client = DiscordIpcClient::new(&self.app_id);
        match client.connect() {
            Ok(()) => {
                tracing::info!("connected to Discord IPC");
                self.client = Some(client);
                self.applied = None;
                self.publish_status(DiscordStatus::Connected);
                true
            }
            Err(e) => {
                tracing::debug!("Discord IPC not available: {e}");
                self.publish_status(DiscordStatus::Unavailable(e.to_string()));
                false
            }
        }
    }

    fn disconnect(&mut self, clear: bool) {
        if let Some(mut c) = self.client.take() {
            if clear {
                let _ = c.clear_activity().and_then(|_| c.recv().map(drop));
            }
            let _ = c.close();
        }
        self.applied = None;
        if !self.app_id.trim().is_empty() {
            self.publish_status(DiscordStatus::Idle);
        }
    }
}

fn non_empty(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()).then_some(s)
}

fn build_activity(v: &PresenceView) -> Activity<'_> {
    let mut a = Activity::new().activity_type(ActivityType::Playing);
    if let Some(d) = non_empty(&v.details) {
        a = a.details(template::clamp_field(d));
    }
    if let Some(s) = non_empty(&v.state) {
        a = a.state(template::clamp_field(s));
    }
    let mut assets = Assets::new();
    let mut has_assets = false;
    if let Some(x) = non_empty(&v.large_image) {
        assets = assets.large_image(x);
        has_assets = true;
    }
    if let Some(x) = non_empty(&v.large_text) {
        assets = assets.large_text(template::clamp_field(x));
    }
    if let Some(x) = non_empty(&v.small_image) {
        assets = assets.small_image(x);
        has_assets = true;
    }
    if let Some(x) = non_empty(&v.small_text) {
        assets = assets.small_text(template::clamp_field(x));
    }
    if has_assets {
        a = a.assets(assets);
    }
    if let Some(start) = v.start_timestamp_ms {
        a = a.timestamps(Timestamps::new().start(start));
    }
    let buttons: Vec<Button<'_>> = v
        .buttons
        .iter()
        .filter(|(l, u)| non_empty(l).is_some() && u.starts_with("http"))
        .take(2)
        .map(|(l, u)| Button::new(template::clamp_len(l.trim(), 32), u.as_str()))
        .collect();
    if !buttons.is_empty() {
        a = a.buttons(buttons);
    }
    a
}
