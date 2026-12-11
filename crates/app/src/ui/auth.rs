//! The auth form, shared by requests, folders, and the collection.

use egui::{Id, RichText, Ui};

use apiman_core::{ApiKeyPlacement, Auth, AuthType};

use crate::theme::{self, Palette};
use crate::widgets::{self, VarLookup};

const LABEL_W: f32 = 120.0;

fn describe(kind: AuthType) -> &'static str {
    match kind {
        AuthType::Inherit => "Use the auth of the enclosing folder or the collection.",
        AuthType::None => "Send no credentials.",
        AuthType::Bearer => "Sends Authorization: Bearer <token>.",
        AuthType::Basic => "Sends Authorization: Basic with the username and password, base64-encoded.",
        AuthType::ApiKey => "Sends a key/value pair as a header or a query parameter.",
    }
}

/// A labelled row in a form.
pub fn form_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let p = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(LABEL_W, 30.0), egui::Sense::hover());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, theme::medium_font(12.5), p.text_dim);
        add(ui);
    });
    ui.add_space(4.0);
}

/// The auth editor. `inherited` describes where an inherited auth comes from.
pub fn editor(ui: &mut Ui, id: Id, auth: &mut Auth, allow_inherit: bool, inherited: Option<String>, vars: Option<&VarLookup>) -> bool {
    let p = Palette::of(ui.ctx());
    let mut changed = false;
    let field_w = (ui.available_width() - LABEL_W - 16.0).clamp(200.0, 520.0);

    form_row(ui, "Type", |ui| {
        let kinds: Vec<AuthType> = [AuthType::Inherit, AuthType::None, AuthType::Bearer, AuthType::Basic, AuthType::ApiKey]
            .into_iter()
            .filter(|k| allow_inherit || *k != AuthType::Inherit)
            .collect();
        let current = auth.kind;
        widgets::dropdown(ui, id.with("type"), RichText::new(current.label()).into(), 220.0, |ui| {
            for kind in kinds {
                if widgets::choice(ui, kind == current, kind.label()) && kind != current {
                    auth.kind = kind;
                    if kind == AuthType::ApiKey && auth.placement.is_none() {
                        auth.placement = Some(ApiKeyPlacement::Header);
                    }
                    changed = true;
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(LABEL_W + 8.0);
        let note = match (auth.kind, &inherited) {
            (AuthType::Inherit, Some(source)) => format!("Uses the auth set on {source}."),
            (kind, _) => describe(kind).to_string(),
        };
        ui.label(RichText::new(note).size(12.0).color(p.text_faint));
    });
    ui.add_space(10.0);

    let mut field = |ui: &mut Ui, label: &str, key: &str, value: &mut String, hint: &str, password: bool| {
        form_row(ui, label, |ui| {
            let r = widgets::text_field_opts(ui, id.with(key), value, hint, field_w, password && apiman_core::credentials::literal(value), vars);
            if r.changed() {
                changed = true;
            }
        });
    };

    match auth.kind {
        AuthType::Bearer => field(ui, "Token", "token", &mut auth.token, "{{token}}", true),
        AuthType::Basic => {
            field(ui, "Username", "user", &mut auth.username, "username", false);
            field(ui, "Password", "pass", &mut auth.password, "password", true);
        }
        AuthType::ApiKey => {
            field(ui, "Key", "key", &mut auth.key, "X-API-Key", false);
            field(ui, "Value", "value", &mut auth.value, "{{api_key}}", true);
            form_row(ui, "Add to", |ui| {
                let placement = auth.placement.unwrap_or(ApiKeyPlacement::Header);
                for (option, label) in [(ApiKeyPlacement::Header, "Header"), (ApiKeyPlacement::Query, "Query params")] {
                    if segment(ui, placement == option, label).clicked() {
                        auth.placement = Some(option);
                        changed = true;
                    }
                }
            });
        }
        AuthType::None | AuthType::Inherit => {}
    }
    if matches!(auth.kind, AuthType::Bearer | AuthType::Basic | AuthType::ApiKey) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(LABEL_W + 8.0);
            ui.label(
                RichText::new(format!("{}  Tip: keep secrets in an environment variable marked secret, then use {{{{name}}}} here.", widgets::icon::LIGHTBULB))
                    .size(12.0)
                    .color(p.text_faint),
            );
        });
    }
    changed
}

/// A pill-shaped toggle in a segmented row.
pub fn segment(ui: &mut Ui, selected: bool, label: &str) -> egui::Response {
    let p = Palette::of(ui.ctx());
    let g = ui.painter().layout_no_wrap(label.to_string(), theme::medium_font(12.0), p.text);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(g.size().x + 20.0, 26.0), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));
    let hovered = response.hovered();
    let (fill, stroke, fg) = if selected {
        (p.accent_soft, egui::Stroke::new(1.0, p.accent.gamma_multiply(0.5)), p.accent)
    } else if hovered {
        (p.hover, egui::Stroke::new(1.0, p.border_strong), p.text)
    } else {
        (p.raised, egui::Stroke::new(1.0, p.border), p.text_dim)
    };
    ui.painter().rect(rect, egui::CornerRadius::same(13), fill, stroke, egui::StrokeKind::Inside);
    ui.painter().galley_with_override_text_color(rect.center() - g.size() / 2.0, g, fg);
    response
}
