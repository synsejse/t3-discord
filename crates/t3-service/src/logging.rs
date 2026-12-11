use tracing_subscriber::{EnvFilter, fmt, prelude::*, reload};

static RELOAD: std::sync::OnceLock<reload::Handle<EnvFilter, tracing_subscriber::Registry>> =
    std::sync::OnceLock::new();

fn filter(directive: &str) -> EnvFilter {
    EnvFilter::try_from_env("T3_DISCORD_LOG")
        .or_else(|_| EnvFilter::try_new(directive))
        .unwrap_or_else(|_| EnvFilter::new("info"))
}

/// Install the global subscriber. `RUST_LOG`-style override: `T3_DISCORD_LOG`.
pub fn init(directive: &str) {
    let (layer, handle) = reload::Layer::new(filter(directive));
    let _ = tracing_subscriber::registry()
        .with(layer)
        .with(fmt::layer().with_target(true))
        .try_init();
    let _ = RELOAD.set(handle);
}

/// Change the log filter at runtime (config reload).
pub fn set_level(directive: &str) {
    if let Some(h) = RELOAD.get() {
        let _ = h.modify(|f| *f = filter(directive));
    }
}
