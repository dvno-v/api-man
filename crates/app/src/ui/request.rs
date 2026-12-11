//! The request editor: name and breadcrumb, the URL bar, and the tabs for
//! params, headers, body, auth, scripts, tests, and docs. The response sits
//! beside or below it.

use egui::{Align, Align2, CornerRadius, Id, Layout, Pos2, Rect, RichText, Sense, Stroke, TextEdit, Ui, vec2};

use apiman_core::http::build;
use apiman_core::{codegen, template, AuthType, BodyType, HttpMethod, KeyValue, RequestNode};

use crate::app::{Action, App, ModalKind, ReqTab, Split};
use crate::code_editor::{self, EditorOptions, Lang};
use crate::theme::{self, Palette};
use crate::ui::{auth, kv, response};
use crate::widgets::{self, icon, Kind, VarLookup};

pub fn url_id(request_id: &str) -> Id {
    Id::unique(("url", request_id))
}

/// The request's name field, in the header.
pub fn name_id(request_id: &str) -> Id {
    Id::unique(("name", request_id))
}

/// The key/value table on one of a request's tabs; its cells are
/// `.with(("k", row))` and `.with(("v", row))`.
pub fn kv_id(request_id: &str, tab: ReqTab) -> Id {
    Id::unique(("kv", request_id, tab_key(tab)))
}

pub fn show(app: &mut App, ui: &mut Ui, id: &str) {
    let p = Palette::of(ui.ctx());
    let split = app.prefs.split;
    let Some(ws) = app.ws.as_ref() else { return };
    if !ws.drafts.contains_key(id) {
        return;
    }
    let lookup = ws.var_lookup();

    egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 18, top: 14, bottom: 0 }).show(ui, |ui| {
        header(app, ui, id, &p);
        ui.add_space(10.0);
        url_bar(app, ui, id, &lookup, &p);
        file_gone(app, ui, id, &p);
        unreadable(app, ui, id, &p);
        missing_vars(app, ui, id, &lookup, &p);
    });
    ui.add_space(6.0);

    let full = ui.available_rect_before_wrap();
    match split {
        Split::Columns => {
            egui::Panel::right("response-right")
                .resizable(true)
                .default_size((full.width() * 0.5).max(360.0))
                .size_range(320.0..=(full.width() - 360.0).max(330.0))
                .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 14, right: 18, top: 0, bottom: 10 }))
                .show(ui, |ui| response::show(app, ui, id));
        }
        Split::Rows => {
            egui::Panel::bottom("response-bottom")
                .resizable(true)
                .default_size((full.height() * 0.5).max(240.0))
                .size_range(160.0..=(full.height() - 140.0).max(170.0))
                .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 18, right: 18, top: 10, bottom: 10 }))
                .show(ui, |ui| response::show(app, ui, id));
        }
    }
    let right_margin = if split == Split::Columns { 10 } else { 18 };
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 18, right: right_margin, top: 0, bottom: 10 }))
        .show(ui, |ui| tabs(app, ui, id, &lookup));
    if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))))
        && let Some(ws) = &mut app.ws
        && ws.is_dirty(id)
    {
        ws.protect_draft(id);
    }
}

