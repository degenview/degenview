//! Moving the chart where "Go to" asked. The bars it needs are already loaded, as far as the
//! market has them (`workspace::go_to`); this only moves the viewport, so no script reruns, no
//! drawing changes, and linked charts follow through the usual time-range sync.

use super::{ChartCard, Scrolled};
use crate::model::chart::go_to::{GoTo, Moment};
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

impl ChartCard {
    /// Puts the "Go to" button on this chart's navigation group.
    pub fn offer_go_to(&mut self) {
        self.offers_go_to = true;
    }

    /// Whether the "Go to" button was clicked since this was last read.
    pub fn take_go_to_request(&mut self) -> bool {
        std::mem::take(&mut self.go_to_requested)
    }

    /// A click of the "Go to date" navigation button, as the frame's overlays report it.
    #[cfg(test)]
    pub fn press_go_to_for_test(&mut self) {
        self.apply_navigation(crate::ui::chart::buttons::NavAction::GoTo, 0);
    }

    /// Shows what was asked, the price range fitting the bars again. A moment before the oldest
    /// bar held shows the oldest bars and says [`Scrolled::BeforeHistory`].
    pub fn go_to(&mut self, target: GoTo, candles: &[Kline], grid: Grid) -> Scrolled {
        let constructed = self.constructed.clone();
        let bars = constructed
            .as_ref()
            .map_or(candles, |built| built.klines.as_slice());
        if bars.is_empty() {
            return Scrolled::NoBars;
        }
        // The frame that draws next measures the move from here, so linked charts follow it.
        self.scroll_from.get_or_insert(self.viewport.horizontal);
        self.viewport.vertical.manual = None;
        self.gesture = None;
        match target {
            GoTo::Date(moment) => match moment.bar(bars, grid) {
                Some(index) => self.scroll_to_time(bars[index].open_time, candles),
                // Older than every bar: `scroll_to_time` takes it to the oldest.
                None => self.scroll_to_time(bars[0].open_time.saturating_sub(1), candles),
            },
            GoTo::Range { from, to } => self.show_range(from, to, bars, grid),
        }
    }

