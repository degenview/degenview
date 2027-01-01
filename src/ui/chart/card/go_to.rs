//! Moving the chart where "Go to" asked. The bars it needs are already loaded, as far as the
//! market has them (`workspace::go_to`); this only moves the viewport, so no script reruns, no
//! drawing changes, and linked charts follow through the usual time-range sync.

use super::{ChartCard, Scrolled};
use crate::model::chart::canvas::visible_window_of;
use crate::model::chart::go_to::{GoTo, Moment};
use crate::model::chart::viewport::MIN_ZOOM;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::{Kline, Timeframe};

#[derive(Default)]
pub(super) struct GoToState {
    /// Whether this chart has the "Go to" button: the workspace's charts do, a preview does not.
    pub(super) offered: bool,
    /// The button was clicked, until the workspace reads it.
    pub(super) requested: bool,
    /// A jump refitted a price scale the user had placed: the next frame places it again, on
    /// what it then draws.
    pub(super) pin_prices: bool,
}

impl ChartCard {
    /// Puts the "Go to" button on this chart's navigation group.
    pub fn offer_go_to(&mut self) {
        self.go_to.offered = true;
    }

    /// Whether the "Go to" button was clicked since this was last read.
    pub fn take_go_to_request(&mut self) -> bool {
        std::mem::take(&mut self.go_to.requested)
    }

    /// A click of the "Go to date" navigation button, as the frame's overlays report it.
    #[cfg(test)]
    pub fn press_go_to_for_test(&mut self) {
        self.apply_navigation(crate::ui::chart::buttons::NavAction::GoTo, 0);
    }