fn header(app: &mut App, ui: &mut Ui, id: &str, p: &Palette) {
    let App { ws, actions, .. } = app;
    let Some(ws) = ws.as_mut() else { return };
    let dirty = ws.is_dirty(id);
    let saved_name = ws.saved.get(id).map(|s| s.name.clone());
    let mut crumbs: Vec<String> = vec![ws.collection.name.clone()];
    crumbs.extend(ws.collection.ancestors(id).iter().map(|f| f.name.clone()));
    let Some(draft) = ws.drafts.get_mut(id) else { return };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for crumb in &crumbs {
            ui.label(RichText::new(crumb).size(12.5).color(p.text_faint));
            ui.label(RichText::new(icon::CARET_RIGHT).size(10.0).color(p.text_faint));
        }
        let name_id = name_id(id);
        let focused = ui.memory(|m| m.has_focus(name_id));
        let width = ui.painter().layout_no_wrap(draft.name.clone(), theme::semibold_font(15.0), p.text).size().x + 24.0;
        let response = ui.add(
            TextEdit::singleline(&mut draft.name)
                .id(name_id)
                .font(theme::semibold_font(15.0))
                .frame(
                    egui::Frame::new()
                        .stroke(if focused { Stroke::new(1.0, p.focus) } else { Stroke::NONE })
                        .corner_radius(5)
                        .inner_margin(egui::Margin::symmetric(5, 3)),
                )
                .desired_width(width.clamp(80.0, 420.0)),
        );
        let response = response.on_hover_text("Rename: press Enter to rename the file");
        if response.hovered() && !focused {
            ui.painter().rect_stroke(response.rect, CornerRadius::same(5), Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        }
        // Enter renames the file now, leaving other unsaved edits unsaved.
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let name = draft.name.trim().to_string();
            if !name.is_empty() && saved_name.as_deref() != Some(name.as_str()) {
                actions.push(Action::RenameRequest(id.to_string(), name));
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_enabled_ui(dirty, |ui| {
                let save = widgets::button(ui, Some(icon::FLOPPY_DISK), "Save", Kind::Ghost).on_hover_text(widgets::shortcut("Ctrl+S"));
                if save.clicked() {
                    actions.push(Action::Save(id.to_string()));
                }
            });
            if dirty && widgets::button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Revert", Kind::Subtle).clicked() {
                actions.push(Action::Revert(id.to_string()));
            }
            if widgets::button(ui, Some(icon::CODE), "Code", Kind::Subtle).on_hover_text(widgets::shortcut("Generate a snippet (Ctrl+Shift+C)")).clicked() {
                actions.push(Action::Show(ModalKind::Snippet));
            }
            if dirty {
                ui.label(RichText::new("Unsaved").size(11.5).color(p.text_faint));
            }
        });
    });
}

/// Splits `?a=1&b=2` off a URL into rows, decoding as it goes.
pub fn split_query(url: &str) -> Option<(String, Vec<KeyValue>)> {
    let q = url.find('?')?;
    let (base, rest) = url.split_at(q);
    let rest = &rest[1..];
    let (query, fragment) = match rest.find('#') {
        Some(h) => (&rest[..h], &rest[h..]),
        None => (rest, ""),
    };
    Some((format!("{base}{fragment}"), apiman_core::http::build::query_rows(query)))
}

