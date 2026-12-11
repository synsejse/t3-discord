//! Background thread that polls the service status and runs IPC actions so
//! the UI thread never blocks on the socket.

use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use t3_ipc::{IpcClient, Request, Response, ServiceStatus, SessionRecord};

#[derive(Default)]
pub struct Shared {
    /// `Ok` = latest status, `Err` = why the service is unreachable.
    pub status: Option<Result<ServiceStatus, String>>,
    pub sessions: Vec<SessionRecord>,
    /// Why the last action failed (shown in the footer).
    pub last_message: Option<(bool, String)>,
}

pub struct Poller {
    pub shared: Arc<Mutex<Shared>>,
    tx: mpsc::Sender<Request>,
}

impl Poller {
    pub fn spawn(client: IpcClient, ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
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

fn run(client: IpcClient, ctx: egui::Context, shared: Arc<Mutex<Shared>>, rx: mpsc::Receiver<Request>) {
    let mut tick = 0u32;
    loop {
        match rx.recv_timeout(Duration::from_millis(1000)) {
            Ok(req) => {
                // Successes are confirmed by the UI itself; only failures are reported back.
                let message = match client.request(&req) {
                    Ok(Response::Sessions { sessions }) => {
                        shared.lock().unwrap().sessions = sessions;
                        None
                    }
                    Ok(_) => None,
                    Err(e) => Some((false, e.to_string())),
                };
                if message.is_some() {
                    shared.lock().unwrap().last_message = message;
                }
                refresh_status(&client, &shared);
                continue_poll(&ctx);
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }

        let status = client.status().map_err(|e| e.to_string());
        let refresh_sessions = status.is_ok() && tick.is_multiple_of(10);
        shared.lock().unwrap().status = Some(status);
        if refresh_sessions
            && let Ok(Response::Sessions { sessions }) = client.request(&Request::RecentSessions { limit: 200 })
        {
            shared.lock().unwrap().sessions = sessions;
        }
        tick = tick.wrapping_add(1);
        continue_poll(&ctx);
    }
}

fn refresh_status(client: &IpcClient, shared: &Arc<Mutex<Shared>>) {
    let status = client.status().map_err(|e| e.to_string());
    shared.lock().unwrap().status = Some(status);
}

fn continue_poll(ctx: &egui::Context) {
    ctx.request_repaint();
}
