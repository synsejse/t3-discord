//! Shared domain model and presence composition.
//!
//! The T3 protocol crate produces [`ThreadSummary`] values; this crate turns
//! them plus the user's [`Config`] into a [`PresenceView`]. Both the service
//! (for the real presence) and the GUI (for the live preview) use it, so what
//! you see in the settings window is exactly what Discord gets.

use chrono::{DateTime, Utc};
use discord_presence::{PresenceView, template};
use serde::{Deserialize, Serialize};
use t3_config::{Config, FrameWhen, IdleBehavior, SmallImage, ThreadSelection};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    Working,
    WaitingForApproval,
    WaitingForInput,
    Idle,
    Error,
}

impl ActivityKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::WaitingForApproval => "Waiting for approval",
            Self::WaitingForInput => "Waiting for input",
            Self::Idle => "Idle",
            Self::Error => "Error",
        }
    }

    /// Whether this counts as "the agent is doing something right now".
    pub fn is_active(self) -> bool {
        matches!(self, Self::Working | Self::WaitingForApproval | Self::WaitingForInput)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::WaitingForApproval => "waiting_for_approval",
            Self::WaitingForInput => "waiting_for_input",
            Self::Idle => "idle",
            Self::Error => "error",
        }
    }
}

/// One thread's current state, as observed over T3 Connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSummary {
    pub environment_id: String,
    pub environment_name: Option<String>,
    pub thread_id: String,
    pub title: Option<String>,
    pub project: Option<String>,
    pub branch: Option<String>,
    /// Provider display name, e.g. "Claude".
    pub provider: Option<String>,
    /// Provider driver id, e.g. "claudeAgent" / "codex".
    #[serde(default)]
    pub driver: Option<String>,
    pub model: Option<String>,
    pub activity: ActivityKind,
    /// When the current activity (turn) started.
    pub since: Option<DateTime<Utc>>,
    /// Last time anything about this thread changed.
    pub updated_at: Option<DateTime<Utc>>,
}

impl ThreadSummary {
    fn last_change(&self) -> DateTime<Utc> {
        self.updated_at.or(self.since).unwrap_or(DateTime::<Utc>::MIN_UTC)
    }
}

/// Usage totals shown by the `{today}` / `{week}` placeholders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub seconds_today: i64,
    pub seconds_week: i64,
}

/// "2h 14m", "14m", or empty for less than a minute.
pub fn format_duration(seconds: i64) -> String {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, 0) => String::new(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Compose the Discord presence for the given threads, or `None` to clear it.
pub fn compose(
    cfg: &Config,
    threads: &[ThreadSummary],
    stats: Stats,
    now: DateTime<Utc>,
) -> Option<PresenceView> {
    let active: Vec<&ThreadSummary> = threads.iter().filter(|t| t.activity.is_active()).collect();

    let selected = match cfg.presence.thread_selection {
        ThreadSelection::MostRecent => active.iter().max_by_key(|t| t.last_change()).copied(),
        ThreadSelection::LongestRunning => active
            .iter()
            .min_by_key(|t| t.since.unwrap_or(DateTime::<Utc>::MAX_UTC))
            .copied(),
    };

    let (thread, idle) = match selected {
        Some(t) => (Some(t), false),
        None => {
            let last = threads.iter().max_by_key(|t| t.last_change());
            let recent = last.filter(|t| {
                (now - t.last_change()).num_seconds() < cfg.presence.idle_timeout_secs as i64
            });
            match (recent, cfg.presence.idle_behavior) {
                (Some(t), _) => (Some(t), true),
                (None, IdleBehavior::ShowIdle) => (last, true),
                (None, IdleBehavior::Clear) => return None,
            }
        }
    };

    let status = if idle { ActivityKind::Idle } else { thread.map_or(ActivityKind::Idle, |t| t.activity) };
    let vars = Vars { cfg, thread, active_count: active.len(), idle, stats };
    let lookup = |k: &str| vars.get(k);
    let p = &cfg.presence;
    let d = &cfg.discord;

    // The main lines for this status, then any rotation frames that apply and
    // have all their placeholders filled.
    let (base_details, base_state, when) = match status {
        ActivityKind::Idle => (&p.idle_details_template, &p.idle_state_template, FrameWhen::Idle),
        ActivityKind::WaitingForApproval | ActivityKind::WaitingForInput => {
            (&p.waiting_details_template, &p.waiting_state_template, FrameWhen::Waiting)
        }
        ActivityKind::Working | ActivityKind::Error => {
            (&p.details_template, &p.state_template, FrameWhen::Working)
        }
    };
    let mut frames = vec![(template::render(base_details, lookup), template::render(base_state, lookup))];
    if p.rotation_interval_secs > 0 {
        frames.extend(
            p.rotation
                .iter()
                .filter(|f| f.when == when || f.when == FrameWhen::Always)
                .filter_map(|f| {
                    Some((
                        template::render_complete(&f.details, lookup)?,
                        template::render_complete(&f.state, lookup)?,
                    ))
                })
                .filter(|(details, state)| !details.is_empty() || !state.is_empty()),
        );
    }
    let slot = now.timestamp().max(0) as u64 / p.rotation_interval_secs.max(1);
    let (details, state) = frames.swap_remove((slot % frames.len() as u64) as usize);

    let status_image = match status {
        ActivityKind::Working => &d.small_image_working,
        ActivityKind::WaitingForApproval | ActivityKind::WaitingForInput => &d.small_image_waiting,
        ActivityKind::Idle | ActivityKind::Error => &d.small_image_idle,
    };
    let small_image = match d.small_image {
        SmallImage::None => String::new(),
        SmallImage::Status => status_image.clone(),
        SmallImage::Provider => thread
            .filter(|_| cfg.privacy.show_model)
            .and_then(|t| d.provider_image(t.model.as_deref(), &[t.driver.as_deref(), t.provider.as_deref()]))
            .map_or_else(|| status_image.clone(), str::to_string),
    };

    let start = if !p.show_elapsed || idle {
        None
    } else if p.elapsed_whole_session {
        active.iter().filter_map(|t| t.since).min()
    } else {
        thread.and_then(|t| t.since)
    };

    Some(PresenceView {
        details,
        state,
        large_image: d.large_image.clone(),
        large_text: template::render(&d.large_text, lookup),
        small_text: match template::render(&d.small_text, lookup) {
            _ if small_image.is_empty() => String::new(),
            text if text.is_empty() => status.label().to_string(),
            text => text,
        },
        small_image,
        start_timestamp_ms: start.map(|s| s.timestamp_millis()),
        buttons: d.buttons.iter().map(|b| (b.label.clone(), b.url.clone())).collect(),
    })
}

struct Vars<'a> {
    cfg: &'a Config,
    thread: Option<&'a ThreadSummary>,
    active_count: usize,
    idle: bool,
    stats: Stats,
}

