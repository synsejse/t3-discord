//! Configuration for t3-discord.
//!
//! The configuration is a single TOML file (by default
//! `$XDG_CONFIG_HOME/t3-discord/config.toml`). Every field has a default, so a
//! missing or partial file is always valid. The GUI edits the same file and the
//! tray service hot-reloads it.

mod paths;

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub use paths::Paths;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not determine a home directory for config/data paths")]
    NoHome,
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid config file {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("could not serialize config: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub connection: ConnectionConfig,
    pub discord: DiscordConfig,
    pub presence: PresenceConfig,
    pub privacy: PrivacyConfig,
}

/// Colour scheme of the settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// Follow the desktop's light/dark setting.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// `tracing` filter directive, e.g. `info` or `t3_api=debug,info`.
    pub log_level: String,
    /// Show the presence as soon as the service starts.
    pub enabled_on_start: bool,
    /// Keep a local history of agent sessions in the database.
    pub record_history: bool,
    /// Days of history to keep; 0 = forever.
    pub history_retention_days: u32,
    /// Colour scheme of the settings window.
    pub theme: ThemeChoice,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            log_level: "info".into(),
            enabled_on_start: true,
            record_history: true,
            history_retention_days: 30,
            theme: ThemeChoice::System,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionConfig {
    /// Which T3 Connect environments to watch. Empty = all environments on the account.
    pub environment_ids: Vec<String>,
    /// Initial reconnect delay in seconds (exponential backoff, capped by `reconnect_max_secs`).
    pub reconnect_min_secs: u64,
    pub reconnect_max_secs: u64,
    /// Override the T3 Connect base URL (leave empty for the default).
    pub base_url_override: String,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            environment_ids: Vec::new(),
            reconnect_min_secs: 2,
            reconnect_max_secs: 120,
            base_url_override: String::new(),
        }
    }
}

/// What the small (badge) image on the presence shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SmallImage {
    /// The logo of the model's maker (see `provider_images`), falling back to
    /// the status badge when the model is unknown.
    #[default]
    Provider,
    /// A badge for the current status (working / waiting / idle).
    Status,
    /// No small image.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordConfig {
    /// Discord application ID (create one at https://discord.com/developers/applications).
    /// Its name is what Discord shows as "Playing <name>".
    pub application_id: String,
    /// Asset key (uploaded under Rich Presence -> Art Assets) or an https URL.
    pub large_image: String,
    /// Tooltip of the large image (a template, same placeholders as the presence lines).
    pub large_text: String,
    pub small_image: SmallImage,
    /// Tooltip of the small image (a template). Falls back to the status when empty.
    pub small_text: String,
    /// Model/provider logos: a keyword → asset key (or https URL). The keyword
    /// is matched case-insensitively against the model name first, then the
    /// provider; the longest matching keyword wins.
    pub provider_images: BTreeMap<String, String>,
    /// Per-status small image asset keys / URLs.
    pub small_image_working: String,
    pub small_image_waiting: String,
    pub small_image_idle: String,
    /// Up to two buttons shown on the presence.
    pub buttons: Vec<PresenceButton>,
}