fn url_bar(app: &mut App, ui: &mut Ui, id: &str, lookup: &VarLookup, p: &Palette) {
    let App { ws, actions, .. } = app;
    let Some(ws) = ws.as_mut() else { return };
    // A URL that lost focus to a click last frame: move its query into
    // Params now, whichever request is on screen.
    if let Some(pending) = ws.ui.move_query.take()
        && let Some(draft) = ws.drafts.get_mut(&pending) {
        let before = draft.params.len();
        move_query_to_params(draft);
        let after = draft.params.len();
        // If the click that took focus from the URL went to the Params
        // table's blank row, the rows just added pushed it down: follow
        // it, or the typing would land in one of the new rows.
        if pending == id && after != before {
            let table = kv_id(id, ReqTab::Params);
            ui.memory_mut(|m| {
                for cell in ["k", "v"] {
                    if m.has_focus(table.with((cell, before))) {
                        m.request_focus(table.with((cell, after)));
                    }
                }
            });
        }
    }
    // A pasted command must never enter the text widget's undo buffer.
    if ui.memory(|m| m.has_focus(url_id(id))) {
        ui.input_mut(|input| {
            input.events.retain(|event| {
                if let egui::Event::Paste(command) = event && codegen::looks_like_curl(command) {
                    actions.push(Action::ImportCurl(id.to_owned(), command.clone()));
                    return false;
                }
                true
            });
        });
    }
    let sending = ws.sending.contains_key(id);
    let focus_url = ws.ui.focus_url.as_deref() == Some(id);
    if focus_url {
        ws.ui.focus_url = None;
    }
    let Some(draft) = ws.drafts.get_mut(id) else { return };

    let height = 38.0;
    let send_w = 96.0;
    let width = ui.available_width();
    let bar_w = width - send_w - 8.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (bar, _) = ui.allocate_exact_size(vec2(bar_w, height), Sense::hover());
        let url_focused = ui.memory(|m| m.has_focus(url_id(id)));
        ui.painter().rect(
            bar,
            CornerRadius::same(8),
            p.raised,
            Stroke::new(1.0, if url_focused { p.focus } else { p.border_strong }),
            egui::StrokeKind::Inside,
        );

        // Method picker
        let method_rect = Rect::from_min_size(bar.min, vec2(104.0, height));
        let method_response = ui.interact(method_rect, Id::unique(("method", id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let method_name = format!("Method {}", draft.method.as_str());
        method_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &method_name));
        if method_response.hovered() {
            ui.painter().rect_filled(method_rect.shrink(3.0), CornerRadius::same(6), p.hover);
        }
        let color = p.method(draft.method);
        ui.painter().text(Pos2::new(method_rect.left() + 14.0, bar.center().y), Align2::LEFT_CENTER, draft.method.as_str(), theme::semibold_font(13.0), color);
        ui.painter().text(Pos2::new(method_rect.right() - 14.0, bar.center().y), Align2::CENTER_CENTER, icon::CARET_DOWN, theme::ui_font(11.0), p.text_faint);
        ui.painter().vline(method_rect.right(), bar.y_range().shrink(8.0), Stroke::new(1.0, p.border));
        egui::Popup::menu(&method_response).width(150.0).show(|ui| {
            for method in HttpMethod::ALL {
                let selected = method == draft.method;
                let text = RichText::new(method.as_str()).font(theme::semibold_font(12.5)).color(p.method(method));
                if widgets::choice(ui, selected, text) {
                    draft.method = method;
                }
            }
        });

        // URL
        let url_rect = Rect::from_min_max(Pos2::new(method_rect.right() + 10.0, bar.top()), Pos2::new(bar.right() - 8.0, bar.bottom()));
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = widgets::highlight_vars(buf.as_str(), lookup, p, theme::ui_font(13.5), p.text);
            job.wrap.max_width = wrap;
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let before = draft.url.clone();
        let output = ui
            .scope_builder(egui::UiBuilder::new().max_rect(url_rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                TextEdit::singleline(&mut draft.url)
                    .id(url_id(id))
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 9)))
                    .desired_width(url_rect.width())
                    .font(theme::ui_font(13.5))
                    .hint_text(RichText::new("Enter a URL, or paste a cURL command").color(p.text_faint))
                    .layouter(&mut layouter)
                    .show(ui)
            })
            .inner;
        let response = &output.response.response;
        if focus_url {
            response.request_focus();
        }
        if response.hovered() {
            widgets::var_hover_card(ui, response, output.galley_pos, &output.galley, &draft.url, lookup);
        }
        if response.changed() && codegen::looks_like_curl(&draft.url) {
            let command = std::mem::replace(&mut draft.url, before);
            actions.push(Action::ImportCurl(id.to_string(), command));
        }
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let pasted = response.changed() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))));
        if enter || pasted {
            move_query_to_params(draft);
        } else if response.lost_focus() {
            // Not now: the press that took focus is still landing, and new
            // rows would shift the Params table under the pointer.
            ws.ui.move_query = Some(id.to_string());
        }
        if enter && !sending {
            actions.push(Action::Send(id.to_string()));
        }

        // Send / Cancel
        if sending {
            if widgets::button_sized(ui, Some(icon::STOP), "Cancel", Kind::Danger, height).clicked() {
                actions.push(Action::Cancel(id.to_string()));
            }
        } else {
            let send = ui.scope(|ui| {
                ui.set_min_width(send_w);
                widgets::button_sized(ui, Some(icon::PAPER_PLANE_RIGHT), "Send", Kind::Primary, height)
            });
            let send = send.inner.on_hover_text(widgets::shortcut("Ctrl+Enter"));
            if send.clicked() {
                move_query_to_params(draft);
                actions.push(Action::Send(id.to_string()));
            }
        }
    });
}

/// Moves a query string typed into the URL into the Params table, so each
/// parameter can be toggled and edited on its own.
fn move_query_to_params(draft: &mut RequestNode) {
    let Some((base, rows)) = split_query(&draft.url) else { return };
    draft.url = base;
    // A key already in the table takes the new value. Each existing row
    // matches once, and rows added here never match, so a repeated key
    // (tag=a&tag=b) stays repeated.
    let existing = draft.params.len();
    let mut matched = vec![false; existing];
    for row in rows {
        let hit = (0..existing).find(|&i| !matched[i] && draft.params[i].enabled && draft.params[i].name == row.name);
        match hit {
            Some(i) => {
                matched[i] = true;
                draft.params[i].value = row.value;
            }
            None => draft.params.push(row),
        }
    }
}

