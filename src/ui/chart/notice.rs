//! A short message over the bottom of the window: what a chart command did, why it did not, or
//! that something is still going on. It never takes the pointer, and the workspace that raised it
//! drops it after a few seconds (a progress notice stays for as long as the work does).

use crate::ui::accessibility;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::theme;
use eframe::egui::{
    self, Align, Align2, Context, Id, Margin, Order, Role, Sense, Ui, epaint::text::LayoutJob,
    pos2, vec2,
};
use std::ops::Range;

pub struct SignedAmount {
    range: Range<usize>,
    positive: bool,
}

impl SignedAmount {
    pub fn in_text(text: &str, amount: &str) -> Option<Self> {
        let positive = match amount.chars().next()? {
            '+' => true,
            '−' | '-' => false,
            _ => return None,
        };
        let start = text.find(amount)?;
        Some(Self {
            range: start..start + amount.len(),
            positive,
        })
    }
}

/// What leads the message.
enum Lead<'a> {
    Icon(Icon, egui::Color32, Option<&'a SignedAmount>),
    /// The candle indicator over the message: work is in progress.
    Progress,
}

/// The side of the candle indicator in a progress notice, and the room between it and the text.
const INDICATOR: f32 = 48.0;
const INDICATOR_GAP: f32 = 10.0;
/// A progress message wraps at this width, so the slow-connection one does not run across the
/// window.
const PROGRESS_TEXT_WIDTH: f32 = 280.0;

/// A notice for what a chart command did (a check) or why it did not (a warning).
pub fn show(ctx: &Context, id: Id, text: &str, error: bool, amount: Option<&SignedAmount>) {
    let lead = if error {
        Lead::Icon(Icon::TriangleFill, kit::ORANGE, None)
    } else {
        Lead::Icon(Icon::Check, theme::text_secondary(), amount)
    };
    area(ctx, id, text, lead, 0.0);
}

/// How far above the bottom a notice sits, and how much higher a progress notice goes when a
/// result is shown too, so the two are read together rather than one over the other.
const BOTTOM: f32 = 32.0;
const RAISED: f32 = 52.0;

/// A notice for work that is still going on: the candle indicator over the message, so it is
/// never taken for a result. It keeps the window repainting for as long as it is shown, so the
/// candles scroll smoothly.
/// `above_a_notice`: a result is on screen as well, and this sits over it.
pub fn show_progress(ctx: &Context, id: Id, text: &str, above_a_notice: bool) {
    let lift = if above_a_notice { RAISED } else { 0.0 };
    area(ctx, id, text, Lead::Progress, lift);
    ctx.request_repaint();
}

fn area(ctx: &Context, id: Id, text: &str, lead: Lead<'_>, lift: f32) {
    // Above sheets as well as the chart: the Studio's "Saved …" must not be hidden by its own
    // window, and a notice takes no pointer, so it hides nothing a sheet needs.
    egui::Area::new(id)
        .order(Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -(BOTTOM + lift)))
        .interactable(false)
        .show(ctx, |ui| {
            let margin = match lead {
                Lead::Icon(..) => Margin::symmetric(14, 9),
                Lead::Progress => Margin::symmetric(22, 16),
            };
            kit::menu_frame()
                .inner_margin(margin)
                .show(ui, |ui| match lead {
                    Lead::Icon(icon, color, amount) => result(ui, text, icon, color, amount),
                    Lead::Progress => progress(ui, text),
                });
        });
}

/// One line: an icon, then what happened.
fn result(
    ui: &mut Ui,
    text: &str,
    icon: Icon,
    color: egui::Color32,
    amount: Option<&SignedAmount>,
) {
    ui.horizontal(|ui| {
        icons::inline(ui, icon, 12.0, color);
        let response = if let Some(amount) = amount {
            let normal = egui::TextFormat {
                font_id: egui::FontId::proportional(size::BODY),
                color: theme::text_primary(),
                coords: egui::epaint::text::VariationCoords::new([("wght", REGULAR)]),
                ..Default::default()
            };
            let ink = if amount.positive {
                theme::up()
            } else {
                theme::down()
            };
            let mut job = LayoutJob::default();
            job.append(&text[..amount.range.start], 0.0, normal.clone());
            job.append(
                &text[amount.range.clone()],
                0.0,
                egui::TextFormat {
                    color: ink,
                    ..normal.clone()
                },
            );
            job.append(&text[amount.range.end..], 0.0, normal);
            ui.label(job)
        } else {
            ui.label(kit::text(text, size::BODY, REGULAR, theme::text_primary()))
        };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    });
}

