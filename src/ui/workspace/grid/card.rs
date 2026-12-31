//! The chart cards of the grid: square, flat panes that fill it edge to edge, told apart only
//! by hairline seams.

use crate::ui::theme;
use eframe::egui::{self, Color32, Margin, Rect, Stroke, StrokeKind, Ui, pos2};

/// Space between a card's edge and its text and controls. A plot takes none of it: it runs to
/// the card's edges, and what is drawn over it keeps this distance itself.
pub const PADDING: i8 = 8;

/// How strongly an outline's colour shows: enough to find the card, not to compete with it.
const OUTLINE_STRENGTH: f32 = 0.45;

/// What the outline round the focused card is mixed from. Gray, as a selection is: colour on a chart
/// is for its bars.
pub fn focus_color() -> Color32 {
    theme::text_secondary()
}

/// Where a card sits in the grid, to know which of its edges another card lies across.
#[derive(Clone, Copy)]
pub struct Slot {
    /// Columns in the grid, a previewed new column included.
    pub columns: usize,
    pub column: usize,
    /// Cards in this card's column.
    pub rows: usize,
    pub row: usize,
}

#[derive(Debug, Default, Eq, PartialEq)]
struct Seams {
    right: bool,
    bottom: bool,
}

impl Slot {
    /// Each card draws the seam to its right and below it, so none is drawn twice and none lies
    /// on the grid's own edge. Every column fills the grid, so there is a card across each seam.
    fn seams(self) -> Seams {
        Seams {
            right: self.column + 1 < self.columns,
            bottom: self.row + 1 < self.rows,
        }
    }
}

/// Draws one card over the whole of `ui`, with `contents` inside it. `outline` marks the card out
/// (focus, replay).
pub fn show<R>(
    ui: &mut Ui,
    slot: Slot,
    outline: Option<Color32>,
    contents: impl FnOnce(&mut Ui) -> R,
) -> R {
    let card = ui.max_rect();
    ui.painter().rect_filled(card, 0.0, theme::surface());
    let inner = contents(ui);
    let painter = ui.painter();
    let seams = slot.seams();
    let seam = |from, to| painter.rect_filled(Rect::from_min_max(from, to), 0.0, theme::border());
    if seams.right {
        seam(pos2(card.right() - 1.0, card.top()), card.right_bottom());
    }
    if seams.bottom {
        seam(pos2(card.left(), card.bottom() - 1.0), card.right_bottom());
    }
    if let Some(color) = outline {
        // Opaque, so that it is one colour over the seams and off them.
        let color = theme::surface().lerp_to_gamma(color, OUTLINE_STRENGTH);
        painter.rect_stroke(card, 0.0, Stroke::new(1.0, color), StrokeKind::Inside);
    }
    inner
}

/// Keeps a card's text and controls [`PADDING`] away from its edges.
pub fn padded<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(Margin::same(PADDING))
        .show(ui, contents)
        .inner
}
