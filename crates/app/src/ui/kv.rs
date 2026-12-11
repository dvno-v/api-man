//! The key/value table used for params, headers, form fields, and variables.
//! Like Postman, there is always one blank row at the bottom; typing into it
//! adds a row. A "Bulk edit" mode swaps the table for `key: value` lines.

use egui::{Align2, CornerRadius, Id, Pos2, Rect, RichText, Sense, Stroke, TextEdit, Ui, UiBuilder, vec2};

use apiman_core::{credentials, KeyValue};

use crate::theme::{self, Palette};
use crate::widgets::{self, VarLookup, icon};

pub struct KvOptions<'a> {
    pub id: Id,
    pub key_hint: &'a str,
    pub value_hint: &'a str,
    /// Rows can be marked secret (environments).
    pub secrets: bool,
    /// Rows can hold a file instead of text (multipart forms).
    pub files: bool,
    pub vars: Option<&'a VarLookup>,
    /// Root for relative file paths, shown in the file picker.
    pub root: Option<&'a std::path::Path>,
}

impl<'a> KvOptions<'a> {
    pub fn new(id: Id) -> Self {
        KvOptions { id, key_hint: "Key", value_hint: "Value", secrets: false, files: false, vars: None, root: None }
    }
}

const ROW_H: f32 = 31.0;
const CHECK_W: f32 = 34.0;

pub fn is_bulk(ui: &Ui, id: Id) -> bool {
    ui.ctx().data(|d| d.get_temp::<bool>(id.with("bulk")).unwrap_or(false))
}

/// A "Bulk edit" / "Table" switch for a tab bar's trailing area.
pub fn bulk_toggle(ui: &mut Ui, id: Id) {
    let bulk = is_bulk(ui, id);
    let label = if bulk { "Table view" } else { "Bulk edit" };
    let glyph = if bulk { icon::TABLE } else { icon::TEXT_ALIGN_LEFT };
    if widgets::button_sized(ui, Some(glyph), label, widgets::Kind::Subtle, 22.0).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(id.with("bulk"), !bulk));
    }
}

fn picked_files_id() -> Id {
    Id::unique("picked-upload-files")
}

/// Records a file chosen with a file button, which allows it to be
/// uploaded from this computer (see [`take_picked_files`]).
pub fn note_picked_file(ctx: &egui::Context, path: &std::path::Path) {
    if let Ok(real) = std::fs::canonicalize(path) {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<std::path::PathBuf>>(picked_files_id()).push(real));
    }
}

/// The files chosen since last asked, for the app to remember.
pub fn take_picked_files(ctx: &egui::Context) -> Vec<std::path::PathBuf> {
    ctx.data_mut(|d| d.remove_temp::<Vec<std::path::PathBuf>>(picked_files_id())).unwrap_or_default()
}

/// Shows the table (or bulk text). Returns true when `rows` changed.
pub fn editor(ui: &mut Ui, rows: &mut Vec<KeyValue>, opts: KvOptions<'_>) -> bool {
    let private = rows.iter().any(|r| r.secret || credentials::sensitive(&r.name) && credentials::literal(&r.value));
    if is_bulk(ui, opts.id) {
        if !private { return bulk(ui, rows, &opts); }
        widgets::hint(ui, "Use table view to keep sensitive values masked.");
    }
    table(ui, rows, &opts)
}

fn to_bulk(rows: &[KeyValue]) -> String {
    rows.iter()
        .map(|r| format!("{}{}: {}", if r.enabled { "" } else { "// " }, r.name, r.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The row `name`, `value`, on line `index` most likely was in `rows`: the
/// one with its name, else its value, else the one on its line.
fn anchor<'a>(rows: &'a [KeyValue], name: &str, value: &str, index: usize) -> Option<&'a KeyValue> {
    rows.iter()
        .find(|r| r.name == name)
        .or_else(|| rows.iter().find(|r| !value.is_empty() && r.value == value))
        .or_else(|| rows.get(index))
}

/// Parses bulk text. Flags (secret, file) can't be typed, so each row takes
/// them from where it came from: `origin`, the rows as bulk editing began,
/// and `previous`, the last keystroke's. Anchoring only to the previous
/// rows lost a secret flag for good at the first half-typed name or `/`,
/// and the value then went into the committed file. A row stays secret if
/// either says so: wrongly secret only keeps a value out of git.
fn from_bulk(text: &str, origin: &[KeyValue], previous: &[KeyValue]) -> Vec<KeyValue> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(index, line)| {
            let (enabled, line) = match line.trim_start().strip_prefix("//") {
                Some(rest) => (false, rest.trim_start()),
                None => (true, line.trim_start()),
            };
            let (name, value) = match line.split_once(':') {
                Some((k, v)) => (k.trim().to_string(), v.strip_prefix(' ').unwrap_or(v).to_string()),
                None => (line.trim().to_string(), String::new()),
            };
            let first = anchor(origin, &name, &value, index);
            let last = anchor(previous, &name, &value, index);
            let secret = first.is_some_and(|o| o.secret) || last.is_some_and(|o| o.secret);
            let file = first.or(last).is_some_and(|o| o.file);
            KeyValue { name, value, enabled, secret, file }
        })
        .collect()
}

