//! A numbered list of steps in a card: how to get a key, an account or a permission. Each step is
//! a neutral numbered disc joined to the next by a hairline, its text in the body size with an
//! optional quieter line under it, and the card may end with a button that opens the page where the
//! steps start.

use super::{CARD_RADIUS, REGULAR, galley_on, paragraph, push_button, size};
use crate::ui::icons::Icon;
use crate::ui::theme;
use eframe::egui::{self, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use std::sync::Arc;

/// The disc's diameter, and the room between it and its words.
const DISC: f32 = 22.0;
const DISC_GAP: f32 = 12.0;
/// Between a step's words and its quieter line, and between one step and the next.
const DETAIL_GAP: f32 = 2.0;
const STEP_GAP: f32 = 20.0;
/// The connector stops this far short of each disc, so it never touches the rings.
const CONNECTOR_GAP: f32 = 3.0;
/// Above the button that ends the list.
const ACTION_GAP: f32 = 16.0;
/// The card's own padding.
const PADDING: egui::Vec2 = vec2(14.0, 14.0);

/// One step: what to do, and optionally a line of detail under it.
#[derive(Clone, Copy, Debug)]
pub struct Step<'a> {
    pub text: &'a str,
    pub detail: Option<&'a str>,
}

impl<'a> Step<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, detail: None }
    }

    #[must_use]
    pub fn detail(mut self, detail: &'a str) -> Self {
        self.detail = Some(detail);
        self
    }
}

/// The button under the steps: a label, and the address it opens in the browser.
#[derive(Clone, Copy, Debug)]
pub struct Opens<'a> {
    pub label: &'a str,
    pub url: &'a str,
}

/// Draws the card of steps across the width there is. Words wrap beside their discs.
pub fn steps(ui: &mut Ui, list: &[Step], opens: Option<Opens>) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(theme::card_fill(false))
        .stroke(Stroke::new(1.0, theme::card_border(false)))
        .corner_radius(CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(PADDING.x as i8, PADDING.y as i8))
        .show(ui, |ui| {
            ui.set_width(width - 2.0 * PADDING.x - 2.0);
            paint_steps(ui, list, opens, false);
        });
}

/// The same steps without a card of their own, for a card that already holds them: they start at
/// the left edge of the room there is and use all of it.
/// They are set a size down from a card's own, and close to their button: a body that holds them
/// brings its own gaps and is read as a whole, not as a list of its own.
pub fn steps_bare(ui: &mut Ui, list: &[Step], opens: Option<Opens>) {
    paint_steps(ui, list, opens, true);
}

/// The discs, the words and the button, in the width the `ui` has. `bare`: no card around them.
fn paint_steps(ui: &mut Ui, list: &[Step], opens: Option<Opens>, bare: bool) {
    let (words_size, detail_size) = if bare {
        (size::SUBHEADLINE + 1.0, size::CAPTION + 0.5)
    } else {
        (size::BODY, size::CAPTION + 1.0)
    };
    let room = (ui.available_width() - DISC - DISC_GAP).max(60.0);
    let layouts: Vec<(Arc<egui::Galley>, Option<Arc<egui::Galley>>)> = list
        .iter()
        .map(|step| {
            (
                paragraph(
                    ui,
                    step.text,
                    words_size,
                    REGULAR,
                    theme::text_primary(),
                    room,
                ),
                step.detail.map(|detail| {
                    paragraph(
                        ui,
                        detail,
                        detail_size,
                        REGULAR,
                        theme::text_secondary(),
                        room,
                    )
                }),
            )
        })
        .collect();
    let heights: Vec<f32> = layouts
        .iter()
        .map(|(words, detail)| {
            let below = detail.as_ref().map_or(0.0, |d| DETAIL_GAP + d.size().y);
            // A one-line step is as tall as its disc, which its words are centred on.
            (lead(words) + words.size().y + below).max(DISC)
        })
        .collect();

    let total = heights.iter().sum::<f32>() + STEP_GAP * heights.len().saturating_sub(1) as f32;
    let (column, _) = ui.allocate_exact_size(vec2(ui.available_width(), total), Sense::hover());
    let mut top = column.top();
    let mut discs: Vec<Pos2> = Vec::new();
    for (index, ((words, detail), height)) in layouts.into_iter().zip(&heights).enumerate() {
        let centre = pos2(column.left() + DISC / 2.0, top + DISC / 2.0);
        discs.push(centre);
        paint_disc(ui, centre, index + 1);
        let left = column.left() + DISC + DISC_GAP;
        let lead = lead(&words);
        let words_height = words.size().y;
        ui.painter()
            .galley(pos2(left, top + lead), words, theme::text_primary());
        if let Some(detail) = detail {
            ui.painter().galley(
                pos2(left, top + lead + words_height + DETAIL_GAP),
                detail,
                theme::text_secondary(),
            );
        }
        top += height + STEP_GAP;
    }
    // Each disc is joined to the next by a hairline down its middle.
    for pair in discs.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        ui.painter().vline(
            from.x,
            (from.y + DISC / 2.0 + CONNECTOR_GAP)..=(to.y - DISC / 2.0 - CONNECTOR_GAP),
            Stroke::new(1.0, theme::card_border(false)),
        );
    }
    if let Some(opens) = opens {
        // The body a bare list sits in already puts a gap between blocks.
        ui.add_space(if bare { ACTION_GAP - 12.0 } else { ACTION_GAP });
        ui.horizontal(|ui| {
            // Under the words, not under the discs.
            ui.add_space(DISC + DISC_GAP);
            let response = push_button(ui, Some(Icon::ArrowUpRightSquare), opens.label, true)
                .on_hover_text(opens.url)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(opens.url));
            }
        });
    }
}