/// The candle indicator with the message centred under it, the card only as wide as the text.
fn progress(ui: &mut Ui, text: &str) {
    let mut job = LayoutJob::simple(
        text.to_owned(),
        egui::FontId::proportional(size::BODY),
        theme::text_primary(),
        PROGRESS_TEXT_WIDTH,
    );
    job.halign = Align::Center;
    let galley = ui.painter().layout_job(job);
    let width = galley.size().x.max(INDICATOR);
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, INDICATOR + INDICATOR_GAP + galley.size().y),
        Sense::hover(),
    );
    LoadingIndicator::new().size(INDICATOR).paint_at(
        ui,
        egui::Rect::from_center_size(
            pos2(rect.center().x, rect.top() + INDICATOR / 2.0),
            vec2(INDICATOR, INDICATOR),
        ),
    );
    ui.painter().galley(
        pos2(rect.center().x, rect.top() + INDICATOR + INDICATOR_GAP),
        galley,
        theme::text_primary(),
    );
    accessibility::label_as(response, Role::Label, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, body: impl FnMut(&Context)) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 400.0),
            )),
            ..Default::default()
        };
        let mut body = body;
        let mut out = ctx.run_ui(raw, |ui| body(ui.ctx()));
        out.textures_delta.clear();
        out
    }

    fn id() -> Id {
        Id::unique("notice-test")
    }

    /// How soon a notice asks for the next frame once it has settled (a new area is laid out
    /// over a few frames first).
    fn settled_repaint(show: impl Fn(&Context)) -> std::time::Duration {
        let ctx = Context::default();
        let mut out = None;
        for step in 0..8 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                )),
                time: Some(f64::from(step) * 0.1),
                ..Default::default()
            };
            let mut frame = ctx.run_ui(raw, |ui| show(ui.ctx()));
            frame.textures_delta.clear();
            out = Some(frame);
        }
        assert!(
            ctx.memory(|memory| memory.area_rect(id())).is_some(),
            "the notice is drawn"
        );
        out.expect("frames")
            .viewport_output
            .values()
            .map(|viewport| viewport.repaint_delay)
            .min()
            .expect("a viewport")
    }

    #[test]
    fn a_progress_notice_keeps_the_window_painting_so_the_candles_scroll() {
        let delay = settled_repaint(|ctx| show_progress(ctx, id(), "Uploading to ImgBB…", false));
        assert!(delay < std::time::Duration::from_millis(100), "{delay:?}");
    }

    #[test]
    fn a_result_notice_does_not_keep_the_window_repainting() {
        let delay = settled_repaint(|ctx| show(ctx, id(), "Link copied", false, None));
        assert!(
            delay >= std::time::Duration::from_millis(100),
            "a message that is finished needs no animation: {delay:?}"
        );
    }

    #[test]
    fn a_progress_notice_leaves_the_pointer_to_the_window_below() {
        let ctx = Context::default();
        frame(&ctx, |ctx| {
            show_progress(ctx, id(), "Uploading to ImgBB…", false)
        });
        // Where the notice sits, the pointer is still the window's.
        let rect = ctx.memory(|memory| memory.area_rect(id())).expect("drawn");
        assert!(
            !ctx.layer_id_at(rect.center())
                .is_some_and(|layer| layer.id == id()),
            "an interactable(false) area is never picked by the pointer"
        );
    }

    /// The notices in both themes: an upload in progress (fast and slow), then a result and a
    /// warning for comparison. `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// gallery_of_the_notices -- --ignored` writes them.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_notices() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{self, AppTheme};
        if gallery_dir().is_none() {
            return;
        }
        let _restore = theme::RestoreDefaultTheme;
        type Notice = fn(&Context);
        let cases: [(&str, Notice); 6] = [
            ("notice-progress", |ctx| {
                show_progress(ctx, Id::unique("n"), "Uploading to ImgBB…", false);
            }),
            ("notice-progress-slow", |ctx| {
                show_progress(
                    ctx,
                    Id::unique("n"),
                    "Still uploading to ImgBB… a slow connection can take a while",
                    false,
                );
            }),
            ("notice-result", |ctx| {
                show(ctx, Id::unique("n"), "Link copied", false, None);
            }),
            ("notice-error", |ctx| {
                show(
                    ctx,
                    Id::unique("n"),
                    "Could not reach ImgBB. Check your connection.",
                    true,
                    None,
                );
            }),
            ("notice-profit", |ctx| {
                let text = "Position closed: +5,000 IDR";
                let amount = SignedAmount::in_text(text, "+5,000 IDR");
                show(ctx, Id::unique("n"), text, false, amount.as_ref());
            }),
            ("notice-loss", |ctx| {
                let text = "Position closed: −5,000 IDR";
                let amount = SignedAmount::in_text(text, "−5,000 IDR");
                show(ctx, Id::unique("n"), text, false, amount.as_ref());
            }),
        ];
        for (suffix, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (name, notice) in cases {
                let mut screen = Screen::new(egui::vec2(560.0, 120.0));
                theme::apply(&screen.ctx, app_theme);
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| notice(ui.ctx())));
                }
                screen.save(&format!("{name}-{suffix}"), last.expect("a frame"));
            }
        }
    }
}