fn bulk(ui: &mut Ui, rows: &mut Vec<KeyValue>, opts: &KvOptions<'_>) -> bool {
    let p = Palette::of(ui.ctx());
    let text_id = opts.id.with("bulk-text");
    let origin_id = opts.id.with("bulk-origin");
    let origin: Vec<KeyValue> = ui.ctx().data(|d| d.get_temp(origin_id)).unwrap_or_else(|| rows.clone());
    // Text still describing these rows is kept as typed; otherwise (first
    // view, or rows changed elsewhere) it starts over from the rows.
    let (mut text, origin) = match ui.ctx().data(|d| d.get_temp::<String>(text_id)).filter(|t| from_bulk(t, &origin, rows) == *rows) {
        Some(text) => (text, origin),
        None => (to_bulk(rows), rows.clone()),
    };
    ui.ctx().data_mut(|d| d.insert_temp(origin_id, origin.clone()));
    ui.horizontal(|ui| {
        widgets::hint(ui, "One per line as key: value. Start a line with // to disable it.");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| bulk_toggle(ui, opts.id));
    });
    ui.add_space(6.0);
    let response = crate::code_editor::show(
        ui,
        opts.id.with("bulk-editor"),
        &mut text,
        crate::code_editor::EditorOptions { height: Some(ui.available_height().clamp(120.0, 360.0)), hint: "Content-Type: application/json", ..Default::default() },
    );
    let _ = p;
    let mut changed = false;
    if response.changed() {
        let parsed = from_bulk(&text, &origin, rows);
        if parsed != *rows {
            *rows = parsed;
            changed = true;
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(text_id, text));
    changed
}

fn table(ui: &mut Ui, rows: &mut Vec<KeyValue>, opts: &KvOptions<'_>) -> bool {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        table_rows(ui, rows, opts)
    })
    .inner
}

