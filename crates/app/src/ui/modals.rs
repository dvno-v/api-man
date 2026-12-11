//! Every dialog: prompts, confirmations, environments, collection and folder
//! settings, app settings, code snippets, cookies, session variables, run
//! setup, import reports, and the shortcut list.

use std::time::{Duration, Instant};

use egui::{Align, Context, CornerRadius, Id, Key, Layout, RichText, Stroke, Ui, vec2};

use apiman_core::codegen::{self, SnippetLang};
use apiman_core::http::build::{self, BuildOptions};
use apiman_core::{rows_to_map, KeyValue, RequestSettings};

use crate::app::{Action, App, MetaTab, Modal, PromptThen, Workspace};
use crate::code_editor::{self, EditorOptions, Lang};
use crate::theme::{self, Palette, ThemeChoice};
use crate::ui::{auth, kv, runner};
use crate::widgets::{self, icon, Kind};

const SAVE_DELAY: Duration = Duration::from_millis(600);

/// What a dialog asks for when it closes.
enum Outcome {
    Keep,
    Close,
    Prompt(PromptThen, String),
}

pub fn show(app: &mut App, ctx: &Context) {
    let Some(mut modal) = app.modal.take() else { return };
    let outcome = draw(app, ctx, &mut modal);
    match outcome {
        Outcome::Keep => {
            if app.modal.is_none() {
                app.modal = Some(modal);
            }
        }
        Outcome::Close => {}
        Outcome::Prompt(then, value) => app.confirm_prompt(then, value),
    }
}

/// A dialog with a title bar. Returns the body's result and whether it was dismissed.
fn dialog<R>(ctx: &Context, id: &str, title: &str, subtitle: &str, width: f32, body: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let p = Palette::of(ctx);
    let frame = egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(theme::R_LG + 1))
        .shadow(ctx.global_style().visuals.window_shadow)
        .inner_margin(egui::Margin::same(0));
    let backdrop = if p.dark { egui::Color32::from_black_alpha(140) } else { egui::Color32::from_black_alpha(70) };
    let mut close_clicked = false;
    let response = egui::Modal::new(Id::unique(("modal", id))).frame(frame).backdrop_color(backdrop).show(ctx, |ui| {
        ui.set_width(width);
        egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 14, top: 16, bottom: 12 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(title).font(theme::semibold_font(15.5)));
                    if !subtitle.is_empty() {
                        ui.add(egui::Label::new(RichText::new(subtitle).size(12.5).color(p.text_dim)).wrap());
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if widgets::icon_button_sized(ui, icon::X, "Close (Esc)", 28.0, false).clicked() {
                        close_clicked = true;
                    }
                });
            });
        });
        egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 22, top: 4, bottom: 20 }).show(ui, body).inner
    });
    let dismissed = close_clicked || response.should_close();
    (response.inner, dismissed)
}

#[derive(Clone, Copy)]
enum Choice {
    Save,
    Discard,
    Cancel,
}

/// Save / Discard / Cancel for unsaved requests. `None` while undecided;
/// closing the dialog counts as Cancel.
fn unsaved(ctx: &Context, id: &str, title: &str, names: &[String], save: &str, discard: &str) -> Option<Choice> {
    let subtitle = match names.len() {
        1 => format!("\u{201c}{}\u{201d} has unsaved edits.", names[0]),
        n => format!("{n} requests have unsaved edits: {}.", names.join(", ")),
    };
    let (choice, dismissed) = dialog(ctx, id, title, &subtitle, 460.0, |ui| {
        let mut choice = None;
        ui.add_space(14.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let save = widgets::button(ui, None, save, Kind::Primary).clicked();
            let discard = widgets::button(ui, None, discard, Kind::Danger).clicked();
            let cancel = widgets::button(ui, None, "Cancel", Kind::Ghost).clicked();
            // Enter clicks a focused button too: the button wins over
            // Enter's shortcut, so Enter on a focused Cancel cancels.
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            choice = if cancel {
                Some(Choice::Cancel)
            } else if discard {
                Some(Choice::Discard)
            } else if save || enter {
                Some(Choice::Save)
            } else {
                None
            };
        });
        choice
    });
    choice.or(dismissed.then_some(Choice::Cancel))
}

/// The Cancel / Confirm row at the bottom of a dialog. Callers check
/// Cancel before Confirm: Enter on a focused Cancel clicks it while also
/// being the dialog's shortcut to confirm.
fn buttons(ui: &mut Ui, confirm: &str, kind: Kind, enabled: bool) -> (bool, bool) {
    let mut ok = false;
    let mut cancel = false;
    ui.add_space(18.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            if widgets::button(ui, None, confirm, kind).clicked() {
                ok = true;
            }
        });
        if widgets::button(ui, None, "Cancel", Kind::Ghost).clicked() {
            cancel = true;
        }
    });
    (ok, cancel)
}

