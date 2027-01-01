//! What the Inputs, Problems and Report tabs say while they have nothing to show, laid out like the Logs
//! and Profile tabs' introductions: a picture, what the tab is for, three numbered steps and an
//! example of what it will hold.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::pine::logs_view::{centered, intro, step};
use crate::ui::{kit, theme};
use eframe::egui::{
    self, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

/// The Inputs tab with a script that declares no inputs.
pub fn inputs(ui: &mut Ui) {
    centered(ui, |ui| {
        intro(
            ui,
            tr!("Tune a script without editing it"),
            tr!("This script has no inputs yet."),
            |ui| {
                step(ui, 1, |ui| {
                    ui.label(muted(tr!(
                        "Declare one in the script with input.int(), input.bool() and friends."
                    )));
                });
                step(ui, 2, |ui| {
                    ui.label(muted(tr!(
                        "It appears here as a control, grouped as you set."
                    )));
                });
                step(ui, 3, |ui| {
                    ui.label(muted(tr!("Change it and the preview chart updates.")));
                });
            },
            input_example,
            inputs_picture,
            |_| {},
        );
    });
}

/// The Problems tab with no diagnostics.
pub fn problems(ui: &mut Ui) {
    centered(ui, |ui| {
        intro(
            ui,
            tr!("How problems show up"),
            tr!("Nothing to fix in this script."),
            |ui| {
                step(ui, 1, |ui| {
                    ui.label(muted(tr!(
                        "Write or edit the script; it is checked as you type."
                    )));
                });
                step(ui, 2, |ui| {
                    ui.label(muted(tr!(
                        "Errors and warnings are listed here, errors first."
                    )));
                });
                step(ui, 3, |ui| {
                    ui.label(muted(tr!("Click a row to go to its line.")));
                });
            },
            severity_key,
            problems_picture,
            |_| {},
        );
    });
}

/// The Report tab of a script that stopped with an error.
pub fn stopped(ui: &mut Ui, message: &str) {
    centered(ui, |ui| {
        ui.label(kit::text(
            tr!("Script stopped with an error"),
            kit::size::SUBHEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        ui.add_space(4.0);
        ui.label(muted(message));
    });
}

/// The Report tab with no strategy and no alerts.
pub fn report(ui: &mut Ui) {
    centered(ui, |ui| {
        intro(
            ui,
            tr!("How to read a report"),
            tr!("See how a strategy would have traded."),
            |ui| {
                step(ui, 1, |ui| {
                    ui.label(muted(tr!("Apply a strategy to the preview chart.")));
                });
                step(ui, 2, |ui| {
                    ui.label(muted(tr!(
                        "Its figures, equity curve and every trade appear here."
                    )));
                });
                step(ui, 3, |ui| {
                    ui.label(muted(tr!("An indicator lists the alerts it raises.")));
                });
            },
            report_example,
            report_picture,
            |_| {},
        );
    });
}

fn muted(text: &str) -> RichText {
    kit::text(
        text,
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_secondary(),
    )
}

/// The soft disc and the card the pictures draw on.
fn card(ui: &Ui, rect: Rect) -> Rect {
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 40.0, kit::ACCENT.gamma_multiply(0.10));
    let card = Rect::from_center_size(rect.center(), vec2(64.0, 54.0));
    painter.rect_filled(card, 9.0, theme::chrome());
    painter.rect_stroke(
        card,
        9.0,
        Stroke::new(1.5, theme::text_tertiary()),
        StrokeKind::Inside,
    );
    card
}

/// Three controls on a card: a switch, a number field and a drop-down, each with a label line.
fn inputs_picture(ui: &Ui, rect: Rect) {
    let card = card(ui, rect);
    let painter = ui.painter();
    let line = Stroke::new(2.2, theme::text_tertiary().gamma_multiply(0.75));
    let right = card.right() - 9.0;
    for (index, length) in [0.30, 0.22, 0.26].into_iter().enumerate() {
        let y = card.top() + 14.0 + index as f32 * 13.0;
        painter.hline(
            card.left() + 9.0..=card.left() + 9.0 + 40.0 * length,
            y,
            line,
        );
        let control = Rect::from_min_max(pos2(right - 20.0, y - 4.5), pos2(right, y + 4.5));
        match index {
            0 => kit::paint_switch(painter, control, 1.0, false),
            _ => {
                painter.rect_filled(control, 3.0, theme::well_fill());
                painter.rect_stroke(
                    control,
                    3.0,
                    Stroke::new(1.0, kit::hairline()),
                    StrokeKind::Inside,
                );
                if index == 1 {
                    painter.hline(
                        control.left() + 4.0..=control.left() + 11.0,
                        control.center().y,
                        Stroke::new(1.6, theme::text_secondary()),
                    );
                } else {
                    icons::paint(
                        painter,
                        Rect::from_center_size(
                            pos2(control.right() - 5.0, control.center().y),
                            vec2(6.0, 6.0),
                        ),
                        Icon::ChevronUpDown,
                        theme::text_secondary(),
                    );
                }
            }
        }
    }
}

/// A page of findings on a soft disc: a red, an amber and a green line, the three outcomes.
fn problems_picture(ui: &Ui, rect: Rect) {
    let card = card(ui, rect);
    let rows = [(kit::RED, 0.70), (theme::YELLOW, 0.46), (kit::GREEN, 0.62)];
    for (index, (color, length)) in rows.into_iter().enumerate() {
        let y = card.top() + 14.0 + index as f32 * 13.0;
        ui.painter()
            .circle_filled(pos2(card.left() + 12.0, y), 2.6, color);
        ui.painter().hline(
            card.left() + 20.0..=card.left() + 20.0 + (card.width() - 32.0) * length,
            y,
            Stroke::new(2.2, color.gamma_multiply(0.75)),
        );
    }
}

/// An equity curve over a dashed starting line, with the closed trades as bars under it.
fn report_picture(ui: &Ui, rect: Rect) {
    let card = card(ui, rect);
    let painter = ui.painter();
    let left = card.left() + 10.0;
    let right = card.right() - 10.0;
    let base = card.top() + 28.0;
    painter.hline(
        left..=right,
        base,
        Stroke::new(1.0, theme::text_tertiary().gamma_multiply(0.6)),
    );
    let curve = [0.0, -4.0, 3.0, -1.0, 8.0, 5.0, 12.0];
    let points: Vec<_> = curve
        .iter()
        .enumerate()
        .map(|(index, rise)| {
            pos2(
                left + (right - left) * index as f32 / (curve.len() - 1) as f32,
                base - rise,
            )
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(2.0, kit::GREEN)));
    for (index, (height, color)) in [(6.0, kit::GREEN), (4.0, kit::RED), (8.0, kit::GREEN)]
        .into_iter()
        .enumerate()
    {
        let x = left + 4.0 + index as f32 * 14.0;
        painter.rect_filled(
            Rect::from_min_size(pos2(x, card.bottom() - 8.0 - height), vec2(8.0, height)),
            2.0,
            color.gamma_multiply(0.8),
        );
    }
}

/// What the two marks of a row mean. Not a row: one that looks real reads as the script's own error.
fn severity_key(ui: &mut Ui, width: f32) {
    egui::Frame::new()
        .fill(theme::well_fill())
        .corner_radius(8.0)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 7.0);
            for (icon, tint, meaning) in [
                (
                    Icon::XmarkOctagonFill,
                    theme::syntax::string(),
                    tr!("An error stops the script from running."),
                ),
                (
                    Icon::TriangleFill,
                    theme::YELLOW,
                    tr!("A warning lets it run."),
                ),
            ] {
                ui.horizontal(|ui| {
                    let (mark, _) = ui.allocate_exact_size(vec2(12.0, 16.0), Sense::hover());
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(mark.center(), vec2(12.0, 12.0)),
                        icon,
                        tint,
                    );
                    ui.add(egui::Label::new(muted(meaning)).wrap());
                });
            }
        });
}