// Indexes past the end on purpose: index `rows.len()` is the blank row.
#[allow(clippy::needless_range_loop)]
fn table_rows(ui: &mut Ui, rows: &mut Vec<KeyValue>, opts: &KvOptions<'_>) -> bool {
    let p = Palette::of(ui.ctx());
    let width = ui.available_width().max(320.0);
    let actions_w = 30.0 + if opts.secrets { 28.0 } else { 0.0 } + if opts.files { 28.0 } else { 0.0 };
    let key_w = ((width - CHECK_W - actions_w) * 0.36).clamp(110.0, 320.0);
    let value_w = width - CHECK_W - actions_w - key_w;
    let mut changed = false;

    // Header
    let (head, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    ui.painter().rect(head, CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }, p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    let caption = |x: f32, text: &str| {
        ui.painter().text(Pos2::new(x, head.center().y), Align2::LEFT_CENTER, text, theme::semibold_font(10.5), p.text_faint);
    };
    caption(head.left() + CHECK_W + 9.0, "KEY");
    caption(head.left() + CHECK_W + key_w + 9.0, "VALUE");
    let toggle = Rect::from_min_max(Pos2::new(head.right() - 92.0, head.top() + 2.0), Pos2::new(head.right() - 4.0, head.bottom() - 2.0));
    ui.scope_builder(UiBuilder::new().max_rect(toggle).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| bulk_toggle(ui, opts.id));
    if !rows.is_empty() {
        let enabled_all = rows.iter().all(|r| r.enabled);
        let cell = Rect::from_min_size(head.min, vec2(CHECK_W, head.height()));
        let mut all = enabled_all;
        ui.scope_builder(UiBuilder::new().max_rect(cell.shrink2(vec2(9.0, 6.0))), |ui| {
            if widgets::check(ui, &mut all).on_hover_text(if enabled_all { "Disable all" } else { "Enable all" }).changed() {
                for r in rows.iter_mut() {
                    r.enabled = all;
                }
                changed = true;
            }
        });
    }

    let count = rows.len();
    let mut remove = None;
    let mut scratch = KeyValue { enabled: true, ..KeyValue::default() };
    for i in 0..=count {
        let ghost = i == count;
        let row: &mut KeyValue = if ghost { &mut scratch } else { &mut rows[i] };
        let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
        let hovered = ui.rect_contains_pointer(rect);
        let last = i == count;
        let radius = if last { CornerRadius { nw: 0, ne: 0, sw: 7, se: 7 } } else { CornerRadius::ZERO };
        let fill = if hovered && !ghost { p.hover.gamma_multiply(0.5) } else { p.raised };
        ui.painter().rect(rect.expand2(vec2(0.0, 0.5)), radius, fill, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        let key_x = rect.left() + CHECK_W;
        let value_x = key_x + key_w;
        let actions_x = value_x + value_w;
        for x in [key_x, value_x, actions_x] {
            ui.painter().vline(x, rect.y_range().shrink(0.5), Stroke::new(1.0, p.border));
        }
        let _ = response;

        // Enabled
        if !ghost {
            let cell = Rect::from_min_size(rect.min, vec2(CHECK_W, ROW_H)).shrink2(vec2(9.0, 7.5));
            ui.scope_builder(UiBuilder::new().max_rect(cell), |ui| {
                if widgets::check(ui, &mut row.enabled).changed() {
                    changed = true;
                }
            });
        }

        let dim = !row.enabled && !ghost;
        let text_color = if dim { p.text_faint } else { p.text };

        // Key
        let key_rect = Rect::from_min_max(Pos2::new(key_x, rect.top()), Pos2::new(value_x, rect.bottom()));
        let key_edit = TextEdit::singleline(&mut row.name)
            .id(opts.id.with(("k", i)))
            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(9, 7)))
            .desired_width(key_w - 18.0)
            .font(theme::ui_font(13.0))
            .text_color(text_color)
            .hint_text(RichText::new(if ghost { opts.key_hint } else { "" }).color(p.text_faint));
        if ui.put(key_rect, key_edit).changed() {
            changed = true;
        }

        // Value
        let value_rect = Rect::from_min_max(Pos2::new(value_x, rect.top()), Pos2::new(actions_x, rect.bottom()));
        if row.file && opts.files {
            changed |= file_cell(ui, value_rect, row, opts, &p);
        } else {
            let reveal_id = opts.id.with(("reveal", i, &row.name, &row.value));
            let revealed = ui.ctx().data(|d| d.get_temp::<bool>(reveal_id).unwrap_or(false));
            let private = row.secret || credentials::sensitive(&row.name) && (opts.secrets || credentials::literal(&row.value));
            let masked = private && !revealed;
            let lookup = opts.vars;
            let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
                let mut job = match lookup {
                    Some(l) => widgets::highlight_vars(buf.as_str(), l, &p, theme::ui_font(13.0), text_color),
                    None => egui::text::LayoutJob::simple_singleline(buf.as_str().to_string(), theme::ui_font(13.0), text_color),
                };
                job.wrap.max_width = wrap;
                ui.fonts_mut(|f| f.layout_job(job))
            };
            let mut edit = TextEdit::singleline(&mut row.value)
                .id(opts.id.with(("v", i)))
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(9, 7)))
                .desired_width(value_w - 18.0)
                .font(theme::ui_font(13.0))
                .text_color(text_color)
                .password(masked)
                .hint_text(RichText::new(if ghost { opts.value_hint } else { "" }).color(p.text_faint));
            if !masked && lookup.is_some() {
                edit = edit.layouter(&mut layouter);
            }
            let out = ui.scope_builder(UiBuilder::new().max_rect(value_rect), |ui| edit.show(ui)).inner;
            if out.response.response.changed() {
                changed = true;
            }
            if let (Some(l), false) = (lookup, masked)
                && out.response.response.hovered() {
                    widgets::var_hover_card(ui, &out.response.response, out.galley_pos, &out.galley, &row.value, l);
                }
            if private && !ghost && hovered {
                let eye = Rect::from_center_size(Pos2::new(actions_x - 16.0, rect.center().y), vec2(22.0, 22.0));
                let eye_response = ui.put(eye, |ui: &mut Ui| {
                    widgets::icon_button_sized(ui, if revealed { icon::EYE_SLASH } else { icon::EYE }, if revealed { "Hide" } else { "Show" }, 22.0, false)
                });
                if eye_response.clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(reveal_id, !revealed));
                }
            }
        }

        // Row actions
        if !ghost {
            let mut x = actions_x + 4.0;
            let cell = |x: f32| Rect::from_min_size(Pos2::new(x, rect.center().y - 12.0), vec2(24.0, 24.0));
            if opts.files {
                let r = ui.put(cell(x), |ui: &mut Ui| {
                    widgets::icon_button_sized(ui, if row.file { icon::TEXT_T } else { icon::PAPERCLIP }, if row.file { "Send text instead" } else { "Send a file instead" }, 24.0, row.file)
                });
                if r.clicked() {
                    row.file = !row.file;
                    row.value.clear();
                    changed = true;
                }
                x += 28.0;
            }
            if opts.secrets {
                let r = ui.put(cell(x), |ui: &mut Ui| {
                    widgets::icon_button_sized(
                        ui,
                        if row.secret { icon::LOCK_SIMPLE } else { icon::LOCK_SIMPLE_OPEN },
                        if credentials::sensitive(&row.name) { "Recognized credentials are always protected." } else if row.secret { "Secret. Click to make it shared." } else { "Shared. Click to encrypt locally." },
                        24.0,
                        row.secret,
                    )
                });
                if r.clicked() {
                    row.secret = credentials::sensitive(&row.name) || !row.secret;
                    changed = true;
                }
                x += 28.0;
            }
            if hovered {
                let r = ui.put(cell(x), |ui: &mut Ui| widgets::icon_button_sized(ui, icon::TRASH, "Remove", 24.0, false));
                if r.clicked() {
                    remove = Some(i);
                }
            }
        }
    }

    if !scratch.name.is_empty() || !scratch.value.is_empty() {
        rows.push(scratch);
        changed = true;
    }
    if let Some(i) = remove {
        rows.remove(i);
        changed = true;
    }
    changed
}

