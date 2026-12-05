//! Hand-painted controls. egui's stock widgets are functional but plain; these
//! give the app its look: soft fills, 1px borders, a clear accent, and
//! consistent heights so rows line up.

use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Pos2, Rect, Response, RichText, Sense, Stroke,
    StrokeKind, TextEdit, Ui, Vec2, WidgetText, vec2,
};
use std::sync::Arc;

use crate::theme::{self, Palette, CONTROL, R_MD, R_SM};
use apiman_core::template;

pub use egui_phosphor::regular as icon;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Filled accent: the one main action on screen.
    Primary,
    /// Bordered, quiet.
    Ghost,
    /// Bordered, red on hover: destructive.
    Danger,
    /// Filled red: confirm a destructive action.
    DangerSolid,
    /// No border until hovered.
    Subtle,
}

fn galley(ui: &Ui, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    ui.painter().layout_no_wrap(text.to_string(), font, color)
}

/// A button with an optional leading icon.
pub fn button(ui: &mut Ui, icon: Option<&str>, text: &str, kind: Kind) -> Response {
    button_sized(ui, icon, text, kind, CONTROL)
}

pub fn button_sized(ui: &mut Ui, icon: Option<&str>, text: &str, kind: Kind, height: f32) -> Response {
    let p = Palette::of(ui.ctx());
    let font = theme::medium_font(12.5);
    let text_g = (!text.is_empty()).then(|| galley(ui, text, font.clone(), p.text));
    let icon_g = icon.map(|i| galley(ui, i, theme::ui_font(14.0), p.text));
    let gap = if text_g.is_some() && icon_g.is_some() { 6.0 } else { 0.0 };
    let content_w = text_g.as_ref().map_or(0.0, |g| g.size().x) + icon_g.as_ref().map_or(0.0, |g| g.size().x) + gap;
    let pad = if text_g.is_some() { 12.0 } else { 7.0 };
    let size = vec2((content_w + pad * 2.0).max(height), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let (fill, stroke, fg) = match kind {
            Kind::Primary => {
                let fill = if pressed || hovered { p.accent_hover } else { p.accent };
                (fill, Stroke::NONE, p.on_accent)
            }
            Kind::DangerSolid => {
                let fill = if hovered { p.rose.gamma_multiply(0.9) } else { p.rose };
                (fill, Stroke::NONE, Color32::WHITE)
            }
            Kind::Ghost => {
                let fill = if pressed { p.active } else if hovered { p.hover } else { p.raised };
                (fill, Stroke::new(1.0, if hovered { p.border_strong } else { p.border }), p.text)
            }
            Kind::Danger => {
                let fill = if hovered { p.rose_soft } else { p.raised };
                (fill, Stroke::new(1.0, if hovered { p.rose } else { p.border }), if hovered { p.rose } else { p.text })
            }
            Kind::Subtle => {
                let fill = if pressed { p.active } else if hovered { p.hover } else { Color32::TRANSPARENT };
                (fill, Stroke::NONE, if hovered { p.text } else { p.text_dim })
            }
        };
        let fg = if enabled { fg } else { fg.gamma_multiply(0.45) };
        let fill = if enabled { fill } else { fill.gamma_multiply(0.6) };
        ui.painter().rect(rect, CornerRadius::same(R_SM + 1), fill, stroke, StrokeKind::Inside);
        if response.has_focus() {
            ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same(R_MD), Stroke::new(2.0, p.focus), StrokeKind::Inside);
        }

        let mut x = rect.center().x - content_w / 2.0;
        if let Some(g) = icon_g {
            let pos = Pos2::new(x, rect.center().y - g.size().y / 2.0);
            x += g.size().x + gap;
            ui.painter().galley(pos, g, fg);
        }
        if let Some(g) = text_g {
            let pos = Pos2::new(x, rect.center().y - g.size().y / 2.0);
            ui.painter().galley_with_override_text_color(pos, g, fg);
        }
    }
    response
}

