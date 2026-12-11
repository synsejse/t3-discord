//! The t3-discord background service.
//!
//! A single actor task owns all state: the signed-in account, one watcher task
//! per T3 environment, the merged thread list, session history and the
//! Discord presence. Everything else (IPC clients, the tray, watchers, network
//! calls) talks to it through messages, so there is no shared mutable state.

mod history;
pub mod logging;
mod state;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use chrono::Utc;
use discord_presence::{DiscordStatus, PresenceHandle};
use t3_api::{Backoff, LinkStatus, RelayClient, RelayEnvironment, WatchEvent, WatchMsg};
use t3_auth::{AuthError, AuthSession, ClerkClient, PendingSignIn, SignedIn, StoredCredentials};
use t3_config::{Config, Paths};
use t3_db::Db;
use t3_ipc::{AuthState, EnvironmentStatus, LinkState, Request, Response, ServiceStatus, SessionRecord};
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use history::History;
use state::ThreadStore;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const ENV_REFRESH: Duration = Duration::from_secs(300);
const TICK: Duration = Duration::from_secs(5);

/// Cheap, cloneable handle to the running service.
#[derive(Clone)]
pub struct ServiceHandle {
    tx: mpsc::Sender<Msg>,
    status: watch::Receiver<ServiceStatus>,
    quit: Arc<Notify>,
    stopped: CancellationToken,
}

impl ServiceHandle {
    pub async fn request(&self, req: Request) -> Response {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Msg::Request(req, tx)).await.is_err() {
            return Response::Error { message: "service stopped".into() };
        }
        rx.await.unwrap_or(Response::Error { message: "service stopped".into() })
    }

    pub fn status(&self) -> watch::Receiver<ServiceStatus> {
        self.status.clone()
    }

    /// Resolves when a client asked the service to quit.
    pub async fn wait_for_quit(&self) {
        self.quit.notified().await
    }

    pub async fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown).await;
        self.stopped.cancelled().await;
    }
}

enum Msg {
    Request(Request, oneshot::Sender<Response>),
    Watch(WatchMsg),
    Discord(DiscordStatus),
    ConfigFileChanged,
    SignInStarted(Result<(Arc<ClerkClient>, PendingSignIn), AuthError>),
    SignInFinished(Result<(Arc<ClerkClient>, SignedIn), AuthError>),
    Environments(u64, Result<Vec<RelayEnvironment>, t3_api::ApiError>),
    Shutdown,
}

struct Account {
    db_id: i32,
    generation: u64,
    session: Arc<AuthSession>,
    relay: Arc<RelayClient>,
    saved_credentials: String,
    environments: Vec<RelayEnvironment>,
    /// Whether the relay has answered with the list of machines, or failed to.
    listed: bool,
    watchers: HashMap<String, CancellationToken>,
}

struct Service {
    paths: Paths,
    config: Config,
    config_error: Option<String>,
    /// Last transient problem worth showing in the GUI.
    notice: Option<String>,
    db: Arc<Db>,
    http: reqwest::Client,
    tx: mpsc::Sender<Msg>,
    watch_tx: mpsc::UnboundedSender<WatchMsg>,
    status_tx: watch::Sender<ServiceStatus>,
    quit: Arc<Notify>,

    presence: PresenceHandle,
    discord_status: Option<DiscordStatus>,
    paused: bool,

    auth: AuthState,
    pending_sign_in: Option<(Arc<ClerkClient>, PendingSignIn)>,
    account: Option<Account>,
    generation: u64,
    links: HashMap<String, LinkState>,

    threads: ThreadStore,
    history: History,
    last_presence: Option<discord_presence::PresenceView>,
}

