//! The change of one bar, beside the chart's title, read as TradingView's legend reads it
//! (measured on its charts): the bar's close against the previous bar's close, for the bar under
//! the crosshair and else the last one, coloured as the bar is and not by the change's sign.

use super::*;

/// What one bar moved from the close before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BarChange {
    amount: f64,
    percent: f64,
    /// The bar's close: the amount is printed to its places.
    price: f64,
    pub(super) color: Color32,
}

impl BarChange {
    /// `None` for a bar with nothing before it: there is nothing it moved from.
    pub(super) fn new(bar: &Kline, previous_close: Option<f64>, color: Color32) -> Option<Self> {
        let previous = previous_close.filter(|close| close.is_finite() && *close != 0.0)?;
        let amount = bar.close - previous;
        amount.is_finite().then(|| Self {
            amount,
            percent: amount / previous.abs() * 100.0,
            price: bar.close,
            color,
        })
    }

    /// `+7.60 (+2.94%)`, or the percent alone without a `format` for the amount. A bar that did
    /// not move has no sign.
    pub(super) fn text(&self, format: Option<PriceFormat>) -> String {
        let sign = if self.amount > 0.0 {
            "+"
        } else if self.amount < 0.0 {
            "−"
        } else {
            ""
        };
        let percent = format!("{sign}{:.2}%", self.percent.abs());
        match format {
            Some(format) => format!(
                "{sign}{} ({percent})",
                format.difference(self.amount.abs(), self.price)
            ),
            None => percent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::canvas_tests::{Harness, SIZE};
    use super::*;
    use crate::model::ChartCanvas;

    fn bar(open: f64, close: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 1,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            volume: 1.0,
        }
    }

    fn text(close: f64, previous: f64) -> String {
        BarChange::new(&bar(previous, close), Some(previous), Color32::WHITE)
            .expect("a change")
            .text(Some(PriceFormat::AUTO))
    }

    #[test]
    fn a_change_reads_from_the_previous_close_to_the_places_of_the_price() {
        assert_eq!(text(266.10, 258.50), "+7.60 (+2.94%)");
        assert_eq!(text(344.60, 350.95), "−6.35 (−1.81%)");
        assert_eq!(text(67_432.0, 67_000.0), "+432.00 (+0.64%)");
        assert_eq!(text(1.00112, 1.00114), "−0.00 (−0.00%)");
        assert_eq!(text(0.5012, 0.5), "+0.0012 (+0.24%)");
        assert_eq!(text(1.0, 1.0), "0.00 (0.00%)");
    }

    #[test]
    fn the_percent_stands_alone_and_a_first_bar_has_no_change() {
        let moved = BarChange::new(&bar(5.0, 11.0), Some(10.0), Color32::WHITE);
        assert_eq!(moved.map(|c| c.text(None)).as_deref(), Some("+10.00%"));
        assert_eq!(BarChange::new(&bar(5.0, 11.0), None, Color32::WHITE), None);
        assert_eq!(
            BarChange::new(&bar(5.0, 11.0), Some(0.0), Color32::WHITE),
            None
        );
    }

    #[test]
    fn the_header_follows_the_last_bar_and_then_the_one_under_the_crosshair() {
        let mut harness = Harness::new(ChartCanvas::default());
        let named = |harness: &mut Harness| {
            harness.draw();
            let change = harness.card.bar_change.get().expect("a change");
            (change.price, change.price - change.amount)
        };
        let closes: Vec<f64> = harness.candles.iter().map(|bar| bar.close).collect();
        let last = closes.len() - 1;
        let (close, previous) = named(&mut harness);
        assert_eq!(close, closes[last]);
        assert!((previous - closes[last - 1]).abs() < 1e-9);

        harness.crosshair = Some(CrosshairInfo {
            frozen: false,
            owner_id: 1,
            x_fraction: 0.5,
            time: None,
            level: None,
        });
        harness.pointer = Some(Pos2::new(SIZE.x * 0.5, SIZE.y * 0.4));
        let (close, previous) = named(&mut harness);
        let hovered = closes
            .iter()
            .position(|value| *value == close)
            .expect("one of the bars");
        assert!(hovered < last);
        assert!((previous - closes[hovered - 1]).abs() < 1e-9);
    }
}
