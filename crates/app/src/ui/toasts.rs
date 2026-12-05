//! Short notices in the bottom-right corner that fade on their own.

use std::time::Duration;

use egui::{Align2, Context, CornerRadius, Id, Order, RichText, Sense, Stroke, vec2};

use crate::app::{App, ToastKind};
use crate::theme::{self, Palette};
use crate::widgets::icon;

fn lifetime(kind: ToastKind) -> Duration {
    match kind {
        ToastKind::Error => Duration::from_secs(8),
        _ => Duration::from_millis(3500),
    }
}

pub fn show(app: &mut App, ctx: &Context) {
    app.toasts.retain(|t| t.born.elapsed() < lifetime(t.kind));
    if app.toasts.is_empty() {
        return;
    }
    let p = Palette::of(ctx);
    let mut dismiss = None;
    egui::Area::new(Id::unique("toasts")).order(Order::Tooltip).anchor(Align2::RIGHT_BOTTOM, vec2(-18.0, -18.0)).interactable(true).show(ctx, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        for toast in app.toasts.iter().rev().take(5).collect::<Vec<_>>().into_iter().rev() {
            let (glyph, color) = match toast.kind {
                ToastKind::Info => (icon::INFO, p.blue),
                ToastKind::Success => (icon::CHECK_CIRCLE, p.green),
                ToastKind::Error => (icon::WARNING_CIRCLE, p.rose),
            };
            let left = lifetime(toast.kind).saturating_sub(toast.born.elapsed());
            let fade = (left.as_secs_f32() / 0.3).min(1.0);
            let r = egui::Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(10))
                .shadow(ctx.global_style().visuals.popup_shadow)
                .inner_margin(egui::Margin::symmetric(14, 11))
                .multiply_with_opacity(fade)
                .show(ui, |ui| {
                    ui.set_max_width(380.0);
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(glyph).size(16.0).color(color));
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(egui::Label::new(RichText::new(&toast.text).font(theme::medium_font(13.0))).wrap());
                            if !toast.detail.is_empty() {
                                ui.add(egui::Label::new(RichText::new(&toast.detail).size(11.5).color(p.text_faint)).wrap());
                            }
                        });
                    });
                })
                .response;
            if r.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                dismiss = Some(toast.id);
            }
        }
    });
    if let Some(id) = dismiss {
        app.toasts.retain(|t| t.id != id);
    }
    ctx.request_repaint_after(Duration::from_millis(100));
}
