//! The command palette (Ctrl+K): fuzzy-find any request or command.

use egui::{Align2, Context, CornerRadius, Id, Key, Modifiers, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

use apiman_core::{HttpMethod, TreeNode};

use crate::app::{Action, App, ModalKind};
use crate::fuzzy;
use crate::theme::{self, Palette, ThemeChoice};
use crate::widgets::{self, icon};

#[derive(Default)]
pub struct PaletteState {
    pub query: String,
    pub selected: usize,
    pub focused: bool,
}

enum Entry {
    Request { id: String, method: HttpMethod, name: String, path: String, url: String },
    Command { glyph: &'static str, label: String, keys: &'static str, action: Action },
    Theme(ThemeChoice),
}

impl Entry {
    fn text(&self) -> String {
        match self {
            Entry::Request { name, path, url, method, .. } => format!("{name} {path} {url} {}", method.as_str()),
            Entry::Command { label, .. } => label.clone(),
            Entry::Theme(t) => format!("Theme: {}", t.label()),
        }
    }

    fn label(&self) -> &str {
        match self {
            Entry::Request { name, .. } => name,
            Entry::Command { label, .. } => label,
            Entry::Theme(t) => t.label(),
        }
    }
}

fn requests(nodes: &[TreeNode], path: &str, out: &mut Vec<Entry>) {
    for node in nodes {
        match node {
            TreeNode::Request(r) => out.push(Entry::Request { id: r.id.clone(), method: r.method, name: r.name.clone(), path: path.to_string(), url: r.url.clone() }),
            TreeNode::Folder(f) => {
                let nested = if path.is_empty() { f.name.clone() } else { format!("{path} / {}", f.name) };
                requests(&f.children, &nested, out);
            }
        }
    }
}

fn entries(app: &App) -> Vec<Entry> {
    let mut out = Vec::new();
    let cmd = |glyph, label: &str, keys, action| Entry::Command { glyph, label: label.to_string(), keys, action };
    if let Some(ws) = app.ws.as_ref() {
        requests(&ws.collection.children, "", &mut out);
        let root = ws.root().to_path_buf();
        let beside = app.new_request_dir().unwrap_or_else(|| root.clone());
        out.push(cmd(icon::PLUS, "New request", "Ctrl+N", Action::PromptNewRequest(beside)));
        out.push(cmd(icon::FOLDER_PLUS, "New folder", "", Action::PromptNewFolder(root.clone())));
        out.push(cmd(icon::PLAY, "Run collection", "Ctrl+Shift+Enter", Action::SetupRun(root.clone())));
        if ws.run.is_some() {
            out.push(cmd(icon::LIST_CHECKS, "Show runner results", "", Action::ShowRunner));
        }
        out.push(cmd(icon::GLOBE_SIMPLE, "Manage environments", "Ctrl+E", Action::Show(ModalKind::Environments)));
        for env in &ws.environments {
            if env.name != ws.active_env {
                out.push(Entry::Command { glyph: icon::ARROWS_LEFT_RIGHT, label: format!("Switch environment: {}", env.name), keys: "", action: Action::SetEnv(env.name.clone()) });
            }
        }
        out.push(cmd(icon::BRACKETS_CURLY, "Session variables", "", Action::Show(ModalKind::Session)));
        out.push(cmd(icon::SLIDERS_HORIZONTAL, "Collection settings", "", Action::Show(ModalKind::Collection)));
        out.push(cmd(icon::COOKIE, "Cookies", "", Action::Show(ModalKind::Cookies)));
        out.push(cmd(icon::CODE, "Generate code for this request", "Ctrl+Shift+C", Action::Show(ModalKind::Snippet)));
        out.push(cmd(icon::FLOPPY_DISK, "Save request", "Ctrl+S", Action::SaveActive));
        if ws.active.as_deref().is_some_and(|id| id != crate::app::RUNNER_TAB) {
            out.push(cmd(icon::MAGNIFYING_GLASS, "Find in the response", "Ctrl+F", Action::FindInResponse));
        }
        out.push(cmd(icon::ARROW_CLOCKWISE, "Reload collection from disk", "", Action::Refresh));
        out.push(cmd(icon::UPLOAD_SIMPLE, "Export to Postman", "", Action::ExportPostman));
        out.push(cmd(icon::DOWNLOAD_SIMPLE, "Import Postman environment", "", Action::ImportPostmanEnvironment));
        out.push(cmd(icon::ARROWS_IN_SIMPLE, "Collapse all folders", "", Action::CollapseAll));
        out.push(cmd(icon::SIGN_OUT, "Close collection", "", Action::CloseWorkspace));
    }
    out.push(cmd(icon::FOLDER_OPEN, "Open collection folder", "Ctrl+O", Action::OpenCollectionDialog));
    out.push(cmd(icon::FOLDER_PLUS, "New collection", "", Action::NewCollection));
    out.push(cmd(icon::DOWNLOAD_SIMPLE, "Import Postman collection", "", Action::ImportPostman));
    for w in app.app_state.workspaces.iter().take(10) {
        let current = app.ws.as_ref().is_some_and(|ws| ws.root().to_string_lossy() == w.root_dir);
        if !current {
            out.push(Entry::Command { glyph: icon::CLOCK_COUNTER_CLOCKWISE, label: format!("Open recent: {}", w.name), keys: "", action: Action::LoadWorkspace(w.root_dir.clone().into()) });
        }
    }
    for t in [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark] {
        if t != app.prefs.theme {
            out.push(Entry::Theme(t));
        }
    }
    out.push(cmd(icon::GEAR_SIX, "Settings", "Ctrl+,", Action::Show(ModalKind::Settings)));
    out.push(cmd(icon::KEYBOARD, "Keyboard shortcuts", "F1", Action::Show(ModalKind::Shortcuts)));
    out
}

/// Orders entries for `query`: `(score, index into entries)`, best first.
///
/// With no query: requests in tree order, then commands. Otherwise the name
/// counts most, and path and URL only break ties. Commands outrank requests
/// that match equally well, and keep their listed order among themselves,
/// so "new request" means the command even while a request is still
/// called "New Request".
fn rank(all: &[Entry], query: &str) -> Vec<(f32, usize)> {
    let mut ranked: Vec<(f32, usize)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            if query.is_empty() {
                return Some((0.0, i));
            }
            let score = match e {
                Entry::Request { .. } => fuzzy::score(e.label(), query).map(|s| s + 10.0).or_else(|| fuzzy::score(&e.text(), query)),
                // The length bonus is at most 4, so +14 puts a command above
                // any request in the same tier, and never across tiers.
                _ => fuzzy::score_any_length(e.label(), query).map(|s| s + 14.0).or_else(|| fuzzy::score_any_length(&e.text(), query)),
            };
            score.map(|s| (s, i))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    ranked
}

pub fn show(app: &mut App, ctx: &Context) {
    if app.palette.is_none() {
        return;
    }
    let p = Palette::of(ctx);
    let all = entries(app);
    let Some(state) = app.palette.as_mut() else { return };

    let query = state.query.trim().to_string();
    let mut ranked = rank(&all, &query);
    ranked.truncate(60);

    let down = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
    let up = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
    let enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if !ranked.is_empty() {
        if down {
            state.selected = (state.selected + 1) % ranked.len();
        }
        if up {
            state.selected = (state.selected + ranked.len() - 1) % ranked.len();
        }
        state.selected = state.selected.min(ranked.len() - 1);
    }

    let mut chosen: Option<usize> = if enter { ranked.get(state.selected).map(|r| r.1) } else { None };
    let area = egui::Modal::default_area(Id::unique("palette")).anchor(Align2::CENTER_TOP, vec2(0.0, 72.0));
    let frame = egui::Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(12))
        .shadow(ctx.global_style().visuals.window_shadow)
        .inner_margin(egui::Margin::same(0));
    let backdrop = if p.dark { egui::Color32::from_black_alpha(110) } else { egui::Color32::from_black_alpha(45) };
    let response = egui::Modal::new(Id::unique("palette-modal")).area(area).frame(frame).backdrop_color(backdrop).show(ctx, |ui| {
        ui.set_width(620.0);
        // Search field
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 4 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::MAGNIFYING_GLASS).size(17.0).color(p.text_faint));
                let id = Id::unique("palette-query");
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut state.query)
                        .id(id)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 12)))
                        .desired_width(f32::INFINITY)
                        .font(theme::ui_font(15.0))
                        .hint_text(RichText::new("Search requests, environments, and commands…").color(p.text_faint)),
                );
                if !state.focused {
                    edit.request_focus();
                    state.focused = true;
                }
                if edit.changed() {
                    state.selected = 0;
                }
            });
        });
        widgets::divider(ui);
        egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
            ui.add_space(6.0);
            if ranked.is_empty() {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| ui.label(RichText::new("No matches").color(p.text_faint)));
                ui.add_space(18.0);
            }
            let mut last_kind = None;
            for (row, (_, index)) in ranked.iter().enumerate() {
                let entry = &all[*index];
                let kind = matches!(entry, Entry::Request { .. });
                if query.is_empty() && last_kind != Some(kind) {
                    last_kind = Some(kind);
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        widgets::caption(ui, if kind { "Requests" } else { "Commands" });
                    });
                }
                let selected = row == state.selected;
                let r = entry_row(ui, entry, selected, &p);
                if selected && (down || up) {
                    r.scroll_to_me(None);
                }
                if r.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                    state.selected = row;
                }
                if r.clicked() {
                    chosen = Some(*index);
                }
            }
            ui.add_space(6.0);
        });
        widgets::divider(ui);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                widgets::kbd(ui, "↑↓");
                ui.label(RichText::new("move").size(11.5).color(p.text_faint));
                ui.add_space(6.0);
                widgets::kbd(ui, "Enter");
                ui.label(RichText::new("open").size(11.5).color(p.text_faint));
                ui.add_space(6.0);
                widgets::kbd(ui, "Esc");
                ui.label(RichText::new("close").size(11.5).color(p.text_faint));
            });
        });
    });
    let close = response.should_close();

    if let Some(index) = chosen {
        app.palette = None;
        match &all[index] {
            Entry::Request { id, .. } => app.act(Action::OpenRequest(id.clone())),
            Entry::Command { action, .. } => app.act(action.clone()),
            Entry::Theme(t) => {
                app.prefs.theme = *t;
                t.apply(ctx);
            }
        }
    } else if close {
        app.palette = None;
    }
}

