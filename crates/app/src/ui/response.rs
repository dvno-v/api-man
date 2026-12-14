//! The response pane: status line, then body, headers, cookies, test results,
//! script console, and exactly what was sent.

use std::sync::Arc;

use egui::{Align, Align2, CornerRadius, Id, Key, Layout, RichText, Sense, Stroke, Ui, vec2};

use apiman_core::{ExecResult, HttpResponse, LogLevel};

use crate::app::{Action, App, BodyViewCache, ImageCache, ModalKind, RespTab};
use crate::body_view::{self, BodyView};
use crate::find::FindState;
use crate::code_editor::{self, EditorOptions};
use crate::theme::{self, Palette};
use crate::widgets::{self, icon, Kind};

pub fn show(app: &mut App, ui: &mut Ui, id: &str) {
    let p = Palette::of(ui.ctx());
    let App { ws, actions, prefs, engine, .. } = app;
    let Some(ws) = ws.as_mut() else { return };
    let sending = ws.sending.contains_key(id);

    if sending {
        let started = ws.ui.send_started.get(id).copied();
        sending_state(ui, id, started, actions, &p);
        return;
    }
    let Some(result) = ws.results.get(id) else {
        idle_state(ui, &p);
        return;
    };

    if result.skipped {
        widgets::empty_state(ui, icon::SKIP_FORWARD, "Skipped", "A pre-request script called pm.execution.skipRequest().");
        return;
    }

    let Some(response) = result.response.clone() else {
        error_state(ui, result, &p);
        if !result.console.is_empty() || !result.tests.is_empty() {
            ui.add_space(14.0);
            console_list(ui, result, &p);
        }
        return;
    };

    status_line(ui, result, &response, &p);
    if let Some(error) = &result.error {
        ui.add_space(6.0);
        strip(ui, &p, icon::WARNING, error, p.rose, p.rose_soft);
    }
    if response.truncated {
        ui.add_space(6.0);
        strip(ui, &p, icon::SCISSORS, &format!("The body was cut off at {} to keep the app responsive.", widgets::format_size(response.body.len())), p.amber, p.amber_soft);
    }
    ui.add_space(4.0);

    let cookies: Vec<_> = {
        let host = result.sent.as_ref().and_then(|s| url::Url::parse(&s.url).ok()).and_then(|u| u.host_str().map(str::to_string));
        match host {
            Some(host) => engine.cookies().into_iter().filter(|c| host == c.domain || host.ends_with(&format!(".{}", c.domain.trim_start_matches('.')))).collect(),
            None => Vec::new(),
        }
    };
    let failed = result.tests.iter().filter(|t| !t.passed).count();
    let mut tab = ws.ui.resp_tab;
    let tabs = [
        (RespTab::Body, None, "Body", 0),
        (RespTab::Headers, None, "Headers", response.headers.len()),
        (RespTab::Cookies, None, "Cookies", cookies.len()),
        (RespTab::Tests, None, if failed > 0 { "Tests ✕" } else { "Tests" }, result.tests.len()),
        (RespTab::Console, None, "Console", result.console.len()),
        (RespTab::Sent, None, "Sent", 0),
    ];
    widgets::tab_bar(ui, &mut tab, &tabs);
    ws.ui.resp_tab = tab;
    ui.add_space(8.0);
    if tab == RespTab::Body && !response.body.is_empty() {
        body_toolbar(ui, id, &response, &mut ws.ui.raw, &mut prefs.wrap_response, &mut ws.ui.find, actions, &p);
        ui.add_space(8.0);
    }

    let view = (tab == RespTab::Body && response.is_text && !response.body.is_empty())
        .then(|| text_view(&mut ws.ui.body_views, id, &response, ws.ui.raw));
    if let Some(view) = view.as_ref().filter(|_| ws.ui.find.open) {
        find_bar(ui, &mut ws.ui.find, view, &p);
        ui.add_space(8.0);
    }
    match tab {
        RespTab::Body => body(ui, id, &response, view, prefs.wrap_response, &mut ws.ui.find, &mut ws.ui.images, actions, &p),
        RespTab::Headers => scroll(ui, "resp-headers", |ui| {
            let rows: Vec<(String, String)> = response.headers.clone();
            pairs_table(ui, &rows, &p);
        }),
        RespTab::Cookies => scroll(ui, "resp-cookies", |ui| {
            if cookies.is_empty() {
                widgets::empty_state(ui, icon::COOKIE, "No cookies for this host", "Cookies set by responses are kept for the session and sent back automatically.");
            } else {
                for c in &cookies {
                    cookie_card(ui, c, &p);
                }
            }
            ui.add_space(8.0);
            if ui.link("Manage all cookies").clicked() {
                actions.push(Action::Show(ModalKind::Cookies));
            }
        }),
        RespTab::Tests => scroll(ui, "resp-tests", |ui| tests_list(ui, result, &p)),
        RespTab::Console => scroll(ui, "resp-console", |ui| console_list(ui, result, &p)),
        RespTab::Sent => scroll(ui, "resp-sent", |ui| sent_view(ui, id, result, actions, &p)),
    }
}

