//! The collection runner: progress, a summary, and one row per executed request.

use egui::{Align, Align2, CornerRadius, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, vec2};

use apiman_core::http::runner::RunOptions;

use crate::app::{Action, App, RunState};
use crate::theme::{self, Palette};
use crate::widgets::{self, icon, Kind};

pub fn show(app: &mut App, ui: &mut Ui) {
    let p = Palette::of(ui.ctx());
    let App { ws, actions, .. } = app;
    let Some(ws) = ws.as_mut() else { return };
    let root = ws.root().to_path_buf();
    let Some(run) = ws.run.as_mut() else {
        widgets::empty_state(ui, icon::PLAY_CIRCLE, "No run yet", "Run the whole collection, or a folder from its menu.");
        ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            ui.allocate_ui_with_layout(vec2(170.0, 30.0), Layout::top_down(Align::Center), |ui| {
                if widgets::button(ui, Some(icon::PLAY), "Run collection…", Kind::Primary).clicked() {
                    actions.push(Action::SetupRun(root.clone()));
                }
            });
        });
        return;
    };

    egui::Frame::new().inner_margin(egui::Margin { left: 22, right: 22, top: 18, bottom: 12 }).show(ui, |ui| {
        header(ui, run, actions, &p);
        ui.add_space(14.0);
        progress(ui, run, &p);
        ui.add_space(14.0);
        summary(ui, run, &p);
    });
    widgets::divider(ui);
    egui::ScrollArea::vertical().id_salt("run-results").auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 14, top: 8, bottom: 16 }).show(ui, |ui| {
            results(ui, run, actions, &p);
        });
    });
    if run.running() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

fn header(ui: &mut Ui, run: &RunState, actions: &mut Vec<Action>, p: &Palette) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon::PLAY_CIRCLE).size(22.0).color(p.accent));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(widgets::strong(&run.label, 16.0));
            let o = &run.options;
            let mut bits = vec![format!("{} request{}", run.per_iteration, if run.per_iteration == 1 { "" } else { "s" })];
            if o.iterations > 1 {
                bits.push(format!("{} iterations", o.iterations));
            }
            if o.delay_ms > 0 {
                bits.push(format!("{} ms delay", o.delay_ms));
            }
            if o.stop_on_failure {
                bits.push("stops on failure".into());
            }
            ui.label(RichText::new(bits.join(" · ")).size(12.0).color(p.text_faint));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if run.running() {
                if widgets::button(ui, Some(icon::STOP), "Stop", Kind::Danger).clicked() {
                    actions.push(Action::StopRun);
                }
            } else {
                if widgets::button(ui, Some(icon::ARROW_CLOCKWISE), "Run again", Kind::Primary).clicked() {
                    actions.push(Action::StartRun(run.target.clone(), run.options.clone()));
                }
                if widgets::button(ui, Some(icon::SLIDERS_HORIZONTAL), "Change…", Kind::Ghost).clicked() {
                    actions.push(Action::SetupRun(run.target.clone()));
                }
            }
        });
    });
}

fn progress(ui: &mut Ui, run: &RunState, p: &Palette) {
    let total = (run.per_iteration * run.options.iterations.max(1)).max(1);
    let done = run.rows.len();
    let fraction = if run.summary.is_some() { 1.0 } else { (done as f32 / total as f32).min(1.0) };
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(3), p.hover);
    let any_failed = run.rows.iter().any(|r| r.result.failed() > 0 || r.result.error.is_some());
    let fill = if run.stopped { p.text_faint } else if any_failed { p.rose } else { p.green };
    let filled = Rect::from_min_size(rect.min, vec2(rect.width() * fraction, rect.height()));
    ui.painter().rect_filled(filled, CornerRadius::same(3), fill);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let status = if run.stopped {
            "Stopped".to_string()
        } else if run.summary.is_some() {
            "Finished".to_string()
        } else {
            match &run.current {
                Some(name) => format!("Running \u{201c}{name}\u{201d}"),
                None => "Starting…".to_string(),
            }
        };
        if run.running() {
            widgets::spinner(ui, 12.0);
        }
        ui.label(RichText::new(status).size(12.5).color(p.text_dim));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let end = run.finished.unwrap_or_else(std::time::Instant::now);
            let elapsed = end.duration_since(run.started).as_secs_f64() * 1000.0;
            ui.label(RichText::new(format!("{done} done · {}", widgets::format_ms(elapsed))).size(12.0).color(p.text_faint));
        });
    });
}

