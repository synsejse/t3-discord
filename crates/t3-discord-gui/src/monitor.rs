//! The monitor: a black band across the top of the window that always shows
//! the card as Discord renders it, next to whether it is live.

use chrono::Utc;
use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, text::LayoutJob, vec2};
use t3_ipc::PresenceView;

use crate::{
    app::Tab,
    theme::{self, SCREEN},
    widgets::{paint_busy, paint_lamp},
};

/// Height of the band's content; also the size of the card's image.
const IMAGE: f32 = 84.0;
const STATE_WIDTH: f32 = 250.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Hide,
    Show,
    StartService,
    Open(Tab),
}

/// Pictures for the card: the downloaded ones when available.
pub struct Images<'a> {
    /// The embedded T3 Code logo, shown until the large image arrives.
    pub logo: &'a egui::TextureHandle,
    pub large: Option<egui::TextureHandle>,
    pub small: Option<egui::TextureHandle>,
}

pub struct Content {
    /// The Discord application the card's images belong to.
    pub application: String,
    /// The card to show, or `None` when nothing is on Discord.
    pub view: Option<PresenceView>,
    /// One or two words in display type: "Live", "Hidden", "Signed out".
    pub headline: &'static str,
    pub lamp: Color32,
    /// A ring instead of a dot when the state is "off".
    pub lit: bool,
    /// The state is on its way somewhere: a turning mark replaces the lamp.
    pub busy: bool,
    /// What the headline means, or what to do about it.
    pub line: String,
    pub action: Option<(&'static str, Action)>,
}

pub fn show(ui: &mut Ui, images: &Images<'_>, content: &Content) -> Option<Action> {
    *ui.visuals_mut() = theme::visuals(&SCREEN);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), IMAGE), Sense::hover());
    let state_left = rect.right() - STATE_WIDTH;
    card(ui, images, content.view.as_ref(), Rect::from_min_max(rect.min, egui::pos2(state_left - 24.0, rect.bottom())));
    state(ui, content, Rect::from_min_max(egui::pos2(state_left, rect.top()), rect.max))
}

fn card(ui: &mut Ui, images: &Images<'_>, view: Option<&PresenceView>, rect: Rect) {
    let image = Rect::from_min_size(rect.min, vec2(IMAGE, IMAGE));
    let text_left = image.right() + 18.0;
    let text_width = (rect.right() - text_left).max(60.0);
    let painter = ui.painter().clone();
    let line = |text: &str, font: egui::FontId, color: Color32| {
        let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
        painter.layout_job(job)
    };

    let Some(v) = view else {
        egui::Image::new(images.logo).corner_radius(8).tint(Color32::from_gray(90)).paint_at(ui, image);
        let galley = line("Nothing is shown on Discord", egui::FontId::proportional(theme::BODY), SCREEN.muted);
        let y = image.center().y - galley.size().y / 2.0;
        ui.painter().galley(egui::pos2(text_left, y), galley, SCREEN.muted);
        return;
    };

    // The picture is shown as uploaded, with nothing drawn around it.
    egui::Image::new(images.large.as_ref().unwrap_or(images.logo)).corner_radius(8).paint_at(ui, image);
    if !v.large_text.is_empty() {
        ui.interact(image, ui.scope_id().with("large_image"), Sense::hover()).on_hover_text(&v.large_text);
    }
    if !v.small_image.is_empty() {
        badge(ui, images.small.as_ref(), v, image);
    }

    let mut lines = Vec::new();
    if !v.details.is_empty() {
        lines.push(line(&v.details, theme::semibold(15.0), SCREEN.text));
    }
    if !v.state.is_empty() {
        lines.push(line(&v.state, egui::FontId::proportional(theme::BODY), SCREEN.text));
    }
    if let Some(started) = v.start_timestamp_ms {
        let elapsed = clock((Utc::now().timestamp_millis() - started) / 1000);
        lines.push(line(&elapsed, theme::medium(theme::BODY), theme::LIVE));
    }
    const LEADING: f32 = 22.0;
    let mut y = image.center().y - lines.len() as f32 * LEADING / 2.0;
    for galley in lines {
        ui.painter().galley(egui::pos2(text_left, y + (LEADING - galley.size().y) / 2.0), galley, SCREEN.text);
        y += LEADING;
    }
}

/// The small round image on the corner of the large one. Until the real
/// picture has been downloaded, status badges are drawn as lamps and anything
/// else as its initial.
fn badge(ui: &mut Ui, picture: Option<&egui::TextureHandle>, v: &PresenceView, image: Rect) {
    const RADIUS: f32 = 14.0;
    let center = image.right_bottom() - vec2(8.0, 8.0);
    let hit = Rect::from_center_size(center, vec2(RADIUS * 2.0, RADIUS * 2.0));
    ui.painter().circle_filled(center, RADIUS + 4.0, SCREEN.ground);
    if !v.small_text.is_empty() {
        ui.interact(hit, ui.scope_id().with("small_image"), Sense::hover()).on_hover_text(&v.small_text);
    }
    if let Some(picture) = picture {
        egui::Image::new(picture).corner_radius(RADIUS).paint_at(ui, hit);
        return;
    }
    let painter = ui.painter();
    let key = v.small_image.to_lowercase();
    let lamp = [("work", theme::LIVE), ("wait", theme::WAITING), ("idle", SCREEN.muted)]
        .into_iter()
        .find(|(name, _)| key.contains(name));
    match lamp {
        Some((_, color)) => {
            painter.circle_filled(center, RADIUS, color);
        }
        None => {
            painter.circle_filled(center, RADIUS, Color32::from_gray(0xe6));
            let initial: String = key.chars().next().into_iter().flat_map(char::to_uppercase).collect();
            painter.text(center, egui::Align2::CENTER_CENTER, initial, theme::semibold(13.0), Color32::BLACK);
        }
    }
}

fn state(ui: &mut Ui, content: &Content, rect: Rect) -> Option<Action> {
    let painter = ui.painter();
    let headline = painter.layout_no_wrap(content.headline.to_owned(), theme::display(21.0), SCREEN.text);
    let headline_pos = egui::pos2(rect.right() - headline.size().x, rect.top());
    let lamp_center = egui::pos2(headline_pos.x - 14.0, headline_pos.y + headline.size().y / 2.0 + 1.0);
    let line_top = headline_pos.y + headline.size().y + 6.0;
    painter.galley(headline_pos, headline, SCREEN.text);
    if content.busy {
        paint_busy(ui, lamp_center, 7.0, SCREEN.text);
    } else {
        paint_lamp(ui, lamp_center, 5.5, content.lamp, content.lit);
    }

    let mut job =
        LayoutJob::simple_singleline(content.line.clone(), egui::FontId::proportional(theme::SMALL + 0.5), SCREEN.muted);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
    let line = ui.painter().layout_job(job);
    ui.painter().galley(egui::pos2(rect.right() - line.size().x, line_top), line, SCREEN.muted);

    let (label, action) = content.action?;
    let text = RichText::new(label).font(theme::medium(13.0)).color(SCREEN.text);
    let width = ui.painter().layout_no_wrap(label.to_owned(), theme::medium(13.0), SCREEN.text).size().x + 26.0;
    let height = ui.spacing().interact_size.y;
    let button = Rect::from_min_size(egui::pos2(rect.right() - width, rect.bottom() - height), vec2(width, height));
    ui.put(button, egui::Button::new(text).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0, SCREEN.rule)))
        .clicked()
        .then_some(action)
}

/// "12:41" or "1:02:41", the way Discord counts an activity's elapsed time.
pub fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}
