//! Today: how long agents ran, when, and what is running now.

use chrono::{DateTime, Local, TimeZone, Utc};
use egui::{RichText, Sense, Ui, vec2};
use t3_ipc::{ActivityKind, AuthState, ServiceStatus, SessionRecord};

use crate::{
    app::App,
    link::{Link, Reach},
    theme::{self, pal},
    widgets::{busy_line, muted, primary_button, section, small_muted, state_line},
};

impl App {
    pub(crate) fn today(&mut self, ui: &mut Ui, link: &Link, sessions: &[SessionRecord]) {
        let Some(s) = link.status() else {
            self.service_absent(ui, link);
            return;
        };
        let p = pal(ui);

        ui.add_space(28.0);
        let today = t3_core::format_duration(s.seconds_today);
        let figure = if today.is_empty() { "0m" } else { &today };
        ui.label(RichText::new(figure).font(theme::display(36.0)).color(p.ink));
        let week = t3_core::format_duration(s.seconds_week);
        ui.label(if week.is_empty() {
            "of agent time today".to_owned()
        } else {
            format!("of agent time today, {week} over the last seven days")
        });
        ui.add_space(14.0);
        day_strip(ui, sessions, self.page_width);

        section(ui, "Running now", "");
        let running: Vec<_> = s.threads.iter().filter(|t| t.activity.is_active()).collect();
        if running.is_empty() {
            nothing_running(ui, s);
        }
        egui::Grid::new("running").num_columns(4).spacing([22.0, 10.0]).max_col_width(250.0).show(ui, |ui| {
            for t in running {
                let color = match t.activity {
                    ActivityKind::Working => theme::LIVE,
                    ActivityKind::Error => theme::PROBLEM,
                    _ => theme::WAITING,
                };
                state_line(ui, color, true, t.activity.label());
                ui.add(egui::Label::new(t.title.as_deref().unwrap_or("Untitled thread")).truncate());
                ui.add(egui::Label::new(t.project.as_deref().unwrap_or_default()).truncate());
                ui.add(
                    egui::Label::new(RichText::new(t.model.as_deref().unwrap_or_default()).color(p.muted)).truncate(),
                );
                ui.end_row();
            }
        });

        section(ui, "Earlier", "");
        let finished: Vec<_> = sessions.iter().filter(|r| r.ended_at.is_some()).take(12).collect();
        if finished.is_empty() {
            muted(ui, "Finished agent runs are listed here.");
        }
        let today = Local::now().date_naive();
        egui::Grid::new("earlier").num_columns(4).spacing([22.0, 8.0]).max_col_width(280.0).show(ui, |ui| {
            for r in finished {
                let start = r.started_at.with_timezone(&Local);
                let format = if start.date_naive() == today { "%H:%M" } else { "%b %e, %H:%M" };
                ui.label(RichText::new(start.format(format).to_string()).color(p.muted));
                ui.label(length(r, Utc::now()));
                ui.add(egui::Label::new(r.project.as_deref().unwrap_or_default()).truncate());
                ui.add(egui::Label::new(r.title.as_deref().unwrap_or("Untitled thread")).truncate());
                ui.end_row();
            }
        });
    }

    /// Shown instead of a page that needs the background service.
    pub(crate) fn service_absent(&mut self, ui: &mut Ui, link: &Link) {
        match link {
            Link::Up(_) => {}
            Link::Checking => {
                ui.add_space(28.0);
                busy_line(ui, "Connecting to the background service");
            }
            Link::Starting => {
                section(ui, "Starting the background service", "");
                busy_line(ui, "Waiting for it to answer");
            }
            Link::Stopped => {
                section(ui, "The background service isn't running", "");
                ui.label("It keeps the connection to T3 and Discord open. This window only changes its settings.");
                ui.add_space(6.0);
                if primary_button(ui, "Start service").clicked() {
                    self.start_service();
                }
            }
            Link::Unresponsive(reason) => {
                section(ui, "The background service isn't answering", "");
                ui.label("It is running but did not reply. This window keeps trying.");
                small_muted(ui, reason);
            }
        }
    }
}