/// Start the service: open the DB, bind the IPC socket and spawn the actor.
pub async fn start(paths: Paths) -> anyhow::Result<ServiceHandle> {
    let listener = t3_ipc::server::bind(&paths.ipc_socket)?;
    let (config, config_error) = match Config::load_from(&paths.config_file) {
        Ok(c) => (c, None),
        Err(e) => {
            tracing::error!("{e}; using defaults");
            (Config::default(), Some(e.to_string()))
        }
    };
    let db = Arc::new(tokio::task::block_in_place(|| Db::open(&paths.database_file))?);

    let (tx, rx) = mpsc::channel(64);
    let (watch_tx, watch_rx) = mpsc::unbounded_channel();
    let (status_tx, status_rx) = watch::channel(ServiceStatus::default());
    let quit = Arc::new(Notify::new());
    let stopped = CancellationToken::new();

    let presence = PresenceHandle::spawn(
        config.discord.application_id.trim(),
        Duration::from_secs(config.presence.min_update_interval_secs.max(1)),
    );
    // Forward Discord status changes into the actor.
    {
        let mut drx = presence.status();
        let tx = tx.clone();
        tokio::spawn(async move {
            loop {
                let s = drx.borrow_and_update().clone();
                if tx.send(Msg::Discord(s)).await.is_err() || drx.changed().await.is_err() {
                    break;
                }
            }
        });
    }
    // Forward watcher events.
    {
        let tx = tx.clone();
        let mut watch_rx = watch_rx;
        tokio::spawn(async move {
            while let Some(m) = watch_rx.recv().await {
                if tx.send(Msg::Watch(m)).await.is_err() {
                    break;
                }
            }
        });
    }
    spawn_config_watcher(&paths, tx.clone());

    let handle = ServiceHandle {
        tx: tx.clone(),
        status: status_rx,
        quit: quit.clone(),
        stopped: stopped.clone(),
    };

    // IPC server
    {
        let h = handle.clone();
        tokio::spawn(t3_ipc::server::serve(listener, move |req| {
            let h = h.clone();
            async move { h.request(req).await }
        }));
    }

    let history = History::new(db.clone(), config.general.record_history);
    history.prune(config.general.history_retention_days);
    let mut svc = Service {
        paused: !config.general.enabled_on_start,
        paths,
        config,
        config_error,
        notice: None,
        db,
        http: t3_auth::http_client(),
        tx,
        watch_tx,
        status_tx,
        quit,
        presence,
        discord_status: None,
        auth: AuthState::SignedOut,
        pending_sign_in: None,
        account: None,
        generation: 0,
        links: HashMap::new(),
        threads: ThreadStore::default(),
        history,
        last_presence: None,
    };
    svc.restore_account();
    svc.publish();

    tokio::spawn(async move {
        svc.run(rx).await;
        stopped.cancel();
    });
    Ok(handle)
}

fn spawn_config_watcher(paths: &Paths, tx: mpsc::Sender<Msg>) {
    use notify::{RecursiveMode, Watcher};
    let Some(dir) = paths.config_file.parent().map(|d| d.to_path_buf()) else { return };
    let file = paths.config_file.clone();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("cannot watch config dir: {e}");
        return;
    }
    let res = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
        if let Ok(ev) = ev
            && ev.kind.is_modify() | ev.kind.is_create()
            && ev.paths.iter().any(|p| p == &file)
        {
            let _ = tx.try_send(Msg::ConfigFileChanged);
        }
    });
    match res {
        Ok(mut w) => {
            if let Err(e) = w.watch(&dir, RecursiveMode::NonRecursive) {
                tracing::warn!("cannot watch config dir: {e}");
                return;
            }
            // Keep the watcher alive for the process lifetime.
            std::mem::forget(w);
        }
        Err(e) => tracing::warn!("config hot-reload unavailable: {e}"),
    }
}

