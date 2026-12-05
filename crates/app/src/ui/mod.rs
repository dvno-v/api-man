//! The window: top bar, sidebar, tab strip, and whatever the active tab shows,
//! with modals, the command palette, and toasts layered on top.

pub mod auth;
pub mod kv;
pub mod modals;
pub mod palette;
pub mod request;
pub mod response;
pub mod runner;
pub mod sidebar;
pub mod toasts;
pub mod topbar;
pub mod welcome;

use egui::{Align, Align2, CornerRadius, Key, KeyboardShortcut, Layout, Modifiers, Pos2, Rect, Sense, Stroke, Ui, vec2};

use crate::app::{Action, App, ModalKind, RUNNER_TAB};
use crate::theme::{self, Palette};
use crate::widgets::{self, icon};

pub fn draw(app: &mut App, ui: &mut Ui) {
    shortcuts(app, ui.ctx());
    let p = Palette::of(ui.ctx());

    topbar::show(app, ui);
    if app.ws.is_some() {
        sidebar::show(app, ui);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| {
            tab_strip(app, ui);
            let active = app.ws.as_ref().and_then(|ws| ws.active.clone());
            match active.as_deref() {
                Some(RUNNER_TAB) => runner::show(app, ui),
                Some(id) => request::show(app, ui, id),
                None => no_tab(app, ui),
            }
        });
    } else {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg)).show(ui, |ui| welcome::show(app, ui));
    }

    let ctx = ui.ctx().clone();
    modals::show(app, &ctx);
    palette::show(app, &ctx);
    toasts::show(app, &ctx);
}

fn shortcuts(app: &mut App, ctx: &egui::Context) {
    let cmd = Modifiers::COMMAND;
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
    let overlay = app.modal.is_some() || app.palette.is_some();

    if (pressed(cmd, Key::K) || pressed(cmd, Key::P))
        && app.modal.is_none() {
            app.act(Action::TogglePalette);
        }
    if overlay {
        return;
    }
    if pressed(cmd, Key::O) {
        app.act(Action::OpenCollectionDialog);
    }
    if pressed(cmd, Key::I) {
        app.act(Action::ImportPostman);
    }
    if pressed(cmd, Key::Comma) {
        app.act(Action::Show(ModalKind::Settings));
    }
    if pressed(Modifiers::NONE, Key::F1) || pressed(cmd, Key::Slash) {
        app.act(Action::Show(ModalKind::Shortcuts));
    }
    let Some(ws) = app.ws.as_ref() else { return };
    let active = ws.active.clone();
    let root = ws.root().to_path_buf();

    if pressed(shift, Key::Enter) {
        app.act(Action::SetupRun(root.clone()));
    } else if pressed(cmd, Key::Enter) {
        app.act(Action::SendActive);
    }
    if pressed(shift, Key::S) {
        app.act(Action::SaveAll);
    } else if pressed(cmd, Key::S) {
        app.act(Action::SaveActive);
    }
    if pressed(cmd, Key::N) {
        // New requests go next to the one being looked at.
        let dir = active
            .as_deref()
            .filter(|id| *id != RUNNER_TAB)
            .and_then(|id| std::path::Path::new(id).parent().map(|p| p.to_path_buf()))
            .unwrap_or(root.clone());
        app.act(Action::PromptNewRequest(dir));
    }
    if pressed(cmd, Key::W)
        && let Some(id) = active.clone() {
            app.act(Action::CloseTab(id));
        }
    if pressed(cmd, Key::E) {
        app.act(Action::Show(ModalKind::Environments));
    }
    if pressed(shift, Key::C) {
        app.act(Action::Show(ModalKind::Snippet));
    }
    if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
        app.act(Action::NextTab(-1));
    } else if pressed(Modifiers::CTRL, Key::Tab) {
        app.act(Action::NextTab(1));
    }
    if pressed(cmd, Key::L)
        && let Some(id) = active.filter(|id| id != RUNNER_TAB) {
            ctx.memory_mut(|m| m.request_focus(request::url_id(&id)));
        }
}

const TAB_H: f32 = 38.0;