fn draw(app: &mut App, ctx: &Context, modal: &mut Modal) -> Outcome {
    match modal {
        Modal::Prompt { title, message, value, confirm, then } => {
            let (result, dismissed) = dialog(ctx, "prompt", title, message, 400.0, |ui| {
                let id = Id::unique("prompt-field");
                let first = !ui.ctx().data(|d| d.get_temp::<bool>(id.with("init")).unwrap_or(false));
                let response = widgets::text_field(ui, id, value, "", ui.available_width());
                if first {
                    response.request_focus();
                    if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
                        let len = value.chars().count();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(len))));
                        state.store(ui.ctx(), id);
                    }
                    ui.ctx().data_mut(|d| d.insert_temp(id.with("init"), true));
                }
                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let (ok, cancel) = buttons(ui, confirm, Kind::Primary, !value.trim().is_empty());
                (ok || enter, cancel)
            });
            let (ok, cancel) = result;
            if cancel || dismissed {
                ctx.data_mut(|d| d.remove::<bool>(Id::unique("prompt-field").with("init")));
                return Outcome::Close;
            }
            if ok && !value.trim().is_empty() {
                ctx.data_mut(|d| d.remove::<bool>(Id::unique("prompt-field").with("init")));
                return Outcome::Prompt(then.clone(), value.clone());
            }
            Outcome::Keep
        }

        Modal::Confirm { title, message, confirm, danger, then } => {
            let ((ok, cancel), dismissed) = dialog(ctx, "confirm", title, "", 420.0, |ui| {
                ui.add(egui::Label::new(RichText::new(message.as_str()).size(13.0)).wrap());
                let enter = !matches!(**then, Action::ConfirmedExecution(..)) && ui.input(|i| i.key_pressed(Key::Enter));
                let (ok, cancel) = buttons(ui, confirm, if *danger { Kind::DangerSolid } else { Kind::Primary }, true);
                (ok || enter, cancel)
            });
            if cancel || dismissed {
                return Outcome::Close;
            }
            if ok {
                app.act((**then).clone());
                return Outcome::Close;
            }
            Outcome::Keep
        }

        Modal::Environments { selected } => environments(app, ctx, selected),
        Modal::Collection { tab } => collection(app, ctx, tab),
        Modal::Folder { tab, draft, .. } => folder(app, ctx, tab, draft),
        Modal::Settings => settings(app, ctx),
        Modal::Security { origin, review } => security(app, ctx, origin, review),
        Modal::Snippet { request_id, lang } => snippet(app, ctx, request_id, lang),
        Modal::Cookies => cookies(app, ctx),
        Modal::Session { rows } => session(app, ctx, rows),
        Modal::RunSetup { target, label, count, iterations, delay, stop_on_failure } => {
            let subtitle = format!("{count} request{} in \u{201c}{label}\u{201d}, in sidebar order.", if *count == 1 { "" } else { "s" });
            let ((ok, cancel), dismissed) = dialog(ctx, "run-setup", "Run requests", &subtitle, 420.0, |ui| {
                auth::form_row(ui, "Iterations", |ui| {
                    widgets::text_field(ui, Id::unique("run-iterations"), iterations, "1", 90.0);
                });
                auth::form_row(ui, "Delay (ms)", |ui| {
                    widgets::text_field(ui, Id::unique("run-delay"), delay, "0", 90.0);
                });
                auth::form_row(ui, "Stop on failure", |ui| {
                    widgets::switch(ui, stop_on_failure);
                });
                ui.add_space(4.0);
                widgets::hint(ui, "Unsaved edits are used as they are. Scripts can change the order with pm.execution.setNextRequest().");
                let parsed = runner::parse_options(iterations, delay, *stop_on_failure);
                if let Err(e) = &parsed {
                    ui.add_space(6.0);
                    ui.label(RichText::new(e).size(12.5).color(Palette::of(ui.ctx()).rose));
                }
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                let (ok, cancel) = buttons(ui, &format!("{}  Run", icon::PLAY), Kind::Primary, parsed.is_ok());
                (if ok || enter { parsed.ok() } else { None }, cancel)
            });
            if cancel || dismissed {
                return Outcome::Close;
            }
            if let Some(options) = ok {
                app.act(Action::StartRun(target.clone(), options));
                return Outcome::Close;
            }
            Outcome::Keep
        }
        Modal::ImportReport { title, lines } => {
            let (ok, dismissed) = dialog(ctx, "import-report", title, "Some parts couldn't be carried over exactly:", 520.0, |ui| {
                let p = Palette::of(ui.ctx());
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for line in lines.iter() {
                        ui.horizontal_top(|ui| {
                            ui.label(RichText::new(icon::WARNING).color(p.amber));
                            ui.add(egui::Label::new(RichText::new(line).size(12.5)).wrap());
                        });
                    }
                });
                let (ok, _) = buttons(ui, "Got it", Kind::Primary, true);
                ok
            });
            if ok || dismissed { Outcome::Close } else { Outcome::Keep }
        }
        Modal::Quit { names } => match unsaved(ctx, "quit", "Save before quitting?", names, "Save all and quit", "Quit without saving") {
            Some(Choice::Save) => {
                app.act(Action::Quit { save: true });
                Outcome::Close
            }
            Some(Choice::Discard) => {
                app.act(Action::Quit { save: false });
                Outcome::Close
            }
            Some(Choice::Cancel) => Outcome::Close,
            None => Outcome::Keep,
        },

        Modal::Leave { names, then } => {
            let title = match **then {
                Action::CloseWorkspace => "Save before closing the collection?",
                _ => "Save before leaving this collection?",
            };
            match unsaved(ctx, "leave", title, names, "Save all and continue", "Discard changes") {
                Some(Choice::Save) => {
                    // If a save fails, the drafts stay dirty and this asks again.
                    app.act(Action::SaveAll);
                    app.act((**then).clone());
                    Outcome::Close
                }
                Some(Choice::Discard) => {
                    app.act(Action::DiscardAll);
                    app.act((**then).clone());
                    Outcome::Close
                }
                Some(Choice::Cancel) => Outcome::Close,
                None => Outcome::Keep,
            }
        }
        Modal::Shortcuts => {
            let (_, dismissed) = dialog(ctx, "shortcuts", "Keyboard shortcuts", "", 440.0, |ui| {
                let p = Palette::of(ui.ctx());
                for (keys, what) in crate::ui::SHORTCUTS {
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        ui.label(RichText::new(*what).color(p.text_dim));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| widgets::kbd(ui, &widgets::shortcut(keys)));
                    });
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(28.0);
                    ui.label(RichText::new("Close a dialog or the palette").color(p.text_dim));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| widgets::kbd(ui, "Esc"));
                });
            });
            if dismissed { Outcome::Close } else { Outcome::Keep }
        }
    }
}