/// Why the list of running agents is empty: still loading, or really nothing.
fn nothing_running(ui: &mut Ui, s: &ServiceStatus) {
    let reach = match &s.auth {
        AuthState::SignedIn { .. } => Reach::of(s),
        AuthState::SignedOut | AuthState::Error { .. } => {
            muted(ui, "Sign in on the Account tab and your agents appear here.");
            return;
        }
        AuthState::Working { .. } | AuthState::AwaitingCode { .. } => {
            muted(ui, "Your agents appear here once you are signed in.");
            return;
        }
    };
    match (&reach, reach.line()) {
        (_, None) => {
            muted(ui, "No agents are running. Start a thread in T3 Code and it appears here.");
        }
        (_, Some(line)) if reach.busy() => busy_line(ui, &line),
        (Reach::NeedsApproval, Some(line)) => {
            muted(ui, format!("{line}. The code is on the Account tab."));
        }
        (Reach::NoneLinked, Some(line)) => {
            muted(ui, format!("{line}. Link T3 Code to T3 Connect and its agents appear here."));
        }
        (_, Some(line)) => {
            muted(ui, format!("{line}."));
        }
    }
}

fn length(r: &SessionRecord, now: DateTime<Utc>) -> String {
    let seconds = (r.ended_at.unwrap_or(now) - r.started_at).num_seconds();
    let text = t3_core::format_duration(seconds);
    if text.is_empty() { "under 1m".into() } else { text }
}

/// The day as a strip from midnight to midnight, with a bar for every agent run.
fn day_strip(ui: &mut Ui, sessions: &[SessionRecord], width: f32) {
    const DAY: f32 = 86_400.0;
    let p = pal(ui);
    let now = Utc::now();
    let midnight = Local::now().date_naive().and_hms_opt(0, 0, 0).expect("midnight exists");
    let midnight = Local.from_local_datetime(&midnight).earliest().map_or(now, |d| d.with_timezone(&Utc));

    // The strip is the one element that runs the full width of the window.
    let (rect, response) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
    let x_at = |t: DateTime<Utc>| {
        rect.left() + ((t - midnight).num_seconds() as f32 / DAY).clamp(0.0, 1.0) * rect.width()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, p.field);
    for quarter in 1..4 {
        let x = rect.left() + rect.width() * quarter as f32 / 4.0;
        painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.0, p.ground));
    }

    let mut hovered = None;
    let pointer = response.hover_pos();
    for r in sessions {
        let end = r.ended_at.unwrap_or(now);
        if end <= midnight || (r.started_at - midnight).num_seconds() as f32 >= DAY {
            continue;
        }
        let left = x_at(r.started_at.max(midnight));
        let right = x_at(end).max(left + 2.0);
        let bar = egui::Rect::from_min_max(egui::pos2(left, rect.top() + 6.0), egui::pos2(right, rect.bottom() - 6.0));
        let color = if r.ended_at.is_none() { theme::LIVE } else { p.ink };
        painter.rect_filled(bar, 1.5, color);
        if pointer.is_some_and(|pos| bar.expand(2.0).contains(pos)) {
            hovered = Some(r);
        }
    }
    painter.line_segment(
        [egui::pos2(x_at(now), rect.top()), egui::pos2(x_at(now), rect.bottom())],
        egui::Stroke::new(1.0, p.muted),
    );

    if let Some(r) = hovered {
        let start = r.started_at.with_timezone(&Local).format("%H:%M");
        let end = r.ended_at.map_or("now".to_owned(), |e| e.with_timezone(&Local).format("%H:%M").to_string());
        response.on_hover_ui_at_pointer(|ui| {
            ui.label(RichText::new(r.title.as_deref().unwrap_or("Untitled thread")).font(theme::semibold(theme::BODY)));
            if let Some(project) = &r.project {
                ui.label(project);
            }
            small_muted(ui, format!("{start} to {end}, {}", length(r, now)));
        });
    }

    // Hours under the strip, at the quarter marks.
    let (labels, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    for (i, hour) in ["00:00", "06:00", "12:00", "18:00"].into_iter().enumerate() {
        let x = labels.left() + labels.width() * i as f32 / 4.0 + if i == 0 { 0.0 } else { 5.0 };
        ui.painter().text(
            egui::pos2(x, labels.top()),
            egui::Align2::LEFT_TOP,
            hour,
            egui::FontId::proportional(theme::SMALL),
            p.muted,
        );
    }
}