fn summary(ui: &mut Ui, run: &RunState, p: &Palette) {
    let mut passed = 0;
    let mut failed = 0;
    let mut errored = 0;
    let mut skipped = 0;
    let mut tests = 0;
    let mut tests_failed = 0;
    for row in &run.rows {
        let r = &row.result;
        tests += r.tests.len();
        tests_failed += r.tests.iter().filter(|t| !t.passed).count();
        if r.skipped {
            skipped += 1;
        } else if r.error.is_some() && r.response.is_none() {
            errored += 1;
        } else if r.failed() > 0 || r.error.is_some() {
            failed += 1;
        } else {
            passed += 1;
        }
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        stat_card(ui, p, "Passed", passed, p.green);
        stat_card(ui, p, "Failed", failed, p.rose);
        stat_card(ui, p, "Errors", errored, p.amber);
        stat_card(ui, p, "Skipped", skipped, p.text_faint);
        if tests > 0 {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{} of {tests} test{} passed", tests - tests_failed, if tests == 1 { "" } else { "s" })).size(12.5).color(p.text_dim));
        }
    });
}

fn stat_card(ui: &mut Ui, p: &Palette, label: &str, n: usize, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(104.0, 52.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(9), p.raised, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
    ui.painter().text(Pos2::new(rect.left() + 12.0, rect.top() + 17.0), Align2::LEFT_CENTER, label, theme::medium_font(11.5), p.text_faint);
    let c = if n == 0 { p.text_faint } else { color };
    ui.painter().text(Pos2::new(rect.left() + 12.0, rect.top() + 36.0), Align2::LEFT_CENTER, n.to_string(), theme::semibold_font(18.0), c);
}

fn results(ui: &mut Ui, run: &mut RunState, actions: &mut Vec<Action>, p: &Palette) {
    if run.rows.is_empty() {
        ui.add_space(20.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Results appear here as each request finishes.").color(p.text_faint));
        });
        return;
    }
    let multi = run.options.iterations > 1;
    let mut last_iteration = usize::MAX;
    let mut toggle = None;
    for (index, row) in run.rows.iter().enumerate() {
        if multi && row.iteration != last_iteration {
            last_iteration = row.iteration;
            ui.add_space(8.0);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            if ui.is_rect_visible(rect) {
                // As widgets::caption draws it, without laying out a widget.
                let mut job = egui::text::LayoutJob::default();
                let format = egui::TextFormat { font_id: theme::semibold_font(10.5), color: p.text_faint, extra_letter_spacing: 0.6, ..Default::default() };
                job.append(&format!("ITERATION {}", row.iteration + 1), 0.0, format);
                let galley = ui.painter().layout_job(job);
                let at = Pos2::new(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0);
                ui.painter().galley(at, galley, p.text_faint);
            }
            ui.add_space(2.0);
        }
        let r = &row.result;
        let open = run.selected == Some(index);
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
        // Thousands of rows: one scrolled out of view keeps its space only.
        if !open && !ui.is_rect_visible(rect) && !response.context_menu_opened() {
            continue;
        }
        if response.hovered() || open {
            ui.painter().rect_filled(rect, CornerRadius::same(7), if open { p.accent_soft } else { p.hover });
        }
        let cy = rect.center().y;
        let mut x = rect.left() + 10.0;
        ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }, theme::ui_font(11.0), p.text_faint);
        x += 18.0;

        // Outcome icon
        let (glyph, color) = if r.skipped {
            (icon::SKIP_FORWARD, p.text_faint)
        } else if r.error.is_some() && r.response.is_none() {
            (icon::WARNING_CIRCLE, p.amber)
        } else if r.failed() > 0 || r.error.is_some() {
            (icon::X_CIRCLE, p.rose)
        } else {
            (icon::CHECK_CIRCLE, p.green)
        };
        ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, glyph, theme::ui_font(15.0), color);
        x += 24.0;

        let method = r.sent.as_ref().and_then(|s| apiman_core::HttpMethod::parse(&s.method));
        if let Some(m) = method {
            let label = match m {
                apiman_core::HttpMethod::Delete => "DEL",
                apiman_core::HttpMethod::Options => "OPT",
                m => m.as_str(),
            };
            ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, label, theme::semibold_font(10.5), p.method(m));
        }
        x += 46.0;
        ui.painter().text(Pos2::new(x, cy), Align2::LEFT_CENTER, &r.request_name, theme::medium_font(13.0), p.text);

        // Right side: status, time, tests
        let mut right = rect.right() - 12.0;
        if let Some(resp) = &r.response {
            ui.painter().text(Pos2::new(right, cy), Align2::RIGHT_CENTER, widgets::format_ms(resp.timing.total_ms), theme::ui_font(12.0), p.text_faint);
            right -= 70.0;
            let (fg, bg) = p.status(resp.status);
            let text = resp.status.to_string();
            let g = ui.painter().layout_no_wrap(text, theme::semibold_font(11.0), fg);
            let pill = Rect::from_min_size(Pos2::new(right - g.size().x - 14.0, cy - 10.0), vec2(g.size().x + 14.0, 20.0));
            ui.painter().rect_filled(pill, CornerRadius::same(10), bg);
            ui.painter().galley(pill.center() - g.size() / 2.0, g, fg);
            right = pill.left() - 12.0;
        } else if r.skipped {
            ui.painter().text(Pos2::new(right, cy), Align2::RIGHT_CENTER, "skipped", theme::ui_font(12.0), p.text_faint);
            right -= 70.0;
        }
        if !r.tests.is_empty() {
            let passed = r.tests.iter().filter(|t| t.passed).count();
            let color = if passed == r.tests.len() { p.green } else { p.rose };
            ui.painter().text(Pos2::new(right, cy), Align2::RIGHT_CENTER, format!("{passed}/{} tests", r.tests.len()), theme::ui_font(12.0), color);
        }
        if response.clicked() {
            toggle = Some(index);
        }
        let request_id = r.request_id.clone();
        response.context_menu(|ui| {
            if widgets::menu_item(ui, icon::ARROW_SQUARE_OUT, "Open request", false) {
                actions.push(Action::OpenRequest(request_id.clone()));
            }
        });

        if open {
            egui::Frame::new().inner_margin(egui::Margin { left: 52, right: 12, top: 4, bottom: 10 }).show(ui, |ui| {
                ui.set_width(width - 64.0);
                if let Some(sent) = &r.sent {
                    ui.add(egui::Label::new(RichText::new(&sent.url).font(theme::mono(12.0)).color(p.text_dim)).wrap().selectable(true));
                    ui.add_space(6.0);
                }
                if let Some(error) = &r.error {
                    ui.add(egui::Label::new(RichText::new(format!("{}  {error}", icon::WARNING)).color(p.rose)).wrap().selectable(true));
                    ui.add_space(6.0);
                }
                if !r.tests.is_empty() {
                    crate::ui::response::tests_list(ui, r, p);
                }
                if !r.console.is_empty() {
                    ui.add_space(6.0);
                    crate::ui::response::console_list(ui, r, p);
                }
                if r.tests.is_empty() && r.console.is_empty() && r.error.is_none() {
                    ui.label(RichText::new("No tests or console output.").size(12.0).color(p.text_faint));
                }
            });
        }
    }
    if let Some(i) = toggle {
        run.selected = if run.selected == Some(i) { None } else { Some(i) };
    }
}

/// Parses the run-setup fields into options, or says what's wrong.
pub fn parse_options(iterations: &str, delay: &str, stop_on_failure: bool) -> Result<RunOptions, String> {
    let iterations: usize = iterations.trim().parse().ok().filter(|n| (1..=1000).contains(n)).ok_or("Iterations must be a number from 1 to 1000")?;
    let delay_ms: u64 = delay.trim().parse().ok().filter(|n| *n <= 60_000).ok_or("Delay must be 0 to 60000 ms")?;
    Ok(RunOptions { iterations, delay_ms, stop_on_failure })
}