fn entry_row(ui: &mut Ui, entry: &Entry, selected: bool, p: &Palette) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    let name = match entry {
        Entry::Theme(t) => format!("Theme: {}", t.label()),
        other => other.label().to_string(),
    };
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, &name));
    let row = rect.shrink2(vec2(8.0, 1.0));
    if selected {
        ui.painter().rect_filled(row, CornerRadius::same(7), p.accent_soft);
    }
    let cy = rect.center().y;
    let left = row.left() + 12.0;
    match entry {
        Entry::Request { method, name, path, url, .. } => {
            let label = match method {
                HttpMethod::Delete => "DEL",
                HttpMethod::Options => "OPT",
                m => m.as_str(),
            };
            ui.painter().text(Pos2::new(left, cy), Align2::LEFT_CENTER, label, theme::semibold_font(10.5), p.method(*method));
            let name_g = ui.painter().layout_no_wrap(name.clone(), theme::medium_font(13.0), p.text);
            let name_w = name_g.size().x;
            ui.painter().galley(Pos2::new(left + 48.0, cy - name_g.size().y / 2.0), name_g, p.text);
            let mut x = left + 48.0 + name_w + 10.0;
            if !path.is_empty() {
                let g = ui.painter().layout_no_wrap(path.clone(), theme::ui_font(12.0), p.text_faint);
                let w = g.size().x;
                ui.painter().galley(Pos2::new(x, cy - g.size().y / 2.0), g, p.text_faint);
                x += w + 10.0;
            }
            if !url.is_empty() {
                let clip = Rect::from_min_max(Pos2::new(x, row.top()), Pos2::new(row.right() - 12.0, row.bottom()));
                if clip.width() > 40.0 {
                    let g = ui.painter().layout_no_wrap(url.clone(), theme::mono(11.5), p.text_faint);
                    let pos = Pos2::new((row.right() - 12.0 - g.size().x).max(x), cy - g.size().y / 2.0);
                    ui.painter().with_clip_rect(clip).galley(pos, g, p.text_faint);
                }
            }
        }
        Entry::Command { glyph, label, keys, .. } => {
            ui.painter().text(Pos2::new(left + 2.0, cy), Align2::LEFT_CENTER, *glyph, theme::ui_font(15.0), if selected { p.accent } else { p.text_dim });
            ui.painter().text(Pos2::new(left + 30.0, cy), Align2::LEFT_CENTER, label, theme::ui_font(13.0), p.text);
            if !keys.is_empty() {
                let text = widgets::shortcut(keys);
                let g = ui.painter().layout_no_wrap(text, theme::medium_font(10.5), p.text_dim);
                let key_rect = Rect::from_min_size(Pos2::new(row.right() - 12.0 - g.size().x - 10.0, cy - 9.0), vec2(g.size().x + 10.0, 18.0));
                ui.painter().rect(key_rect, CornerRadius::same(4), p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
                ui.painter().galley(key_rect.center() - g.size() / 2.0, g, p.text_dim);
            }
        }
        Entry::Theme(t) => {
            let glyph = match t {
                ThemeChoice::System => icon::CIRCLE_HALF,
                ThemeChoice::Light => icon::SUN,
                ThemeChoice::Dark => icon::MOON,
            };
            ui.painter().text(Pos2::new(left + 2.0, cy), Align2::LEFT_CENTER, glyph, theme::ui_font(15.0), if selected { p.accent } else { p.text_dim });
            ui.painter().text(Pos2::new(left + 30.0, cy), Align2::LEFT_CENTER, format!("Theme: {}", t.label()), theme::ui_font(13.0), p.text);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(name: &str, path: &str) -> Entry {
        Entry::Request { id: name.into(), method: HttpMethod::Get, name: name.into(), path: path.into(), url: String::new() }
    }

    fn command(label: &str) -> Entry {
        Entry::Command { glyph: "", label: label.into(), keys: "", action: Action::CollapseAll }
    }

    fn top(all: &[Entry], query: &str) -> String {
        rank(all, query).first().map(|r| all[r.1].label().to_string()).unwrap_or_default()
    }

    #[test]
    fn commands_win_ties_with_requests() {
        let all = [request("New Request", ""), request("asd", "New Folder"), command("New request"), command("New folder")];
        for q in ["new request", "new req", "New Request", "new"] {
            let first = rank(&all, q)[0].1;
            assert!(matches!(all[first], Entry::Command { .. }), "{q:?} picked {}", all[first].label());
        }
        assert_eq!(top(&all, "new"), "New request", "listed order, not length, decides between commands");
        assert_eq!(top(&all, "new f"), "New folder");
    }

    #[test]
    fn requests_still_come_first_when_they_match_better() {
        let all = [request("Create user", "Users"), request("Update pet", ""), command("Cookies"), command("Open collection folder")];
        assert_eq!(top(&all, "create user"), "Create user");
        assert_eq!(top(&all, "pet"), "Update pet");
        assert_eq!(top(&all, "users"), "Create user", "found by its folder");
        assert_eq!(top(&all, "cook"), "Cookies");
    }
}