fn schedule_env_save(ws: &mut Workspace) {
    ws.env_save_at = Some(Instant::now() + SAVE_DELAY);
}

fn environments(app: &mut App, ctx: &Context, selected: &mut usize) -> Outcome {
    let App { ws, actions, .. } = app;
    let Some(ws) = ws.as_mut() else { return Outcome::Close };
    let p = Palette::of(ctx);
    let subtitle = "Values for {{variables}}, per target. Secret values stay on this machine.";
    let (_, dismissed) = dialog(ctx, "environments", "Environments", subtitle, 820.0, |ui| {
        ui.horizontal_top(|ui| {
            // List
            ui.allocate_ui(vec2(200.0, 440.0), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(200.0);
                    for (i, env) in ws.environments.iter().enumerate() {
                        let is_active = env.name == ws.active_env;
                        let text = if is_active { format!("{}  {}", env.name, icon::CHECK) } else { env.name.clone() };
                        if widgets::choice(ui, i == *selected, RichText::new(text).size(13.0)) {
                            *selected = i;
                        }
                    }
                    if ws.environments.is_empty() {
                        ui.label(RichText::new("None yet.").color(p.text_faint));
                    }
                    ui.add_space(8.0);
                    if widgets::button_sized(ui, Some(icon::PLUS), "New environment", Kind::Ghost, 28.0).clicked() {
                        actions.push(Action::PromptNewEnvironment);
                    }
                    ui.add_space(4.0);
                    if widgets::button_sized(ui, Some(icon::DOWNLOAD_SIMPLE), "Import Postman…", Kind::Subtle, 28.0).clicked() {
                        actions.push(Action::ImportPostmanEnvironment);
                    }
                });
            });
            ui.add_space(8.0);
            let sep = ui.cursor();
            ui.painter().vline(sep.left(), sep.top()..=sep.top() + 440.0, Stroke::new(1.0, p.border));
            ui.add_space(16.0);

            // Editor
            ui.vertical(|ui| {
                ui.set_min_height(440.0);
                let Some(env) = ws.environments.get_mut(*selected) else {
                    widgets::empty_state(ui, icon::GLOBE_SIMPLE, "No environment selected", "Create one to hold values like base_url and token.");
                    return;
                };
                let index = *selected;
                let name = env.name.clone();
                let is_active = ws.active_env == name;
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(&name, 15.0));
                    if is_active {
                        widgets::pill(ui, "Active", p.green, p.green_soft);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if widgets::icon_button(ui, icon::TRASH, "Delete").clicked() {
                            actions.push(Action::ConfirmRemoveEnvironment(index));
                        }
                        if widgets::icon_button(ui, icon::UPLOAD_SIMPLE, "Export to Postman").clicked() {
                            actions.push(Action::ExportEnvironment(index));
                        }
                        if widgets::icon_button(ui, icon::PENCIL_SIMPLE, "Rename").clicked() {
                            actions.push(Action::PromptRenameEnvironment(index, name.clone()));
                        }
                        if !is_active {
                            ui.add_space(6.0);
                            if widgets::button_sized(ui, None, "Use this one", Kind::Ghost, 26.0).clicked() {
                                actions.push(Action::SetEnv(name.clone()));
                            }
                        }
                    });
                });
                ui.add_space(10.0);
                let mut changed = false;
                egui::ScrollArea::vertical().id_salt(("env-vars", index)).max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                    let mut opts = kv::KvOptions::new(Id::unique(("env-kv", index)));
                    opts.key_hint = "Variable";
                    opts.value_hint = "Value";
                    opts.secrets = true;
                    changed = kv::editor(ui, &mut env.values, opts);
                });
                ui.add_space(8.0);
                let secrets = env.values.iter().filter(|v| v.secret).count();
                let file = env.file_path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();

                let note = if secrets > 0 {
                    format!("{} {secrets} secret value(s). New saves use the OS keyring.", icon::LOCK_SIMPLE)
                } else {
                    format!("{} Saved to environments/{file}. Mark a value secret with the lock to keep it out of git.", icon::INFO)
                };
                ui.label(RichText::new(note).size(12.0).color(p.text_faint));
                if changed {
                    schedule_env_save(ws);
                }
            });
        });
    });
    if dismissed {
        Outcome::Close
    } else {
        Outcome::Keep
    }
}

