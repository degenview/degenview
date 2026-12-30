//! Moving the chart where "Go to" asked. The bars it needs are already loaded, as far as the
//! market has them (`workspace::go_to`); this only moves the viewport, so no script reruns, no
//! drawing changes, and linked charts follow through the usual time-range sync.

use super::{ChartCard, Scrolled};
use crate::model::chart::canvas::visible_window_of;
use crate::model::chart::go_to::{GoTo, Moment};
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::{Kline, Timeframe};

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
    pub fn go_to(
        &mut self,
        target: GoTo,
        candles: &[Kline],
        grid: Grid,
        timeframe: Timeframe,
    ) -> Scrolled {
        let constructed = self.constructed.clone();
        let bars = constructed
            .as_ref()
            .map_or(candles, |built| built.klines.as_slice());
        // Constructed bars come from candles, so without those there is nothing to go to.
        if bars.is_empty() || candles.is_empty() {
            return Scrolled::NoBars;
        }
        // The frame that draws next measures the move from here, so linked charts follow it.
        self.scroll_from.get_or_insert(self.viewport.horizontal);
        self.reset_price_scale();
        self.gesture = None;
        match target {
            GoTo::Date(moment) => {
                let asked = moment.bar(candles, grid, timeframe);
                // Older than every candle: `scroll_to_time` takes it to the oldest.
                let time = asked.map_or_else(
                    || {
                        bars[0]
                            .open_time
                            .min(candles[0].open_time)
                            .saturating_sub(1)
                    },
                    |index| candles[index].open_time,
                );
                self.scroll_to_time(time, candles)
            }
            GoTo::Range { from, to } => {
                let time_of = |moment: Moment| {
                    moment
                        .bar(candles, grid, timeframe)
                        .map(|index| candles[index].open_time)
                };
                self.show_range(time_of(from), time_of(to), bars)
            }
        }
    }

    /// The open times of the first and last bar on screen.
    pub fn shown_span(&self, candles: &[Kline]) -> Option<(i64, i64)> {
        let bars = self
            .constructed
            .as_ref()
            .map_or(candles, |built| built.klines.as_slice());
        let widths = self.bar_widths(bars);
        let view = self.viewport.horizontal;
        let window = visible_window_of(
            bars.len(),
            view.visible,
            view.right_offset,
            self.reserved_slots(),
            widths.as_deref(),
        );
        let shown = bars.get(window.start..window.end)?;
        Some((shown.first()?.open_time, shown.last()?.open_time))
    }

    /// Fits the bars from the one running at `from` to the one running at `to` across the plot,
    /// or centres them where they are fewer than the chart can be zoomed in to. `from` is `None`
    /// when it is before the history.
    fn show_range(&mut self, from: Option<i64>, to: Option<i64>, bars: &[Kline]) -> Scrolled {
        let running = |time: i64| {
            bars.partition_point(|bar| bar.open_time <= time)
                .saturating_sub(1)
        };
        let first = from.map_or(0, running);
        let last = to.map_or(0, running).max(first);
        let widths = self.bar_widths(bars);
        let axis = self.bar_axis(bars.len(), widths.as_deref());
        let free = axis.reserved as f64;
        let (from_units, to_units) = (
            axis.units_at(first as f64),
            axis.units_at((last + 1) as f64),
        );
        let horizontal = &mut self.viewport.horizontal;
        // The plot is the bars shown and the free slots together; the range is to fill both.
        horizontal.set_visible((to_units - from_units - free).round() as usize, axis);
        let shown = (horizontal.visible + axis.reserved) as f64;
        horizontal.right_offset = axis.offset_at((from_units + to_units) / 2.0 + shown / 2.0);
        horizontal.clamp(axis);
        self.bar_marker = None;
        if from.is_some() {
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
        card.viewport.vertical.zoom = 3.0;
        let target = GoTo::Date(Moment::At(500 * HOUR + HOUR / 2));
        assert_eq!(
            card.go_to(target, &bars, Grid::Utc, Timeframe::HOUR_1),
            Scrolled::Done
        );
        let (left, right) = span(&card, bars.len());
        // The middle of the bars' slots: the free ones at the right edge are beside them.
        let middle = (left + right - card.reserved_slots() as f64) / 2.0;
        assert!((middle - 500.5).abs() <= 1.0, "{left}..{right}");
        assert!(card.prices_fit_screen());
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
        assert_eq!(
            card.go_to(target, &bars, Grid::Utc, Timeframe::HOUR_1),
            Scrolled::Done
        );
        assert_eq!(span(&card, bars.len()), (100.0, 400.0));
    }

    #[test]
    fn a_range_too_short_to_zoom_to_sits_in_the_middle() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        let target = GoTo::Range {
            from: Moment::At(500 * HOUR),
            to: Moment::At(501 * HOUR),
        };
        assert_eq!(
            card.go_to(target, &bars, Grid::Utc, Timeframe::HOUR_1),
            Scrolled::Done
        );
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
                card.go_to(target, &bars, Grid::Utc, Timeframe::HOUR_1),
                Scrolled::BeforeHistory,
                "{target:?}"
            );
            assert!(card.viewport.horizontal.right_offset > 600.0, "{target:?}");
        }
        let mut card = ChartCard::default();
        let target = GoTo::Date(Moment::At(0));
        assert_eq!(
            card.go_to(target, &[], Grid::Utc, Timeframe::HOUR_1),
            Scrolled::NoBars
        );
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
        assert_eq!(
            card.go_to(target, &rising, Grid::Utc, Timeframe::HOUR_1),
            Scrolled::Done
        );
        let index = built
            .klines
            .partition_point(|brick| brick.open_time <= 500 * HOUR)
            - 1;
        assert_eq!(card.bar_marker(), Some(built.klines[index].open_time));
    }

    #[test]
    fn the_span_shown_is_the_range_last_gone_to() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        let target = GoTo::Range {
            from: Moment::At(100 * HOUR),
            to: Moment::At(399 * HOUR),
        };
        card.go_to(target, &bars, Grid::Utc, Timeframe::HOUR_1);
        assert_eq!(card.shown_span(&bars), Some((100 * HOUR, 399 * HOUR)));
        assert_eq!(card.shown_span(&[]), None);
    }

    #[test]
    fn bars_built_from_candles_that_are_gone_are_not_gone_to() {
        let mut card = ChartCard::default();
        card.appearance_mut().style.chart_type = ChartType::Renko;
        card.constructed_series(
            &candles(1_000),
            ChartType::Renko,
            ("BTCUSDT", DataSource::Binance),
        );
        // A replay that starts before this chart's first candle leaves it none.
        let target = GoTo::Date(Moment::At(500 * HOUR));
        assert_eq!(
            card.go_to(target, &[], Grid::Utc, Timeframe::HOUR_1),
            Scrolled::NoBars
        );
    }
}
