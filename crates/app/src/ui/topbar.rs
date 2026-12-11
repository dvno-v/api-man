//! The bar across the top: brand, collection switcher, search, environment
//! picker, and app-level toggles.

use egui::{Align, Align2, CornerRadius, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

use crate::app::{Action, App, ModalKind, Split};
use crate::theme::{self, Palette, ThemeChoice, TOPBAR};
use crate::widgets::{self, icon};

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    egui::Panel::top("topbar")
        .exact_size(TOPBAR)
        .resizable(false)
        .frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(12, 0)))
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                brand(ui, &p);
                ui.add_space(6.0);
                collection_menu(app, ui, &p);

                // Right side first so the search box can take what's left in the middle.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    right_controls(app, ui, &p);
                    if app.ws.is_some() {
                        ui.add_space(8.0);
                        environment_menu(app, ui, &p);
                        if app.profile().protected {
                            widgets::pill(ui, "PROTECTED", p.rose, p.rose_soft);
                        }
                        ui.add_space(8.0);
                        let free = ui.available_width();
                        let search_w = (free - 24.0).clamp(160.0, 420.0);
                        ui.add_space(((free - search_w) / 2.0).max(0.0));
                        search_box(app, ui, &p, search_w);
                    }
                });
            });
        });
}

fn brand(ui: &mut Ui, p: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(7), p.accent);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::LIGHTNING, theme::semibold_font(14.0), p.on_accent);
    ui.label(RichText::new("api-man").font(theme::semibold_font(14.0)).color(p.text));
}

fn collection_menu(app: &mut App, ui: &mut Ui, p: &Palette) {
    let (name, root) = match app.ws.as_ref() {
        Some(ws) => (ws.collection.name.clone(), Some(ws.root().display().to_string())),
        None => ("No collection".to_string(), None),
    };
    let label = RichText::new(format!("{}  {}", icon::FOLDER_SIMPLE, name)).font(theme::medium_font(13.0));
    let recents: Vec<(String, String)> = app.app_state.workspaces.iter().map(|w| (w.name.clone(), w.root_dir.clone())).collect();
    let mut actions = Vec::new();
    let response = widgets::dropdown(ui, "collection-menu", label.into(), 230.0, |ui| {
        if let Some(root) = &root {
            ui.label(widgets::faint(ui, root).size(11.0));
            ui.add_space(2.0);
            if widgets::menu_item(ui, icon::SLIDERS_HORIZONTAL, "Collection settings", false) {
                actions.push(Action::Show(ModalKind::Collection));
            }
            if widgets::menu_item(ui, icon::ARROW_CLOCKWISE, "Reload from disk", false) {
                actions.push(Action::Refresh);
            }
            if widgets::menu_item(ui, icon::UPLOAD_SIMPLE, "Export to Postman…", false) {
                actions.push(Action::ExportPostman);
            }
            ui.separator();
        }
        if widgets::menu_item(ui, icon::FOLDER_OPEN, "Open folder…", false) {
            actions.push(Action::OpenCollectionDialog);
        }
        if widgets::menu_item(ui, icon::FOLDER_PLUS, "New collection…", false) {
            actions.push(Action::NewCollection);
        }
        if widgets::menu_item(ui, icon::DOWNLOAD_SIMPLE, "Import from Postman…", false) {
            actions.push(Action::ImportPostman);
        }
        let others: Vec<_> = recents.iter().filter(|(_, dir)| Some(dir) != root.as_ref()).take(8).collect();
        if !others.is_empty() {
            ui.separator();
            widgets::caption(ui, "Recent");
            for (name, dir) in others {
                let r = ui
                    .add(egui::Button::new(RichText::new(format!("{}  {}", icon::CLOCK_COUNTER_CLOCKWISE, name))).frame_when_inactive(false).min_size(vec2(ui.available_width(), 26.0)))
                    .on_hover_text(dir);
                if r.clicked() {
                    actions.push(Action::LoadWorkspace(dir.into()));
                }
            }
        }
        if root.is_some() {
            ui.separator();
            if widgets::menu_item(ui, icon::SIGN_OUT, "Close collection", false) {
                actions.push(Action::CloseWorkspace);
            }
        }
    });
    let _ = response;
    let _ = p;
    app.actions.extend(actions);
}