fn schedule_meta_save(ws: &mut Workspace) {
    ws.meta_save_at = Some(Instant::now() + SAVE_DELAY);
}

fn meta_tabs(ui: &mut Ui, tab: &mut MetaTab, counts: [usize; 5], with_vars: bool) {
    let all = [
        (MetaTab::Variables, None, "Variables", counts[0]),
        (MetaTab::Headers, None, "Headers", counts[1]),
        (MetaTab::Auth, None, "Auth", counts[2]),
        (MetaTab::Scripts, None, "Scripts", counts[3]),
        (MetaTab::Docs, None, "Docs", counts[4]),
    ];
    let tabs: Vec<_> = all.into_iter().filter(|t| with_vars || !matches!(t.0, MetaTab::Variables | MetaTab::Headers)).collect();
    widgets::tab_bar(ui, tab, &tabs);
    ui.add_space(12.0);
}

fn scripts_pair(ui: &mut Ui, id: &str, scripts: &mut apiman_core::Scripts, height: f32) -> bool {
    let mut changed = false;
    widgets::caption(ui, "Pre-request");
    changed |= code_editor::show(ui, (id, "pre"), &mut scripts.pre, EditorOptions { lang: Lang::JavaScript, height: Some(height), ..Default::default() }).changed();
    ui.add_space(10.0);
    widgets::caption(ui, "Post-response");
    changed |= code_editor::show(ui, (id, "post"), &mut scripts.post, EditorOptions { lang: Lang::JavaScript, height: Some(height), ..Default::default() }).changed();
    changed
}

fn collection(app: &mut App, ctx: &Context, tab: &mut MetaTab) -> Outcome {
    let Some(ws) = app.ws.as_mut() else { return Outcome::Close };
    let lookup = ws.var_lookup();
    let (_, dismissed) = dialog(ctx, "collection", "Collection settings", "Applies to every request. Saved to collection.yaml as you type.", 780.0, |ui| {
        let c = &mut ws.collection;
        let mut changed = false;
        auth::form_row(ui, "Name", |ui| {
            changed |= widgets::text_field(ui, Id::unique("collection-name"), &mut c.name, "My API", 320.0).changed();
        });
        ui.add_space(4.0);
        let counts = [
            c.variables.len(),
            c.headers.iter().filter(|h| h.enabled).count(),
            usize::from(!matches!(c.auth.kind, apiman_core::AuthType::None | apiman_core::AuthType::Inherit)),
            usize::from(!c.scripts.is_empty()),
            usize::from(!c.docs.trim().is_empty()),
        ];
        meta_tabs(ui, tab, counts, true);
        ui.allocate_ui(vec2(ui.available_width(), 380.0), |ui| {
            ui.set_min_height(380.0);
            match tab {
                MetaTab::Variables => {
                    egui::ScrollArea::vertical().id_salt("cvars").show(ui, |ui| {
                        let mut opts = kv::KvOptions::new(Id::unique("collection-vars"));
                        opts.key_hint = "Variable";
                        opts.secrets = true;
                        changed |= kv::editor(ui, &mut c.variables, opts);
                        ui.add_space(8.0);
                        widgets::hint(ui, "Lock sensitive values to encrypt them locally. Environment values take precedence.");
                    });
                }
                MetaTab::Headers => {
                    egui::ScrollArea::vertical().id_salt("cheaders").show(ui, |ui| {
                        let mut opts = kv::KvOptions::new(Id::unique("collection-headers"));
                        opts.key_hint = "Header";
                        opts.vars = Some(&lookup);
                        changed |= kv::editor(ui, &mut c.headers, opts);
                        ui.add_space(8.0);
                        widgets::hint(ui, "Sent with every request. A request header with the same name wins.");
                    });
                }
                MetaTab::Auth => {
                    changed |= auth::editor(ui, Id::unique("collection-auth"), &mut c.auth, false, None, Some(&lookup));
                    ui.add_space(8.0);
                    widgets::hint(ui, "Requests and folders set to \u{201c}Inherit\u{201d} use this.");
                }
                MetaTab::Scripts => {
                    changed |= scripts_pair(ui, "collection-scripts", &mut c.scripts, 150.0);
                }
                MetaTab::Docs => {
                    changed |= code_editor::show(ui, "collection-docs", &mut c.docs, EditorOptions { line_numbers: false, hint: "What this API is, how to authenticate, where to get keys…", ..Default::default() }).changed();
                }
            }
        });
        if changed {
            schedule_meta_save(ws);
        }
    });
    if dismissed { Outcome::Close } else { Outcome::Keep }
}