    /// Shows what was asked, as TradingView does: the prices refit the bars shown, and a price
    /// scale the user had placed stays placed. A moment before the oldest bar held shows the
    /// oldest and says [`Scrolled::BeforeHistory`].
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
        self.sync
            .scrolled_from
            .get_or_insert(self.viewport.horizontal);
        self.go_to.pin_prices |= !self.prices_fit_screen();
        self.reset_price_scale();
        self.gesture = None;
        let asked = |moment: Moment| moment.bar(candles, grid, timeframe);
        match target {
            GoTo::Date(moment) => {
                let index = asked(moment);
                let time = index.map_or(bars[0].open_time, |index| candles[index].open_time);
                let moved = self.scroll_to_time(time, candles);
                if index.is_some() {
                    moved
                } else {
                    Scrolled::BeforeHistory
                }
            }
            GoTo::Range { from, to } => {
                let first = asked(from).map(|index| candles[index].open_time);
                // A candle that built several bars has them all before the next one opens.
                let end = asked(to).map_or(candles[0].open_time, |index| {
                    candles
                        .get(index + 1)
                        .map_or(i64::MAX, |next| next.open_time)
                });
                self.show_range(first, end, bars)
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

    /// Fits the bars from the one running at `from` to the last that opened before `end` across
    /// the plot, at least two of them. `from` is `None` when it is before the history.
    fn show_range(&mut self, from: Option<i64>, end: i64, bars: &[Kline]) -> Scrolled {
        let first = from.map_or(0, |time| {
            bars.partition_point(|bar| bar.open_time <= time)
                .saturating_sub(1)
        });
        let last = bars
            .partition_point(|bar| bar.open_time < end)
            .saturating_sub(1)
            .max(first)
            .max(1.min(bars.len() - 1));
        // One bar alone is shown with the one before it.
        let first = first.min(last.saturating_sub(1));
        let widths = self.bar_widths(bars);
        self.viewport.margin_folded = false;
        let (units, free) = {
            let axis = self.bar_axis(bars.len(), widths.as_deref());
            let units = axis.units_at((last + 1) as f64) - axis.units_at(first as f64);
            (units, axis.reserved)
        };
        // Shorter than the right margin itself: the margin gives way.
        self.viewport.margin_folded = units.round() < (MIN_ZOOM + free) as f64;
        let axis = self.bar_axis(bars.len(), widths.as_deref());
        let middle = (axis.units_at(first as f64) + axis.units_at((last + 1) as f64)) / 2.0;
        let horizontal = &mut self.viewport.horizontal;
        // The plot is the bars shown and the free slots together; the range is to fill both.
        horizontal.fit((units - axis.reserved as f64).round() as usize, axis);
        let shown = (horizontal.visible + axis.reserved) as f64;
        horizontal.right_offset = axis.offset_at(middle + shown / 2.0);
        horizontal.clamp(axis);
        self.marks.bar = None;
        if from.is_some() {
            Scrolled::Done
        } else {
            Scrolled::BeforeHistory
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::canvas_tests::{Harness, series};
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
        assert!(
            ((left + right) / 2.0 - 500.5).abs() <= 1.0,
            "{left}..{right}"
        );
        assert!(card.prices_fit_screen());
        assert_eq!(card.bar_marker(), Some(500 * HOUR));
    }

    #[test]
    fn a_date_is_mid_plot_however_much_of_it_is_margin() {
        let bars = candles(1_000);
        for (margin, zoomed) in [(10, 20), (10, 120), (60, 20), (200, 50)] {
            let mut card = with_margin(margin);
            card.set_visible_candles(zoomed);
            card.go_to(
                GoTo::Date(Moment::At(500 * HOUR)),
                &bars,
                Grid::Utc,
                Timeframe::HOUR_1,
            );
            let (left, right) = span(&card, bars.len());
            assert!(
                ((left + right) / 2.0 - 500.5).abs() < 1e-9,
                "{margin}/{zoomed}: {left}..{right}"
            );
        }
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

    fn range(from: i64, to: i64) -> GoTo {
        GoTo::Range {
            from: Moment::At(from * HOUR),
            to: Moment::At(to * HOUR),
        }
    }

    fn with_margin(right: u16) -> ChartCard {
        let mut card = ChartCard::default();
        card.appearance_mut().canvas.margins.right = right;
        card
    }

    /// Every length of range, anywhere in the series, whatever the right margin and the zoom
    /// before: exactly those bars are on screen.
    #[test]
    fn any_range_is_exactly_what_shows() {
        let bars = candles(1_000);
        for margin in [0, 10, 200, 500] {
            for zoomed in [20, 120, 1_000] {
                for length in [2_i64, 3, 10, 19, 20, 21, 100, 220, 500, 999, 1_000] {
                    for from in [0, 1, 500, 1_000 - length] {
                        if from + length > 1_000 {
                            continue;
                        }
                        let mut card = with_margin(margin);
                        card.set_visible_candles(zoomed);
                        let to = from + length - 1;
                        let case = format!("margin {margin}, zoom {zoomed}, {from}..={to}");
                        assert_eq!(
                            card.go_to(range(from, to), &bars, Grid::Utc, Timeframe::HOUR_1),
                            Scrolled::Done,
                            "{case}"
                        );
                        assert_eq!(
                            card.shown_span(&bars),
                            Some((from * HOUR, to * HOUR)),
                            "{case}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn one_bar_is_shown_with_the_one_before_it_and_the_oldest_with_the_one_after() {
        let bars = candles(1_000);
        for (asked, shown) in [(500, (499, 500)), (0, (0, 1)), (999, (998, 999))] {
            let mut card = ChartCard::default();
            card.go_to(range(asked, asked), &bars, Grid::Utc, Timeframe::HOUR_1);
            assert_eq!(
                card.shown_span(&bars),
                Some((shown.0 * HOUR, shown.1 * HOUR)),
                "{asked}"
            );
        }
        // A range that ends before the history shows the oldest bars.
        let mut card = ChartCard::default();
        assert_eq!(
            card.go_to(range(-9, -5), &bars, Grid::Utc, Timeframe::HOUR_1),
            Scrolled::BeforeHistory
        );
        assert_eq!(card.shown_span(&bars), Some((0, HOUR)));
    }

    #[test]
    fn a_series_of_one_or_two_bars_is_gone_to_without_trouble() {
        for count in [1, 2] {
            let bars = candles(count);
            for target in [range(0, 0), range(-3, 9), GoTo::Date(Moment::At(0))] {
                let mut card = with_margin(200);
                card.go_to(target, &bars, Grid::Utc, Timeframe::HOUR_1);
                assert!(card.shown_span(&bars).is_some(), "{count}: {target:?}");
            }
        }
    }

    #[test]
    fn a_tight_range_stays_through_frames_and_the_margin_returns_on_the_way_out() {
        let mut harness = Harness::new(Default::default());
        harness.candles = series(1_000);
        harness.draw();
        let candles = harness.candles.clone();
        harness
            .card
            .go_to(range(400, 402), &candles, Grid::Utc, Timeframe::HOUR_1);
        harness.draw();
        assert_eq!(
            harness.card.shown_span(&candles),
            Some((400 * HOUR, 402 * HOUR))
        );
        assert_eq!(harness.card.reserved_slots(), 0, "no room for a margin");

        // Kept across a restart, short of the usual least zoom.
        let mut restored = ChartCard::default();
        restored.set_visible_candles(harness.card.visible_candles());
        restored.restore_viewport(harness.card.saved_viewport());
        assert_eq!(
            restored.shown_span(&candles),
            Some((400 * HOUR, 402 * HOUR))
        );

        // Zoomed out far enough, the margin is back and the right edge has not jumped.
        let right_edge = |card: &ChartCard| {
            candles.len() as f64 + card.reserved_slots() as f64
                - card.viewport.horizontal.right_offset
        };
        let edge = right_edge(&harness.card);
        harness.card.viewport.horizontal.visible = 80;
        harness.draw();
        assert!(harness.card.reserved_slots() > 0);
        assert!((right_edge(&harness.card) - edge).abs() < 1e-6);
    }

    #[test]
    fn a_margin_returning_on_the_newest_bar_stays_beyond_it() {
        let mut harness = Harness::new(Default::default());
        harness.candles = series(1_000);
        harness.draw();
        let candles = harness.candles.clone();
        harness
            .card
            .go_to(range(997, 999), &candles, Grid::Utc, Timeframe::HOUR_1);
        harness.draw();
        harness.card.viewport.horizontal.visible = 80;
        harness.draw();
        assert!(harness.card.reserved_slots() > 0);
        assert!(harness.card.viewport.horizontal.follows_latest());
    }

    #[test]
    fn scrolling_to_the_latest_bar_brings_the_margin_back() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        card.go_to(range(400, 402), &bars, Grid::Utc, Timeframe::HOUR_1);
        card.scroll_to_latest();
        assert!(card.reserved_slots() > 0);
    }

    #[test]
    fn a_placed_price_scale_stays_placed_around_the_bars_gone_to() {
        for placed in [false, true] {
            let mut harness = Harness::new(Default::default());
            harness.candles = series(1_000);
            harness.draw();
            if placed {
                harness.card.place_prices_for_test(1.0, 2.0);
                harness.draw();
            }
            let candles = harness.candles.clone();
            harness.card.go_to(
                GoTo::Date(Moment::At(500 * HOUR)),
                &candles,
                Grid::Utc,
                Timeframe::HOUR_1,
            );
            harness.draw();
            assert_eq!(harness.card.prices_fit_screen(), !placed);
            if let Some(range) = harness.card.viewport.vertical.manual {
                let close = candles[500].close;
                assert!(range.minimum < close && close < range.maximum, "{range:?}");
            }
        }
    }

    #[test]
    fn the_oldest_bar_gone_to_from_before_it_sits_mid_plot() {
        let bars = candles(1_000);
        let mut card = ChartCard::default();
        card.go_to(
            GoTo::Date(Moment::At(-HOUR)),
            &bars,
            Grid::Utc,
            Timeframe::HOUR_1,
        );
        let (left, right) = span(&card, bars.len());
        assert!(((left + right) / 2.0 - 0.5).abs() <= 1.0, "{left}..{right}");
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
            assert_eq!(
                card.shown_span(&bars).map(|(first, _)| first),
                Some(0),
                "{target:?}"
            );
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