fn tab_strip(app: &mut App, ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    let Some(ws) = app.ws.as_mut() else { return };
    let strip = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), TAB_H));
    ui.painter().rect_filled(strip, CornerRadius::ZERO, p.panel);
    ui.painter().hline(strip.x_range(), strip.bottom() - 0.5, Stroke::new(1.0, p.border));

    let mut actions = Vec::new();
    ui.scope_builder(egui::UiBuilder::new().max_rect(strip), |ui| {
        egui::ScrollArea::horizontal().id_salt("tab-strip").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for id in ws.tabs.clone() {
                    let active = ws.active.as_deref() == Some(id.as_str());
                    let response = if id == RUNNER_TAB {
                        let running = ws.run.as_ref().is_some_and(|r| r.running());
                        tab_button(ui, &p, &id, None, "Runner", Some(if running { icon::CIRCLE_NOTCH } else { icon::PLAY }), false, false, active)
                    } else {
                        let Some(draft) = ws.drafts.get(&id) else { continue };
                        let sending = ws.sending.contains_key(&id);
                        tab_button(ui, &p, &id, Some(draft.method), &draft.name, None, ws.is_dirty(&id), sending, active)
                    };
                    if response.clicked {
                        actions.push(Action::SetActive(id.clone()));
                    }
                    if response.close {
                        actions.push(Action::CloseTab(id.clone()));
                    }
                    response.response.context_menu(|ui| {
                        if widgets::menu_item(ui, icon::X, "Close", false) {
                            actions.push(Action::CloseTab(id.clone()));
                        }
                        if widgets::menu_item(ui, icon::X_SQUARE, "Close others", false) {
                            actions.push(Action::CloseOtherTabs(id.clone()));
                        }
                        if id != RUNNER_TAB {
                            ui.separator();
                            if widgets::menu_item(ui, icon::COPY, "Duplicate", false) {
                                actions.push(Action::Duplicate(id.clone()));
                            }
                        }
                    });
                }
            });
        });
    });
    ui.advance_cursor_after_rect(strip);
    app.actions.extend(actions);
}

struct TabResponse {
    response: egui::Response,
    clicked: bool,
    close: bool,
}

#[allow(clippy::too_many_arguments)]
fn tab_button(
    ui: &mut Ui,
    p: &Palette,
    id: &str,
    method: Option<apiman_core::HttpMethod>,
    name: &str,
    glyph: Option<&str>,
    dirty: bool,
    busy: bool,
    active: bool,
) -> TabResponse {
    let name_g = ui.painter().layout_no_wrap(name.to_string(), theme::ui_font(12.5), p.text);
    let method_text = method.map(|m| match m {
        apiman_core::HttpMethod::Delete => "DEL".to_string(),
        apiman_core::HttpMethod::Options => "OPT".to_string(),
        m => m.as_str().to_string(),
    });
    let method_g = method_text.map(|t| ui.painter().layout_no_wrap(t, theme::semibold_font(10.0), p.text));
    let lead_w = method_g.as_ref().map_or(0.0, |g| g.size().x + 7.0) + glyph.map_or(0.0, |_| 20.0);
    let name_w = name_g.size().x.min(180.0);
    let width = 14.0 + lead_w + name_w + 8.0 + 20.0 + 8.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, TAB_H), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, name));
    let close_rect = Rect::from_center_size(Pos2::new(rect.right() - 18.0, rect.center().y), vec2(20.0, 20.0));
    let close_hovered = ui.rect_contains_pointer(close_rect);
    let hovered = response.hovered();

    if active {
        let body = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom()));
        ui.painter().rect_filled(body, CornerRadius::ZERO, p.bg);
        ui.painter().hline(rect.x_range(), rect.top() + 1.0, Stroke::new(2.0, p.accent));
    } else if hovered {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, p.hover);
    }
    ui.painter().vline(rect.right() - 0.5, rect.y_range(), Stroke::new(1.0, p.border));

    let mut x = rect.left() + 14.0;
    let cy = rect.center().y;
    if let Some(g) = glyph {
        ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, g, theme::ui_font(14.0), p.accent);
        x += 20.0;
    }
    if let (Some(g), Some(m)) = (method_g, method) {
        let color = p.method(m);
        let size = g.size();
        ui.painter().galley_with_override_text_color(Pos2::new(x, cy - size.y / 2.0), g, color);
        x += size.x + 7.0;
    }
    let text_color = if active { p.text } else { p.text_dim };
    let clip = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + name_w, rect.bottom()));
    ui.painter().with_clip_rect(clip).galley_with_override_text_color(Pos2::new(x, cy - name_g.size().y / 2.0), name_g.clone(), text_color);
    if name_g.size().x > name_w {
        // Fade the cut-off end rather than chopping a glyph in half.
        let fade = Rect::from_min_max(Pos2::new(clip.right() - 18.0, rect.top() + 3.0), Pos2::new(clip.right(), rect.bottom()));
        let bg = if active { p.bg } else if hovered { p.hover } else { p.panel };
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(fade, egui::Color32::TRANSPARENT);
        for (i, v) in mesh.vertices.iter_mut().enumerate() {
            v.color = if i == 1 || i == 3 { bg } else { egui::Color32::TRANSPARENT };
        }
        ui.painter().add(mesh);
    }

    // The close button doubles as the unsaved dot, like most editors.
    let mut close = false;
    if busy && !close_hovered {
        egui::Spinner::new().size(11.0).color(p.accent).paint_at(ui, Rect::from_center_size(close_rect.center(), vec2(11.0, 11.0)));
    } else if hovered || active || dirty {
        if close_hovered {
            ui.painter().rect_filled(close_rect, CornerRadius::same(4), p.active);
        }
        if dirty && !close_hovered {
            ui.painter().circle_filled(close_rect.center(), 3.5, p.accent);
        } else {
            ui.painter().text(close_rect.center(), Align2::CENTER_CENTER, icon::X, theme::ui_font(12.0), if close_hovered { p.text } else { p.text_faint });
        }
    }
    let clicked_close = response.clicked() && close_hovered;
    if clicked_close || response.middle_clicked() {
        close = true;
    }
    let response = response.on_hover_text(match method {
        Some(_) => id.to_string(),
        None => "Collection runner".to_string(),
    });
    TabResponse { clicked: response.clicked() && !clicked_close, close, response }
}

