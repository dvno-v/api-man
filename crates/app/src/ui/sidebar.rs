//! The collection tree: filter, folders, requests, context menus, and drag to move.

use std::path::Path;

use egui::{Align2, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, vec2};

use apiman_core::{FolderNode, RequestNode, TreeNode};

use crate::app::{Action, App, ModalKind, Workspace};
use crate::theme::{self, Palette, ROW};
use crate::widgets::{self, icon};

/// What's being dragged: a request id.
#[derive(Clone)]
struct DragRequest(String);

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    egui::Panel::left("sidebar")
        .resizable(true)
        .default_size(280.0)
        .size_range(220.0..=520.0)
        .frame(egui::Frame::new().fill(p.panel))
        .show(ui, |ui| {
            let Some(ws) = app.ws.as_mut() else { return };
            let mut actions = Vec::new();
            header(ui, ws, &mut actions, &p);
            filter(ui, ws, &p);
            ui.add_space(4.0);

            let filter = ws.ui.filter.trim().to_lowercase();
            egui::ScrollArea::vertical().id_salt("tree").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                // Borrowed, not cloned: the tree is drawn every frame. Folder
                // toggles are the only change, applied once it's drawn.
                let mut tree = TreeCx { ws: &*ws, actions: &mut actions, filter: &filter, p: &p, shown: 0, toggles: Vec::new() };
                let collection = &tree.ws.collection;
                for node in &collection.children {
                    tree.node(ui, node, 0);
                }
                if tree.shown == 0 {
                    ui.add_space(30.0);
                    if filter.is_empty() {
                        widgets::empty_state(ui, icon::TRAY, "No requests yet", "Create one with the + above.");
                    } else {
                        widgets::empty_state(ui, icon::MAGNIFYING_GLASS, "Nothing matches", "Try a different filter.");
                    }
                }
                // The empty space below the tree is the collection root: a drop
                // target, and right-click for "new" actions.
                let rest = ui.available_rect_before_wrap();
                let rest = Rect::from_min_size(rest.min, vec2(rest.width(), rest.height().max(60.0)));
                let response = ui.allocate_rect(rest, Sense::click());
                let root = tree.ws.root().to_path_buf();
                drop_target(ui, &response, &root, tree.actions, &p);
                response.context_menu(|ui| new_menu(ui, &root, tree.actions));
                for id in std::mem::take(&mut tree.toggles) {
                    if !ws.ui.collapsed.remove(&id) {
                        ws.ui.collapsed.insert(id);
                    }
                }
            });
            footer(ui, ws, &mut actions, &p);
            app.actions.extend(actions);
        });
}

fn header(ui: &mut Ui, ws: &Workspace, actions: &mut Vec<Action>, p: &Palette) {
    let root = ws.root().to_path_buf();
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        widgets::caption(ui, "Requests");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(8.0);
            let more = widgets::icon_button(ui, icon::DOTS_THREE, "More");
            egui::Popup::menu(&more).show(|ui| {
                if widgets::menu_item(ui, icon::PLAY, "Run collection…", false) {
                    actions.push(Action::SetupRun(root.clone()));
                }
                if widgets::menu_item(ui, icon::SLIDERS_HORIZONTAL, "Collection settings", false) {
                    actions.push(Action::Show(ModalKind::Collection));
                }
                ui.separator();
                if widgets::menu_item(ui, icon::DOWNLOAD_SIMPLE, "Import Postman collection…", false) {
                    actions.push(Action::ImportPostman);
                }
                if widgets::menu_item(ui, icon::DOWNLOAD_SIMPLE, "Import Postman environment…", false) {
                    actions.push(Action::ImportPostmanEnvironment);
                }
                if widgets::menu_item(ui, icon::UPLOAD_SIMPLE, "Export to Postman…", false) {
                    actions.push(Action::ExportPostman);
                }
                ui.separator();
                if widgets::menu_item(ui, icon::ARROWS_IN_SIMPLE, "Collapse all folders", false) {
                    actions.push(Action::CollapseAll);
                }
                if widgets::menu_item(ui, icon::ARROW_CLOCKWISE, "Reload from disk", false) {
                    actions.push(Action::Refresh);
                }
            });
            if widgets::icon_button(ui, icon::PLAY, "Run collection").clicked() {
                actions.push(Action::SetupRun(root.clone()));
            }
            if widgets::icon_button(ui, icon::FOLDER_PLUS, "New folder").clicked() {
                actions.push(Action::PromptNewFolder(root.clone()));
            }
            if widgets::icon_button(ui, icon::PLUS, &format!("New request ({})", widgets::shortcut("Ctrl+N"))).clicked() {
                actions.push(Action::PromptNewRequest(root.clone()));
            }
        });
    });
    let _ = p;
    ui.add_space(6.0);
}