fn search_box(app: &mut App, ui: &mut Ui, p: &Palette, width: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::Text);
    let hovered = response.hovered();
    ui.painter().rect(
        rect,
        CornerRadius::same(7),
        if hovered { p.raised } else { p.bg },
        Stroke::new(1.0, if hovered { p.border_strong } else { p.border }),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(Pos2::new(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, icon::MAGNIFYING_GLASS, theme::ui_font(14.0), p.text_faint);
    ui.painter().text(Pos2::new(rect.left() + 32.0, rect.center().y), Align2::LEFT_CENTER, "Search requests and commands", theme::ui_font(12.5), p.text_faint);
    let key = widgets::shortcut("Ctrl+K");
    let g = ui.painter().layout_no_wrap(key, theme::medium_font(10.5), p.text_dim);
    let key_rect = Rect::from_min_size(Pos2::new(rect.right() - g.size().x - 18.0, rect.center().y - 9.0), vec2(g.size().x + 10.0, 18.0));
    ui.painter().rect(key_rect, CornerRadius::same(4), p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    ui.painter().galley(key_rect.center() - g.size() / 2.0, g, p.text_dim);
    if response.clicked() {
        app.actions.push(Action::TogglePalette);
    }
}

fn environment_menu(app: &mut App, ui: &mut Ui, p: &Palette) {
    let Some(ws) = app.ws.as_ref() else { return };
    let names: Vec<String> = ws.environments.iter().map(|e| e.name.clone()).collect();
    let active = ws.active_env.clone();
    let label = if active.is_empty() {
        RichText::new(format!("{}  No environment", icon::GLOBE_SIMPLE)).color(p.text_dim)
    } else {
        RichText::new(format!("{}  {}", icon::GLOBE_SIMPLE, active)).font(theme::medium_font(13.0))
    };
    let mut actions = Vec::new();
    let response = widgets::dropdown(ui, "env-menu", label.into(), 190.0, |ui| {
        widgets::caption(ui, "Environment");
        if widgets::choice(ui, active.is_empty(), "No environment") {
            actions.push(Action::SetEnv(String::new()));
        }
        for name in &names {
            if widgets::choice(ui, *name == active, name.as_str()) {
                actions.push(Action::SetEnv(name.clone()));
            }
        }
        ui.separator();
        if widgets::menu_item(ui, icon::LOCK_SIMPLE, "Security…", false) {
            actions.push(Action::Show(ModalKind::Security));
        }
        if widgets::menu_item(ui, icon::PENCIL_SIMPLE, "Manage environments…", false) {
            actions.push(Action::Show(ModalKind::Environments));
        }
        if widgets::menu_item(ui, icon::BRACKETS_CURLY, "Session variables…", false) {
            actions.push(Action::Show(ModalKind::Session));
        }
    });
    let _ = response;
    app.actions.extend(actions);
}

fn right_controls(app: &mut App, ui: &mut Ui, p: &Palette) {
    if widgets::icon_button_sized(ui, icon::GEAR_SIX, "Settings", 30.0, false).clicked() {
        app.actions.push(Action::Show(ModalKind::Settings));
    }
    let theme_icon = match app.prefs.theme {
        ThemeChoice::System => icon::CIRCLE_HALF,
        ThemeChoice::Light => icon::SUN,
        ThemeChoice::Dark => icon::MOON,
    };
    let next = app.prefs.theme.next();
    if widgets::icon_button_sized(ui, theme_icon, &format!("Theme: {} (click for {})", app.prefs.theme.label(), next.label()), 30.0, false).clicked() {
        app.prefs.theme = next;
        next.apply(ui.ctx());
    }
    if !app.settings().validate_tls {
        let r = widgets::icon_button_sized(ui, icon::SHIELD_WARNING, "TLS verification is off: certificates aren't checked. Click to change.", 30.0, false);
        ui.painter().circle_filled(r.rect.right_top() + egui::vec2(-7.0, 7.0), 3.5, p.amber);
        if r.clicked() {
            app.actions.push(Action::Show(ModalKind::Settings));
        }
    }
    if app.ws.is_some() {
        if widgets::icon_button_sized(ui, icon::LOCK_SIMPLE, "Security", 30.0, false).clicked() {
            app.actions.push(Action::Show(ModalKind::Security));
        }
        let (glyph, tip) = match app.prefs.split {
            Split::Columns => (icon::SQUARE_SPLIT_HORIZONTAL, "Response beside the request (click to stack)"),
            Split::Rows => (icon::SQUARE_SPLIT_VERTICAL, "Response below the request (click to put beside)"),
        };
        if widgets::icon_button_sized(ui, glyph, tip, 30.0, false).clicked() {
            app.prefs.split = match app.prefs.split {
                Split::Columns => Split::Rows,
                Split::Rows => Split::Columns,
            };
        }
        if widgets::icon_button_sized(ui, icon::COOKIE, "Cookies", 30.0, false).clicked() {
            app.actions.push(Action::Show(ModalKind::Cookies));
        }
    }
}