/// How far below the disc's top the words start: the first line sits level with the disc's centre.
fn lead(words: &egui::Galley) -> f32 {
    let first_line = words
        .rows
        .first()
        .map_or(words.size().y, |row| row.height());
    (DISC / 2.0 - first_line / 2.0).max(0.0)
}

/// A step's number in a ring on the card's own colour.
fn paint_disc(ui: &Ui, centre: Pos2, number: usize) {
    let painter = ui.painter();
    let rect = Rect::from_center_size(centre, vec2(DISC, DISC));
    painter.rect_filled(rect, DISC / 2.0, theme::card_fill(false));
    painter.rect_stroke(
        rect,
        DISC / 2.0,
        Stroke::new(1.0, theme::card_border(false)),
        StrokeKind::Inside,
    );
    let digits = galley_on(
        painter,
        &number.to_string(),
        size::SUBHEADLINE,
        REGULAR,
        theme::text_secondary(),
        f32::INFINITY,
    );
    painter.galley(
        centre - digits.size() / 2.0,
        digits,
        theme::text_secondary(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;

    const LIST: [Step; 3] = [
        Step {
            text: "Create a free account.",
            detail: None,
        },
        Step {
            text: "Open the API Keys section of the dashboard and generate a key, which is long enough to wrap onto a second line in a narrow card.",
            detail: Some("Alpaca shows the secret only once."),
        },
        Step {
            text: "[Çåþý ţĥé ķéý ĥéŕé ~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~~]",
            detail: None,
        },
    ];

    /// Every width keeps the words inside the card, and the card as tall as its steps.
    #[test]
    fn the_card_holds_its_steps_at_any_width() {
        let _theme = theme::RestoreDefaultTheme;
        for width in [200.0_f32, 320.0, 560.0] {
            let mut screen = Screen::new(vec2(width + 40.0, 400.0));
            let mut tops = Vec::new();
            for _ in 0..2 {
                let output = screen.run(Vec::new(), |ui| {
                    ui.set_width(width);
                    let before = ui.cursor().top();
                    steps(
                        ui,
                        &LIST,
                        Some(Opens {
                            label: "Open the dashboard",
                            url: "https://example.com/",
                        }),
                    );
                    tops.push(ui.cursor().top() - before);
                });
                assert!(Screen::truncated_text(&output).is_empty(), "{width}");
            }
            assert!(
                tops.last().copied().unwrap_or_default() > 3.0 * DISC,
                "{width}"
            );
        }
    }

    #[test]
    fn a_step_can_carry_a_detail() {
        let step = Step::new("Copy the key.").detail("It is shown once.");
        assert_eq!(step.text, "Copy the key.");
        assert_eq!(step.detail, Some("It is shown once."));
        assert_eq!(Step::new("Paste it.").detail, None);
    }
}