#[allow(clippy::too_many_arguments)]
fn body_toolbar(ui: &mut Ui, id: &str, response: &HttpResponse, raw: &mut bool, wrap: &mut bool, find: &mut FindState, actions: &mut Vec<Action>, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if response.is_text {
            if crate::ui::auth::segment(ui, !*raw, "Pretty").clicked() {
                *raw = false;
            }
            if crate::ui::auth::segment(ui, *raw, "Raw").clicked() {
                *raw = true;
            }
            ui.add_space(6.0);
        }
        let ct = response.content_type().unwrap_or("no content type");
        ui.label(RichText::new(ct).size(11.5).color(p.text_faint));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, icon::DOWNLOAD_SIMPLE, "Save body to a file").clicked() {
                actions.push(Action::SaveResponse(id.to_string()));
            }
            if response.is_text {
                if widgets::icon_button(ui, icon::COPY, "Copy body").clicked() {
                    actions.push(Action::CopyResponse(id.to_string()));
                }
                if widgets::icon_button_sized(ui, icon::TEXT_ALIGN_LEFT, if *wrap { "Soft wrap: on" } else { "Soft wrap: off" }, 26.0, *wrap).clicked() {
                    *wrap = !*wrap;
                }
                if widgets::icon_button_sized(ui, icon::MAGNIFYING_GLASS, &widgets::shortcut("Find (Ctrl+F)"), 26.0, find.open).clicked() {
                    if find.open {
                        find.close();
                    } else {
                        find.show();
                    }
                }
            }
        });
    });
}

/// The find bar's query field.
pub fn find_field_id() -> Id {
    Id::unique("response-find")
}

/// The query, the match count, previous and next, and close. Enter goes to
/// the next match, Shift+Enter the previous, Esc closes.
fn find_bar(ui: &mut Ui, find: &mut FindState, view: &Arc<BodyView>, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let field = find_field_id();
        if std::mem::take(&mut find.focus) {
            ui.memory_mut(|m| m.request_focus(field));
            // Select the last query, so typing replaces it.
            let mut state = egui::TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&find.query)));
            state.store(ui.ctx(), field);
        }
        let response = widgets::text_field(ui, field, &mut find.query, "Find in the body", 260.0);
        // Searched here, so the count beside the field is for what it holds.
        find.update(view);
        let (enter, escape, back) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape), i.modifiers.shift));
        if response.lost_focus() && escape {
            find.close();
            return;
        }
        if response.lost_focus() && enter {
            find.step(if back { -1 } else { 1 });
            ui.memory_mut(|m| m.request_focus(field));
        }
        ui.add_space(6.0);
        let none = find.matches.is_empty() && !find.query.is_empty();
        ui.label(RichText::new(find.count_label()).size(12.0).color(if none { p.rose } else { p.text_faint }));
        ui.add_space(4.0);
        ui.add_enabled_ui(!find.matches.is_empty(), |ui| {
            if widgets::icon_button(ui, icon::CARET_UP, "Previous match (Shift+Enter)").clicked() {
                find.step(-1);
            }
            if widgets::icon_button(ui, icon::CARET_DOWN, "Next match (Enter)").clicked() {
                find.step(1);
            }
        });
        if widgets::icon_button(ui, icon::X, "Close find (Esc)").clicked() {
            find.close();
        }
    });
}

