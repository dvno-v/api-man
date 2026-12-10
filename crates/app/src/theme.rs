//! One place for every colour, size, and font.
//!
//! The tokens are the ones the Electron version's stylesheet defined, so the
//! app keeps its look: warm neutrals, an indigo accent, and a colour per HTTP
//! method. Light and dark are complete token sets; nothing else in the UI
//! hard-codes a colour.

use std::sync::Arc;

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle,
    Theme, Visuals,
};

use apiman_core::HttpMethod;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub inset: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub focus: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub green: Color32,
    pub amber: Color32,
    pub blue: Color32,
    pub violet: Color32,
    pub rose: Color32,
    pub green_soft: Color32,
    pub amber_soft: Color32,
    pub rose_soft: Color32,
    pub blue_soft: Color32,
    pub selection: Color32,
    /// Behind text that matches a search.
    pub mark: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn soft(rgb: u32, alpha: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        (((rgb >> 16) & 0xff) * alpha as u32 / 255) as u8,
        (((rgb >> 8) & 0xff) * alpha as u32 / 255) as u8,
        ((rgb & 0xff) * alpha as u32 / 255) as u8,
        alpha,
    )
}

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: hex(0xfbfbfc),
    panel: hex(0xf4f4f6),
    raised: hex(0xffffff),
    hover: hex(0xecedf0),
    active: hex(0xe4e5ea),
    inset: hex(0xf0f0f3),
    border: hex(0xe3e4e9),
    border_strong: hex(0xcdcfd6),
    focus: hex(0x8b93f8),
    text: hex(0x1c1d21),
    text_dim: hex(0x5f6470),
    text_faint: hex(0x9298a5),
    accent: hex(0x5b63d3),
    accent_hover: hex(0x4d55c4),
    accent_soft: soft(0x5b63d3, 26),
    on_accent: hex(0xffffff),
    green: hex(0x0f9d68),
    amber: hex(0xb7791f),
    blue: hex(0x2563c9),
    violet: hex(0x7c50d0),
    rose: hex(0xd33b52),
    green_soft: soft(0x0f9d68, 31),
    amber_soft: soft(0xb7791f, 31),
    rose_soft: soft(0xd33b52, 31),
    blue_soft: soft(0x2563c9, 31),
    selection: soft(0x5b63d3, 46),
    mark: soft(0xf2b01e, 92),
};

pub const DARK: Palette = Palette {
    dark: true,
    bg: hex(0x131418),
    panel: hex(0x17181d),
    raised: hex(0x1d1f25),
    hover: hex(0x23252c),
    active: hex(0x2a2c35),
    inset: hex(0x101115),
    border: hex(0x24262d),
    border_strong: hex(0x33363f),
    focus: hex(0x6f78e8),
    text: hex(0xe7e8ec),
    text_dim: hex(0x9ba1b0),
    text_faint: hex(0x6a7080),
    accent: hex(0x7079e8),
    accent_hover: hex(0x838bf0),
    accent_soft: soft(0x7079e8, 41),
    on_accent: hex(0x0d0e13),
    green: hex(0x3ecf9b),
    amber: hex(0xe0b355),
    blue: hex(0x5ba3f5),
    violet: hex(0xb18cf0),
    rose: hex(0xf0687d),
    green_soft: soft(0x3ecf9b, 36),
    amber_soft: soft(0xe0b355, 36),
    rose_soft: soft(0xf0687d, 36),
    blue_soft: soft(0x5ba3f5, 36),
    selection: soft(0x7079e8, 71),
    mark: soft(0xe0b355, 82),
};

impl Palette {
    pub fn of(ctx: &Context) -> Palette {
        match ctx.theme() {
            Theme::Dark => DARK,
            Theme::Light => LIGHT,
        }
    }

    pub fn method(&self, method: HttpMethod) -> Color32 {
        match method {
            HttpMethod::Get => self.green,
            HttpMethod::Post => self.amber,
            HttpMethod::Put => self.blue,
            HttpMethod::Patch => self.violet,
            HttpMethod::Delete => self.rose,
            HttpMethod::Head | HttpMethod::Options => self.text_faint,
        }
    }

    pub fn status(&self, status: u16) -> (Color32, Color32) {
        match status {
            500.. => (self.rose, self.rose_soft),
            400.. => (self.amber, self.amber_soft),
            300.. => (self.blue, self.blue_soft),
            _ => (self.green, self.green_soft),
        }
    }
}

// Sizes, from the stylesheet.
pub const R_SM: u8 = 5;
pub const R_MD: u8 = 7;
pub const R_LG: u8 = 11;
pub const ROW: f32 = 27.0;
pub const CONTROL: f32 = 30.0;
pub const TOPBAR: f32 = 46.0;

pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn ui_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium_font(size: f32) -> FontId {
    FontId::new(size, medium())
}

pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, semibold())
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add(&mut fonts, "inter-medium", include_bytes!("../assets/fonts/Inter-Medium.ttf"));
    add(&mut fonts, "inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf"));
    add(&mut fonts, "jetbrains-mono", include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"));

    // egui's bundled fonts stay as fallbacks for glyphs Inter lacks (emoji, CJK).
    let fallbacks: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| {
        let mut list = vec![first.to_string()];
        list.extend(fallbacks.iter().cloned());
        list
    };
    fonts.families.insert(FontFamily::Proportional, with("inter"));
    fonts.families.insert(medium(), with("inter-medium"));
    fonts.families.insert(semibold(), with("inter-semibold"));
    let mut mono = vec!["jetbrains-mono".to_string()];
    mono.extend(fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default());
    fonts.families.insert(FontFamily::Monospace, mono);

    // Phosphor icons resolve from every family, so they mix into any label.
    // They sit right after the text font, which has no private-use glyphs
    // (they were stripped from the bundled copies) to shadow them.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    for family in [FontFamily::Proportional, medium(), semibold(), FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.retain(|name| name != "phosphor");
            list.insert(1, "phosphor".to_string());
        }
    }
    fonts
}

fn visuals(p: &Palette) -> Visuals {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    let radius = CornerRadius::same(R_SM);

    v.override_text_color = Some(p.text);
    v.weak_text_color = Some(p.text_faint);
    v.hyperlink_color = p.accent;
    v.faint_bg_color = p.panel;
    v.extreme_bg_color = p.inset;
    v.text_edit_bg_color = Some(p.raised);
    v.warn_fg_color = p.amber;
    v.error_fg_color = p.rose;
    v.panel_fill = p.bg;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(R_LG);
    v.menu_corner_radius = CornerRadius::same(R_MD);
    let shadow_alpha = if p.dark { 120 } else { 40 };
    v.window_shadow = Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(shadow_alpha) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(shadow_alpha / 2) };
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.text_cursor.stroke = Stroke::new(1.5, p.accent);
    v.button_frame = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.bg;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.raised;
    w.inactive.weak_bg_fill = p.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text_dim);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.active;
    w.active.weak_bg_fill = p.active;
    w.active.bg_stroke = Stroke::new(1.0, p.focus);
    w.active.fg_stroke = Stroke::new(1.0, p.text);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.active;
    w.open.weak_bg_fill = p.active;
    w.open.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = radius;
    v
}

fn style_for(style: &mut egui::Style, p: &Palette) {
    style.visuals = visuals(p);
    style.text_styles = [
        (TextStyle::Small, ui_font(11.0)),
        (TextStyle::Body, ui_font(13.0)),
        (TextStyle::Button, ui_font(13.0)),
        (TextStyle::Heading, semibold_font(18.0)),
        (TextStyle::Monospace, mono(12.5)),
    ]
    .into();
    let s = &mut style.spacing;
    s.item_spacing = egui::vec2(8.0, 6.0);
    s.button_padding = egui::vec2(10.0, 5.0);
    s.interact_size = egui::vec2(24.0, 22.0);
    s.menu_margin = Margin::same(6);
    s.window_margin = Margin::same(16);
    s.combo_height = 320.0;
    s.scroll.bar_width = 8.0;
    s.scroll.floating = true;
    s.scroll.bar_inner_margin = 2.0;
    s.tooltip_width = 360.0;
    s.menu_width = 220.0;
    style.interaction.tooltip_delay = 0.35;
    style.interaction.selectable_labels = false;
    style.animation_time = 0.12;
    style.url_in_tooltip = true;
    style.wrap_mode = None;
}

/// Installs fonts and both themes. The OS theme is followed unless the user picks one.
pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    ctx.style_mut_of(Theme::Light, |s| style_for(s, &LIGHT));
    ctx.style_mut_of(Theme::Dark, |s| style_for(s, &DARK));
}

/// The user's theme choice, persisted between runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub fn next(self) -> ThemeChoice {
        match self {
            ThemeChoice::System => ThemeChoice::Light,
            ThemeChoice::Light => ThemeChoice::Dark,
            ThemeChoice::Dark => ThemeChoice::System,
        }
    }

    pub fn apply(self, ctx: &Context) {
        ctx.set_theme(match self {
            ThemeChoice::System => egui::ThemePreference::System,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::Dark => egui::ThemePreference::Dark,
        });
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        }
    }
}
