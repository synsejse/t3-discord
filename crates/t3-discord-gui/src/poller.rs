//! Background thread that polls the service status and runs IPC actions so
//! the UI thread never blocks on the socket.

use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use t3_ipc::{IpcClient, IpcError, Request, Response, ServiceStatus, SessionRecord};

/// What the last attempt to reach the background service found.
#[derive(Clone, Default)]
pub enum Service {
    /// Not asked yet, or the first answer is still on its way.
    #[default]
    Unknown,
    /// Nothing is listening on the socket.
    Stopped,
    /// Something is listening, but it did not give a usable answer.
    Unresponsive(String),
    Up(Box<ServiceStatus>),
}

#[derive(Default)]
pub struct Shared {
    pub service: Service,
    pub sessions: Vec<SessionRecord>,
    /// Why the last action failed (shown in the footer).
    pub last_message: Option<(bool, String)>,
}

pub struct Poller {
    pub shared: Arc<Mutex<Shared>>,
    tx: mpsc::Sender<Request>,
}

/// How often to ask a running service, and how often to look for one that is not there.
const POLL_UP: Duration = Duration::from_millis(1000);
const POLL_DOWN: Duration = Duration::from_millis(250);
const SESSIONS_EVERY: Duration = Duration::from_secs(10);

impl Poller {
    pub fn spawn(client: IpcClient, ctx: egui::Context) -> Self {
        // Ask once before the first frame, so the window opens on the real
        // state. A stuck service gets a short wait and the thread takes over.
        let first = ask(&client.clone().with_timeout(Duration::from_millis(250)));
        let service = if matches!(first, Service::Unresponsive(_)) { Service::Unknown } else { first };
        let shared = Arc::new(Mutex::new(Shared { service, ..Shared::default() }));
        let (tx, rx) = mpsc::channel::<Request>();
        let s = shared.clone();
        thread::Builder::new()
            .name("ipc-poller".into())
            .spawn(move || run(client, ctx, s, rx))
            .expect("spawn poller");
        Self { shared, tx }
    }

    pub fn send(&self, req: Request) {
        let _ = self.tx.send(req);
    }
}

fn ask(client: &IpcClient) -> Service {
    match client.status() {
        Ok(status) => Service::Up(Box::new(status)),
        Err(IpcError::NotRunning(_)) => Service::Stopped,
        Err(e) => Service::Unresponsive(e.to_string()),
    }
}

fn run(client: IpcClient, ctx: egui::Context, shared: Arc<Mutex<Shared>>, rx: mpsc::Receiver<Request>) {
    let mut sessions_at: Option<Instant> = None;
    let mut wait = Duration::ZERO;
    loop {
        match rx.recv_timeout(wait) {
            Ok(req) => {
                // Successes are confirmed by the UI itself; only failures are reported back.
                match client.request(&req) {
                    Ok(Response::Sessions { sessions }) => shared.lock().unwrap().sessions = sessions,
                    Ok(_) => {}
                    Err(e) => shared.lock().unwrap().last_message = Some((false, e.to_string())),
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }

        let service = ask(&client);
        let up = matches!(service, Service::Up(_));
        shared.lock().unwrap().service = service;
        if !up {
            // Fetch the history again as soon as the service is back.
            sessions_at = None;
        } else if sessions_at.is_none_or(|at| at.elapsed() >= SESSIONS_EVERY)
            && let Ok(Response::Sessions { sessions }) = client.request(&Request::RecentSessions { limit: 200 })
        {
            shared.lock().unwrap().sessions = sessions;
            sessions_at = Some(Instant::now());
        }
        wait = if up { POLL_UP } else { POLL_DOWN };
        ctx.request_repaint();
    }
}
