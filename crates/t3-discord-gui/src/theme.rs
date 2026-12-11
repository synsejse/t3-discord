//! Colour, type and spacing for the settings window.
//!
//! The window has two surfaces. The monitor at the top is always black, like
//! the T3 mark, and shows the card as Discord renders it. The desk below
//! follows the desktop's light/dark setting and uses Discord's own greys so the
//! window sits naturally next to it. Colour is reserved for state: the three
//! lamp colours are Discord's status colours and nothing else is tinted.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};
use t3_config::ThemeChoice;

pub struct Palette {
    pub dark: bool,
    /// Window background.
    pub ground: Color32,
    /// Text fields and menus.
    pub field: Color32,
    /// Buttons and other raised controls.
    pub raised: Color32,
    pub raised_hover: Color32,
    /// Hairlines and control outlines.
    pub rule: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// The one emphasis colour: primary buttons, the selected tab, focus rings.
    pub ink: Color32,
    pub on_ink: Color32,
    pub link: Color32,
    /// Text colour for error messages (the red lamp is too light for text on a light ground).
    pub problem_text: Color32,
}

/// Lamp colours, shared by both themes and the monitor: Discord's status colours.
pub const LIVE: Color32 = Color32::from_rgb(0x23, 0xa5, 0x5a);
pub const WAITING: Color32 = Color32::from_rgb(0xf0, 0xb2, 0x32);
pub const PROBLEM: Color32 = Color32::from_rgb(0xf2, 0x3f, 0x43);

pub const DARK: Palette = Palette {
    dark: true,
    ground: Color32::from_rgb(0x2b, 0x2d, 0x31),
    field: Color32::from_rgb(0x1e, 0x1f, 0x22),
    raised: Color32::from_rgb(0x38, 0x3a, 0x40),
    raised_hover: Color32::from_rgb(0x43, 0x45, 0x4c),
    rule: Color32::from_rgb(0x4a, 0x4d, 0x55),
    text: Color32::from_rgb(0xf2, 0xf3, 0xf5),
    muted: Color32::from_rgb(0xb5, 0xba, 0xc1),
    ink: Color32::WHITE,
    on_ink: Color32::BLACK,
    link: Color32::from_rgb(0x00, 0xa8, 0xfc),
    problem_text: Color32::from_rgb(0xfa, 0x77, 0x7c),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    ground: Color32::from_rgb(0xf2, 0xf3, 0xf5),
    field: Color32::WHITE,
    raised: Color32::from_rgb(0xe3, 0xe5, 0xe8),
    raised_hover: Color32::from_rgb(0xd4, 0xd7, 0xdc),
    rule: Color32::from_rgb(0xc4, 0xc9, 0xce),
    text: Color32::from_rgb(0x06, 0x06, 0x07),
    muted: Color32::from_rgb(0x4e, 0x50, 0x58),
    ink: Color32::BLACK,
    on_ink: Color32::WHITE,
    link: Color32::from_rgb(0x00, 0x6c, 0xe7),
    problem_text: Color32::from_rgb(0xc2, 0x25, 0x2e),
};

/// The monitor: pure black with Discord's dark-theme text colours.
pub const SCREEN: Palette = Palette {
    dark: true,
    ground: Color32::BLACK,
    field: Color32::from_rgb(0x1e, 0x1f, 0x22),
    raised: Color32::from_rgb(0x1e, 0x1f, 0x22),
    raised_hover: Color32::from_rgb(0x2b, 0x2d, 0x31),
    rule: Color32::from_rgb(0x4a, 0x4d, 0x55),
    text: Color32::from_rgb(0xf2, 0xf3, 0xf5),
    muted: Color32::from_rgb(0xb5, 0xba, 0xc1),
    ink: Color32::WHITE,
    on_ink: Color32::BLACK,
    link: Color32::from_rgb(0x00, 0xa8, 0xfc),
    problem_text: Color32::from_rgb(0xfa, 0x77, 0x7c),
};