impl Vars<'_> {
    fn get(&self, key: &str) -> Option<String> {
        let p = &self.cfg.privacy;
        let hidden = || Some(p.hidden_placeholder.clone());
        let t = self.thread;
        let project_hidden = t
            .and_then(|t| t.project.as_deref())
            .is_some_and(|name| p.hidden_projects.iter().any(|h| h.eq_ignore_ascii_case(name)));
        match key {
            "status" => Some(
                if self.idle { ActivityKind::Idle } else { t.map_or(ActivityKind::Idle, |t| t.activity) }
                    .label()
                    .to_string(),
            ),
            "project" if !p.show_project_name || project_hidden => hidden(),
            "project" => t.and_then(|t| t.project.clone()),
            "thread" if !p.show_thread_title || project_hidden => hidden(),
            "thread" => t.and_then(|t| t.title.clone()),
            "branch" if !p.show_project_name || project_hidden => None,
            "branch" => t.and_then(|t| t.branch.clone()),
            "model" if !p.show_model => None,
            "model" => t.and_then(|t| t.model.clone()),
            "provider" => t.and_then(|t| t.provider.clone()),
            "environment" if !p.show_environment_name => None,
            "environment" => t.and_then(|t| t.environment_name.clone()),
            "active_count" => Some(self.active_count.to_string()),
            "more" => match self.active_count.saturating_sub(1) {
                0 => None,
                1 => Some("1 more thread".into()),
                n => Some(format!("{n} more threads")),
            },
            "today" => Some(format_duration(self.stats.seconds_today)),
            "week" => Some(format_duration(self.stats.seconds_week)),
            "threads" => Some(match self.active_count {
                0 => "no active threads".into(),
                1 => "1 active thread".into(),
                n => format!("{n} active threads"),
            }),
            _ => None,
        }
    }
}

/// Placeholders understood by the templates, for help text in the GUI.
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    ("{status}", "Working / Waiting for approval / Waiting for input / Idle"),
    ("{project}", "Project name"),
    ("{thread}", "Thread title"),
    ("{branch}", "Git branch of the thread, if known"),
    ("{model}", "Model, e.g. Claude Opus 5.5"),
    ("{provider}", "Agent provider, e.g. Codex / Claude"),
    ("{environment}", "Name of the T3 environment (machine)"),
    ("{active_count}", "Number of threads currently active"),
    ("{threads}", "\"2 active threads\""),
    ("{more}", "\"2 more threads\" (empty with a single active thread)"),
    ("{today}", "Agent time today, e.g. 2h 14m"),
    ("{week}", "Agent time in the last 7 days"),
];