/// How a text body is shown, worked out once per response.
fn text_view(cache: &mut std::collections::HashMap<String, BodyViewCache>, id: &str, response: &HttpResponse, raw: bool) -> Arc<BodyView> {
    let fresh = cache.get(id).is_some_and(|c| std::ptr::eq(c.body.as_ptr(), Arc::as_ptr(&response.body)) && c.raw == raw);
    if !fresh {
        let content_type = response.content_type().unwrap_or("");
        let view = body_view::view_body(&response.text(), Some(content_type), raw);
        cache.insert(id.to_string(), BodyViewCache { body: Arc::downgrade(&response.body), raw, view: Arc::new(view) });
    }
    cache.get(id).map(|c| c.view.clone()).expect("just cached")
}

fn scroll(ui: &mut Ui, salt: &str, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(ui.available_width() - 2.0);
        add(ui);
    });
}

fn idle_state(ui: &mut Ui, p: &Palette) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 70.0).max(20.0));
        let (rect, _) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::hover());
        ui.painter().rect(rect, CornerRadius::same(12), p.panel, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::PAPER_PLANE_RIGHT, theme::ui_font(21.0), p.text_faint);
        ui.add_space(12.0);
        ui.label(RichText::new("Send the request to see the response").font(theme::medium_font(13.5)).color(p.text_dim));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let w = 130.0;
            ui.add_space((ui.available_width() - w) / 2.0);
            ui.label(RichText::new("Press").size(12.0).color(p.text_faint));
            widgets::kbd(ui, &widgets::shortcut("Ctrl+Enter"));
        });
    });
}

fn sending_state(ui: &mut Ui, id: &str, started: Option<std::time::Instant>, actions: &mut Vec<Action>, p: &Palette) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 60.0).max(20.0));
        widgets::spinner(ui, 26.0);
        ui.add_space(12.0);
        let elapsed = started.map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
        ui.label(RichText::new("Sending…").font(theme::medium_font(13.5)).color(p.text_dim));
        ui.label(RichText::new(widgets::format_ms(elapsed)).font(theme::mono(12.0)).color(p.text_faint));
        ui.add_space(10.0);
        ui.allocate_ui_with_layout(vec2(100.0, 30.0), Layout::top_down(Align::Center), |ui| {
            if widgets::button(ui, Some(icon::STOP), "Cancel", Kind::Ghost).clicked() {
                actions.push(Action::Cancel(id.to_string()));
            }
        });
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
}

fn hint_for(error: &str) -> &'static str {
    let e = error.to_lowercase();
    if e.contains("unresolved variable") {
        "Define the variable in the active environment (Ctrl+E) or in the collection's variables."
    } else if e.contains("could not resolve host") {
        "Check the host name, and that you're online. A typo in a {{base_url}} variable is a common cause."
    } else if e.contains("connection refused") {
        "Nothing is listening there. Is the server running, and on that port?"
    } else if e.contains("tls") || e.contains("certificate") {
        "For a self-signed certificate, turn off TLS verification in Settings (Ctrl+,)."
    } else if e.contains("timed out") {
        "The server took too long. The timeout can be raised in Settings (Ctrl+,)."
    } else if e.contains("script") {
        "Fix the script and send again. Its console output is below."
    } else if e.contains("no url") {
        "Type a URL in the bar above."
    } else {
        ""
    }
}

fn error_state(ui: &mut Ui, result: &ExecResult, p: &Palette) {
    let message = result.error.clone().unwrap_or_else(|| "No response".into());
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(p.rose_soft)
        .stroke(Stroke::new(1.0, p.rose.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING_OCTAGON).size(20.0).color(p.rose));
                ui.label(RichText::new(if message.contains("cancelled") { "Cancelled" } else { "The request didn't complete" }).font(theme::semibold_font(14.0)));
            });
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(&message).font(theme::mono(12.5)).color(p.text)).wrap().selectable(true));
            let hint = hint_for(&message);
            if !hint.is_empty() {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(hint).size(12.5).color(p.text_dim)).wrap());
            }
        });
}

fn strip(ui: &mut Ui, _p: &Palette, glyph: &str, text: &str, fg: egui::Color32, bg: egui::Color32) {
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(7)).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(glyph).color(fg));
            ui.add(egui::Label::new(RichText::new(text).size(12.5)).wrap().selectable(true));
        });
    });
}