/// A square icon-only button with a tooltip.
pub fn icon_button(ui: &mut Ui, glyph: &str, tooltip: &str) -> Response {
    icon_button_sized(ui, glyph, tooltip, 26.0, false)
}

pub fn icon_button_sized(ui: &mut Ui, glyph: &str, tooltip: &str, size: f32, on: bool) -> Response {
    let p = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let response = if tooltip.is_empty() { response } else { response.on_hover_text(tooltip) };
    let enabled = ui.is_enabled();
    // The tooltip's first line doubles as the accessible name.
    let name = tooltip.lines().next().unwrap_or(glyph).to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if response.is_pointer_button_down_on() {
            p.active
        } else if hovered {
            p.hover
        } else if on {
            p.accent_soft
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, CornerRadius::same(R_SM), fill);
        let color = if !ui.is_enabled() {
            p.text_faint.gamma_multiply(0.6)
        } else if on {
            p.accent
        } else if hovered {
            p.text
        } else {
            p.text_dim
        };
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, theme::ui_font(size * 0.58), color);
    }
    response
}

/// An underlined tab with an icon and an optional count badge.
pub fn tab(ui: &mut Ui, glyph: Option<&str>, label: &str, count: usize, active: bool) -> Response {
    let p = Palette::of(ui.ctx());
    let font = theme::medium_font(12.5);
    let color = if active { p.text } else { p.text_dim };
    let text_g = galley(ui, label, font, color);
    let icon_g = glyph.map(|g| galley(ui, g, theme::ui_font(13.5), color));
    let count_text = (count > 0).then(|| count.to_string());
    let count_g = count_text.as_ref().map(|c| galley(ui, c, theme::medium_font(10.5), p.text_dim));

    let icon_w = icon_g.as_ref().map_or(0.0, |g| g.size().x + 6.0);
    let count_w = count_g.as_ref().map_or(0.0, |g| g.size().x + 10.0 + 6.0);
    let width = icon_w + text_g.size().x + count_w + 20.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, label));

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fg = if active || hovered { p.text } else { p.text_dim };
        let mut x = rect.left() + 10.0;
        let cy = rect.center().y;
        if let Some(g) = icon_g {
            let color = if active { p.accent } else { fg };
            ui.painter().galley_with_override_text_color(Pos2::new(x, cy - g.size().y / 2.0), g.clone(), color);
            x += g.size().x + 6.0;
        }
        ui.painter().galley_with_override_text_color(Pos2::new(x, cy - text_g.size().y / 2.0), text_g.clone(), fg);
        x += text_g.size().x + 6.0;
        if let Some(g) = count_g {
            let badge = Rect::from_min_size(Pos2::new(x, cy - 8.0), vec2(g.size().x + 10.0, 16.0));
            let (bg, fgc) = if active { (p.accent_soft, p.accent) } else { (p.hover, p.text_dim) };
            ui.painter().rect_filled(badge, CornerRadius::same(8), bg);
            ui.painter().galley_with_override_text_color(badge.center() - g.size() / 2.0, g, fgc);
        }
        if active {
            let line = Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.bottom() - 2.0), Pos2::new(rect.right() - 6.0, rect.bottom()));
            ui.painter().rect_filled(line, CornerRadius::same(1), p.accent);
        } else if hovered {
            let line = Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.bottom() - 2.0), Pos2::new(rect.right() - 6.0, rect.bottom()));
            ui.painter().rect_filled(line, CornerRadius::same(1), p.border_strong);
        }
    }
    response
}