/// Every `{{name}}` the request uses, wherever it appears.
fn referenced(request: &RequestNode) -> Vec<String> {
    let mut texts: Vec<&str> = vec![&request.url];
    for row in request.params.iter().chain(&request.headers).filter(|r| r.enabled) {
        texts.push(&row.name);
        texts.push(&row.value);
    }
    if request.body.kind != BodyType::None {
        if request.body.text.len() < 200_000 {
            texts.push(&request.body.text);
        }
        texts.push(&request.body.variables);
        for row in request.body.fields.iter().filter(|r| r.enabled) {
            texts.push(&row.value);
        }
    }
    let a = &request.auth;
    match a.kind {
        AuthType::Bearer => texts.push(&a.token),
        AuthType::Basic => texts.extend([a.username.as_str(), a.password.as_str()]),
        AuthType::ApiKey => texts.extend([a.key.as_str(), a.value.as_str()]),
        _ => {}
    }
    let mut names = Vec::new();
    for text in texts {
        for name in template::referenced_names(text) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// For a request whose file couldn't be read: it can't be saved over.
fn unreadable(app: &mut App, ui: &mut Ui, id: &str, p: &Palette) {
    let Some(err) = app.ws.as_ref().and_then(|ws| ws.drafts.get(id)).and_then(|d| d.unreadable.clone()) else { return };
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(p.rose_soft)
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(icon::WARNING).color(p.rose));
                ui.label(
                    RichText::new(format!(
                        "api-man couldn't read this file, so it won't save over it: {err}. Fix it in a text editor (a merge conflict?); it reloads by itself."
                    ))
                    .color(p.text)
                    .size(12.5),
                );
            });
        });
}

/// For an unsaved request whose file was deleted or moved outside the app.
fn file_gone(app: &mut App, ui: &mut Ui, id: &str, p: &Palette) {
    let Some(ws) = app.ws.as_ref() else { return };
    if ws.collection.find_request(id).is_some() {
        return;
    }
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(p.amber_soft)
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).color(p.amber));
                ui.label(RichText::new("This request's file was deleted or moved outside api-man. Your unsaved edits are kept here.").color(p.text).size(12.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.link(RichText::new("Close and discard").size(12.5)).clicked() {
                        app.actions.push(Action::CloseTabNow(id.to_string()));
                    }
                    if ui.link(RichText::new("Save to write it back").size(12.5)).clicked() {
                        app.actions.push(Action::Save(id.to_string()));
                    }
                });
            });
        });
}

fn missing_vars(app: &mut App, ui: &mut Ui, id: &str, lookup: &VarLookup, p: &Palette) {
    let Some(ws) = app.ws.as_ref() else { return };
    let Some(draft) = ws.drafts.get(id) else { return };
    let missing: Vec<String> = referenced(draft).into_iter().filter(|n| lookup.state(n) == widgets::VarState::Missing).collect();
    if missing.is_empty() {
        return;
    }
    let env = ws.active_env.clone();
    ui.add_space(8.0);
    egui::Frame::new()
        .fill(p.amber_soft)
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).color(p.amber));
                let names = missing.iter().map(|n| format!("{{{{{n}}}}}")).collect::<Vec<_>>().join(", ");
                let where_ = if env.is_empty() { "No environment is selected".to_string() } else { format!("Not defined in \u{201c}{env}\u{201d}") };
                ui.label(RichText::new(format!("{where_}: ")).color(p.text).size(12.5));
                ui.label(RichText::new(names).font(theme::mono(12.0)).color(p.amber));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.link(RichText::new("Manage environments").size(12.5)).clicked() {
                        app.actions.push(Action::Show(ModalKind::Environments));
                    }
                });
            });
        });
}