fn no_tab(app: &mut App, ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    let Some(ws) = app.ws.as_ref() else { return };
    let root = ws.root().to_path_buf();
    let empty = ws.collection.children.is_empty();
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 150.0).max(24.0));
        let (rect, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
        ui.painter().rect(rect, CornerRadius::same(14), p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::PAPER_PLANE_TILT, theme::ui_font(24.0), p.accent);
        ui.add_space(14.0);
        ui.label(widgets::strong(if empty { "This collection is empty" } else { "No request open" }, 16.0));
        ui.add_space(4.0);
        ui.label(widgets::dim(ui, if empty { "Create the first request, or import one from Postman or cURL." } else { "Pick one from the sidebar, or search for it." }));
        ui.add_space(18.0);
        ui.allocate_ui_with_layout(vec2(330.0, 34.0), Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(((330.0 - 300.0) / 2.0f32).max(0.0));
            if widgets::button(ui, Some(icon::PLUS), "New request", widgets::Kind::Primary).clicked() {
                app.actions.push(Action::PromptNewRequest(root.clone()));
            }
            if widgets::button(ui, Some(icon::MAGNIFYING_GLASS), "Search", widgets::Kind::Ghost).clicked() {
                app.actions.push(Action::TogglePalette);
            }
            if widgets::button(ui, Some(icon::DOWNLOAD_SIMPLE), "Import", widgets::Kind::Ghost).clicked() {
                app.actions.push(Action::ImportPostman);
            }
        });
        ui.add_space(26.0);
        shortcut_grid(ui, &p);
    });
}

pub const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+K", "Search requests and commands"),
    ("Ctrl+Enter", "Send the request"),
    ("Ctrl+S", "Save the request"),
    ("Ctrl+Shift+S", "Save all requests"),
    ("Ctrl+N", "New request"),
    ("Ctrl+W", "Close the tab"),
    ("Ctrl+L", "Focus the URL"),
    ("Ctrl+E", "Manage environments"),
    ("Ctrl+Shift+C", "Generate code"),
    ("Ctrl+Shift+Enter", "Run the collection"),
    ("Ctrl+Tab", "Next tab"),
    ("Ctrl+O", "Open a collection"),
    ("Ctrl+I", "Import a Postman collection"),
    ("Ctrl+,", "Settings"),
    ("F1", "Keyboard shortcuts"),
];

fn shortcut_grid(ui: &mut Ui, p: &Palette) {
    let rows = [SHORTCUTS[0], SHORTCUTS[1], SHORTCUTS[2], SHORTCUTS[3], SHORTCUTS[6]];
    let width = 300.0;
    for (keys, what) in rows {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
        ui.painter().text(Pos2::new(rect.left(), rect.center().y), Align2::LEFT_CENTER, what, theme::ui_font(12.5), p.text_dim);
        let label = widgets::shortcut(keys);
        let g = ui.painter().layout_no_wrap(label, theme::medium_font(11.0), p.text_dim);
        let key_rect = Rect::from_min_size(Pos2::new(rect.right() - g.size().x - 10.0, rect.center().y - 10.0), vec2(g.size().x + 10.0, 20.0));
        ui.painter().rect(key_rect, CornerRadius::same(4), p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        ui.painter().galley(key_rect.center() - g.size() / 2.0, g, p.text_dim);
    }
}
