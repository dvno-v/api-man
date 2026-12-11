//! api-man: a Postman-style API client whose collections are plain YAML files.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod body_view;
mod code_editor;
mod find;
mod fuzzy;
mod theme;
mod security;
mod ui;
mod widgets;

#[cfg(test)]
mod screenshots;
#[cfg(test)]
mod e2e;
#[cfg(test)]
mod interaction;

use app::{App, Prefs};

const PREFS_KEY: &str = "api-man-prefs";

struct ApiMan {
    app: App,
    title: String,
}

impl ApiMan {
    fn new(cc: &eframe::CreationContext<'_>) -> ApiMan {
        theme::install(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let prefs: Prefs = cc.storage.and_then(|s| eframe::get_value(s, PREFS_KEY)).unwrap_or_default();
        let app = App::new(cc.egui_ctx.clone(), prefs, apiman_core::state::AppState::default_path());
        ApiMan { app, title: String::new() }
    }
}

impl eframe::App for ApiMan {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Closing the window with unsaved edits asks first.
        if ui.ctx().input(|i| i.viewport().close_requested()) && !self.app.quit_confirmed {
            // Pending autosaves first: one that fails is something to ask about.
            self.app.flush_now();
            let names = self.app.dirty_names();
            if !names.is_empty() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.app.modal = Some(app::Modal::Quit { names });
            }
        }
        self.app.drain_messages();
        ui::draw(&mut self.app, ui);
        self.app.apply_actions();
        self.app.flush_debounced();

        let title = match &self.app.ws {
            Some(ws) => format!("{} — api-man", ws.collection.name),
            None => "api-man".to_string(),
        };
        if title != self.title {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.app.remember_tabs();
        eframe::set_value(storage, PREFS_KEY, &self.app.prefs);
    }

    fn on_exit(&mut self) {
        self.app.flush_now();
    }
}

/// The window and Dock icon, at 256 px: the most the Dock shows. Without
/// one, eframe shows egui's logo, even over an app bundle's own icon.
fn icon() -> Option<egui::IconData> {
    let image = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png).ok()?;
    let image = image.resize_exact(256, 256, image::imageops::FilterType::Triangle).into_rgba8();
    Some(egui::IconData { width: image.width(), height: image.height(), rgba: image.into_raw() })
}

fn main() -> eframe::Result {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("api-man")
        .with_app_id("api-man")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([900.0, 600.0]);
    if let Some(icon) = icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, persist_window: true, ..Default::default() };
    eframe::run_native("api-man", options, Box::new(|cc| Ok(Box::new(ApiMan::new(cc)))))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_loads() {
        let icon = super::icon().expect("the bundled icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