fn status_line(ui: &mut Ui, result: &ExecResult, response: &HttpResponse, p: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (fg, bg) = p.status(response.status);
        widgets::pill(ui, &format!("{} {}", response.status, response.status_text), fg, bg);
        let stat = |ui: &mut Ui, glyph: &str, text: String, tip: String| {
            ui.label(RichText::new(format!("{glyph} {text}")).size(12.5).color(p.text_dim)).on_hover_text(tip);
        };
        let t = &response.timing;
        stat(ui, icon::TIMER, widgets::format_ms(t.total_ms), format!("Total {}\nFirst byte {}", widgets::format_ms(t.total_ms), widgets::format_ms(t.first_byte_ms)));
        stat(ui, icon::DATABASE, widgets::format_size(response.body_size), format!("{} bytes", response.body_size));
        if !response.redirects.is_empty() {
            let tip = response.redirects.join("\n");
            stat(ui, icon::ARROW_BEND_DOWN_RIGHT, format!("{} redirect{}", response.redirects.len(), if response.redirects.len() == 1 { "" } else { "s" }), tip);
        }
        ui.label(RichText::new(&response.version).size(11.5).color(p.text_faint));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !result.tests.is_empty() {
                let passed = result.tests.iter().filter(|t| t.passed).count();
                let total = result.tests.len();
                if passed == total {
                    widgets::pill(ui, &format!("{} {passed}/{total} passed", icon::CHECK), p.green, p.green_soft);
                } else {
                    widgets::pill(ui, &format!("{} {} failed", icon::X, total - passed), p.rose, p.rose_soft);
                }
            }
        });
    });
}

/// Most pixels an image may have to be shown. Decoding takes 4 bytes a
/// pixel, and a 25 MB PNG can claim billions.
const MAX_IMAGE_PIXELS: u64 = 40_000_000;

/// Whether an image of this size can be shown, or why not. A side past the
/// GPU's texture limit (often 8192) crashed the app.
pub(crate) fn image_fits(size: Option<(u32, u32)>, max_side: usize) -> Result<(), String> {
    let Some((w, h)) = size else {
        return Err("api-man can't read this image's format to show it".into());
    };
    if w as usize > max_side || h as usize > max_side {
        return Err(format!("{w} × {h} px is larger than this screen's graphics can show ({max_side} px a side)"));
    }
    if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
        return Err(format!("{w} × {h} px is too many pixels to show"));
    }
    Ok(())
}

/// The URI an image response is shown under, or why it isn't shown. Its
/// bytes are handed to egui once, not copied every frame; the old
/// response's image is forgotten. The size is read from the header first.
fn image_uri(
    ctx: &egui::Context,
    images: &mut std::collections::HashMap<String, ImageCache>,
    id: &str,
    response: &HttpResponse,
    content_type: &str,
) -> Result<String, String> {
    if let Some(image) = images.get(id).filter(|i| i.is_of(&response.body)) {
        return image.shown.clone();
    }
    if let Some(ImageCache { shown: Ok(uri), .. }) = images.remove(id) {
        ctx.forget_image(&uri);
    }
    let size = image::ImageReader::new(std::io::Cursor::new(response.body.as_slice()))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok());
    let shown = image_fits(size, ctx.input(|i| i.max_texture_side)).map(|()| {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // The extension tells the loaders the format.
        let mime = content_type.split(';').next().unwrap_or("").trim();
        let uri = format!("bytes://response-{n}-{}", mime.replace('/', "."));
        ctx.include_bytes(uri.clone(), response.body.to_vec());
        uri
    });
    images.insert(id.to_string(), ImageCache { body: Arc::downgrade(&response.body), shown: shown.clone() });
    shown
}