impl Default for DiscordConfig {
    fn default() -> Self {
        let provider_images = [
            ("claude", "claude"),
            ("gpt", "openai"),
            ("codex", "openai"),
            ("openai", "openai"),
            ("gemini", "gemini"),
            ("cursor", "cursor"),
            ("opencode", "opencode"),
            ("grok", "grok"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        Self {
            application_id: String::new(),
            large_image: "t3code".into(),
            large_text: "T3 Code".into(),
            small_image: SmallImage::Provider,
            small_text: "{model}".into(),
            provider_images,
            small_image_working: "working".into(),
            small_image_waiting: "waiting".into(),
            small_image_idle: "idle".into(),
            buttons: Vec::new(),
        }
    }
}

impl DiscordConfig {
    /// The logo for a thread's model/provider, if a keyword matches.
    pub fn provider_image(&self, model: Option<&str>, provider: &[Option<&str>]) -> Option<&str> {
        let find = |hay: &str| {
            let hay = hay.to_lowercase();
            self.provider_images
                .iter()
                .filter(|(k, v)| !k.is_empty() && !v.is_empty() && hay.contains(&k.to_lowercase()))
                .max_by_key(|(k, _)| k.len())
                .map(|(_, v)| v.as_str())
        };
        model
            .and_then(find)
            .or_else(|| provider.iter().flatten().find_map(|p| find(p)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PresenceButton {
    pub label: String,
    pub url: String,
}

/// What to do when no thread is actively running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IdleBehavior {
    /// Keep showing the last thread with an idle status.
    #[default]
    ShowIdle,
    /// Clear the Discord presence entirely.
    Clear,
}

/// Which thread to display when several are active at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThreadSelection {
    /// The thread whose activity changed most recently.
    #[default]
    MostRecent,
    /// The thread that has been running the longest.
    LongestRunning,
}

/// When a rotation frame may be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FrameWhen {
    #[default]
    Working,
    Waiting,
    Idle,
    Always,
}

/// One extra presence frame (see `PresenceConfig::rotation`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RotationFrame {
    pub when: FrameWhen,
    pub details: String,
    pub state: String,
}

impl RotationFrame {
    fn new(when: FrameWhen, details: &str, state: &str) -> Self {
        Self { when, details: details.into(), state: state.into() }
    }

    pub fn defaults() -> Vec<Self> {
        vec![
            Self::new(FrameWhen::Working, "{status} in {project}", "with {model}"),
            Self::new(FrameWhen::Working, "{status} in {project}", "{branch} on {environment}"),
            Self::new(FrameWhen::Working, "{status} in {project}", "plus {more}"),
            Self::new(FrameWhen::Working, "{status} in {project}", "{today} of agent time today"),
            Self::new(FrameWhen::Waiting, "Waiting on you in {project}", "with {model}"),
            Self::new(FrameWhen::Idle, "Idle in {project}", "{today} of agent time today"),
            Self::new(FrameWhen::Idle, "Idle in {project}", "{week} of agent time this week"),
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresenceConfig {
    /// First line. Placeholders: {project} {thread} {status} {model} {provider}
    /// {environment} {active_count} {threads} {more} {branch} {today} {week}
    pub details_template: String,
    /// Second line, same placeholders.
    pub state_template: String,
    /// Templates used while the agent waits for you (approval or input).
    pub waiting_details_template: String,
    pub waiting_state_template: String,
    /// Template used when idle (if `idle_behavior = show_idle`).
    pub idle_details_template: String,
    pub idle_state_template: String,
    /// Extra frames the presence cycles through, after the main lines above.
    /// A frame is skipped whenever one of its placeholders is empty.
    pub rotation: Vec<RotationFrame>,
    /// Seconds each frame stays up. 0 disables rotation.
    pub rotation_interval_secs: u64,
    pub idle_behavior: IdleBehavior,
    /// Seconds without activity before switching to idle.
    pub idle_timeout_secs: u64,
    pub thread_selection: ThreadSelection,
    /// Show an elapsed timer since the current turn / session started.
    pub show_elapsed: bool,
    /// Elapsed timer covers the whole session instead of the current turn.
    pub elapsed_whole_session: bool,
    /// Minimum seconds between Discord updates (Discord rate-limits to ~1/15s).
    pub min_update_interval_secs: u64,
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self {
            details_template: "{status} in {project}".into(),
            state_template: "{thread}".into(),
            waiting_details_template: "Waiting on you in {project}".into(),
            waiting_state_template: "{thread}".into(),
            idle_details_template: "Idle in {project}".into(),
            idle_state_template: "{thread}".into(),
            rotation: RotationFrame::defaults(),
            rotation_interval_secs: 15,
            idle_behavior: IdleBehavior::ShowIdle,
            idle_timeout_secs: 300,
            thread_selection: ThreadSelection::MostRecent,
            show_elapsed: true,
            elapsed_whole_session: false,
            min_update_interval_secs: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    pub show_project_name: bool,
    pub show_thread_title: bool,
    pub show_model: bool,
    pub show_environment_name: bool,
    /// Text substituted for hidden values.
    pub hidden_placeholder: String,
    /// Projects (by name) that are never shown; the presence shows `hidden_placeholder`.
    pub hidden_projects: Vec<String>,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            show_project_name: true,
            show_thread_title: true,
            show_model: true,
            show_environment_name: true,
            hidden_placeholder: "a secret project".into(),
            hidden_projects: Vec::new(),
        }
    }
}

impl Config {
    /// Load from `path`, returning defaults if the file does not exist.
    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|source| ConfigError::Parse {
                path: path.to_owned(),
                source,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(ConfigError::Io {
                path: path.to_owned(),
                source,
            }),
        }
    }

    /// Load from the default location.
    pub fn load() -> Result<Self, ConfigError> {
        Self::load_from(&Paths::resolve()?.config_file)
    }

    /// Atomically write to `path` (write temp file + rename).
    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        let io = |source| ConfigError::Io {
            path: path.to_owned(),
            source,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let text = toml::to_string_pretty(self)?;
        let tmp = path.with_extension("toml.tmp");
        {
            let mut f = fs::File::create(&tmp).map_err(io)?;
            f.write_all(b"# t3-discord configuration. Edited by the GUI; safe to edit by hand.\n\n")
                .map_err(io)?;
            f.write_all(text.as_bytes()).map_err(io)?;
            f.sync_all().map_err(io)?;
        }
        fs::rename(&tmp, path).map_err(io)?;
        Ok(())
    }

    pub fn save(&self) -> Result<(), ConfigError> {
        self.save_to(&Paths::resolve()?.config_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_partial() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), cfg);

        let partial: Config = toml::from_str("[discord]\napplication_id = \"123\"\n").unwrap();
        assert_eq!(partial.discord.application_id, "123");
        assert_eq!(partial.presence, PresenceConfig::default());
    }
}