fn filter(ui: &mut Ui, ws: &mut Workspace, p: &Palette) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        let width = ui.available_width() - 10.0;
        let id = ui.make_persistent_id("tree-filter");
        let focused = ui.memory(|m| m.has_focus(id));
        egui::Frame::new()
            .fill(p.raised)
            .stroke(Stroke::new(1.0, if focused { p.focus } else { p.border }))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin { left: 8, right: 4, top: 0, bottom: 0 })
            .show(ui, |ui| {
                ui.set_width(width - 14.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(egui::RichText::new(icon::FUNNEL_SIMPLE).color(p.text_faint));
                    let clear_w = if ws.ui.filter.is_empty() { 0.0 } else { 24.0 };
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut ws.ui.filter)
                            .id(id)
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 6)))
                            .desired_width(ui.available_width() - clear_w)
                            .font(theme::ui_font(12.5))
                            .hint_text(egui::RichText::new("Filter by name, URL, or method").color(p.text_faint)),
                    );
                    if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        ws.ui.filter.clear();
                    }
                    if !ws.ui.filter.is_empty() && widgets::icon_button_sized(ui, icon::X, "Clear", 20.0, false).clicked() {
                        ws.ui.filter.clear();
                    }
                });
            });
    });
}

fn footer(ui: &mut Ui, ws: &Workspace, actions: &mut Vec<Action>, p: &Palette) {
    let rect = ui.max_rect();
    let footer = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 30.0), rect.max);
    ui.painter().rect_filled(footer, CornerRadius::ZERO, p.panel);
    ui.painter().hline(footer.x_range(), footer.top(), Stroke::new(1.0, p.border));
    let count = ws.collection.requests().len();
    let folders = count_folders(&ws.collection.children);
    let text = format!(
        "{count} request{}{}",
        if count == 1 { "" } else { "s" },
        if folders > 0 { format!(" · {folders} folder{}", if folders == 1 { "" } else { "s" }) } else { String::new() }
    );
    ui.painter().text(Pos2::new(footer.left() + 12.0, footer.center().y), Align2::LEFT_CENTER, text, theme::ui_font(11.5), p.text_faint);
    let path_rect = Rect::from_center_size(Pos2::new(footer.right() - 20.0, footer.center().y), vec2(22.0, 22.0));
    let response = ui.put(path_rect, |ui: &mut Ui| widgets::icon_button_sized(ui, icon::COPY_SIMPLE, &format!("Copy folder path\n{}", ws.root().display()), 22.0, false));
    if response.clicked() {
        actions.push(Action::Copy(ws.root().display().to_string()));
    }
}

fn count_folders(nodes: &[TreeNode]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            TreeNode::Folder(f) => 1 + count_folders(&f.children),
            TreeNode::Request(_) => 0,
        })
        .sum()
}

fn new_menu(ui: &mut Ui, dir: &Path, actions: &mut Vec<Action>) {
    if widgets::menu_item(ui, icon::PLUS, "New request", false) {
        actions.push(Action::PromptNewRequest(dir.to_path_buf()));
    }
    if widgets::menu_item(ui, icon::FOLDER_PLUS, "New folder", false) {
        actions.push(Action::PromptNewFolder(dir.to_path_buf()));
    }
}

