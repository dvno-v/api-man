//! What shows when no collection is open: what the app is, how to start, and recent collections.

use egui::{Align, Align2, CornerRadius, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

use crate::app::{Action, App};
use crate::theme::{self, Palette};
use crate::widgets::{self, icon, Kind};

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    let width = 540.0f32.min(ui.available_width() - 40.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.14).max(30.0));
            let (rect, _) = ui.allocate_exact_size(vec2(60.0, 60.0), Sense::hover());
            ui.painter().rect_filled(rect, CornerRadius::same(16), p.accent);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::LIGHTNING, theme::semibold_font(30.0), p.on_accent);
            ui.add_space(18.0);
            ui.label(RichText::new("api-man").font(theme::semibold_font(26.0)));
            ui.add_space(6.0);
            ui.label(RichText::new("Postman-style API client. Collections are plain YAML files you can commit.").size(14.0).color(p.text_dim));
            ui.add_space(26.0);

            ui.allocate_ui_with_layout(vec2(width, 36.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let total = 168.0 + 150.0 + 178.0 + 16.0;
                ui.add_space(((width - total) / 2.0).max(0.0));
                if widgets::button_sized(ui, Some(icon::FOLDER_OPEN), "Open collection", Kind::Primary, 36.0).on_hover_text(widgets::shortcut("Ctrl+O")).clicked() {
                    app.actions.push(Action::OpenCollectionDialog);
                }
                if widgets::button_sized(ui, Some(icon::FOLDER_PLUS), "New collection", Kind::Ghost, 36.0).clicked() {
                    app.actions.push(Action::NewCollection);
                }
                if widgets::button_sized(ui, Some(icon::DOWNLOAD_SIMPLE), "Import Postman", Kind::Ghost, 36.0).clicked() {
                    app.actions.push(Action::ImportPostman);
                }
            });

            let recents: Vec<(String, String)> = app.app_state.workspaces.iter().map(|w| (w.name.clone(), w.root_dir.clone())).collect();
            if !recents.is_empty() {
                ui.add_space(36.0);
                ui.allocate_ui_with_layout(vec2(width, 20.0), Layout::left_to_right(Align::Center), |ui| {
                    widgets::caption(ui, "Recent");
                });
                ui.add_space(6.0);
                for (name, dir) in recents.iter().take(8) {
                    recent_row(app, ui, &p, width, name, dir);
                }
            }

            ui.add_space(36.0);
            ui.allocate_ui_with_layout(vec2(width, 120.0), Layout::top_down(Align::Min), |ui| {
                widgets::caption(ui, "How it works");
                ui.add_space(6.0);
                let point = |ui: &mut Ui, glyph: &str, text: &str| {
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(glyph).size(15.0).color(p.accent));
                        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(p.text_dim)).wrap());
                    });
                    ui.add_space(4.0);
                };
                point(ui, icon::FILE_TEXT, "Each request is one .yaml file; folders are folders. Diffs and code review just work.");
                point(ui, icon::LOCK_SIMPLE, "Secret environment values live in a git-ignored .local.yaml next to the shared file.");
                point(ui, icon::CODE, "Scripts use Postman's pm.* API, so existing collections and tests keep running.");
            });
            ui.add_space(30.0);
        });
    });
}

fn recent_row(app: &mut App, ui: &mut Ui, p: &Palette, width: f32, name: &str, dir: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    ui.painter().rect(rect, CornerRadius::same(9), if hovered { p.hover } else { p.raised }, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    ui.painter().text(Pos2::new(rect.left() + 16.0, rect.center().y), Align2::LEFT_CENTER, icon::FOLDER_SIMPLE, theme::ui_font(18.0), p.text_dim);
    ui.painter().text(Pos2::new(rect.left() + 44.0, rect.top() + 16.0), Align2::LEFT_CENTER, name, theme::medium_font(13.5), p.text);
    let clip = Rect::from_min_max(Pos2::new(rect.left() + 44.0, rect.top()), Pos2::new(rect.right() - 44.0, rect.bottom()));
    ui.painter().with_clip_rect(clip).text(Pos2::new(rect.left() + 44.0, rect.top() + 33.0), Align2::LEFT_CENTER, dir, theme::ui_font(11.5), p.text_faint);
    let x_rect = Rect::from_center_size(Pos2::new(rect.right() - 22.0, rect.center().y), vec2(24.0, 24.0));
    let mut forget = false;
    if hovered || ui.rect_contains_pointer(x_rect) {
        forget = ui.put(x_rect, |ui: &mut Ui| widgets::icon_button_sized(ui, icon::X, "Remove from recents", 24.0, false)).clicked();
    }
    if forget {
        app.actions.push(Action::ForgetWorkspace(dir.to_string()));
    } else if response.clicked() {
        app.actions.push(Action::LoadWorkspace(dir.into()));
    }
}