impl Service {
    async fn run(&mut self, mut rx: mpsc::Receiver<Msg>) {
        let mut tick = tokio::time::interval(TICK);
        let mut env_refresh = tokio::time::interval(ENV_REFRESH);
        env_refresh.reset();
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    if !self.handle(msg) {
                        break;
                    }
                }
                _ = tick.tick() => self.recompute(),
                _ = env_refresh.tick() => self.refresh_environments(),
            }
            self.publish();
        }
        self.stop_account(false);
        self.history.close_all();
        self.presence.shutdown();
        // Give the presence thread a moment to clear the activity.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    /// Returns false to stop.
    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Request(req, reply) => {
                let resp = self.on_request(req);
                let _ = reply.send(resp);
            }
            Msg::Watch(m) => self.on_watch(m),
            Msg::Discord(s) => self.discord_status = Some(s),
            Msg::ConfigFileChanged => self.reload_config(),
            Msg::SignInStarted(res) => match res {
                Ok((clerk, pending)) => {
                    self.auth = AuthState::AwaitingCode { email: pending.email.clone() };
                    self.pending_sign_in = Some((clerk, pending));
                }
                Err(e) => self.auth = AuthState::Error { message: e.to_string() },
            },
            Msg::SignInFinished(res) => match res {
                Ok((clerk, signed_in)) => self.complete_sign_in(clerk, signed_in),
                Err(e @ AuthError::WrongCode(_)) => {
                    // Let the user retry with the same pending sign-in.
                    if let Some((_, p)) = &self.pending_sign_in {
                        self.auth = AuthState::AwaitingCode { email: p.email.clone() };
                    }
                    tracing::info!("{e}");
                    self.notice = Some(e.to_string());
                }
                Err(e) => {
                    self.pending_sign_in = None;
                    self.auth = AuthState::Error { message: e.to_string() };
                }
            },
            Msg::Environments(generation, res) => self.on_environments(generation, res),
            Msg::Shutdown => return false,
        }
        true
    }

    fn on_request(&mut self, req: Request) -> Response {
        match req {
            Request::Ping => Response::Pong { version: VERSION.into() },
            Request::Status => {
                self.publish();
                Response::Status(Box::new(self.status_tx.borrow().clone()))
            }
            Request::ReloadConfig => {
                self.reload_config();
                Response::Ok
            }
            Request::SetPaused { paused } => {
                self.paused = paused;
                self.recompute();
                Response::Ok
            }
            Request::Reconnect => {
                if self.account.is_some() {
                    self.restart_watchers();
                    self.refresh_environments();
                    Response::Ok
                } else {
                    Response::Error { message: "not signed in".into() }
                }
            }
            Request::SignInStart { email } => {
                let email = email.trim().to_string();
                if !email.contains('@') {
                    return Response::Error { message: "enter the email address of your T3 account".into() };
                }
                self.notice = None;
                self.auth = AuthState::Working { message: format!("Sending a code to {email}…") };
                let clerk = Arc::new(ClerkClient::new(self.http.clone(), clerk_url(), None));
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = clerk.begin_email_sign_in(&email).await.map(|p| (clerk, p));
                    let _ = tx.send(Msg::SignInStarted(res)).await;
                });
                Response::Ok
            }
            Request::SignInCode { code } => {
                let Some((clerk, pending)) = self.pending_sign_in.clone() else {
                    return Response::Error { message: "no sign-in in progress".into() };
                };
                self.notice = None;
                self.auth = AuthState::Working { message: "Checking the code…".into() };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = clerk.complete_email_sign_in(&pending, &code).await.map(|s| (clerk, s));
                    let _ = tx.send(Msg::SignInFinished(res)).await;
                });
                Response::Ok
            }
            Request::CancelSignIn => {
                self.pending_sign_in = None;
                if !matches!(self.auth, AuthState::SignedIn { .. }) {
                    self.auth = AuthState::SignedOut;
                }
                Response::Ok
            }
            Request::SignOut => {
                self.sign_out();
                Response::Ok
            }
            Request::RecentSessions { limit } => match self.db.recent_sessions(limit.min(500) as i64) {
                Ok(rows) => Response::Sessions {
                    sessions: rows
                        .into_iter()
                        .map(|r| SessionRecord {
                            environment_id: r.environment_id,
                            thread_id: r.thread_id,
                            project: r.project_name,
                            title: r.thread_title,
                            model: r.model,
                            status: r.last_status,
                            started_at: r.started_at.and_utc(),
                            ended_at: r.ended_at.map(|t| t.and_utc()),
                        })
                        .collect(),
                },
                Err(e) => Response::Error { message: e.to_string() },
            },
            Request::Quit => {
                self.quit.notify_one();
                Response::Ok
            }
        }
    }

    // ------------------------------------------------------------- config

    fn reload_config(&mut self) {
        let new = match Config::load_from(&self.paths.config_file) {
            Ok(c) => {
                self.config_error = None;
                c
            }
            Err(e) => {
                tracing::error!("{e}");
                self.config_error = Some(e.to_string());
                return;
            }
        };
        if new == self.config {
            return;
        }
        tracing::info!("configuration reloaded");
        let old = std::mem::replace(&mut self.config, new);
        logging::set_level(&self.config.general.log_level);
        self.presence.set_application_id(self.config.discord.application_id.trim());
        self.presence
            .set_min_interval(Duration::from_secs(self.config.presence.min_update_interval_secs.max(1)));
        self.history.set_enabled(self.config.general.record_history);

        if old.connection.base_url_override != self.config.connection.base_url_override
            || old.connection.reconnect_min_secs != self.config.connection.reconnect_min_secs
            || old.connection.reconnect_max_secs != self.config.connection.reconnect_max_secs
        {
            if self.account.is_some() {
                self.stop_account(false);
                self.restore_account();
            }
        } else if old.connection.environment_ids != self.config.connection.environment_ids {
            self.reconcile_watchers();
        }
        self.recompute();
    }

    fn relay_url(&self) -> url::Url {
        let o = self.config.connection.base_url_override.trim();
        let s = if o.is_empty() { t3_api::DEFAULT_RELAY_URL } else { o };
        let s = if s.ends_with('/') { s.to_string() } else { format!("{s}/") };
        url::Url::parse(&s).unwrap_or_else(|_| url::Url::parse(t3_api::DEFAULT_RELAY_URL).expect("valid"))
    }

    fn backoff(&self) -> Backoff {
        let c = &self.config.connection;
        let min = Duration::from_secs(c.reconnect_min_secs.max(1));
        Backoff { min, max: Duration::from_secs(c.reconnect_max_secs).max(min) }
    }

    // ------------------------------------------------------------- account

    fn restore_account(&mut self) {
        let row = match self.db.active_account() {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(e) => {
                self.auth = AuthState::Error { message: format!("database: {e}") };
                return;
            }
        };
        let creds: StoredCredentials = match serde_json::from_str(&row.credentials_json) {
            Ok(c) => c,
            Err(e) => {
                self.auth = AuthState::Error { message: format!("stored credentials unreadable ({e}); sign in again") };
                return;
            }
        };
        match AuthSession::restore(self.http.clone(), clerk_url(), &creds) {
            Ok(session) => {
                self.auth = AuthState::SignedIn {
                    user_id: row.user_id.clone(),
                    display_name: row.display_name.clone(),
                    email: row.email.clone(),
                };
                self.activate(row.id, Arc::new(session), row.credentials_json);
            }
            Err(e) => self.auth = AuthState::Error { message: e.to_string() },
        }
    }

    fn complete_sign_in(&mut self, clerk: Arc<ClerkClient>, signed_in: SignedIn) {
        self.pending_sign_in = None;
        let clerk = Arc::try_unwrap(clerk).unwrap_or_else(|arc| {
            ClerkClient::new(self.http.clone(), clerk_url(), arc.client_jwt())
        });
        let session = Arc::new(AuthSession::from_sign_in(clerk, &signed_in));
        let creds = serde_json::to_string(&session.credentials()).expect("serialize credentials");
        match self.db.upsert_active_account(
            &signed_in.user_id,
            signed_in.display_name.as_deref(),
            signed_in.email.as_deref(),
            &creds,
        ) {
            Ok(row) => {
                tracing::info!("signed in as {}", signed_in.email.as_deref().unwrap_or(&signed_in.user_id));
                self.auth = AuthState::SignedIn {
                    user_id: signed_in.user_id,
                    display_name: signed_in.display_name,
                    email: signed_in.email,
                };
                self.stop_account(false);
                self.activate(row.id, session, creds);
            }
            Err(e) => self.auth = AuthState::Error { message: format!("could not store the session: {e}") },
        }
    }

    fn activate(&mut self, db_id: i32, session: Arc<AuthSession>, saved_credentials: String) {
        self.generation += 1;
        let relay = Arc::new(RelayClient::new(self.http.clone(), self.relay_url(), session.clone()));
        self.account = Some(Account {
            db_id,
            generation: self.generation,
            session,
            relay,
            saved_credentials,
            environments: Vec::new(),
            listed: false,
            watchers: HashMap::new(),
        });
        // Show cached environments immediately.
        if let Ok(envs) = self.db.environments(db_id) {
            for e in envs {
                self.links.entry(e.id).or_insert(LinkState::Disconnected);
            }
        }
        self.refresh_environments();
    }

    fn stop_account(&mut self, forget: bool) {
        if let Some(acc) = self.account.take() {
            for (_, c) in acc.watchers {
                c.cancel();
            }
            if forget {
                let session = acc.session.clone();
                tokio::spawn(async move { session.sign_out().await });
                if let Err(e) = self.db.delete_account(acc.db_id) {
                    tracing::warn!("could not delete account: {e}");
                }
            }
        }
        self.links.clear();
        for c in self.threads.clear() {
            self.history.apply(&c);
        }
    }

    fn sign_out(&mut self) {
        self.stop_account(true);
        self.pending_sign_in = None;
        self.auth = AuthState::SignedOut;
        self.recompute();
    }

    fn persist_credentials_if_changed(&mut self) {
        let Some(acc) = self.account.as_mut() else { return };
        let now = serde_json::to_string(&acc.session.credentials()).expect("serialize credentials");
        if now != acc.saved_credentials {
            match self.db.update_credentials(acc.db_id, &now) {
                Ok(()) => acc.saved_credentials = now,
                Err(e) => tracing::warn!("could not persist rotated credentials: {e}"),
            }
        }
    }

    // -------------------------------------------------------- environments

    fn refresh_environments(&mut self) {
        let Some(acc) = &self.account else { return };
        let relay = acc.relay.clone();
        let generation = acc.generation;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let res = relay.list_environments().await;
            let _ = tx.send(Msg::Environments(generation, res)).await;
        });
    }

    fn on_environments(&mut self, generation: u64, res: Result<Vec<RelayEnvironment>, t3_api::ApiError>) {
        if self.account.as_ref().map(|a| a.generation) != Some(generation) {
            return; // stale (signed out / switched account meanwhile)
        }
        self.persist_credentials_if_changed();
        if let Some(acc) = self.account.as_mut() {
            acc.listed = true;
        }
        match res {
            Ok(envs) => {
                self.notice = None;
                let acc = self.account.as_mut().expect("checked");
                for e in &envs {
                    let meta = serde_json::json!({
                        "httpBaseUrl": e.endpoint.http_base_url,
                        "providerKind": e.endpoint.provider_kind,
                        "linkedAt": e.linked_at,
                    })
                    .to_string();
                    if let Err(err) = self.db.upsert_environment(acc.db_id, &e.environment_id, &e.display_name(), &meta) {
                        tracing::warn!("could not cache environment: {err}");
                    }
                }
                tracing::info!("{} environment(s) on this account", envs.len());
                acc.environments = envs;
                self.reconcile_watchers();
            }
            Err(e) if e.is_auth_fatal() => self.session_expired(),
            Err(e) => {
                tracing::warn!("listing environments failed: {e}");
                // Keep existing watchers; try again on the next refresh.
                if self.account.as_ref().is_some_and(|a| a.environments.is_empty()) {
                    self.notice = Some(format!("Could not list environments: {e}"));
                }
            }
        }
    }

    fn session_expired(&mut self) {
        tracing::warn!("T3 session expired; sign-in required");
        self.stop_account(true);
        self.auth = AuthState::Error { message: AuthError::SessionExpired.to_string() };
        self.recompute();
    }

    fn is_watched(&self, env_id: &str) -> bool {
        let ids = &self.config.connection.environment_ids;
        ids.is_empty() || ids.iter().any(|i| i == env_id)
    }

    fn reconcile_watchers(&mut self) {
        let backoff = self.backoff();
        let watched: HashSet<String> = self
            .account
            .as_ref()
            .map(|a| a.environments.iter().map(|e| e.environment_id.clone()).filter(|id| self.is_watched(id)).collect())
            .unwrap_or_default();
        let Some(acc) = self.account.as_mut() else { return };

        let stale: Vec<String> = acc.watchers.keys().filter(|id| !watched.contains(*id)).cloned().collect();
        let mut removed_envs = Vec::new();
        for id in stale {
            if let Some(c) = acc.watchers.remove(&id) {
                c.cancel();
            }
            removed_envs.push(id);
        }
        for env in acc.environments.iter().filter(|e| watched.contains(&e.environment_id)) {
            if acc.watchers.contains_key(&env.environment_id) {
                continue;
            }
            let cancel = CancellationToken::new();
            acc.watchers.insert(env.environment_id.clone(), cancel.clone());
            tracing::info!(env = %env.environment_id, name = %env.display_name(), "watching environment");
            tokio::spawn(t3_api::watch_environment(
                acc.relay.clone(),
                env.clone(),
                backoff,
                self.watch_tx.clone(),
                cancel,
            ));
        }
        let known: HashSet<String> = acc.environments.iter().map(|e| e.environment_id.clone()).collect();
        self.links.retain(|id, _| known.contains(id));
        for id in removed_envs {
            self.links.insert(id.clone(), LinkState::Disconnected);
            for c in self.threads.clear_environment(&id) {
                self.history.apply(&c);
            }
        }
        self.recompute();
    }

    fn restart_watchers(&mut self) {
        if let Some(acc) = self.account.as_mut() {
            for (_, c) in acc.watchers.drain() {
                c.cancel();
            }
            acc.relay.invalidate_token();
        }
        self.reconcile_watchers();
    }

    fn on_watch(&mut self, m: WatchMsg) {
        let Some(acc) = &self.account else { return };
        if !acc.watchers.contains_key(&m.environment_id) {
            return; // from a cancelled watcher
        }
        match m.event {
            WatchEvent::Link(s) => {
                let state = match s {
                    LinkStatus::Connecting => LinkState::Connecting,
                    LinkStatus::Connected { .. } => LinkState::Connected,
                    LinkStatus::ApprovalPending { code } => LinkState::ApprovalPending { code },
                    LinkStatus::Offline(_) => LinkState::Offline,
                    LinkStatus::Error(message) => LinkState::Error { message },
                };
                self.links.insert(m.environment_id, state);
            }
            WatchEvent::Threads(list) => {
                for c in self.threads.replace_environment(&m.environment_id, list) {
                    self.history.apply(&c);
                }
                self.recompute();
            }
            WatchEvent::AuthExpired => self.session_expired(),
        }
        self.persist_credentials_if_changed();
    }

    // ------------------------------------------------------------ presence

    fn recompute(&mut self) {
        let signed_in = matches!(self.auth, AuthState::SignedIn { .. });
        let view = if self.paused || !signed_in {
            None
        } else {
            let stats = t3_core::Stats {
                seconds_today: self.history.seconds_today(),
                seconds_week: self.history.seconds_week(),
            };
            t3_core::compose(&self.config, &self.threads.sorted(), stats, Utc::now())
        };
        if view != self.last_presence {
            self.presence.set(view.clone());
            self.last_presence = view;
        }
    }

    fn publish(&self) {
        let envs = self
            .account
            .as_ref()
            .map(|a| {
                a.environments
                    .iter()
                    .map(|e| EnvironmentStatus {
                        id: e.environment_id.clone(),
                        name: e.display_name(),
                        watched: self.is_watched(&e.environment_id),
                        link: self.links.get(&e.environment_id).cloned().unwrap_or(LinkState::Disconnected),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let status = ServiceStatus {
            version: VERSION.into(),
            auth: self.auth.clone(),
            environments: envs,
            listing_machines: self.account.as_ref().is_some_and(|a| !a.listed),
            discord: self.discord_status.clone(),
            paused: self.paused,
            presence: self.last_presence.clone(),
            threads: self.threads.sorted(),
            seconds_today: self.history.seconds_today(),
            seconds_week: self.history.seconds_week(),
            config_error: self.config_error.clone(),
            notice: self.notice.clone(),
        };
        self.status_tx.send_if_modified(|cur| {
            let changed = serde_json::to_value(&*cur).ok() != serde_json::to_value(&status).ok();
            if changed {
                *cur = status;
            }
            changed
        });
    }
}

fn clerk_url() -> url::Url {
    let s = std::env::var("T3_DISCORD_CLERK_URL").unwrap_or_else(|_| t3_auth::DEFAULT_CLERK_URL.to_string());
    url::Url::parse(&s).unwrap_or_else(|_| url::Url::parse(t3_auth::DEFAULT_CLERK_URL).expect("valid"))
}