fn drop_target(ui: &Ui, response: &egui::Response, dir: &Path, actions: &mut Vec<Action>, p: &Palette) {
    if let Some(payload) = response.dnd_hover_payload::<DragRequest>() {
        let current_dir = Path::new(&payload.0).parent().map(Path::to_path_buf);
        if current_dir.as_deref() != Some(dir) {
            ui.painter().rect(response.rect.shrink(1.0), CornerRadius::same(5), p.accent_soft, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
        }
    }
    if let Some(payload) = response.dnd_release_payload::<DragRequest>() {
        let current_dir = Path::new(&payload.0).parent().map(Path::to_path_buf);
        if current_dir.as_deref() != Some(dir) {
            actions.push(Action::MoveRequest(payload.0.clone(), dir.to_path_buf()));
        }
    }
}

struct TreeCx<'a> {
    ws: &'a Workspace,
    actions: &'a mut Vec<Action>,
    filter: &'a str,
    p: &'a Palette,
    shown: usize,
    /// Folders clicked open or shut this frame.
    toggles: Vec<String>,
}

fn request_matches(r: &RequestNode, filter: &str) -> bool {
    filter.is_empty()
        || r.name.to_lowercase().contains(filter)
        || r.url.to_lowercase().contains(filter)
        || r.method.as_str().to_lowercase() == filter
}

fn folder_matches(f: &FolderNode, filter: &str) -> bool {
    filter.is_empty()
        || f.name.to_lowercase().contains(filter)
        || f.children.iter().any(|c| match c {
            TreeNode::Request(r) => request_matches(r, filter),
            TreeNode::Folder(f) => folder_matches(f, filter),
        })
}