#[allow(clippy::too_many_arguments)]
fn body(
    ui: &mut Ui,
    id: &str,
    response: &HttpResponse,
    view: Option<Arc<BodyView>>,
    wrap_pref: bool,
    find: &mut FindState,
    images: &mut std::collections::HashMap<String, ImageCache>,
    actions: &mut Vec<Action>,
    p: &Palette,
) {
    if response.body.is_empty() {
        widgets::empty_state(ui, icon::FILE_DASHED, "Empty body", "The response has no content.");
        return;
    }
    let content_type = response.content_type().unwrap_or("").to_string();
    let Some(view) = view.filter(|_| response.is_text) else {
        let mut not_shown = None;
        if content_type.starts_with("image/") && !content_type.contains("svg") {
            match image_uri(ui.ctx(), images, id, response, &content_type) {
                Ok(uri) => {
                    egui::ScrollArea::both().id_salt("img").auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(egui::Image::new(uri).max_width(ui.available_width()).corner_radius(6));
                        ui.add_space(8.0);
                        ui.label(RichText::new(format!("{content_type} · {}", widgets::format_size(response.body.len()))).size(12.0).color(p.text_faint));
                    });
                    return;
                }
                Err(why) => not_shown = Some(why),
            }
        }
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            let title = if not_shown.is_some() { "Image not shown" } else { "Binary response" };
            let mut detail = format!("{} · {}", if content_type.is_empty() { "unknown type" } else { &content_type }, widgets::format_size(response.body.len()));
            if let Some(why) = &not_shown {
                detail = format!("{why}. {detail}");
            }
            widgets::empty_state(ui, icon::FILE_ARCHIVE, title, &detail);
            ui.add_space(10.0);
            ui.allocate_ui_with_layout(vec2(140.0, 30.0), Layout::top_down(Align::Center), |ui| {
                if widgets::button(ui, Some(icon::DOWNLOAD_SIMPLE), "Save to file", Kind::Ghost).clicked() {
                    actions.push(Action::SaveResponse(id.to_string()));
                }
            });
        });
        return;
    };

    if let Some(notice) = &view.notice {
        ui.label(RichText::new(format!("{}  {notice}", icon::INFO)).size(12.0).color(p.text_faint));
        ui.add_space(6.0);
    }
    let mut text: &str = view.text.as_str();
    let (marks, current) = if find.open { (find.matches.as_slice(), find.chars.get(find.current).cloned()) } else { (&[][..], None) };
    code_editor::show(
        ui,
        ("response-body", id),
        &mut text,
        EditorOptions { lang: view.lang, wrap: view.wrap && wrap_pref, highlight: true, marks, current, reveal: find.reveal, ..Default::default() },
    );
    find.reveal = false;
}

fn pairs_table(ui: &mut Ui, rows: &[(String, String)], p: &Palette) {
    let width = ui.available_width();
    let key_w = (width * 0.34).clamp(120.0, 260.0);
    egui::Frame::new().stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(7)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, (k, v)) in rows.iter().enumerate() {
            let bg = if i % 2 == 0 { p.raised } else { p.panel };
            egui::Frame::new().fill(bg).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_width(width - 22.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui(vec2(key_w, 18.0), |ui| {
                        ui.add(egui::Label::new(RichText::new(k).font(theme::medium_font(12.5)).color(p.text_dim)).selectable(true).wrap());
                    });
                    ui.add(egui::Label::new(RichText::new(v).font(theme::mono(12.0))).selectable(true).wrap());
                });
            });
        }
    });
}

fn cookie_card(ui: &mut Ui, c: &apiman_core::http::engine::CookieInfo, p: &Palette) {
    egui::Frame::new().fill(p.raised).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(7)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(&c.name).font(theme::semibold_font(12.5)));
            ui.label(RichText::new(format!("{}{}", c.domain, c.path)).size(12.0).color(p.text_faint));
            if c.secure {
                widgets::pill(ui, "Secure", p.text_dim, p.hover);
            }
            if c.http_only {
                widgets::pill(ui, "HttpOnly", p.text_dim, p.hover);
            }
        });
        ui.add(egui::Label::new(RichText::new(apiman_core::credentials::MASK).font(theme::mono(12.0))).selectable(true).wrap());
        if let Some(exp) = &c.expires {
            ui.label(RichText::new(format!("Expires {exp}")).size(11.5).color(p.text_faint));
        }
    });
    ui.add_space(6.0);
}