/// Sample data for previews.
pub fn sample_threads(now: DateTime<Utc>) -> Vec<ThreadSummary> {
    vec![ThreadSummary {
        environment_id: "sample".into(),
        environment_name: Some("workstation".into()),
        thread_id: "sample".into(),
        title: Some("Add tray icon and settings window".into()),
        project: Some("t3-discord".into()),
        branch: Some("main".into()),
        provider: Some("Claude".into()),
        driver: Some("claudeAgent".into()),
        model: Some("Claude Opus 5.5".into()),
        activity: ActivityKind::Working,
        since: Some(now - chrono::Duration::minutes(4)),
        updated_at: Some(now),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_rotation() -> Config {
        let mut cfg = Config::default();
        cfg.presence.rotation_interval_secs = 0;
        cfg
    }

    #[test]
    fn compose_working() {
        let now = Utc::now();
        let v = compose(&no_rotation(), &sample_threads(now), Stats::default(), now).unwrap();
        assert_eq!(v.details, "Working in t3-discord");
        assert_eq!(v.state, "Add tray icon and settings window");
        assert!(v.start_timestamp_ms.is_some());
        assert_eq!(v.small_image, "claude");
        assert_eq!(v.small_text, "Claude Opus 5.5");
    }

    #[test]
    fn small_image_modes() {
        let now = Utc::now();
        let mut cfg = no_rotation();
        let mut threads = sample_threads(now);
        threads[0].model = Some("GPT-6.2-Sol".into());
        threads[0].driver = Some("codex".into());
        let view = |cfg: &Config, threads: &[ThreadSummary]| compose(cfg, threads, Stats::default(), now).unwrap();
        assert_eq!(view(&cfg, &threads).small_image, "openai");

        // Unknown model: fall back to the driver, then to the status badge.
        threads[0].model = Some("o9-mini".into());
        assert_eq!(view(&cfg, &threads).small_image, "openai");
        threads[0].driver = Some("somethingElse".into());
        threads[0].provider = None;
        assert_eq!(view(&cfg, &threads).small_image, "working");

        cfg.discord.small_image = SmallImage::Status;
        threads[0].activity = ActivityKind::WaitingForApproval;
        let v = view(&cfg, &threads);
        assert_eq!(v.small_image, "waiting");
        assert_eq!(v.details, "Waiting on you in t3-discord");

        cfg.discord.small_image = SmallImage::None;
        let v = view(&cfg, &threads);
        assert!(v.small_image.is_empty() && v.small_text.is_empty());
    }

    #[test]
    fn rotation_skips_incomplete_frames() {
        let cfg = Config::default();
        let interval = cfg.presence.rotation_interval_secs as i64;
        let now = DateTime::from_timestamp(1_800_000_000 / interval * interval, 0).unwrap();
        let mut threads = sample_threads(now);
        threads[0].since = Some(now);
        let stats = Stats { seconds_today: 2 * 3600 + 14 * 60, seconds_week: 0 };
        let states = |threads: &[ThreadSummary], stats| -> Vec<String> {
            (0..8)
                .map(|i| compose(&cfg, threads, stats, now + chrono::Duration::seconds(i * interval)).unwrap().state)
                .collect()
        };

        // One thread: the "+N more threads" frame is skipped.
        let seen = states(&threads, stats);
        assert!(seen.contains(&"Add tray icon and settings window".to_string()));
        assert!(seen.contains(&"with Claude Opus 5.5".to_string()));
        assert!(seen.contains(&"main on workstation".to_string()));
        assert!(seen.contains(&"2h 14m of agent time today".to_string()));
        assert!(!seen.iter().any(|s| s.contains("more")));

        // No usage yet: the "today" frame is skipped as well.
        assert!(!states(&threads, Stats::default()).iter().any(|s| s.contains("today")));

        let mut second = threads[0].clone();
        second.thread_id = "other".into();
        threads.push(second);
        assert!(states(&threads, stats).contains(&"plus 1 more thread".to_string()));
    }

    #[test]
    fn privacy_and_idle() {
        let now = Utc::now();
        let mut cfg = no_rotation();
        cfg.privacy.hidden_projects = vec!["T3-DISCORD".into()];
        let v = compose(&cfg, &sample_threads(now), Stats::default(), now).unwrap();
        assert_eq!(v.details, "Working in a secret project");

        cfg.privacy.show_model = false;
        let v = compose(&cfg, &sample_threads(now), Stats::default(), now).unwrap();
        assert_eq!(v.small_image, "working");
        assert_eq!(v.small_text, "Working");

        let mut threads = sample_threads(now);
        threads[0].activity = ActivityKind::Idle;
        threads[0].updated_at = Some(now - chrono::Duration::hours(2));
        let v = compose(&cfg, &threads, Stats::default(), now).unwrap();
        assert_eq!(v.details, "Idle in a secret project");
        assert!(v.start_timestamp_ms.is_none());

        cfg.presence.idle_behavior = IdleBehavior::Clear;
        assert!(compose(&cfg, &threads, Stats::default(), now).is_none());
        assert!(compose(&cfg, &[], Stats::default(), now).is_none());
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration(59), "");
        assert_eq!(format_duration(14 * 60), "14m");
        assert_eq!(format_duration(2 * 3600), "2h");
        assert_eq!(format_duration(2 * 3600 + 14 * 60 + 5), "2h 14m");
    }
}
