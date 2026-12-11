//! t3-discord settings window.
//!
//! A thin client: it edits the shared TOML config and talks to the tray
//! service over the local IPC socket for live status and actions.

mod app;
mod assets;
mod demo;
mod link;
mod monitor;
mod pages;
mod poller;
mod shot;
mod theme;
mod widgets;

use anyhow::Result;

/// The T3 Code logo (window icon and in-app artwork).
pub const LOGO_PNG: &[u8] = include_bytes!("../../../assets/icons/t3code-256.png");

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();

    let paths = t3_config::Paths::resolve()?;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("T3 Discord Presence")
            .with_app_id("t3-discord")
            .with_icon(eframe::icon_data::from_png_bytes(LOGO_PNG)?)
            .with_inner_size(shot::size().unwrap_or([880.0, 700.0]))
            .with_min_inner_size([680.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "t3-discord",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, paths)))),
    )
    .map_err(|e| anyhow::anyhow!("failed to start GUI: {e}"))
}
