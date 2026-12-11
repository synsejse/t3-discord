//! Made-up activity for screenshots, so they never show anyone's real threads.
//! Turned on with `T3_DISCORD_GUI_DEMO=1` (see [`crate::shot`]).
//!
//! Other values show a state that is hard to catch on a real account:
//! `checking`, `starting`, `stopped`, `unresponsive`, `signedout`, `signing`,
//! `code`, `finding`, `reaching`, `approval`, `offline` and `standby`.

use chrono::{Duration, Utc};
use t3_config::Config;
use t3_ipc::{
    ActivityKind, AuthState, DiscordStatus, EnvironmentStatus, LinkState, ServiceStatus, SessionRecord,
    ThreadSummary,
};

use crate::link::Link;

/// The made-up service state, or `None` when the demo is off.
pub fn link(config: &Config) -> Option<Link> {
    let scenario = crate::shot::var("T3_DISCORD_GUI_DEMO")?.to_lowercase();
    let machine = |name: &str, link| EnvironmentStatus { id: name.into(), name: name.into(), watched: true, link };
    let mut s = status(config);
    let quiet = |s: &mut ServiceStatus| {
        s.presence = None;
        s.threads.clear();
    };
    match scenario.as_str() {
        "checking" => return Some(Link::Checking),
        "starting" => return Some(Link::Starting),
        "stopped" => return Some(Link::Stopped),
        "unresponsive" => return Some(Link::Unresponsive("I/O error: timed out".into())),
        "signedout" => {
            quiet(&mut s);
            s.environments.clear();
            s.auth = AuthState::SignedOut;
        }
        "signing" => {
            quiet(&mut s);
            s.environments.clear();
            s.auth = AuthState::Working { message: "Checking the code…".into() };
        }
        "code" => {
            quiet(&mut s);
            s.environments.clear();
            s.auth = AuthState::AwaitingCode { email: "you@example.com".into() };
        }
        "finding" => {
            quiet(&mut s);
            s.environments.clear();
            s.listing_machines = true;
        }
        "reaching" => {
            quiet(&mut s);
            s.environments = vec![machine("workstation", LinkState::Connecting), machine("laptop", LinkState::Offline)];
        }
        "approval" => {
            quiet(&mut s);
            s.environments = vec![machine("workstation", LinkState::ApprovalPending { code: "ABCD-EFGH".into() })];
        }
        "offline" => {
            quiet(&mut s);
            s.environments = vec![machine("workstation", LinkState::Offline), machine("laptop", LinkState::Offline)];
        }
        "standby" => quiet(&mut s),
        _ => {}
    }
    Some(Link::Up(Box::new(s)))
}

struct Run {
    title: &'static str,
    project: &'static str,
    model: &'static str,
    /// Minutes ago it started, and how long it ran (`None` while still running).
    started: i64,
    minutes: Option<i64>,
}

const RUNS: &[Run] = &[
    Run { title: "Rework the settings window", project: "t3-discord", model: "Claude Opus 5.5", started: 13, minutes: None },
    Run { title: "Cache relay tokens between reconnects", project: "relay-client", model: "GPT-5 Codex", started: 4, minutes: None },
    Run { title: "Draw the tray icon from the logo", project: "t3-discord", model: "Claude Opus 5.5", started: 95, minutes: Some(40) },
    Run { title: "Tidy the flake outputs", project: "dotfiles", model: "Gemini 3 Pro", started: 190, minutes: Some(18) },
    Run { title: "Port the shell stream parser", project: "relay-client", model: "GPT-5 Codex", started: 330, minutes: Some(85) },
    Run { title: "Write the session history migration", project: "t3-discord", model: "Claude Opus 5.5", started: 470, minutes: Some(35) },
    Run { title: "Sketch the presence templates", project: "t3-discord", model: "Claude Opus 5.5", started: 560, minutes: Some(42) },
];

pub fn sessions() -> Vec<SessionRecord> {
    let now = Utc::now();
    RUNS.iter()
        .map(|r| {
            let started_at = now - Duration::minutes(r.started);
            SessionRecord {
                environment_id: "demo".into(),
                thread_id: r.title.into(),
                project: Some(r.project.into()),
                title: Some(r.title.into()),
                model: Some(r.model.into()),
                status: "working".into(),
                started_at,
                ended_at: r.minutes.map(|m| started_at + Duration::minutes(m)),
            }
        })
        .collect()
}

fn status(config: &Config) -> ServiceStatus {
    let now = Utc::now();
    let threads: Vec<ThreadSummary> = RUNS
        .iter()
        .filter(|r| r.minutes.is_none())
        .enumerate()
        .map(|(i, r)| ThreadSummary {
            environment_id: "demo".into(),
            environment_name: Some("workstation".into()),
            thread_id: r.title.into(),
            title: Some(r.title.into()),
            project: Some(r.project.into()),
            branch: Some("main".into()),
            provider: None,
            driver: None,
            model: Some(r.model.into()),
            activity: if i == 0 { ActivityKind::Working } else { ActivityKind::WaitingForApproval },
            since: Some(now - Duration::minutes(r.started) + Duration::seconds(19)),
            // The first run is the one the card is about.
            updated_at: Some(now - Duration::seconds(i as i64 * 30)),
        })
        .collect();
    let seconds_today = RUNS.iter().map(|r| r.minutes.unwrap_or(r.started) * 60).sum();
    let stats = t3_core::Stats { seconds_today, seconds_week: seconds_today + 15 * 3600 + 28 * 60 };
    let machine = |name: &str, link| EnvironmentStatus { id: name.into(), name: name.into(), watched: true, link };
    ServiceStatus {
        version: env!("CARGO_PKG_VERSION").into(),
        auth: AuthState::SignedIn { user_id: "demo".into(), display_name: Some("Demo account".into()), email: None },
        environments: vec![machine("workstation", LinkState::Connected), machine("laptop", LinkState::Offline)],
        listing_machines: false,
        discord: Some(DiscordStatus::Connected),
        paused: false,
        presence: t3_core::compose(config, &threads, stats, now),
        threads,
        seconds_today: stats.seconds_today,
        seconds_week: stats.seconds_week,
        config_error: None,
        notice: None,
    }
}