fn tabs(app: &mut App, ui: &mut Ui, id: &str, lookup: &VarLookup) {
    let App { ws, actions, .. } = app;
    let Some(ws) = ws.as_mut() else { return };
    let mut tab = ws.ui.req_tab.get(id).copied().unwrap_or_default();
    let inherited = {
        let Some(draft) = ws.drafts.get(id) else { return };
        let ancestors = ws.collection.ancestors(id);
        build::auth_source(draft, &ancestors).map(|source| {
            let effective = build::effective_auth(draft, &ancestors, &ws.collection);
            format!("{source} ({})", effective.kind.label())
        })
    };
    let root = ws.collection.root_dir.clone();
    let Some(draft) = ws.drafts.get_mut(id) else { return };

    let enabled = |rows: &[KeyValue]| rows.iter().filter(|r| r.enabled && !r.name.is_empty()).count();
    let scripts = usize::from(!draft.scripts.pre.trim().is_empty()) + usize::from(!draft.scripts.post.trim().is_empty());
    let body_count = usize::from(draft.body.kind != BodyType::None);
    let auth_count = usize::from(!matches!(draft.auth.kind, AuthType::None | AuthType::Inherit));
    let kv_id = kv_id(id, tab);
    let tabs = [
        (ReqTab::Params, None, "Params", enabled(&draft.params)),
        (ReqTab::Headers, None, "Headers", enabled(&draft.headers)),
        (ReqTab::Body, None, "Body", body_count),
        (ReqTab::Auth, None, "Auth", auth_count),
        (ReqTab::Scripts, None, "Scripts", scripts),
        (ReqTab::Tests, None, "Tests", draft.asserts.len()),
        (ReqTab::Docs, None, "Docs", usize::from(!draft.docs.trim().is_empty())),
    ];
    widgets::tab_bar(ui, &mut tab, &tabs);
    ws.ui.req_tab.insert(id.to_string(), tab);
    ui.add_space(12.0);

    match tab {
        ReqTab::Params => scroll(ui, "params", |ui| {
            let mut opts = kv::KvOptions::new(kv_id);
            opts.key_hint = "Add a query parameter";
            opts.vars = Some(lookup);
            kv::editor(ui, &mut draft.params, opts);
            ui.add_space(8.0);
            widgets::hint(ui, "Enabled parameters are added to the URL's query string. A query typed into the URL moves here when you leave the field.");
        }),
        ReqTab::Headers => scroll(ui, "headers", |ui| {
            let mut opts = kv::KvOptions::new(kv_id);
            opts.key_hint = "Add a header";
            opts.vars = Some(lookup);
            kv::editor(ui, &mut draft.headers, opts);
            ui.add_space(8.0);
            auto_headers(ui, draft);
        }),
        ReqTab::Body => body(ui, id, draft, kv_id, lookup, &root, actions),
        ReqTab::Auth => scroll(ui, "auth", |ui| {
            auth::editor(ui, Id::unique(("auth", id)), &mut draft.auth, true, inherited.clone(), Some(lookup));
        }),
        ReqTab::Scripts => scripts_tab(ui, id, draft),
        ReqTab::Tests => {
            widgets::hint(ui, "One JavaScript expression per line; each must be truthy. res is the response: res.code === 200, res.json().id > 0, res.headers.get(\"Content-Type\").includes(\"json\"). Use pm.test() in the post-response script for anything longer.");
            ui.add_space(8.0);
            let mut text = draft.asserts.join("\n");
            let r = code_editor::show(
                ui,
                ("asserts", id),
                &mut text,
                EditorOptions { lang: Lang::JavaScript, hint: "res.code === 200", ..Default::default() },
            );
            if r.changed() {
                draft.asserts = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
            }
        }
        ReqTab::Docs => {
            widgets::hint(ui, "Markdown notes, saved with the request and exported to Postman as its description.");
            ui.add_space(8.0);
            code_editor::show(ui, ("docs", id), &mut draft.docs, EditorOptions { line_numbers: false, hint: "What this request is for, what it needs, what it returns…", ..Default::default() });
        }
    }
}

fn tab_key(tab: ReqTab) -> &'static str {
    match tab {
        ReqTab::Params => "params",
        ReqTab::Headers => "headers",
        ReqTab::Body => "body",
        _ => "other",
    }
}

fn scroll(ui: &mut Ui, salt: &str, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width() - 2.0);
        add(ui);
        ui.add_space(12.0);
    });
}

/// Lists the headers that get added without being in the table.
fn auto_headers(ui: &mut Ui, draft: &RequestNode) {
    let p = Palette::of(ui.ctx());
    let has = |name: &str| draft.headers.iter().any(|h| h.enabled && h.name.eq_ignore_ascii_case(name));
    let mut auto: Vec<(String, String)> = Vec::new();
    if !has("user-agent") {
        auto.push(("User-Agent".into(), build::USER_AGENT.into()));
    }
    if !has("accept") {
        auto.push(("Accept".into(), "*/*".into()));
    }
    if !has("content-type") {
        let ct = match draft.body.kind {
            BodyType::Json | BodyType::GraphQl => Some("application/json"),
            BodyType::Xml => Some("application/xml"),
            BodyType::Text => Some("text/plain"),
            BodyType::UrlEncoded => Some("application/x-www-form-urlencoded"),
            BodyType::Form => Some("multipart/form-data; boundary=…"),
            BodyType::Binary => Some("from the file type"),
            BodyType::None => None,
        };
        if let Some(ct) = ct {
            auto.push(("Content-Type".into(), ct.into()));
        }
    }
    match draft.auth.kind {
        AuthType::Bearer | AuthType::Basic if !has("authorization") => auto.push(("Authorization".into(), "from the Auth tab".into())),
        AuthType::Inherit if !has("authorization") => auto.push(("Authorization".into(), "inherited, if the folder or collection sets auth".into())),
        _ => {}
    }
    if auto.is_empty() {
        return;
    }
    widgets::caption(ui, "Added automatically");
    ui.add_space(2.0);
    for (name, value) in auto {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.label(RichText::new(name).font(theme::mono(12.0)).color(p.text_dim));
            ui.label(RichText::new(value).size(12.0).color(p.text_faint));
        });
    }
    ui.add_space(2.0);
    widgets::hint(ui, "Set the same header above to override one. Collection headers apply too.");
}

