//! Window state and chrome: the monitor, the tabs, the page and the save bar.

use std::time::{Duration, Instant};

use chrono::Utc;
use egui::{Color32, ScrollArea, Ui};
use t3_config::{Config, Paths, ThemeChoice};
use t3_ipc::{
    ActivityKind, AuthState, DiscordStatus, IpcClient, Request, ServiceStatus, SessionRecord, ThreadSummary,
};

use crate::{
    assets::Assets,
    demo,
    link::{Link, Reach},
    monitor::{self, Action, Content},
    poller::{Poller, Service},
    shot::{self, Shot},
    theme::{self, GUTTER, pal},
    widgets::{lamp, primary_button, tab},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Today,
    Account,
    Wording,
    Discord,
    Privacy,
    Advanced,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::Today, Tab::Account, Tab::Wording, Tab::Discord, Tab::Privacy, Tab::Advanced];

    fn label(self) -> &'static str {
        match self {
            Tab::Today => "Today",
            Tab::Account => "Account",
            Tab::Wording => "Wording",
            Tab::Discord => "Discord",
            Tab::Privacy => "Privacy",
            Tab::Advanced => "Advanced",
        }
    }
}

/// Which situation the monitor shows while editing the wording.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Preview {
    /// Whatever your threads are doing right now.
    Live,
    Working,
    Waiting,
    Idle,
}

/// How long a service this window launched gets to answer before it counts as failed.
const START_TIMEOUT: Duration = Duration::from_secs(10);

/// A short confirmation or failure shown in the bar at the bottom.
struct Notice {
    ok: bool,
    text: String,
    at: Instant,
}