    /// Fits the bars from `from` to `to` across the plot, or centres them where they are fewer
    /// than the chart can be zoomed in to.
    fn show_range(&mut self, from: Moment, to: Moment, bars: &[Kline], grid: Grid) -> Scrolled {
        let start = from.bar(bars, grid);
        let first = start.unwrap_or(0);
        let last = to.bar(bars, grid).unwrap_or(0).max(first);
        let widths = self.bar_widths(bars);
        let axis = self.bar_axis(bars.len(), widths.as_deref());
        let (from_units, to_units) = (
            axis.units_at(first as f64),
            axis.units_at((last + 1) as f64),
        );
        let horizontal = &mut self.viewport.horizontal;
        horizontal.set_visible((to_units - from_units).round() as usize, axis);
        let shown = (horizontal.visible + axis.reserved) as f64;
        horizontal.right_offset = axis.offset_at((from_units + to_units) / 2.0 + shown / 2.0);
        horizontal.clamp(axis);
        self.bar_marker = None;
        if start.is_some() {
            Scrolled::Done
        } else {
            Scrolled::BeforeHistory
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::chart::kind::ChartType;
    use degenview_market_core::DataSource;

    const HOUR: i64 = 3_600_000;

    fn candles(count: i64) -> Vec<Kline> {
        (0..count)
            .map(|index| Kline {
                open_time: index * HOUR,
                close_time: (index + 1) * HOUR - 1,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect()
    }

    /// The bars at the plot's left and right edges, the free slots left out.
    fn span(card: &ChartCard, total: usize) -> (f64, f64) {
        let view = card.viewport.horizontal;
        let reserved = card.reserved_slots() as f64;
        let right = total as f64 + reserved - view.right_offset;
        (right - view.visible as f64 - reserved, right)
    }

    #[test]
    fn a_date_centres_its_bar_and_fits_the_prices() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        card.place_prices_for_test(1.0, 2.0);
        let target = GoTo::Date(Moment::At(500 * HOUR + HOUR / 2));
        assert_eq!(card.go_to(target, &bars, Grid::Utc), Scrolled::Done);
        let (left, right) = span(&card, bars.len());
        // The middle of the bars' slots: the free ones at the right edge are beside them.
        let middle = (left + right - card.reserved_slots() as f64) / 2.0;
        assert!((middle - 500.5).abs() <= 1.0, "{left}..{right}");
        assert!(card.prices_are_autoscaled());
        assert_eq!(card.bar_marker(), Some(500 * HOUR));
    }

    #[test]
    fn a_range_fills_the_view() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        let target = GoTo::Range {
            from: Moment::At(100 * HOUR),
            to: Moment::At(399 * HOUR),
        };
        assert_eq!(card.go_to(target, &bars, Grid::Utc), Scrolled::Done);
        assert_eq!(card.viewport.horizontal.visible, 300);
        let (left, right) = span(&card, bars.len());
        let reserved = card.reserved_slots() as f64;
        assert!((left - 100.0).abs() <= reserved, "{left}..{right}");
        assert!((right - 400.0).abs() <= reserved, "{left}..{right}");
    }

    #[test]
    fn a_range_too_short_to_zoom_to_sits_in_the_middle() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        let target = GoTo::Range {
            from: Moment::At(500 * HOUR),
            to: Moment::At(501 * HOUR),
        };
        assert_eq!(card.go_to(target, &bars, Grid::Utc), Scrolled::Done);
        let (left, right) = span(&card, bars.len());
        assert!(left < 500.0 && right > 502.0);
        assert!(
            ((left + right) / 2.0 - 501.0).abs() <= 1.0,
            "{left}..{right}"
        );
    }

    #[test]
    fn before_the_oldest_bar_it_goes_to_the_oldest_and_says_so() {
        let bars = candles(1_000);
        for target in [
            GoTo::Date(Moment::At(-HOUR)),
            GoTo::Range {
                from: Moment::At(-HOUR),
                to: Moment::At(300 * HOUR),
            },
        ] {
            let mut card = ChartCard::default();
            assert_eq!(
                card.go_to(target, &bars, Grid::Utc),
                Scrolled::BeforeHistory,
                "{target:?}"
            );
            assert!(card.viewport.horizontal.right_offset > 600.0, "{target:?}");
        }
        let mut card = ChartCard::default();
        let target = GoTo::Date(Moment::At(0));
        assert_eq!(card.go_to(target, &[], Grid::Utc), Scrolled::NoBars);
    }

    #[test]
    fn a_price_built_chart_goes_to_its_own_bar_of_that_time() {
        // A rising market, so that Renko builds a brick every few candles.
        let rising: Vec<Kline> = candles(1_000)
            .into_iter()
            .enumerate()
            .map(|(index, candle)| {
                let price = 100.0 + index as f64;
                Kline {
                    open: price,
                    high: price + 1.0,
                    low: price - 1.0,
                    close: price,
                    ..candle
                }
            })
            .collect();
        let mut card = ChartCard::default();
        card.appearance_mut().style.chart_type = ChartType::Renko;
        let built = card
            .constructed_series(&rising, ChartType::Renko, ("BTCUSDT", DataSource::Binance))
            .expect("Renko builds its own bars");
        assert_ne!(built.klines.len(), rising.len(), "not the candles");
        let target = GoTo::Date(Moment::At(500 * HOUR));
        assert_eq!(card.go_to(target, &rising, Grid::Utc), Scrolled::Done);
        let index = Moment::At(500 * HOUR)
            .bar(&built.klines, Grid::Utc)
            .expect("a brick by then");
        assert_eq!(card.bar_marker(), Some(built.klines[index].open_time));
    }
}
