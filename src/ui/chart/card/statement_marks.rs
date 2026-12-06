//! Painting the neutral marks a statement puts on a chart.
//!
//! A level is drawn by the cost-basis painter itself, so moving the statement's level from the
//! chart card's old field to a mark changes no pixel. Later kinds get their painter beside it.

use super::*;

/// Paints `marks` over `plot`, in order. Returns whether any was drawn: a level above or below
/// what the plot shows is not drawn at all.
pub(in crate::ui) fn paint(
    painter: &egui::Painter,
    plot: Rect,
    scale: &PriceScale,
    marks: impl Iterator<Item = StatementMark>,
    format: PriceFormat,
) -> bool {
    let mut drawn = false;
    for mark in marks {
        match mark {
            StatementMark::Level { price } => {
                drawn |= cost_basis::paint(painter, plot, scale, price, format);
            }
        }
    }
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BrokerMark;
    use crate::model::ChartCanvas;
    use crate::ui::chart::card::canvas_tests::{Harness, series};
    use crate::ui::chart::card::snapshot_tests::{dumped, settled};

    /// The close the level sits at: on the plot, so a mistake cannot hide in an undrawn mark.
    fn price() -> f64 {
        series(300)[260].close
    }

    fn frame(setup: impl FnOnce(&mut ChartCard)) -> Vec<String> {
        let mut harness = Harness::new(ChartCanvas::default());
        setup(&mut harness.card);
        let (shapes, _) = settled(&mut harness);
        dumped(&shapes)
    }

    #[test]
    fn a_level_mark_paints_what_the_old_field_painted() {
        let old = frame(|card| card.set_cost_basis(Some(price())));
        let marked = frame(|card| {
            card.set_statement_marks(Arc::from([StatementMark::Level { price: price() }]))
        });
        assert_eq!(marked, old);
        assert!(
            old.iter().any(|shape| shape.contains("IBKR cost basis")),
            "the level is on the chart"
        );
    }

    #[test]
    fn a_hidden_level_is_not_painted_even_when_both_fields_hold_it() {
        let shapes = frame(|card| {
            card.set_cost_basis(Some(price()));
            card.set_statement_marks(Arc::from([StatementMark::Level { price: price() }]));
            let mut marks = card.broker_marks();
            marks.set(BrokerMark::CostBasis, false);
            card.set_broker_marks(marks);
        });
        assert!(
            !shapes.iter().any(|shape| shape.contains("IBKR cost basis")),
            "a hidden level stays hidden"
        );
    }
}