/// A row of tabs over a hairline, as used by every pane. Scrolls sideways
/// instead of overlapping when the pane is narrow.
pub fn tab_bar<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, tabs: &[(T, Option<&str>, &str, usize)]) {
    let p = Palette::of(ui.ctx());
    let top = ui.cursor().top();
    let rect = ui.available_rect_before_wrap();
    ui.painter().hline(rect.x_range(), top + 34.0 - 0.5, Stroke::new(1.0, p.border));
    egui::ScrollArea::horizontal()
        .id_salt(ui.next_auto_id())
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (value, glyph, label, count) in tabs {
                    if tab(ui, *glyph, label, *count, *current == *value).clicked() {
                        *current = *value;
                    }
                }
            });
        });
}

/// A small rounded badge.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let g = galley(ui, text, theme::semibold_font(11.5), fg);
    let size = vec2(g.size().x + 14.0, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, fg);
    response
}

/// A keyboard hint, like `Ctrl K`.
pub fn kbd(ui: &mut Ui, text: &str) {
    let p = Palette::of(ui.ctx());
    let g = galley(ui, text, theme::medium_font(10.5), p.text_dim);
    let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 10.0, 18.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(4), p.panel, Stroke::new(1.0, p.border), StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, p.text_dim);
}

pub fn shortcut(text: &str) -> String {
    if cfg!(target_os = "macos") { text.replace("Ctrl+", "⌘") } else { text.to_string() }
}

/// Dim explanatory text that wraps.
pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    let p = Palette::of(ui.ctx());
    ui.add(egui::Label::new(RichText::new(text.into()).color(p.text_dim).size(12.5)).wrap());
}

pub fn faint(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(Palette::of(ui.ctx()).text_faint)
}

pub fn dim(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(Palette::of(ui.ctx()).text_dim)
}

pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text.into()).font(theme::semibold_font(size))
}

/// A small uppercase caption above a field or group.
pub fn caption(ui: &mut Ui, text: &str) {
    let p = Palette::of(ui.ctx());
    ui.label(RichText::new(text.to_uppercase()).font(theme::semibold_font(10.5)).color(p.text_faint).extra_letter_spacing(0.6));
}

/// A centred icon + message for empty panes.
pub fn empty_state(ui: &mut Ui, glyph: &str, title: &str, detail: &str) {
    let p = Palette::of(ui.ctx());
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 60.0).max(16.0));
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
        ui.painter().rect(rect, CornerRadius::same(12), p.panel, Stroke::new(1.0, p.border), StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, theme::ui_font(21.0), p.text_faint);
        ui.add_space(10.0);
        ui.label(RichText::new(title).font(theme::medium_font(13.5)).color(p.text_dim));
        if !detail.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(detail).size(12.0).color(p.text_faint));
        }
    });
}