pub fn tests_list(ui: &mut Ui, result: &ExecResult, p: &Palette) {
    if result.tests.is_empty() {
        widgets::empty_state(ui, icon::CHECK_SQUARE, "No tests ran", "Add pm.test() calls to the post-response script, or expressions in the Tests tab.");
        return;
    }
    for test in &result.tests {
        let (glyph, color) = if test.passed { (icon::CHECK_CIRCLE, p.green) } else { (icon::X_CIRCLE, p.rose) };
        egui::Frame::new().inner_margin(egui::Margin::symmetric(4, 5)).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(glyph).size(15.0).color(color));
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(&test.name).size(13.0)).wrap().selectable(true));
                    if let Some(error) = &test.error {
                        ui.add(egui::Label::new(RichText::new(error).font(theme::mono(12.0)).color(p.rose)).wrap().selectable(true));
                    }
                });
            });
        });
        widgets::divider(ui);
    }
}

pub fn console_list(ui: &mut Ui, result: &ExecResult, p: &Palette) {
    if result.console.is_empty() {
        widgets::empty_state(ui, icon::TERMINAL, "Nothing logged", "console.log() output from this request's scripts shows up here.");
        return;
    }
    egui::Frame::new().fill(p.inset).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(7)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for line in &result.console {
            let (glyph, color) = match line.level {
                LogLevel::Error => (icon::X_CIRCLE, p.rose),
                LogLevel::Warn => (icon::WARNING, p.amber),
                LogLevel::Info => (icon::INFO, p.blue),
                LogLevel::Log => (icon::CARET_RIGHT, p.text_faint),
            };
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(glyph).size(12.0).color(color));
                ui.add(egui::Label::new(RichText::new(&line.text).font(theme::mono(12.0))).wrap().selectable(true));
            });
        }
    });
}

fn sent_view(ui: &mut Ui, id: &str, result: &ExecResult, actions: &mut Vec<Action>, p: &Palette) {
    let Some(sent) = &result.sent else {
        widgets::empty_state(ui, icon::PAPER_PLANE_RIGHT, "Nothing was sent", "");
        return;
    };
    ui.horizontal(|ui| {
        let m = apiman_core::HttpMethod::parse(&sent.method).unwrap_or_default();
        ui.label(RichText::new(&sent.method).font(theme::semibold_font(13.0)).color(p.method(m)));
        ui.add(egui::Label::new(RichText::new(&sent.url).font(theme::mono(12.5))).wrap().selectable(true));
    });
    ui.add_space(8.0);
    widgets::caption(ui, "Headers");
    ui.add_space(4.0);
    pairs_table(ui, &sent.headers, p);
    if let Some(body) = sent.body_text() {
        ui.add_space(12.0);
        widgets::caption(ui, "Body");
        ui.add_space(4.0);
        let mut text: &str = &body;
        let lang = if body.trim_start().starts_with(['{', '[']) { code_editor::Lang::Json } else { code_editor::Lang::Plain };
        code_editor::show(ui, ("sent-body", id), &mut text, EditorOptions { lang, height: Some(220.0), ..Default::default() });
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if widgets::button(ui, Some(icon::TERMINAL_WINDOW), "Copy as cURL", Kind::Ghost).clicked() {
            actions.push(Action::Copy(apiman_core::codegen::snippet(apiman_core::codegen::SnippetLang::Curl, sent)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> HttpResponse {
        let mut bytes = Vec::new();
        image::RgbaImage::new(w, h).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        HttpResponse { body: Arc::new(bytes), ..HttpResponse::default() }
    }

    /// A side past the GPU's texture limit crashed the app; the size is
    /// read from the header, and only images that fit go to egui.
    #[test]
    fn only_images_that_fit_are_handed_to_egui() {
        let ctx = egui::Context::default();
        let max = ctx.input(|i| i.max_texture_side);
        let mut images = std::collections::HashMap::new();
        let small = png(10, 10);
        assert!(image_uri(&ctx, &mut images, "a", &small, "image/png").is_ok());
        let wide = png(max as u32 + 1, 1);
        let err = image_uri(&ctx, &mut images, "a", &wide, "image/png").unwrap_err();
        assert!(err.contains("larger than"), "{err}");
        assert!(image_uri(&ctx, &mut images, "b", &HttpResponse { body: Arc::new(b"\x89PNG garbage".to_vec()), ..HttpResponse::default() }, "image/png").is_err());
        assert_eq!(image_fits(Some((8000, 8000)), 16384), Err("8000 × 8000 px is too many pixels to show".into()));
        assert_eq!(image_fits(Some((6000, 6000)), 8192), Ok(()));
    }
}