/// The desk palette for the theme `ui` is drawn in.
pub fn pal(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

/// The least room left and right of the column, in a narrow window.
pub const GUTTER: f32 = 28.0;
/// The monitor, the tabs and the page share one column no wider than this,
/// centred in the window.
pub const MEASURE: f32 = 780.0;

/// Run `add` in the centred column. Everything in the window goes through
/// this, so the card, the tabs and the settings line up on both sides.
pub fn column<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let full = ui.available_rect_before_wrap();
    let width = (full.width() - 2.0 * GUTTER).clamp(0.0, MEASURE);
    let left = full.center().x - width / 2.0;
    let rect = egui::Rect::from_min_max(egui::pos2(left, full.top()), egui::pos2(left + width, full.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add).inner
}

// ---------------------------------------------------------------- type

const DISPLAY: &str = "display";
const MEDIUM: &str = "medium";
const SEMIBOLD: &str = "semibold";

/// Krona One: wide, sturdy letterforms that echo the T3 mark. Used for the
/// state word, the tabs and the one big figure, never for running text.
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(DISPLAY.into()))
}

/// Be Vietnam Pro Medium: control labels.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

/// Be Vietnam Pro SemiBold: section headings and names.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub const BODY: f32 = 14.0;
pub const SMALL: f32 = 12.5;
pub const HEADING: f32 = 16.5;

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut add = |name: &str, bytes: &'static [u8], family: FontFamily| {
        fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_static(bytes)));
        // Built-in fonts stay as fallbacks for symbols the text faces lack.
        let mut chain = vec![name.to_owned()];
        chain.extend(fallbacks.iter().cloned());
        fonts.families.insert(family, chain);
    };
    add(
        "BeVietnamPro-Regular",
        include_bytes!("../../../assets/fonts/BeVietnamPro-Regular.ttf"),
        FontFamily::Proportional,
    );
    add(
        "BeVietnamPro-Medium",
        include_bytes!("../../../assets/fonts/BeVietnamPro-Medium.ttf"),
        FontFamily::Name(MEDIUM.into()),
    );
    add(
        "BeVietnamPro-SemiBold",
        include_bytes!("../../../assets/fonts/BeVietnamPro-SemiBold.ttf"),
        FontFamily::Name(SEMIBOLD.into()),
    );
    add(
        "KronaOne-Regular",
        include_bytes!("../../../assets/fonts/KronaOne-Regular.ttf"),
        FontFamily::Name(DISPLAY.into()),
    );
    ctx.set_fonts(fonts);
}

// ---------------------------------------------------------------- visuals

pub fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.ground;
    v.window_fill = p.field;
    v.window_stroke = Stroke::new(1.0, p.rule);
    v.window_corner_radius = CornerRadius::same(6);
    v.menu_corner_radius = CornerRadius::same(6);
    v.extreme_bg_color = p.field;
    v.text_edit_bg_color = Some(p.field);
    v.faint_bg_color = p.raised;
    v.hyperlink_color = p.link;
    v.warn_fg_color = p.text;
    v.error_fg_color = p.problem_text;
    v.selection.bg_fill = p.ink.gamma_multiply(if p.dark { 0.28 } else { 0.16 });
    v.selection.stroke = Stroke::new(1.5, p.ink);
    v.text_cursor.stroke = Stroke::new(2.0, p.ink);
    v.popup_shadow = egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(60) };

    let radius = CornerRadius::same(4);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.ground;
    w.noninteractive.weak_bg_fill = p.ground;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.rule);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.raised;
    w.inactive.weak_bg_fill = p.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.rule);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.raised_hover;
    w.hovered.weak_bg_fill = p.raised_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.muted);
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.rule;
    w.active.weak_bg_fill = p.rule;
    w.active.bg_stroke = Stroke::new(1.0, p.ink);
    w.active.fg_stroke = Stroke::new(1.5, p.text);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.raised_hover;
    w.open.weak_bg_fill = p.raised_hover;
    w.open.bg_stroke = Stroke::new(1.0, p.muted);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = radius;
    v
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_visuals_of(egui::Theme::Dark, visuals(&DARK));
    ctx.set_visuals_of(egui::Theme::Light, visuals(&LIGHT));
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(SMALL)),
            (TextStyle::Body, FontId::proportional(BODY)),
            (TextStyle::Button, medium(BODY)),
            (TextStyle::Heading, semibold(HEADING)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(10.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
        s.spacing.icon_width = 18.0;
        s.spacing.icon_spacing = 8.0;
        s.spacing.combo_width = 120.0;
        s.spacing.text_edit_width = 320.0;
        s.spacing.scroll.floating = true;
    });
}

pub fn set_choice(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_theme(match choice {
        ThemeChoice::System => egui::ThemePreference::System,
        ThemeChoice::Light => egui::ThemePreference::Light,
        ThemeChoice::Dark => egui::ThemePreference::Dark,
    });
}
