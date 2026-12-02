//! The IBKR cost-basis line: a dashed level at what a share of this market cost the account,
//! with one small label above it at the plot's left edge. It answers the one question a position
//! asks of a chart — is the market above or below what I paid — so it carries no pointer behaviour
//! and no menu: the IBKR tab is where a position is read, edited or refreshed.
//!
//! The level is the statement's, not a live mark: it moves when a new statement is read, and
//! nowhere else.

use super::*;
use crate::i18n::tr;

/// The gap between the level and its label, and between the label and the plot's left edge.
const MARGIN: f32 = 8.0;
/// The label's padding either side of its words.
const PAD_X: f32 = 7.0;
const LABEL_HEIGHT: f32 = 19.0;
const FONT: f32 = 11.0;
/// A dash, then a gap: long enough to read as a level rather than the crosshair's dots.
const DASH: f32 = 6.0;
const GAP: f32 = 4.0;

/// The level `price` stands at, and its label. `None` when the level is off the plot, where a
/// line would claim it is showing something it is not.
fn place(plot: Rect, scale: &PriceScale, price: f64, size: Vec2) -> Option<(f32, Rect)> {
    let y = scale.y(price);
    if !y.is_finite() || !plot.y_range().contains(y) {
        return None;
    }
    // Above the level, and below it where the plot's top leaves no room.
    let top = if y - MARGIN - size.y >= plot.top() {
        y - MARGIN - size.y
    } else {
        y + MARGIN
    };
    let pill = Rect::from_min_size(Pos2::new(plot.left() + MARGIN, top), size);
    // A level at the very bottom of a plot has its label hanging over the axis: it waits for the
    // view to move rather than cover the time axis.
    (pill.bottom() <= plot.bottom()).then_some((y, pill))
}

/// Draws the level at `price` over `plot`. Returns whether it was drawn: a level above or below
/// what the plot shows is not drawn at all.
pub(in crate::ui) fn paint(
    painter: &egui::Painter,
    plot: Rect,
    scale: &PriceScale,
    price: f64,
    format: PriceFormat,
) -> bool {
    let label = format!("{}  {}", tr!("IBKR cost basis"), format.format(price));
    let galley = painter.layout_no_wrap(label, FontId::proportional(FONT), theme::ACCENT);
    let size = Vec2::new(galley.size().x + 2.0 * PAD_X, LABEL_HEIGHT);
    let Some((y, pill)) = place(plot, scale, price, size) else {
        return false;
    };
    painter.extend(Shape::dashed_line(
        &[Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
        Stroke::new(1.0, theme::with_alpha(theme::ACCENT, 0.8)),
        DASH,
        GAP,
    ));
    painter.rect_filled(pill, 3.0, theme::with_alpha(theme::ACCENT, 0.14));
    painter.galley(
        Pos2::new(pill.left() + PAD_X, pill.center().y - galley.size().y / 2.0),
        galley,
        theme::ACCENT,
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> Rect {
        Rect::from_min_size(Pos2::new(0.0, 40.0), Vec2::new(400.0, 300.0))
    }

    fn size() -> Vec2 {
        Vec2::new(120.0, LABEL_HEIGHT)
    }

    #[test]
    fn the_label_sits_above_the_level() {
        let scale = PriceScale::linear(80.0, 120.0, plot().top(), plot().height());
        let (y, pill) = place(plot(), &scale, 100.0, size()).expect("the level is on the plot");
        assert!(pill.bottom() <= y - MARGIN, "clear of the line");
        assert_eq!(pill.left(), plot().left() + MARGIN);
    }

    #[test]
    fn a_level_off_the_plot_is_not_drawn() {
        let scale = PriceScale::linear(80.0, 120.0, plot().top(), plot().height());
        assert!(place(plot(), &scale, 200.0, size()).is_none());
        assert!(place(plot(), &scale, 10.0, size()).is_none());
        assert!(place(plot(), &scale, f64::NAN, size()).is_none());
    }

    #[test]
    fn a_level_at_the_top_keeps_its_label_below_the_line() {
        let scale = PriceScale::linear(80.0, 120.0, plot().top(), plot().height());
        let (y, pill) = place(plot(), &scale, 119.0, size()).expect("the level is on the plot");
        assert!(pill.top() >= y);
        assert!(pill.top() <= y + MARGIN);
    }
}