fn body(ui: &mut Ui, id: &str, draft: &mut RequestNode, kv_id: Id, lookup: &VarLookup, root: &std::path::Path, actions: &mut Vec<Action>) {
    let p = Palette::of(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for kind in BodyType::ALL {
            if auth::segment(ui, draft.body.kind == kind, kind.label()).clicked() && draft.body.kind != kind {
                draft.body.kind = kind;
            }
        }
        if matches!(draft.body.kind, BodyType::Json) {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button_sized(ui, Some(icon::MAGIC_WAND), "Beautify", Kind::Subtle, 26.0).clicked() {
                    match beautify_json(&draft.body.text) {
                        Some(pretty) => draft.body.text = pretty,
                        None => actions.push(Action::Toast(crate::app::ToastKind::Error, "The body is not valid JSON".into())),
                    }
                }
            });
        }
    });
    ui.add_space(10.0);
    match draft.body.kind {
        BodyType::None => widgets::empty_state(ui, icon::PROHIBIT, "This request has no body", "Pick a type above to add one."),
        BodyType::Json | BodyType::Text | BodyType::Xml => {
            let lang = match draft.body.kind {
                BodyType::Json => Lang::Json,
                BodyType::Xml => Lang::Xml,
                _ => Lang::Plain,
            };
            let highlight = draft.body.text.len() < 300_000;
            code_editor::show(ui, ("body", id), &mut draft.body.text, EditorOptions { lang, highlight, hint: if lang == Lang::Json { "{\n  \"name\": \"{{user}}\"\n}" } else { "" }, ..Default::default() });
        }
        BodyType::Form | BodyType::UrlEncoded => scroll(ui, "form", |ui| {
            let mut opts = kv::KvOptions::new(kv_id);
            opts.key_hint = "Add a field";
            opts.files = draft.body.kind == BodyType::Form;
            opts.vars = Some(lookup);
            opts.root = Some(root);
            kv::editor(ui, &mut draft.body.fields, opts);
            if draft.body.kind == BodyType::Form {
                ui.add_space(8.0);
                widgets::hint(ui, "Use the paperclip to send a file. Paths inside the collection folder are stored relative to it.");
            }
        }),
        BodyType::GraphQl => {
            let h = ui.available_height();
            widgets::caption(ui, "Query");
            code_editor::show(ui, ("gql", id), &mut draft.body.text, EditorOptions { lang: Lang::JavaScript, height: Some((h * 0.62 - 30.0).max(100.0)), hint: "query {\n  user(id: 1) { name }\n}", ..Default::default() });
            ui.add_space(8.0);
            widgets::caption(ui, "Variables");
            code_editor::show(ui, ("gqlv", id), &mut draft.body.variables, EditorOptions { lang: Lang::Json, hint: "{ \"id\": 1 }", ..Default::default() });
        }
        BodyType::Binary => {
            ui.horizontal(|ui| {
                if widgets::button(ui, Some(icon::FOLDER_OPEN), "Choose file…", Kind::Ghost).clicked()
                    && let Some(path) = rfd::FileDialog::new().set_directory(root).pick_file() {
                        crate::ui::kv::note_picked_file(ui.ctx(), &path);
                        let stored = path.strip_prefix(root).map(|r| r.to_string_lossy().into_owned()).unwrap_or_else(|_| path.to_string_lossy().into_owned());
                        draft.body.file = stored;
                    }
                if draft.body.file.is_empty() {
                    ui.label(RichText::new("No file chosen").color(p.text_faint));
                } else {
                    ui.label(RichText::new(&draft.body.file).font(theme::mono(12.5)));
                }
            });
            ui.add_space(8.0);
            widgets::hint(ui, "The file is sent as the raw request body. Content-Type is guessed from the extension unless you set it in Headers.");
        }
    }
}