fn folder(app: &mut App, ctx: &Context, tab: &mut MetaTab, draft: &mut Box<apiman_core::FolderNode>) -> Outcome {
    let Some(ws) = app.ws.as_ref() else { return Outcome::Close };
    let lookup = ws.var_lookup();
    if matches!(tab, MetaTab::Variables | MetaTab::Headers) {
        *tab = MetaTab::Auth;
    }
    let title = format!("Folder \u{201c}{}\u{201d}", draft.name);
    let ((ok, cancel), dismissed) = dialog(ctx, "folder", &title, "Applies to every request inside this folder, including subfolders.", 720.0, |ui| {
        let counts = [0, 0, usize::from(draft.auth.kind != apiman_core::AuthType::Inherit), usize::from(!draft.scripts.is_empty()), usize::from(!draft.docs.trim().is_empty())];
        meta_tabs(ui, tab, counts, false);
        ui.allocate_ui(vec2(ui.available_width(), 360.0), |ui| {
            ui.set_min_height(360.0);
            match tab {
                MetaTab::Auth => {
                    auth::editor(ui, Id::unique("folder-auth"), &mut draft.auth, true, Some("the parent folder or collection".into()), Some(&lookup));
                }
                MetaTab::Scripts => {
                    scripts_pair(ui, "folder-scripts", &mut draft.scripts, 140.0);
                }
                _ => {
                    code_editor::show(ui, "folder-docs", &mut draft.docs, EditorOptions { line_numbers: false, ..Default::default() });
                }
            }
        });
        buttons(ui, "Save", Kind::Primary, true)
    });
    if cancel || dismissed {
        return Outcome::Close;
    }
    if ok {
        app.act(Action::SaveFolder(draft.clone()));
        return Outcome::Close;
    }
    Outcome::Keep
}

fn security(app: &mut App, ctx: &Context, origin: &mut String, review: &mut String) -> Outcome {
    let Some(ws) = app.ws.as_ref() else { return Outcome::Close };
    let key = ws.scope_key();
    let digest = ws.scripts_digest();
    let mut profile = app.profile();
    let env = if ws.active_env.is_empty() { "No environment" } else { &ws.active_env };
    let subtitle = format!("{}  /  {env}   ·   Saved on this computer", ws.collection.name);
    let p = Palette::of(ctx);
    let mut encrypt = false;
    let (_, dismissed) = dialog(ctx, "security", "Security", &subtitle, 560.0, |ui| {
        egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
            if !ws.active_env.is_empty() {
                ui.checkbox(&mut profile.protected, "Protected environment");
                widgets::hint(ui, "Confirm changes, scripted requests and every collection or folder run.");
                ui.add_space(12.0);
            }
            widgets::caption(ui, "Scripts and assertions");
            let mut trusted = profile.approved_scripts.as_ref() == Some(&digest);
            if !trusted {
                let message = if profile.approved_scripts.is_some() {
                    "Scripts have changed. Review them again before approving."
                } else {
                    "Restricted mode blocks requests that would run JavaScript."
                };
                ui.label(RichText::new(message).color(p.amber));
            }
            widgets::hint(ui, "Scripts can edit requests, inspect responses and set session variables. Approve only code you trust.");
            if digest != *review {
                ui.label(RichText::new("Scripts changed while this dialog was open. Reopen Security after reviewing the changes.").color(p.rose));
            } else if ui.checkbox(&mut trusted, "I trust this version of the collection’s scripts").changed() {
                profile.approved_scripts = trusted.then(|| digest.clone());
                profile.script_secrets = false;
                profile.script_network = false;
            }
            if trusted {
                ui.indent("script-grants", |ui| {
                    ui.checkbox(&mut profile.script_secrets, "Allow scripts to read secrets and unmasked responses");
                    ui.checkbox(&mut profile.script_network, "Allow extra HTTP requests with pm.sendRequest");
                });
            }
            ui.add_space(12.0);
            widgets::caption(ui, "Approved destinations");
            widgets::hint(ui, "While secrets are available, requests and redirects need an approved origin. Uploads and script HTTP calls always need one. Include the scheme and any non-default port.");
            profile.origins.retain(|entry| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(entry).font(theme::mono(12.5)));
                    !widgets::icon_button(ui, icon::TRASH, "Revoke destination").clicked()
                }).inner
            });
            ui.horizontal(|ui| {
                widgets::text_field(ui, Id::unique("trusted-origin"), origin, "https://api.example.com", 340.0);
                let parsed = apiman_core::security::parse_origin(origin);
                if ui.add_enabled_ui(parsed.is_some(), |ui| widgets::button(ui, None, "Approve", Kind::Ghost)).inner.clicked()
                    && let Some(entry) = parsed {
                    if !profile.origins.contains(&entry) {
                        profile.origins.push(entry);
                    }
                    origin.clear();
                }
            });
            if !origin.is_empty() && apiman_core::security::parse_origin(origin).is_none() {
                widgets::hint(ui, "Enter just the origin. Leave out paths, credentials and query parameters.");
            }
            ui.add_space(12.0);
            widgets::caption(ui, "Local secret storage");
            widgets::hint(ui, "New saves use the OS keyring. Encrypt existing plaintext local files across this collection. Keep the collection at this path so the keys remain available.");
            encrypt = widgets::button(ui, Some(icon::LOCK_SIMPLE), "Encrypt existing local files", Kind::Ghost).clicked();
        });
    });
    if profile != app.profile() {
        app.act(Action::SetProfile(key, profile));
    }
    if encrypt {
        app.act(Action::EncryptLocal);
    }
    if dismissed { Outcome::Close } else { Outcome::Keep }
}