impl TreeCx<'_> {
    fn node(&mut self, ui: &mut Ui, node: &TreeNode, depth: usize) {
        match node {
            TreeNode::Folder(f) => {
                if folder_matches(f, self.filter) {
                    self.folder(ui, f, depth);
                }
            }
            TreeNode::Request(r) => {
                if request_matches(r, self.filter) {
                    self.request(ui, r, depth);
                }
            }
        }
    }

    fn row(&self, ui: &mut Ui, depth: usize, active: bool) -> (Rect, egui::Response) {
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click_and_drag());
        if !ui.is_rect_visible(rect) {
            return (rect, response);
        }
        let p = self.p;
        let row = Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.top()), Pos2::new(rect.right() - 6.0, rect.bottom()));
        if active {
            ui.painter().rect_filled(row, CornerRadius::same(6), p.accent_soft);
        } else if ui.rect_contains_pointer(rect) || response.context_menu_opened() {
            ui.painter().rect_filled(row, CornerRadius::same(6), p.hover);
        }
        // Indent guides, faint, one per level.
        for level in 0..depth {
            let x = rect.left() + 20.0 + level as f32 * 14.0;
            ui.painter().vline(x, rect.y_range(), Stroke::new(1.0, p.border));
        }
        (rect, response)
    }

    fn folder(&mut self, ui: &mut Ui, f: &FolderNode, depth: usize) {
        self.shown += 1;
        let collapsed = self.filter.is_empty() && self.ws.ui.collapsed.contains(&f.id);
        let (rect, response) = self.row(ui, depth, false);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, !collapsed, &f.name));
        // A row scrolled out of view keeps its space and nothing else.
        if ui.is_rect_visible(rect) || response.context_menu_opened() {
            self.folder_row(ui, f, depth, collapsed, rect, response);
        }
        if !collapsed {
            for child in &f.children {
                self.node(ui, child, depth + 1);
            }
        }
    }

    fn folder_row(&mut self, ui: &mut Ui, f: &FolderNode, depth: usize, collapsed: bool, rect: Rect, response: egui::Response) {
        let p = *self.p;
        let x = rect.left() + 14.0 + depth as f32 * 14.0;
        let cy = rect.center().y;
        // Where the pointer is, not `hovered()`: pressing one of the buttons
        // below takes the hover from the row, and if that hid the buttons,
        // the release would land on nothing and the click would be lost.
        let dragging = egui::DragAndDrop::has_payload_of_type::<DragRequest>(ui.ctx());
        let hovered = ui.rect_contains_pointer(rect) && !dragging;
        ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, if collapsed { icon::CARET_RIGHT } else { icon::CARET_DOWN }, theme::ui_font(11.0), p.text_faint);
        let glyph = if collapsed { icon::FOLDER_SIMPLE } else { icon::FOLDER_OPEN };
        ui.painter().text(Pos2::new(x + 15.0, cy), Align2::LEFT_CENTER, glyph, theme::ui_font(15.0), p.text_dim);

        // Hover actions on the right; the name is clipped to stop before them.
        let mut right = rect.right() - 10.0;
        let mut add = None;
        let mut run = None;
        if hovered || response.context_menu_opened() {
            let run_rect = Rect::from_center_size(Pos2::new(right - 10.0, cy), vec2(20.0, 20.0));
            run = Some(ui.put(run_rect, |ui: &mut Ui| widgets::icon_button_sized(ui, icon::PLAY, "Run folder", 20.0, false)));
            let add_rect = Rect::from_center_size(Pos2::new(right - 32.0, cy), vec2(20.0, 20.0));
            add = Some(ui.put(add_rect, |ui: &mut Ui| widgets::icon_button_sized(ui, icon::PLUS, "New request here", 20.0, false)));
            right -= 46.0;
        } else {
            let count = count_requests(&f.children);
            if count > 0 {
                ui.painter().text(Pos2::new(right - 4.0, cy), Align2::RIGHT_CENTER, count.to_string(), theme::ui_font(11.0), p.text_faint);
                right -= 24.0;
            }
        }
        let has_settings = f.auth.kind != apiman_core::AuthType::Inherit || !f.scripts.is_empty();
        let name_left = x + 36.0;
        let clip = Rect::from_min_max(Pos2::new(name_left, rect.top()), Pos2::new(right, rect.bottom()));
        ui.painter().with_clip_rect(clip).text(Pos2::new(name_left, cy), Align2::LEFT_CENTER, &f.name, theme::medium_font(12.5), p.text);
        if has_settings {
            let w = ui.painter().layout_no_wrap(f.name.clone(), theme::medium_font(12.5), p.text).size().x;
            if name_left + w + 18.0 < right {
                ui.painter().text(Pos2::new(name_left + w + 7.0, cy), Align2::LEFT_CENTER, icon::GEAR_SIX, theme::ui_font(11.0), p.text_faint);
            }
        }

        let clicked_action = add.as_ref().is_some_and(|r| r.clicked()) || run.as_ref().is_some_and(|r| r.clicked());
        if add.is_some_and(|r| r.clicked()) {
            self.actions.push(Action::PromptNewRequest(f.dir_path.clone()));
        }
        if run.is_some_and(|r| r.clicked()) {
            self.actions.push(Action::SetupRun(f.dir_path.clone()));
        }
        if response.clicked() && !clicked_action {
            self.toggles.push(f.id.clone());
        }
        drop_target(ui, &response, &f.dir_path, self.actions, &p);
        let dir = f.dir_path.clone();
        let id = f.id.clone();
        let name = f.name.clone();
        let actions = &mut *self.actions;
        response.context_menu(|ui| {
            new_menu(ui, &dir, actions);
            ui.separator();
            if widgets::menu_item(ui, icon::PLAY, "Run folder…", false) {
                actions.push(Action::SetupRun(dir.clone()));
            }
            if widgets::menu_item(ui, icon::GEAR_SIX, "Folder settings", false) {
                actions.push(Action::EditFolder(id.clone()));
            }
            if widgets::menu_item(ui, icon::PENCIL_SIMPLE, "Rename", false) {
                actions.push(Action::PromptRename { folder: true, id: id.clone(), name: name.clone() });
            }
            ui.separator();
            if widgets::menu_item(ui, icon::TRASH, "Delete", true) {
                actions.push(Action::ConfirmDelete(dir.clone(), name.clone()));
            }
        });
    }

    fn request(&mut self, ui: &mut Ui, r: &RequestNode, depth: usize) {
        self.shown += 1;
        let p = *self.p;
        let active = self.ws.active.as_deref() == Some(r.id.as_str());
        let (rect, response) = self.row(ui, depth, active);
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, active, &r.name));
        if !(ui.is_rect_visible(rect) || response.context_menu_opened() || response.dragged()) {
            return;
        }
        let cy = rect.center().y;
        let x = rect.left() + 16.0 + depth as f32 * 14.0;
        // Show the draft's method and name when open, so edits show up live.
        let (method, name) = match self.ws.drafts.get(&r.id) {
            Some(d) => (d.method, d.name.clone()),
            None => (r.method, r.name.clone()),
        };
        let label = match method {
            apiman_core::HttpMethod::Delete => "DEL",
            apiman_core::HttpMethod::Options => "OPT",
            m => m.as_str(),
        };
        ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, label, theme::semibold_font(10.0), p.method(method));

        let mut right = rect.right() - 12.0;
        let dirty = self.ws.is_dirty(&r.id);
        let sending = self.ws.sending.contains_key(&r.id);
        if sending {
            egui::Spinner::new().size(10.0).color(p.accent).paint_at(ui, Rect::from_center_size(Pos2::new(right - 5.0, cy), vec2(10.0, 10.0)));
            right -= 16.0;
        } else if dirty {
            ui.painter().circle_filled(Pos2::new(right - 4.0, cy), 3.5, p.accent);
            right -= 14.0;
        } else if let Some(status) = self.ws.results.get(&r.id).and_then(|res| res.response.as_ref().map(|resp| resp.status)) {
            let (fg, _) = p.status(status);
            ui.painter().text(Pos2::new(right, cy), Align2::RIGHT_CENTER, status.to_string(), theme::medium_font(10.5), fg.gamma_multiply(0.85));
            right -= 30.0;
        } else if self.ws.results.get(&r.id).is_some_and(|res| res.error.is_some()) {
            ui.painter().text(Pos2::new(right, cy), Align2::RIGHT_CENTER, icon::WARNING_CIRCLE, theme::ui_font(12.0), p.rose);
            right -= 18.0;
        }
        let name_left = x + 42.0;
        let clip = Rect::from_min_max(Pos2::new(name_left, rect.top()), Pos2::new(right, rect.bottom()));
        ui.painter().with_clip_rect(clip).text(
            Pos2::new(name_left, cy),
            Align2::LEFT_CENTER,
            &name,
            theme::ui_font(12.5),
            if active { p.text } else { p.text_dim.lerp_to_gamma(p.text, 0.5) },
        );

        let url = apiman_core::credentials::map_url(&r.url, None, |_| apiman_core::credentials::MASK.into());
        let response = if url.is_empty() { response } else { response.on_hover_text_at_pointer(&url) };
        response.dnd_set_drag_payload(DragRequest(r.id.clone()));
        if response.dragged() {
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), response.id.with("drag"), egui::PopupAnchor::Pointer).show(|ui| {
                ui.label(format!("{}  {}", icon::ARROWS_OUT_CARDINAL, name));
            });
        }
        if response.clicked() || response.double_clicked() {
            self.actions.push(Action::OpenRequest(r.id.clone()));
        }
        if response.middle_clicked() {
            self.actions.push(Action::CloseTab(r.id.clone()));
        }
        let id = r.id.clone();

        let file = r.file_path.clone();
        let actions = &mut *self.actions;
        response.context_menu(|ui| {
            if widgets::menu_item(ui, icon::ARROW_SQUARE_OUT, "Open", false) {
                actions.push(Action::OpenRequest(id.clone()));
            }
            if widgets::menu_item(ui, icon::PAPER_PLANE_TILT, "Send", false) {
                actions.push(Action::OpenRequest(id.clone()));
                actions.push(Action::Send(id.clone()));
            }
            ui.separator();
            if widgets::menu_item(ui, icon::PENCIL_SIMPLE, "Rename", false) {
                actions.push(Action::PromptRename { folder: false, id: id.clone(), name: name.clone() });
            }
            if widgets::menu_item(ui, icon::COPY, "Duplicate", false) {
                actions.push(Action::Duplicate(id.clone()));
            }
            if widgets::menu_item(ui, icon::LINK_SIMPLE, "Copy URL", false) {
                actions.push(Action::Copy(url.clone()));
            }
            if widgets::menu_item(ui, icon::FILE_TEXT, "Copy file path", false) {
                actions.push(Action::Copy(file.display().to_string()));
            }
            ui.separator();
            if widgets::menu_item(ui, icon::TRASH, "Delete", true) {
                actions.push(Action::ConfirmDelete(file.clone(), name.clone()));
            }
        });
    }
}

fn count_requests(nodes: &[TreeNode]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            TreeNode::Folder(f) => count_requests(&f.children),
            TreeNode::Request(_) => 1,
        })
        .sum()
}

pub fn collect_folders(nodes: &[TreeNode], out: &mut Vec<String>) {
    for n in nodes {
        if let TreeNode::Folder(f) = n {
            out.push(f.id.clone());
            collect_folders(&f.children, out);
        }
    }
}