/// Pretty-prints JSON, tolerating bare `{{var}}` placeholders by swapping
/// them for strings and back.
pub fn beautify_json(text: &str) -> Option<String> {
    let mut placeholders = Vec::new();
    let mut masked = String::new();
    let mut last = 0;
    for token in template::tokens(text) {
        masked.push_str(&text[last..token.range.start]);
        let before = text[..token.range.start].trim_end().chars().last();
        let quoted = before == Some('"');
        if quoted {
            masked.push_str(&text[token.range.clone()]);
        } else {
            let key = format!("\"__am_var_{}__\"", placeholders.len());
            masked.push_str(&key);
            placeholders.push((key, text[token.range.clone()].to_string()));
        }
        last = token.range.end;
    }
    masked.push_str(&text[last..]);
    let value: serde_json::Value = serde_json::from_str(&masked).ok()?;
    let mut pretty = serde_json::to_string_pretty(&value).ok()?;
    for (key, original) in placeholders {
        pretty = pretty.replacen(&key, &original, 1);
    }
    Some(pretty)
}

const SNIPPETS_PRE: &[(&str, &str)] = &[
    ("Set an environment variable", "pm.environment.set(\"name\", \"value\");\n"),
    ("Set a session variable", "pm.variables.set(\"name\", \"value\");\n"),
    ("Read a variable", "const value = pm.variables.get(\"name\");\n"),
    ("Add a header", "pm.request.headers.upsert({ key: \"X-Request-Id\", value: pm.variables.replaceIn(\"{{$guid}}\") });\n"),
    ("Timestamp", "pm.variables.set(\"now\", new Date().toISOString());\n"),
    ("Send a request", "pm.sendRequest(\"https://postman-echo.com/get\", (err, res) => {\n  console.log(err ? err : res.json());\n});\n"),
    ("Skip this request", "if (!pm.environment.get(\"token\")) {\n  pm.execution.skipRequest();\n}\n"),
];

const SNIPPETS_POST: &[(&str, &str)] = &[
    ("Status code is 200", "pm.test(\"Status code is 200\", () => {\n  pm.response.to.have.status(200);\n});\n"),
    ("Response time under 500 ms", "pm.test(\"Response time is under 500 ms\", () => {\n  pm.expect(pm.response.responseTime).to.be.below(500);\n});\n"),
    ("JSON value check", "pm.test(\"Has the expected id\", () => {\n  const json = pm.response.json();\n  pm.expect(json.id).to.eql(1);\n});\n"),
    ("Body contains text", "pm.test(\"Body mentions success\", () => {\n  pm.expect(pm.response.text()).to.include(\"success\");\n});\n"),
    ("Header is present", "pm.test(\"Content-Type is set\", () => {\n  pm.response.to.have.header(\"Content-Type\");\n});\n"),
    ("Save a token", "const json = pm.response.json();\npm.environment.set(\"token\", json.token);\n"),
    ("Chain to a request", "pm.execution.setNextRequest(\"Request name\");\n"),
    ("Log the response", "console.log(pm.response.json());\n"),
];

fn insert_snippet(code: &mut String, snippet: &str) {
    if !code.is_empty() && !code.ends_with('\n') {
        code.push('\n');
    }
    code.push_str(snippet);
}