fn settings(app: &mut App, ctx: &Context) -> Outcome {
    let p = Palette::of(ctx);
    let mut s: RequestSettings = app.settings();
    let mut theme = app.prefs.theme;
    let mut auto_save = app.prefs.auto_save;
    let mut clear = false;
    let subtitle = if let Some(ws) = &app.ws {
        format!("Requests apply to {} / {} on this machine.", ws.collection.name, if ws.active_env.is_empty() { "No environment" } else { &ws.active_env })
    } else { "Open a collection to manage security permissions.".into() };
    let (_, dismissed) = dialog(ctx, "settings", "Settings", &subtitle, 500.0, |ui| {
        widgets::caption(ui, "Appearance");
        ui.add_space(4.0);
        auth::form_row(ui, "Theme", |ui| {
            for choice in [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark] {
                if auth::segment(ui, theme == choice, choice.label()).clicked() {
                    theme = choice;
                }
            }
        });
        ui.add_space(10.0);
        widgets::caption(ui, "Editing");
        ui.add_space(4.0);
        auth::form_row(ui, "Auto-save", |ui| {
            widgets::switch(ui, &mut auto_save);
            let note = if auto_save { "Edits save a second after you stop typing" } else { "Save with Ctrl+S" };
            ui.label(RichText::new(widgets::shortcut(note)).size(12.0).color(p.text_faint));
        });
        ui.add_space(10.0);
        widgets::caption(ui, "Requests");
        ui.add_space(4.0);
        auth::form_row(ui, "Timeout", |ui| {
            let mut text = s.timeout_ms.to_string();
            if widgets::text_field(ui, Id::unique("timeout"), &mut text, "30000", 110.0).changed()
                && let Ok(v) = text.trim().parse::<u64>() {
                    s.timeout_ms = v.clamp(100, 600_000);
                }
            ui.label(RichText::new("ms").color(p.text_faint));
        });
        auth::form_row(ui, "Follow redirects", |ui| {
            widgets::switch(ui, &mut s.follow_redirects);
            if s.follow_redirects {
                ui.add_space(14.0);
                ui.label(RichText::new("up to").color(p.text_faint));
                let mut text = s.max_redirects.to_string();
                if widgets::text_field(ui, Id::unique("max-redirects"), &mut text, "10", 60.0).changed()
                    && let Ok(v) = text.trim().parse::<u32>() {
                        s.max_redirects = v.min(50);
                    }
            }
        });
        ui.add_enabled_ui(app.ws.is_some(), |ui| {
        auth::form_row(ui, "Verify TLS", |ui| {
            widgets::switch(ui, &mut s.validate_tls);
            if !s.validate_tls {
                ui.label(RichText::new("Off: certificates aren't checked").size(12.0).color(p.amber));
            }
        });
        });
        auth::form_row(ui, "Cookie jar", |ui| {
            widgets::switch(ui, &mut s.cookie_jar);
            ui.add_space(10.0);
            if widgets::button_sized(ui, None, "Clear cookies", Kind::Ghost, 26.0).clicked() {
                clear = true;
            }
        });
        auth::form_row(ui, "Uploads", |ui| {
            let n = s.allowed_files.len();
            let text = match n {
                0 => "Only files inside the collection".to_string(),
                1 => "Collection files, and 1 file you chose".to_string(),
                n => format!("Collection files, and {n} files you chose"),
            };
            ui.label(RichText::new(text).size(12.5).color(p.text_dim))
                .on_hover_text("A collection can only upload files inside its folder, or ones you chose with a file button on this computer.");
            if n > 0 {
                ui.add_space(10.0);
                if widgets::button_sized(ui, None, "Forget them", Kind::Ghost, 26.0).clicked() {
                    s.allowed_files.clear();
                }
            }
        });
        ui.add_space(8.0);
        if let Some(path) = &app.state_path {
            ui.label(RichText::new(format!("Settings file: {}", path.display())).size(11.5).color(p.text_faint));
        }
    });
    if theme != app.prefs.theme {
        app.prefs.theme = theme;
        theme.apply(ctx);
    }
    app.prefs.auto_save = auto_save;
    if s != app.settings() {
        app.act(Action::SetSettings(s));
    }
    if clear {
        app.engine.clear_cookies();
        app.toast(crate::app::ToastKind::Success, "Cookies cleared", "");
    }
    if dismissed { Outcome::Close } else { Outcome::Keep }
}