/// The call that makes a script report, in the editor's colours.
fn report_example(ui: &mut Ui, width: f32) {
    let mono = |color: Color32| TextFormat {
        font_id: FontId::monospace(11.0),
        color,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    job.append("strategy.entry", 0.0, mono(theme::syntax::function()));
    job.append("(", 0.0, mono(theme::text_secondary()));
    job.append("\"Long\"", 0.0, mono(theme::syntax::string()));
    job.append(", ", 0.0, mono(theme::text_secondary()));
    job.append("strategy.long", 0.0, mono(theme::syntax::variable()));
    job.append(")", 0.0, mono(theme::text_secondary()));
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(width, galley.size().y + 18.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, theme::well_fill());
    ui.painter().galley(
        pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 9.0),
        galley,
        Color32::PLACEHOLDER,
    );
}

/// The call that makes a control, in the editor's colours.
fn input_example(ui: &mut Ui, width: f32) {
    let mono = |color: Color32| TextFormat {
        font_id: FontId::monospace(11.0),
        color,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    job.append("input.int", 0.0, mono(theme::syntax::function()));
    job.append("(", 0.0, mono(theme::text_secondary()));
    job.append("14", 0.0, mono(theme::syntax::number()));
    job.append(", ", 0.0, mono(theme::text_secondary()));
    job.append("\"Length\"", 0.0, mono(theme::syntax::string()));
    job.append(")", 0.0, mono(theme::text_secondary()));
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(vec2(width, galley.size().y + 18.0), Sense::hover());
    ui.painter().rect_filled(rect, 8.0, theme::well_fill());
    ui.painter().galley(
        pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 9.0),
        galley,
        Color32::PLACEHOLDER,
    );
}