pub struct App {
    pub(crate) paths: Paths,
    pub(crate) poller: Poller,
    pub(crate) tab: Tab,
    /// Config as on disk.
    saved: Config,
    /// Config being edited.
    pub(crate) draft: Config,
    load_error: Option<String>,
    notice: Option<Notice>,
    /// When this window launched the service, until it answers or times out.
    starting: Option<Instant>,
    pub(crate) preview: Preview,
    pub(crate) new_hidden_project: String,
    pub(crate) new_provider_keyword: String,
    pub(crate) email: String,
    pub(crate) code: String,
    /// Width of the page area; most content keeps to [`theme::MEASURE`] instead.
    pub(crate) page_width: f32,
    logo: egui::TextureHandle,
    assets: Assets,
    shot: Option<Shot>,
    forced_theme: Option<ThemeChoice>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, paths: Paths) -> Self {
        theme::apply(&cc.egui_ctx);
        let (saved, load_error) = match Config::load_from(&paths.config_file) {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        };
        let poller = Poller::spawn(IpcClient::new(&paths.ipc_socket), cc.egui_ctx.clone());
        let named = |name: &str| shot::var(name).map(|v| v.to_lowercase());
        Self {
            paths,
            poller,
            tab: match named("T3_DISCORD_GUI_TAB").as_deref() {
                Some("account") => Tab::Account,
                Some("wording") => Tab::Wording,
                Some("discord") => Tab::Discord,
                Some("privacy") => Tab::Privacy,
                Some("advanced") => Tab::Advanced,
                _ => Tab::Today,
            },
            draft: saved.clone(),
            saved,
            load_error,
            notice: None,
            starting: None,
            preview: match named("T3_DISCORD_GUI_PREVIEW").as_deref() {
                Some("working") => Preview::Working,
                Some("waiting") => Preview::Waiting,
                Some("idle") => Preview::Idle,
                _ => Preview::Live,
            },
            new_hidden_project: String::new(),
            new_provider_keyword: String::new(),
            email: String::new(),
            code: String::new(),
            page_width: theme::MEASURE,
            logo: load_logo(&cc.egui_ctx),
            assets: Assets::spawn(cc.egui_ctx.clone()),
            shot: Shot::from_env(),
            forced_theme: match named("T3_DISCORD_GUI_THEME").as_deref() {
                Some("light") => Some(ThemeChoice::Light),
                Some("dark") => Some(ThemeChoice::Dark),
                _ => None,
            },
        }
    }

    fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    pub(crate) fn confirm(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { ok: true, text: text.into(), at: Instant::now() });
    }

    fn fail(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice { ok: false, text: text.into(), at: Instant::now() });
    }

    fn save(&mut self) {
        match self.draft.save_to(&self.paths.config_file) {
            Ok(()) => {
                self.saved = self.draft.clone();
                self.poller.send(Request::ReloadConfig);
                self.confirm("Changes saved");
            }
            Err(e) => self.fail(format!("Could not save changes: {e}")),
        }
    }

    pub(crate) fn start_service(&mut self) {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("t3-discord-tray")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| "t3-discord-tray".into());
        match std::process::Command::new(&exe).spawn() {
            Ok(mut child) => {
                // Reap it if it ever exits while this window is still open.
                std::thread::spawn(move || drop(child.wait()));
                self.starting = Some(Instant::now());
            }
            Err(e) => self.fail(format!("Could not start {}: {e}", exe.display())),
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Hide => {
                self.poller.send(Request::SetPaused { paused: true });
                self.confirm("Hidden from Discord");
            }
            Action::Show => {
                self.poller.send(Request::SetPaused { paused: false });
                self.confirm("Showing on Discord");
            }
            Action::StartService => self.start_service(),
            Action::Open(tab) => self.tab = tab,
        }
    }

    /// The service's state for this frame, and the recent agent runs.
    fn observe(&mut self) -> (Link, Vec<SessionRecord>) {
        if let Some(link) = demo::link(&self.saved) {
            return (link, demo::sessions());
        }
        let mut shared = self.poller.shared.lock().unwrap();
        let failure = shared.last_message.take();
        let (service, sessions) = (shared.service.clone(), shared.sessions.clone());
        drop(shared);
        if let Some((_, text)) = failure {
            self.fail(text);
        }

        let link = match service {
            Service::Up(status) => {
                self.starting = None;
                Link::Up(status)
            }
            Service::Unknown => Link::Checking,
            _ if self.starting.is_some_and(|at| at.elapsed() < START_TIMEOUT) => Link::Starting,
            down => {
                if self.starting.take().is_some() {
                    self.fail("The background service did not start. Run t3-discord-tray in a terminal to see why.");
                }
                match down {
                    Service::Unresponsive(reason) => Link::Unresponsive(reason),
                    _ => Link::Stopped,
                }
            }
        };
        (link, sessions)
    }

    /// Threads to compose a preview from, and whether they are sample data.
    fn preview_threads(&self, live: Option<&ServiceStatus>) -> (Vec<ThreadSummary>, bool) {
        let now = Utc::now();
        let forced = match self.preview {
            _ if self.tab != Tab::Wording => None,
            Preview::Live => None,
            Preview::Working => Some(ActivityKind::Working),
            Preview::Waiting => Some(ActivityKind::WaitingForApproval),
            Preview::Idle => Some(ActivityKind::Idle),
        };
        let live_threads = live.map(|s| s.threads.clone()).unwrap_or_default();
        match forced {
            None if !live_threads.is_empty() => (live_threads, false),
            None => (t3_core::sample_threads(now), true),
            Some(activity) => {
                let mut threads = t3_core::sample_threads(now);
                threads[0].activity = activity;
                (threads, true)
            }
        }
    }

    fn monitor_content(&self, link: &Link) -> Content {
        let live = link.status();
        // A preview shows the application being edited; the live card shows the saved one.
        let application = |draft: bool| {
            if draft { &self.draft } else { &self.saved }.discord.application_id.clone()
        };
        let off = |headline, line: &str, action| Content {
            application: application(false),
            view: None,
            headline,
            lamp: theme::SCREEN.muted,
            lit: false,
            busy: false,
            line: line.to_owned(),
            action,
        };
        // On its way somewhere, with nothing for you to do.
        let busy = |headline, line: &str| Content { busy: true, ..off(headline, line, None) };
        let alert = |color, headline, line: &str, action| Content { lamp: color, lit: true, ..off(headline, line, action) };

        let forced_preview = self.tab == Tab::Wording && self.preview != Preview::Live;
        if self.dirty() || forced_preview {
            let (threads, sample) = self.preview_threads(live);
            let stats = live.map_or(
                t3_core::Stats { seconds_today: 2 * 3600 + 14 * 60, seconds_week: 11 * 3600 },
                |s| t3_core::Stats { seconds_today: s.seconds_today, seconds_week: s.seconds_week },
            );
            let line = match (self.dirty(), sample) {
                (true, false) => "Your unsaved changes",
                (true, true) => "Your unsaved changes on sample data",
                (false, _) => "Sample data",
            };
            return Content {
                application: application(true),
                view: t3_core::compose(&self.draft, &threads, stats, Utc::now()),
                ..off("Preview", line, None)
            };
        }

        let s = match link {
            Link::Up(s) => s,
            Link::Checking => return busy("Connecting", "Reaching the background service"),
            Link::Starting => return busy("Starting", "Waiting for the background service"),
            Link::Stopped => {
                return alert(
                    theme::PROBLEM,
                    "Offline",
                    "The background service isn't running",
                    Some(("Start service", Action::StartService)),
                );
            }
            Link::Unresponsive(_) => {
                return alert(theme::PROBLEM, "Not responding", "The background service isn't answering", None);
            }
        };
        let open = |label, tab: Tab| (self.tab != tab).then_some((label, Action::Open(tab)));
        let hide = Some(("Hide from Discord", Action::Hide));
        match (&s.auth, &s.discord) {
            (AuthState::SignedOut, _) => off("Signed out", "Sign in to T3 to go live", open("Sign in", Tab::Account)),
            (AuthState::Error { .. }, _) => {
                alert(theme::PROBLEM, "Signed out", "Sign in to T3 again to go live", open("Sign in", Tab::Account))
            }
            (AuthState::Working { message }, _) => busy("Signing in", message.trim_end_matches('…')),
            (AuthState::AwaitingCode { .. }, _) => alert(
                theme::WAITING,
                "Signing in",
                "Enter the code T3 emailed you",
                open("Enter code", Tab::Account),
            ),
            _ if s.paused => off("Hidden", "Nothing is shown on Discord", Some(("Show on Discord", Action::Show))),
            (_, Some(DiscordStatus::NotConfigured)) => alert(
                theme::WAITING,
                "Not set up",
                "Add your Discord application ID",
                open("Open Discord settings", Tab::Discord),
            ),
            (_, Some(DiscordStatus::Unavailable(_))) => {
                alert(theme::PROBLEM, "No Discord", "Open the Discord desktop app to go live", None)
            }
            (_, Some(DiscordStatus::Connecting)) => busy("Connecting", "Reaching the Discord desktop app"),
            _ => match (&s.presence, Reach::of(s)) {
                (Some(view), _) => Content {
                    view: Some(view.clone()),
                    ..alert(theme::LIVE, "Live", "Showing on Discord", hide)
                },
                (None, reach) if reach.busy() => busy("Connecting", &reach.line().unwrap_or_default()),
                (None, Reach::NeedsApproval) => alert(
                    theme::WAITING,
                    "Approval needed",
                    "Approve this device in T3 Code",
                    open("See the code", Tab::Account),
                ),
                (None, Reach::Ready) if s.threads.iter().any(|t| t.activity.is_active()) => {
                    off("Standing by", "Nothing to show right now", hide)
                }
                (None, reach) => off("Standing by", &reach.line().unwrap_or("No agents are running".into()), hide),
            },
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        theme::set_choice(&ctx, self.forced_theme.unwrap_or(self.draft.general.theme));
        if let Some(shot) = &mut self.shot {
            shot.tick(&ctx);
        }

        let (link, sessions) = self.observe();

        // The elapsed timer and rotating lines move on their own.
        ctx.request_repaint_after(Duration::from_secs(1));

        let save_shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);
        if self.dirty() && ctx.input_mut(|i| i.consume_shortcut(&save_shortcut)) {
            self.save();
        }

        let ground = pal(root).ground;
        let sides = |top, bottom| egui::Margin { left: GUTTER, right: GUTTER, top, bottom };

        egui::Panel::top("monitor")
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(sides(22, 22)))
            .show(root, |ui| {
                let content = self.monitor_content(&link);
                let images = monitor::Images {
                    logo: &self.logo,
                    large: content.view.as_ref().and_then(|v| self.assets.get(&content.application, &v.large_image)),
                    small: content.view.as_ref().and_then(|v| self.assets.get(&content.application, &v.small_image)),
                };
                if let Some(action) = monitor::show(ui, &images, &content) {
                    self.perform(action);
                }
            });

        egui::Panel::top("tabs")
            .frame(egui::Frame::new().fill(ground).inner_margin(sides(0, 0)))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 30.0;
                    for t in Tab::ALL {
                        if tab(ui, t.label(), self.tab == t).clicked() {
                            self.tab = t;
                        }
                    }
                });
            });

        self.notice = self.notice.take().filter(|n| n.at.elapsed() < Duration::from_secs(6));
        if self.dirty() || self.notice.is_some() {
            egui::Panel::bottom("save_bar")
                .frame(egui::Frame::new().fill(ground).inner_margin(sides(12, 12)))
                .show(root, |ui| self.save_bar(ui));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(ground).inner_margin(sides(0, 0)))
            .show(root, |ui| {
                let mut page = ScrollArea::vertical().auto_shrink(false);
                if let Some(offset) = self.shot.as_ref().and_then(|_| shot::scroll()) {
                    page = page.vertical_scroll_offset(offset);
                }
                page.show(ui, |ui| {
                    self.page_width = ui.available_width();
                    ui.set_max_width(theme::MEASURE);
                    if let Some(e) = &self.load_error {
                        ui.add_space(20.0);
                        ui.colored_label(
                            pal(ui).problem_text,
                            format!("The config file could not be read, so these are the defaults. {e}"),
                        );
                    }
                    match self.tab {
                        Tab::Today => self.today(ui, &link, &sessions),
                        Tab::Account => self.account(ui, &link),
                        Tab::Wording => self.wording(ui),
                        Tab::Discord => self.discord(ui),
                        Tab::Privacy => self.privacy(ui),
                        Tab::Advanced => self.advanced(ui),
                    }
                    ui.add_space(36.0);
                });
            });
    }
}

impl App {
    fn save_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            match &self.notice {
                Some(n) if n.ok => {
                    ui.label(&n.text);
                }
                Some(n) => {
                    lamp(ui, theme::PROBLEM, true);
                    ui.colored_label(pal(ui).problem_text, &n.text);
                }
                None => {
                    ui.label("You have unsaved changes");
                }
            }
            if self.dirty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if primary_button(ui, "Save changes").clicked() {
                        self.save();
                    }
                    if ui.button("Discard changes").clicked() {
                        self.draft = self.saved.clone();
                        self.confirm("Changes discarded");
                    }
                });
            }
        });
    }
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    let icon = eframe::icon_data::from_png_bytes(crate::LOGO_PNG).expect("embedded logo is a valid PNG");
    let image =
        egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
    ctx.load_texture("t3code-logo", image, egui::TextureOptions::LINEAR)
}
