//! The few building blocks the pages are made of. Groups are separated by
//! space and a heading, never by boxes.

use egui::{Color32, Response, RichText, Sense, Stroke, Ui};

use crate::theme::{self, pal};

/// Width of the label column in settings rows.
const LABEL_WIDTH: f32 = 200.0;

/// Start a group of settings: generous space, a heading, an optional line of guidance.
pub fn section(ui: &mut Ui, title: &str, guidance: &str) {
    ui.add_space(26.0);
    ui.label(RichText::new(title).font(theme::semibold(theme::HEADING)).color(pal(ui).text));
    if !guidance.is_empty() {
        muted(ui, guidance);
    }
    ui.add_space(4.0);
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).color(pal(ui).muted))
}

pub fn small_muted(ui: &mut Ui, text: impl Into<String>) -> Response {
    ui.label(RichText::new(text).size(theme::SMALL).color(pal(ui).muted))
}

/// One setting: its name on the left, the control on the right, and help
/// (always visible, not hidden in a tooltip) under the control.
pub fn field(ui: &mut Ui, label: &str, help: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        let height = ui.spacing().interact_size.y;
        ui.allocate_ui_with_layout(
            egui::vec2(LABEL_WIDTH, height),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(LABEL_WIDTH);
                ui.label(label);
            },
        );
        ui.vertical(|ui| {
            ui.horizontal(|ui| add(ui));
            if !help.is_empty() {
                small_muted(ui, help);
            }
        });
    });
}

/// A text field in a settings row, reaching the right edge of the column.
pub fn text_field(ui: &mut Ui, value: &mut String, hint: &str) -> Response {
    let width = ui.available_width();
    text_field_sized(ui, value, hint, width)
}

/// A text field exactly `width` wide.
pub fn text_field_sized(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .margin(egui::Margin::symmetric(8, 6))
            .desired_width(width.max(24.0)),
    )
}

/// The width left in this row for fields, once a quiet button labelled
/// `trailing` and the gaps between `fields` fields and it are set aside.
pub fn room_before(ui: &Ui, trailing: &str, fields: usize) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let button = ui.painter().layout_no_wrap(trailing.to_owned(), font, Color32::PLACEHOLDER).size().x
        + 2.0 * ui.spacing().button_padding.x;
    (ui.available_width() - button - fields as f32 * ui.spacing().item_spacing.x).max(0.0)
}

/// A status lamp: a filled dot, or a ring when `lit` is false.
pub fn lamp(ui: &mut Ui, color: Color32, lit: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
    paint_lamp(ui, rect.center(), 4.5, color, lit);
}

pub fn paint_lamp(ui: &Ui, center: egui::Pos2, radius: f32, color: Color32, lit: bool) {
    if lit {
        ui.painter().circle_filled(center, radius, color);
    } else {
        ui.painter().circle_stroke(center, radius - 0.75, Stroke::new(1.5, color));
    }
}

/// Work in progress: a short arc going round a faint ring. It stands where a
/// lamp would, for states that are on their way somewhere.
pub fn paint_busy(ui: &Ui, center: egui::Pos2, radius: f32, color: Color32) {
    const WIDTH: f32 = 2.0;
    const SECONDS_PER_TURN: f64 = 0.9;
    let radius = radius - WIDTH / 2.0;
    let turn = (ui.input(|i| i.time) / SECONDS_PER_TURN).fract() as f32 * std::f32::consts::TAU;
    let arc = (0..=10)
        .map(|step| {
            let angle = turn + step as f32 / 10.0 * 1.9;
            center + radius * egui::vec2(angle.cos(), angle.sin())
        })
        .collect();
    ui.painter().circle_stroke(center, radius, Stroke::new(WIDTH, color.gamma_multiply(0.3)));
    ui.painter().add(egui::Shape::line(arc, Stroke::new(WIDTH, color)));
    ui.ctx().request_repaint();
}

/// The busy mark followed by what is being waited for. It takes the same
/// room as a lamp, so the two line up in a list.
pub fn busy_line(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
        paint_busy(ui, rect.center(), 6.0, pal(ui).ink);
        ui.label(text);
    });
}

/// A lamp followed by a plain-text state. The lamp carries the colour; the text stays ink.
pub fn state_line(ui: &mut Ui, color: Color32, lit: bool, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        lamp(ui, color, lit);
        ui.label(text);
    });
}

/// The single most important action in view: solid ink.
pub fn primary_button(ui: &mut Ui, text: &str) -> Response {
    let p = pal(ui);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.hovered.weak_bg_fill = p.ink.gamma_multiply(0.85);
        w.active.weak_bg_fill = p.ink.gamma_multiply(0.7);
        ui.add(
            egui::Button::new(RichText::new(text).font(theme::medium(theme::BODY)).color(p.on_ink))
                .fill(p.ink)
                .stroke(Stroke::NONE),
        )
    })
    .inner
}

/// A quiet text-only button for row-level actions such as "Remove".
pub fn quiet_button(ui: &mut Ui, text: &str) -> Response {
    let muted = pal(ui).muted;
    ui.add(egui::Button::new(RichText::new(text).color(muted)).frame_when_inactive(false))
}

/// A top-level tab: display type, an ink bar under the current one.
pub fn tab(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let p = pal(ui);
    let font = theme::display(12.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, p.text);
    let size = egui::vec2(galley.size().x, 44.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let color = if selected || response.hovered() || response.has_focus() { p.ink } else { p.muted };
    let pos = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().galley_with_override_text_color(pos, galley, color);
    if selected {
        let bar = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 3.0), rect.right_bottom());
        ui.painter().rect_filled(bar, 0.0, p.ink);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand2(egui::vec2(6.0, -6.0)),
            4.0,
            Stroke::new(1.5, p.ink),
            egui::StrokeKind::Outside,
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A placeholder token such as `{project}`; click copies it.
pub fn token(ui: &mut Ui, text: &str, meaning: &str) -> Response {
    let p = pal(ui);
    ui.add(
        egui::Button::new(RichText::new(text).font(theme::medium(13.0)).color(p.text))
            .fill(p.raised)
            .stroke(Stroke::NONE)
            .corner_radius(4),
    )
    .on_hover_text(meaning)
}
