//! t3-discord tray service.
//!
//! Runs the long-lived service (T3 Connect ↔ Discord Rich Presence) and shows
//! a StatusNotifierItem tray icon for quick actions. `--no-tray` runs headless
//! (useful under systemd without a tray host); the GUI and the IPC socket keep
//! working either way.

mod icon;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use ksni::{
    MenuItem, Tray, TrayMethods,
    menu::{CheckmarkItem, StandardItem},
};
use t3_ipc::{ActivityKind, AuthState, DiscordStatus, Request, ServiceStatus};
use t3_service::ServiceHandle;

#[derive(Parser, Debug)]
#[command(version, about = "Shows T3 Code agent activity as your Discord status")]
struct Args {
    /// Do not show a tray icon.
    #[arg(long)]
    no_tray: bool,
    /// Use this config file instead of the default.
    #[arg(long, env = "T3_DISCORD_CONFIG")]
    config: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    if let Some(c) = &args.config {
        // Paths::resolve() reads this, keeping every component consistent.
        // SAFETY: single-threaded at this point, before the runtime starts.
        unsafe { std::env::set_var("T3_DISCORD_CONFIG", c) };
    }
    let paths = t3_config::Paths::resolve()?;
    let config = t3_config::Config::load_from(&paths.config_file).unwrap_or_default();
    t3_service::logging::init(&config.general.log_level);

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async move {
        let service = t3_service::start(paths).await?;

        let tray_handle = if args.no_tray {
            None
        } else {
            let tray = T3Tray {
                service: service.clone(),
                status: service.status().borrow().clone(),
            };
            match tray.spawn().await {
                Ok(h) => Some(h),
                Err(e) => {
                    tracing::warn!("tray icon unavailable ({e}); running headless");
                    None
                }
            }
        };

        // Mirror service status into the tray.
        if let Some(h) = tray_handle.clone() {
            let mut rx = service.status();
            tokio::spawn(async move {
                while rx.changed().await.is_ok() {
                    let s = rx.borrow_and_update().clone();
                    if h.update(|t| t.status = s).await.is_none() {
                        break;
                    }
                }
            });
        }

        tokio::select! {
            _ = service.wait_for_quit() => {}
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm() => {}
        }
        tracing::info!("shutting down");
        service.shutdown().await;
        if let Some(h) = tray_handle {
            h.shutdown().await;
        }
        anyhow::Ok(())
    })
}

async fn sigterm() {
    match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(mut s) => {
            s.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

struct T3Tray {
    service: ServiceHandle,
    status: ServiceStatus,
}

impl T3Tray {
    fn send(&self, req: Request) {
        let svc = self.service.clone();
        tokio::spawn(async move {
            if let t3_ipc::Response::Error { message } = svc.request(req).await {
                tracing::warn!("{message}");
            }
        });
    }

    fn badge(&self) -> icon::Badge {
        use icon::Badge;
        let s = &self.status;
        if s.paused {
            return Badge::Paused;
        }
        if matches!(s.auth, AuthState::Error { .. } | AuthState::SignedOut) {
            return Badge::Problem;
        }
        if s.threads.iter().any(|t| t.activity == ActivityKind::Working) {
            Badge::Working
        } else if s.threads.iter().any(|t| t.activity.is_active()) {
            Badge::Waiting
        } else {
            Badge::None
        }
    }

    fn summary(&self) -> String {
        let s = &self.status;
        match &s.auth {
            AuthState::SignedOut => return "Not signed in to T3".into(),
            AuthState::AwaitingCode { .. } | AuthState::Working { .. } => return "Signing in…".into(),
            AuthState::Error { message } => return format!("Auth error: {message}"),
            AuthState::SignedIn { .. } => {}
        }
        match &s.presence {
            _ if s.paused => "Hidden on Discord".into(),
            Some(p) if !p.details.is_empty() => p.details.clone(),
            Some(p) => p.state.clone(),
            None => "Nothing running".into(),
        }
    }
}

fn open_gui() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("t3-discord-gui")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "t3-discord-gui".into());
    match std::process::Command::new(&exe).spawn() {
        // Wait for it on a thread so the finished window is not left behind as a zombie.
        Ok(mut child) => {
            std::thread::spawn(move || match child.wait() {
                Ok(status) if !status.success() => tracing::warn!("settings window exited with {status}"),
                _ => {}
            });
        }
        Err(e) => tracing::error!("could not launch {}: {e}", exe.display()),
    }
}

impl Tray for T3Tray {
    fn id(&self) -> String {
        "t3-discord".into()
    }

    fn title(&self) -> String {
        "T3 Discord Presence".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let b = self.badge();
        icon::SIZES.iter().map(|&size| icon::render(size, b)).collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "T3 Discord Presence".into(),
            description: self.summary(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        open_gui();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let s = &self.status;
        let mut items: Vec<MenuItem<Self>> = vec![
            StandardItem {
                label: self.summary(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        ];
        let discord = match &s.discord {
            Some(DiscordStatus::Connected) => "Discord: connected",
            Some(DiscordStatus::NotConfigured) => "Discord: set an application id",
            Some(DiscordStatus::Unavailable(_)) => "Discord: not running",
            Some(DiscordStatus::Connecting) => "Discord: connecting…",
            _ => "Discord: idle",
        };
        items.push(
            StandardItem {
                label: discord.into(),
                enabled: false,
                ..Default::default()
            }
            .into(),
        );
        items.push(MenuItem::Separator);
        items.push(
            CheckmarkItem {
                label: "Show on Discord".into(),
                checked: !s.paused,
                activate: Box::new(|t: &mut Self| {
                    let paused = !t.status.paused;
                    t.status.paused = paused;
                    t.send(Request::SetPaused { paused });
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Settings…".into(),
                icon_name: "preferences-system".into(),
                activate: Box::new(|_| open_gui()),
                ..Default::default()
            }
            .into(),
        );
        match s.auth {
            AuthState::SignedIn { .. } => {
                items.push(
                    StandardItem {
                        label: "Reconnect".into(),
                        icon_name: "view-refresh".into(),
                        activate: Box::new(|t: &mut Self| t.send(Request::Reconnect)),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            AuthState::AwaitingCode { .. } | AuthState::Working { .. } => {
                items.push(
                    StandardItem {
                        label: "Cancel sign-in".into(),
                        activate: Box::new(|t: &mut Self| t.send(Request::CancelSignIn)),
                        ..Default::default()
                    }
                    .into(),
                );
            }
            _ => {
                items.push(
                    StandardItem {
                        label: "Sign in to T3…".into(),
                        icon_name: "system-users".into(),
                        activate: Box::new(|_| open_gui()),
                        ..Default::default()
                    }
                    .into(),
                );
            }
        }
        items.push(MenuItem::Separator);
        items.push(
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| t.send(Request::Quit)),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}