/// A pill-shaped on/off switch.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let p = Palette::of(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(vec2(30.0, 17.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let state = *on;
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, state, ""));
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let bg = if *on { p.accent } else { p.border_strong };
    ui.painter().rect_filled(rect, CornerRadius::same(9), bg);
    let x = egui::lerp(rect.left() + 8.5..=rect.right() - 8.5, t);
    ui.painter().circle_filled(Pos2::new(x, rect.center().y), 6.5, Color32::WHITE);
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A compact rounded checkbox.
pub fn check(ui: &mut Ui, on: &mut bool) -> Response {
    let p = Palette::of(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let state = *on;
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, state, ""));
    let hovered = response.hovered();
    if *on {
        ui.painter().rect_filled(rect, CornerRadius::same(4), if hovered { p.accent_hover } else { p.accent });
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::CHECK, theme::semibold_font(11.0), p.on_accent);
    } else {
        ui.painter().rect(
            rect,
            CornerRadius::same(4),
            p.raised,
            Stroke::new(1.0, if hovered { p.text_faint } else { p.border_strong }),
            StrokeKind::Inside,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// The frame every text field sits in.
pub fn field_frame(ui: &Ui, focused: bool, hovered: bool) -> egui::Frame {
    let p = Palette::of(ui.ctx());
    let stroke = if focused {
        Stroke::new(1.0, p.focus)
    } else if hovered {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border)
    };
    egui::Frame::new().fill(p.raised).stroke(stroke).corner_radius(CornerRadius::same(R_SM + 1)).inner_margin(egui::Margin::symmetric(8, 0))
}

/// A framed single-line text field. Returns the TextEdit response.
pub fn text_field(ui: &mut Ui, id: Id, text: &mut String, hint_text: &str, width: f32) -> Response {
    text_field_opts(ui, id, text, hint_text, width, false, None)
}

pub fn text_field_opts(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    hint_text: &str,
    width: f32,
    password: bool,
    vars: Option<&VarLookup>,
) -> Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let hovered = ui.rect_contains_pointer(ui.available_rect_before_wrap().with_max_x(ui.cursor().left() + width));
    let p = Palette::of(ui.ctx());
    let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
        let job = match vars {
            Some(lookup) => highlight_vars(buf.as_str(), lookup, &p, theme::ui_font(13.0), p.text),
            None => LayoutJob::simple_singleline(buf.as_str().to_string(), theme::ui_font(13.0), p.text),
        };
        let mut job = job;
        job.wrap.max_width = wrap;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let inner = field_frame(ui, focused, hovered).show(ui, |ui| {
        let mut edit = TextEdit::singleline(text)
            .id(id)
            .hint_text(RichText::new(hint_text).color(p.text_faint))
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 6)))
            .desired_width(width - 18.0)
            .password(password)
            .font(theme::ui_font(13.0));
        if vars.is_some() && !password {
            edit = edit.layouter(&mut layouter);
        }
        edit.show(ui).response.response
    });
    inner.inner
}

/// How `{{name}}` tokens resolve, for highlighting and hover cards.
pub struct VarLookup {
    pub values: apiman_core::VarMap,
    /// Where each name came from: "environment", "collection", "session".
    pub sources: std::collections::HashMap<String, &'static str>,
}