/// What a snippet is built from. The preview never opens an upload file.
#[derive(Clone, PartialEq)]
struct SnippetKey {
    lang: SnippetLang,
    draft: apiman_core::RequestNode,
    vars: apiman_core::VarMap,
    headers: Vec<KeyValue>,
    auth: apiman_core::Auth,
    root: std::path::PathBuf,
}

#[derive(Clone)]
struct SnippetCache {
    key: SnippetKey,
    code: Result<String, String>,
}

fn snippet_cache_id() -> Id {
    Id::unique("snippet-cache")
}

pub(crate) fn snippet_code(
    ctx: &Context,
    ws: &Workspace,
    draft: &apiman_core::RequestNode,
    lang: SnippetLang,
) -> Result<String, String> {
    let ancestors = ws.collection.ancestors(&draft.id);
    let key = SnippetKey {
        lang,
        draft: draft.clone(),
        vars: ws.display_vars(),
        headers: ws.collection.headers.clone(),
        auth: build::effective_auth(draft, &ancestors, &ws.collection),
        root: ws.collection.root_dir.clone(),
    };
    let id = snippet_cache_id();
    let cached = ctx.data_mut(|d| d.get_temp_mut_or_default::<Option<SnippetCache>>(id).as_ref().filter(|c| c.key == key).map(|c| c.code.clone()));
    if let Some(code) = cached {
        return code;
    }
    let options = BuildOptions { multipart_boundary: Some("----apiman-boundary".into()), ..Default::default() };
    let mut safe = draft.clone();
    if safe.body.uploads_file() {
        safe.body = apiman_core::Body::text(apiman_core::BodyType::Text, "[upload omitted]");
    }
    let mut vars = key.vars.clone();
    let mut extracted = Vec::new();
    apiman_core::credentials::protect_request(&mut safe, &mut extracted);
    for row in extracted {
        vars.insert(row.name, apiman_core::credentials::MASK.into());
    }
    let redactor = ws.redactor();
    let code = build::build_request(&safe, &ws.collection, &vars, &options)
        .map(|mut sent| {
            redactor.sent(&mut sent);
            codegen::snippet(lang, &sent)
        }).map_err(|e| redactor.text(&e.0));
    ctx.data_mut(|d| d.insert_temp(id, Some(SnippetCache { key, code: code.clone() })));
    code
}

fn snippet(app: &mut App, ctx: &Context, request_id: &str, lang: &mut SnippetLang) -> Outcome {
    let Some(ws) = app.ws.as_ref() else { return Outcome::Close };
    let Some(draft) = ws.drafts.get(request_id) else { return Outcome::Close };
    let mut copy = None;
    let (_, dismissed) = dialog(ctx, "snippet", "Generate code", "Credentials are masked. Uploads and scripts are omitted. Replace placeholders before running.", 720.0, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for option in SnippetLang::ALL {
                if auth::segment(ui, *lang == option, option.label()).clicked() {
                    *lang = option;
                }
            }
        });
        ui.add_space(10.0);
        match snippet_code(ctx, ws, draft, *lang) {
            Ok(code) => {
                let mut view: &str = &code;
                let highlight = if matches!(lang, SnippetLang::Fetch) { Lang::JavaScript } else { Lang::Plain };
                code_editor::show(ui, ("snippet", *lang as u8), &mut view, EditorOptions { lang: highlight, wrap: true, height: Some(320.0), ..Default::default() });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(ui, Some(icon::COPY), "Copy", Kind::Primary).clicked() {
                        copy = Some(code.clone());
                    }
                });
            }
            Err(e) => {
                let p = Palette::of(ui.ctx());
                ui.label(RichText::new(format!("{}  {e}", icon::WARNING)).color(p.rose));
            }
        }
    });
    if dismissed {
        ctx.data_mut(|d| d.remove::<Option<SnippetCache>>(snippet_cache_id()));
    }
    if let Some(code) = copy {
        app.act(Action::Copy(code));
    }
    if dismissed { Outcome::Close } else { Outcome::Keep }
}