fn scripts_tab(ui: &mut Ui, id: &str, draft: &mut RequestNode) {
    let p = Palette::of(ui.ctx());
    let which_id = Id::unique(("script-which", id));
    let mut post = ui.ctx().data(|d| d.get_temp::<bool>(which_id)).unwrap_or(!draft.scripts.post.is_empty() && draft.scripts.pre.is_empty());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let pre_label = if draft.scripts.pre.trim().is_empty() { "Pre-request".to_string() } else { "Pre-request  •".to_string() };
        let post_label = if draft.scripts.post.trim().is_empty() { "Post-response".to_string() } else { "Post-response  •".to_string() };
        if auth::segment(ui, !post, &pre_label).clicked() {
            post = false;
        }
        if auth::segment(ui, post, &post_label).clicked() {
            post = true;
        }
        ui.add_space(8.0);
        ui.label(RichText::new(if post { "Runs after the response arrives: tests, extracting values." } else { "Runs before the request is built: set variables, sign, add headers." }).size(12.0).color(p.text_faint));
    });
    let snippets = if post { SNIPPETS_POST } else { SNIPPETS_PRE };
    let wide = ui.available_width() > 620.0;
    if !wide {
        // No room for the side list: offer the snippets as a menu instead.
        ui.add_space(6.0);
        let code = if post { &mut draft.scripts.post } else { &mut draft.scripts.pre };
        widgets::dropdown(ui, ("snippet-menu", post), RichText::new(format!("{}  Insert a snippet", icon::MAGIC_WAND)).into(), 200.0, |ui| {
            for (label, snippet) in snippets {
                if widgets::choice(ui, false, *label) {
                    insert_snippet(code, snippet);
                }
            }
        });
    }
    ui.ctx().data_mut(|d| d.insert_temp(which_id, post));
    ui.add_space(10.0);

    let code = if post { &mut draft.scripts.post } else { &mut draft.scripts.pre };
    ui.horizontal_top(|ui| {
        let editor_w = if wide { ui.available_width() - 214.0 } else { ui.available_width() };
        let h = ui.available_height();
        ui.allocate_ui(vec2(editor_w, h), |ui| {
            let hint = if post { "pm.test(\"Status is 200\", () => pm.response.to.have.status(200));" } else { "pm.environment.set(\"ts\", Date.now());" };
            code_editor::show(ui, ("script", id, post), code, EditorOptions { lang: Lang::JavaScript, hint, ..Default::default() });
        });
        if wide {
            ui.allocate_ui(vec2(200.0, h), |ui| {
                ui.vertical(|ui| {
                    widgets::caption(ui, "Snippets");
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt(("snippets", post)).show(ui, |ui| {
                        for (label, snippet) in snippets {
                            let r = ui.add(
                                egui::Button::new(RichText::new(*label).size(12.5).color(p.accent))
                                    .frame_when_inactive(false)
                                    .min_size(vec2(196.0, 24.0)),
                            );
                            if r.on_hover_text(RichText::new(*snippet).font(theme::mono(11.5))).clicked() {
                                insert_snippet(code, snippet);
                            }
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new("Collection and folder scripts run first, outermost to innermost.").size(11.5).color(p.text_faint));
                    });
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_decodes_a_query() {
        let (base, rows) = split_query("https://x.dev/a?q=a+b&n=%7B1%7D&flag#top").unwrap();
        assert_eq!(base, "https://x.dev/a#top");
        assert_eq!(rows, vec![KeyValue::new("q", "a b"), KeyValue::new("n", "{1}"), KeyValue::new("flag", "")]);
        assert!(split_query("https://x.dev/a").is_none());
    }

    #[test]
    fn keeps_variables_in_a_query() {
        let (_, rows) = split_query("{{base}}/users?page={{page}}").unwrap();
        assert_eq!(rows, vec![KeyValue::new("page", "{{page}}")]);
    }

    #[test]
    fn beautify_tolerates_placeholders() {
        let pretty = beautify_json("{\"id\":{{id}},\"name\":\"{{name}}\"}").unwrap();
        assert_eq!(pretty, "{\n  \"id\": {{id}},\n  \"name\": \"{{name}}\"\n}");
        assert!(beautify_json("{nope").is_none());
    }

    #[test]
    fn a_repeated_query_key_stays_repeated() {
        let mut r = RequestNode::new("r", "/tmp/r.yaml".into());
        r.url = "https://x.dev/items?tag=a&tag=b&ids[]=1&ids[]=2".into();
        move_query_to_params(&mut r);
        let pairs: Vec<_> = r.params.iter().map(|p| (p.name.as_str(), p.value.as_str())).collect();
        assert_eq!(pairs, [("tag", "a"), ("tag", "b"), ("ids[]", "1"), ("ids[]", "2")]);

        // Against existing rows: each one matches once, the rest are added.
        r.url = "https://x.dev/items?tag=c&tag=d&tag=e".into();
        move_query_to_params(&mut r);
        let tags: Vec<_> = r.params.iter().filter(|p| p.name == "tag").map(|p| p.value.as_str()).collect();
        assert_eq!(tags, ["c", "d", "e"]);
    }

    #[test]
    fn moves_query_into_params_without_duplicates() {
        let mut r = RequestNode::new("r", "/tmp/r.yaml".into());
        r.url = "https://x.dev?a=1&b=2".into();
        r.params = vec![KeyValue::new("a", "0")];
        move_query_to_params(&mut r);
        assert_eq!(r.url, "https://x.dev");
        assert_eq!(r.params, vec![KeyValue::new("a", "1"), KeyValue::new("b", "2")]);
    }
}