fn file_cell(ui: &mut Ui, rect: Rect, row: &mut KeyValue, opts: &KvOptions<'_>, p: &Palette) -> bool {
    let mut changed = false;
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        if widgets::button_sized(ui, Some(icon::FOLDER_OPEN), "Choose…", widgets::Kind::Ghost, 24.0).clicked() {
            let mut dialog = rfd::FileDialog::new().set_title("Choose a file to upload");
            if let Some(root) = opts.root {
                dialog = dialog.set_directory(root);
            }
            if let Some(path) = dialog.pick_file() {
                note_picked_file(ui.ctx(), &path);
                // Paths inside the collection are stored relative, so the file travels with it.
                let stored = opts.root.and_then(|root| path.strip_prefix(root).ok()).map(|rel| rel.to_string_lossy().into_owned());
                row.value = stored.unwrap_or_else(|| path.to_string_lossy().into_owned());
                changed = true;
            }
        }
        let label = if row.value.is_empty() { RichText::new("No file chosen").color(p.text_faint) } else { RichText::new(&row.value).font(theme::mono(12.0)) };
        ui.add(egui::Label::new(label).truncate());
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_round_trips_and_keeps_flags() {
        let rows = vec![
            KeyValue::new("Accept", "application/json"),
            KeyValue::new("X-Debug", "1").disabled(),
            KeyValue { secret: true, ..KeyValue::new("token", "abc: def") },
        ];
        let text = to_bulk(&rows);
        assert_eq!(text, "Accept: application/json\n// X-Debug: 1\ntoken: abc: def");
        assert_eq!(from_bulk(&text, &rows, &rows), rows);
    }

    /// Typed a keystroke at a time, as a person would.
    #[test]
    fn a_secret_stays_secret_through_every_keystroke() {
        let origin = vec![KeyValue::new("base", "https://x"), KeyValue::new("apiKey", "sk-live-123").secret()];
        let steps = [
            "base: https://x\n/apiKey: sk-live-123",
            "base: https://x\n// apiKey: sk-live-123",
            "base: https://x\n// apiKe: sk-live-123",
            "base: https://x\n// api_key: sk-live-123",
            "base: https://x\napi_key: sk-live-12",
            "added: 1\nbase: https://x\napi_key: sk-live-1",
        ];
        let mut previous = origin.clone();
        for text in steps {
            let rows = from_bulk(text, &origin, &previous);
            previous = rows.clone();
            let key = rows.iter().find(|r| r.name.contains("pi")).unwrap();
            assert!(key.secret, "lost at {text:?}");
            assert!(!rows.iter().find(|r| r.name == "base").unwrap().secret);
        }
    }

    #[test]
    fn bulk_accepts_loose_input() {
        let parsed = from_bulk("  a:1\n\nb\n//c: 3", &[], &[]);
        assert_eq!(parsed, vec![KeyValue::new("a", "1"), KeyValue::new("b", ""), KeyValue::new("c", "3").disabled()]);
    }
}