impl VarLookup {
    pub fn state(&self, name: &str) -> VarState {
        if template::is_dynamic(name) {
            VarState::Dynamic
        } else if self.values.contains_key(name) {
            VarState::Defined
        } else {
            VarState::Missing
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VarState {
    Defined,
    Missing,
    Dynamic,
}

/// Lays out `text` with `{{variables}}` tinted: accent when defined, red when
/// not, violet for generated `$` values.
pub fn highlight_vars(text: &str, lookup: &VarLookup, p: &Palette, font: FontId, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let plain = TextFormat { font_id: font.clone(), color, ..Default::default() };
    let mut last = 0;
    for token in template::tokens(text) {
        if token.range.start > last {
            job.append(&text[last..token.range.start], 0.0, plain.clone());
        }
        let (fg, bg) = match lookup.state(&token.name) {
            VarState::Defined => (p.accent, p.accent_soft),
            VarState::Missing => (p.rose, p.rose_soft),
            VarState::Dynamic => (p.violet, p.accent_soft),
        };
        job.append(&text[token.range.clone()], 0.0, TextFormat { font_id: font.clone(), color: fg, background: bg, ..Default::default() });
        last = token.range.end;
    }
    if last < text.len() {
        job.append(&text[last..], 0.0, plain);
    }
    job
}

/// Shows a card describing the variable under the pointer, if any.
pub fn var_hover_card(ui: &Ui, response: &Response, galley_pos: Pos2, galley: &Galley, text: &str, lookup: &VarLookup) {
    let Some(pointer) = response.hover_pos() else { return };
    let cursor = galley.cursor_from_pos(pointer - galley_pos);
    let char_index = cursor.index.0;
    let byte_index = text.char_indices().nth(char_index).map(|(i, _)| i).unwrap_or(text.len());
    let Some(token) = template::tokens(text).into_iter().find(|t| t.range.contains(&byte_index)) else { return };
    let p = Palette::of(ui.ctx());
    egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), response.id.with("var"), egui::PopupAnchor::Pointer).show(|ui| {
        ui.set_max_width(320.0);
        ui.label(RichText::new(format!("{{{{{}}}}}", token.name)).font(theme::mono(12.0)).color(p.accent));
        match lookup.state(&token.name) {
            VarState::Dynamic => {
                ui.label(dim(ui, "Generated fresh each time the request is sent."));
            }
            VarState::Missing => {
                ui.label(RichText::new("Not defined in the collection, the active environment, or this session.").color(p.rose));
            }
            VarState::Defined => {
                let value = lookup.values.get(&token.name).cloned().unwrap_or_default();
                let source = lookup.sources.get(&token.name).copied().unwrap_or("");
                ui.label(RichText::new(if value.is_empty() { "(empty)".to_string() } else { value }).font(theme::mono(12.0)));
                if !source.is_empty() {
                    ui.label(faint(ui, format!("from {source}")).size(11.0));
                }
            }
        }
    });
}

/// A dropdown button: shows `label`, opens a menu built by `add_items`.
pub fn dropdown<R>(ui: &mut Ui, id_salt: impl std::hash::Hash + std::fmt::Debug, label: WidgetText, width: f32, add_items: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let p = Palette::of(ui.ctx());
    let id = ui.make_persistent_id(id_salt);
    let (rect, response) = ui.allocate_exact_size(vec2(width, CONTROL), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let name = label.text().to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
    if ui.is_rect_visible(rect) {
        let stroke = if open { p.focus } else if response.hovered() { p.border_strong } else { p.border };
        ui.painter().rect(rect, CornerRadius::same(R_SM + 1), p.raised, Stroke::new(1.0, stroke), StrokeKind::Inside);
        let g = label.into_galley(ui, Some(egui::TextWrapMode::Truncate), rect.width() - 34.0, egui::TextStyle::Body);
        ui.painter().galley(Pos2::new(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, p.text);
        ui.painter().text(Pos2::new(rect.right() - 14.0, rect.center().y), Align2::CENTER_CENTER, icon::CARET_DOWN, theme::ui_font(12.0), p.text_dim);
    }
    egui::Popup::menu(&response)
        .id(id)
        .width(width.max(160.0))
        .show(|ui| {
            ui.set_min_width(width.max(160.0) - 12.0);
            add_items(ui)
        })
        .map(|r| r.inner)
}

/// A menu row with an icon; returns true when chosen.
pub fn menu_item(ui: &mut Ui, glyph: &str, label: &str, danger: bool) -> bool {
    let p = Palette::of(ui.ctx());
    let color = if danger { p.rose } else { p.text };
    let text = format!("{glyph}  {label}");
    let response = ui.add(egui::Button::new(RichText::new(text).color(color)).frame_when_inactive(false).min_size(vec2(ui.available_width(), 26.0)));
    response.clicked()
}

/// A selectable row in a dropdown.
pub fn choice(ui: &mut Ui, selected: bool, text: impl Into<WidgetText>) -> bool {
    ui.add(egui::Button::selectable(selected, text).min_size(vec2(ui.available_width(), 26.0))).clicked()
}

/// Paints a hairline under the last allocated row.
pub fn divider(ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    let rect = ui.available_rect_before_wrap();
    let y = ui.cursor().top();
    ui.painter().hline(rect.x_range(), y, Stroke::new(1.0, p.border));
    ui.add_space(1.0);
}

/// A tiny animated spinner.
pub fn spinner(ui: &mut Ui, size: f32) {
    let p = Palette::of(ui.ctx());
    ui.add(egui::Spinner::new().size(size).color(p.accent));
}

/// Formats a byte count the way the response bar shows it.
pub fn format_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

pub fn format_ms(ms: f64) -> String {
    if ms < 1000.0 { format!("{} ms", ms.round() as i64) } else { format!("{:.2} s", ms / 1000.0) }
}