fn cookies(app: &mut App, ctx: &Context) -> Outcome {
    let p = Palette::of(ctx);
    let mut all = app.engine.cookies();
    all.sort_by(|a, b| a.domain.cmp(&b.domain).then(a.name.cmp(&b.name)));
    let mut remove = None;
    let mut clear = false;
    let enabled = app.settings().cookie_jar;
    let subtitle = if enabled { "Kept for this session and sent back automatically, like a browser." } else { "The cookie jar is off in Settings." };
    let (_, dismissed) = dialog(ctx, "cookies", "Cookies", subtitle, 640.0, |ui| {
        if all.is_empty() {
            ui.allocate_ui(vec2(ui.available_width(), 200.0), |ui| {
                widgets::empty_state(ui, icon::COOKIE, "No cookies", "Responses with Set-Cookie headers will fill this.");
            });
            return;
        }
        egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            let mut last_domain = String::new();
            for (i, c) in all.iter().enumerate() {
                if c.domain != last_domain {
                    last_domain = c.domain.clone();
                    ui.add_space(6.0);
                    widgets::caption(ui, &c.domain);
                    ui.add_space(2.0);
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(28.0);
                    ui.label(RichText::new(&c.name).font(theme::medium_font(12.5)));
                    ui.add(egui::Label::new(RichText::new(apiman_core::credentials::MASK).font(theme::mono(12.0)).color(p.text_dim)).truncate());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, icon::TRASH, "Delete").clicked() {
                            remove = Some(i);
                        }
                        ui.label(RichText::new(&c.path).size(11.5).color(p.text_faint));
                    });
                });
            }
        });
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Some(icon::TRASH), "Clear all", Kind::Danger).clicked() {
                clear = true;
            }
        });
    });
    if let Some(i) = remove {
        let c = &all[i];
        app.engine.remove_cookie(&c.domain, &c.path, &c.name);
    }
    if clear {
        app.engine.clear_cookies();
    }
    if dismissed { Outcome::Close } else { Outcome::Keep }
}

fn session(app: &mut App, ctx: &Context, rows: &mut Vec<KeyValue>) -> Outcome {
    let Some(ws) = app.ws.as_mut() else { return Outcome::Close };
    // A script may set or remove variables while this is open.
    if rows_to_map(rows) != ws.runtime {
        sync_session_rows(rows, &ws.runtime);
    }
    let secrets = ws.scopes().secrets;
    for row in rows.iter_mut() {
        row.secret |= secrets.contains(&row.name) || apiman_core::credentials::sensitive(&row.name);
    }
    let subtitle = "Set by scripts with pm.variables.set(). They override every other scope and are forgotten when the app closes.";
    let mut changed = false;
    let mut clear = false;
    let (_, dismissed) = dialog(ctx, "session", "Session variables", subtitle, 620.0, |ui| {
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            let mut opts = kv::KvOptions::new(Id::unique("session-kv"));
            opts.key_hint = "Variable";
            changed = kv::editor(ui, rows, opts);
        });
        if !ws.hidden.is_empty() {
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                let names = ws.hidden.iter().map(|n| format!("{{{{{n}}}}}")).collect::<Vec<_>>().join(", ");
                ui.label(RichText::new(format!("Unset by a script, so hidden from every scope: {names}.")).size(12.0).color(Palette::of(ui.ctx()).text_dim));
                if ui.link(RichText::new("Bring them back").size(12.0)).clicked() {
                    ws.hidden.clear();
                }
            });
        }
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Some(icon::BROOM), "Clear all", Kind::Danger).clicked() {
                clear = true;
            }
        });
    });
    if changed {
        ws.runtime = rows_to_map(rows);
        ws.session_secrets = rows.iter().filter(|r| r.enabled && r.secret).map(|r| r.name.clone()).collect();
    }
    if clear {
        ws.runtime.clear();
        ws.hidden.clear();
        ws.session_secrets.clear();
        rows.clear();
    }
    if dismissed { Outcome::Close } else { Outcome::Keep }
}

/// Brings the dialog's rows up to date with `runtime`, keeping their order
/// and any rows that are off or unnamed (those aren't in `runtime`).
fn sync_session_rows(rows: &mut Vec<KeyValue>, runtime: &apiman_core::VarMap) {
    rows.retain(|r| !r.enabled || r.name.is_empty() || runtime.contains_key(&r.name));
    for row in rows.iter_mut().filter(|r| r.enabled && !r.name.is_empty()) {
        if let Some(value) = runtime.get(&row.name) {
            row.value = value.clone();
        }
    }
    for (name, value) in runtime {
        if !rows.iter().any(|r| r.enabled && &r.name == name) {
            rows.push(KeyValue::new(name.clone(), value.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_rows_follow_scripts_but_keep_rows_that_are_off() {
        let mut rows = vec![KeyValue::new("token", "a"), KeyValue::new("user", "ada"), KeyValue::new("", "half typed")];
        rows[1].enabled = false;
        let mut runtime = apiman_core::VarMap::new();
        runtime.insert("token".into(), "b".into());
        runtime.insert("id".into(), "7".into());
        sync_session_rows(&mut rows, &runtime);
        let view: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.value.as_str(), r.enabled)).collect();
        assert_eq!(view, [("token", "b", true), ("user", "ada", false), ("", "half typed", true), ("id", "7", true)]);
        assert_eq!(rows_to_map(&rows), runtime);
    }
}
