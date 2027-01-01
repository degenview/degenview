//! The bar magnifier (TradingView's `use_bar_magnifier`): the lower-timeframe candles inside each
//! chart bar, in time order, so the broker fills orders along the path those candles took instead
//! of the path it assumes for the chart bar. The strategy itself still runs once per chart bar.

use degenview_market_core::Kline;

/// One lower-timeframe candle's prices: open, high, low and close.
pub type SubBar = [f64; 4];

/// The lower-timeframe candles of a series of chart bars, found by the chart bar's open time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Magnifier {
    prices: Vec<SubBar>,
    /// Per chart bar that has candles inside it: its open time and the range of `prices` they take.
    bars: Vec<(i64, usize, usize)>,
}

impl Magnifier {
    /// Assigns each of `candles` (lower-timeframe, `step_ms` apart, in time order) to the chart
    /// bar of `bars` it opens in. A bar holds the candles opening from its open up to its end: its
    /// close time rounded up to a whole `step_ms`, and never past the next bar's open, so a gap in
    /// the bars never pulls later candles into a bar. Candles outside every bar are dropped.
    ///
    /// A bar keeps its candles only when they can stand for it, so no fill lands at a price the bar
    /// did not trade; otherwise it fills along its own assumed path:
    /// - The market's own candles (`proxy` false) must reach the bar's high and low: a bar whose
    ///   candles miss part of it (a hole in the lower timeframe) is left out.
    /// - Another market's candles (`proxy`, a perpetual magnified by its spot pair) must cover the
    ///   whole bar, one candle per step; their prices are then mapped onto the bar's range (their
    ///   lowest low to its low, their highest high to its high), so the order in which they reached
    ///   the extremes is what is kept.
    ///
    /// Every kept path is held inside the bar's high and low, starts at the bar's open and ends at
    /// its close.
    pub fn new(bars: &[Kline], step_ms: i64, candles: &[Kline], proxy: bool) -> Self {
        let mut magnifier = Self::default();
        let step = step_ms.max(1);
        let mut cursor = 0;
        for (index, bar) in bars.iter().enumerate() {
            let open = bar.open_time;
            let length = (bar.close_time - open).max(1);
            let mut end = open + (length + step - 1) / step * step;
            if let Some(next) = bars.get(index + 1) {
                end = end.min(next.open_time);
            }
            while cursor < candles.len() && candles[cursor].open_time < open {
                cursor += 1;
            }
            let mut inside: Vec<&Kline> = Vec::new();
            while cursor < candles.len() && candles[cursor].open_time < end {
                let candle = &candles[cursor];
                // A candle repeated or out of order is not a step of the path.
                if inside
                    .last()
                    .is_none_or(|last| candle.open_time > last.open_time)
                {
                    inside.push(candle);
                }
                cursor += 1;
            }
            if let Some(path) = bar_path(bar, &inside, step, end, proxy) {
                let start = magnifier.prices.len();
                magnifier.prices.extend(path);
                magnifier.bars.push((open, start, magnifier.prices.len()));
            }
        }
        magnifier.prices.shrink_to_fit();
        magnifier.bars.shrink_to_fit();
        magnifier
    }

    /// The candles inside the chart bar that opens at `open_time`; empty when there are none.
    pub fn within(&self, open_time: i64) -> &[SubBar] {
        match self.bars.binary_search_by_key(&open_time, |bar| bar.0) {
            Ok(index) => {
                let (_, start, end) = self.bars[index];
                &self.prices[start..end]
            }
            Err(_) => &[],
        }
    }

    /// How many chart bars have candles inside them.
    pub fn bars_covered(&self) -> usize {
        self.bars.len()
    }

    /// How many lower-timeframe candles it holds.
    pub fn candles(&self) -> usize {
        self.prices.len()
    }

    /// The open time of the oldest chart bar with candles inside it.
    pub fn first_open(&self) -> Option<i64> {
        self.bars.first().map(|bar| bar.0)
    }

    /// This magnifier's bars that open before `from`, then `newer`'s: the magnifier carried on
    /// over bars that came later, each bar's path its own. While more than `max_candles` are held
    /// the oldest bars are let go; the second value says whether any were.
    pub fn extended(&self, from: i64, newer: &Magnifier, max_candles: usize) -> (Self, bool) {
        let kept = self.bars.partition_point(|bar| bar.0 < from);
        let paths: Vec<(i64, &[SubBar])> = self.bars[..kept]
            .iter()
            .map(|&(open, start, end)| (open, &self.prices[start..end]))
            .chain(
                newer
                    .bars
                    .iter()
                    .map(|&(open, start, end)| (open, &newer.prices[start..end])),
            )
            .collect();
        let mut held: usize = paths.iter().map(|(_, path)| path.len()).sum();
        let mut skip = 0;
        while held > max_candles && skip < paths.len() {
            held -= paths[skip].1.len();
            skip += 1;
        }
        let mut magnifier = Self {
            prices: Vec::with_capacity(held),
            bars: Vec::with_capacity(paths.len() - skip),
        };
        for (open, path) in &paths[skip..] {
            let start = magnifier.prices.len();
            magnifier.prices.extend_from_slice(path);
            magnifier.bars.push((*open, start, magnifier.prices.len()));
        }
        (magnifier, skip > 0)
    }
}

/// The path of `bar` along `inside` (its candles, in time order), or `None` when they cannot stand
/// for it (see [`Magnifier::new`]).
fn bar_path(
    bar: &Kline,
    inside: &[&Kline],
    step: i64,
    end: i64,
    proxy: bool,
) -> Option<Vec<SubBar>> {
    let first = inside.first()?;
    let high = inside
        .iter()
        .map(|candle| candle.high)
        .fold(f64::MIN, f64::max);
    let low = inside
        .iter()
        .map(|candle| candle.low)
        .fold(f64::MAX, f64::min);
    let (bar_high, bar_low) = (bar.high.max(bar.low), bar.low.min(bar.high));
    let map: Box<dyn Fn(f64) -> f64> = if proxy {
        let whole = first.open_time == bar.open_time
            && inside.len() as i64 == (end - bar.open_time) / step
            && inside
                .windows(2)
                .all(|pair| pair[1].open_time - pair[0].open_time == step);
        if !whole || high <= low {
            return None;
        }
        let scale = (bar_high - bar_low) / (high - low);
        Box::new(move |price| bar_low + (price - low) * scale)
    } else {
        // A little room for rounding: the bar's extremes are the candles' own.
        let room = 1e-9 * bar_high.abs().max(1.0);
        if high < bar_high - room || low > bar_low + room {
            return None;
        }
        Box::new(|price| price)
    };
    let clamp = |price: f64| map(price).clamp(bar_low, bar_high);
    let mut path: Vec<SubBar> = inside
        .iter()
        .map(|candle| {
            [
                clamp(candle.open),
                clamp(candle.high),
                clamp(candle.low),
                clamp(candle.close),
            ]
        })
        .collect();
    let last = path.len() - 1;
    path[0][0] = bar.open.clamp(bar_low, bar_high);
    path[last][3] = bar.close.clamp(bar_low, bar_high);
    for prices in &mut path {
        // The open and close moved to the bar's own stay within the candle's high and low.
        prices[1] = prices[1].max(prices[0]).max(prices[3]);
        prices[2] = prices[2].min(prices[0]).min(prices[3]);
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::StrategySettings;
    use crate::strategy::broker::{Broker, Order, OrderKind};

    fn candle(open_time: i64, open: f64, high: f64, low: f64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time,
            open,
            high,
            low,
            close,
            volume: 0.0,
        }
    }

    fn order(kind: OrderKind, id: &str, is_long: bool) -> Order {
        Order {
            kind,
            id: id.to_owned(),
            is_long,
            quantity: Some(1.0),
            quantity_percent: None,
            reversal: 0.0,
            waiting: 0.0,
            limit: None,
            stop: None,
            from_entry: None,
            profit_ticks: None,
            loss_ticks: None,
            sequence: 0,
            called: 0,
            comment: String::new(),
            comment_profit: None,
            comment_loss: None,
            oca: None,
            placed: None,
            covered_side: None,
            overridden: Vec::new(),
            immediately: false,
        }
    }

    fn broker() -> Broker {
        Broker::new(StrategySettings {
            commission_value: 0.0,
            slippage: 0,
            ..StrategySettings::default()
        })
    }

    /// A long opened at 100 with a stop at 95 and a take-profit at 110; the bar after it opens at
    /// 104 and reaches both, and the assumed path goes to its nearer extreme, the high, first.
    fn long_with_bracket() -> Broker {
        let mut broker = broker();
        broker.place(order(OrderKind::Entry, "L", true));
        broker.process(candle(0, 100.0, 100.0, 100.0, 100.0), 0, 0, 0.01);
        let mut exit = order(OrderKind::Exit, "X", true);
        exit.quantity = None;
        exit.stop = Some(95.0);
        exit.limit = Some(110.0);
        broker.place(exit);
        broker
    }

    const BOTH: (f64, f64, f64, f64) = (104.0, 111.0, 94.0, 100.0);

    #[test]
    fn without_sub_bars_the_assumed_path_takes_the_profit_first() {
        let mut broker = long_with_bracket();
        let (open, high, low, close) = BOTH;
        broker.process_within(candle(60, open, high, low, close), 60, &[], 1, 0.01);
        assert_eq!(broker.closed_trades.len(), 1);
        assert_eq!(broker.closed_trades[0].exit_price, 110.0);
    }

    #[test]
    fn sub_bars_that_fall_first_fill_the_stop() {
        let mut broker = long_with_bracket();
        let (open, high, low, close) = BOTH;
        // The minutes: down to 94 first, then up to 111.
        let minutes: [SubBar; 3] = [
            [104.0, 104.5, 94.0, 96.0],
            [96.0, 104.0, 95.5, 103.0],
            [103.0, 111.0, 99.0, 100.0],
        ];
        broker.process_within(candle(60, open, high, low, close), 60, &minutes, 1, 0.01);
        assert_eq!(broker.closed_trades.len(), 1);
        assert_eq!(broker.closed_trades[0].exit_price, 95.0);
    }

    #[test]
    fn a_gap_between_sub_bars_fills_at_the_next_ones_open() {
        let mut broker = long_with_bracket();
        let minutes: [SubBar; 2] = [[101.0, 102.0, 99.0, 99.5], [93.0, 111.0, 92.0, 100.0]];
        broker.process_within(candle(60, 101.0, 111.0, 92.0, 100.0), 60, &minutes, 1, 0.01);
        assert_eq!(broker.closed_trades[0].exit_price, 93.0);
    }

    #[test]
    fn a_limit_entry_fills_where_a_sub_bar_reaches_it() {
        let mut broker = broker();
        let mut entry = order(OrderKind::Entry, "L", true);
        entry.limit = Some(97.0);
        broker.place(entry);
        // The chart bar's own path (open nearer the low) would reach 97 on its way down; the
        // minutes open with a gap below it, so it fills at that minute's open.
        let minutes: [SubBar; 2] = [[100.0, 103.0, 99.0, 99.0], [96.0, 98.0, 95.0, 97.5]];
        broker.process_within(candle(0, 100.0, 103.0, 95.0, 97.5), 0, &minutes, 0, 0.01);
        assert_eq!(broker.position_size(), 1.0);
        assert_eq!(broker.open_trades[0].entry_price, 96.0);
        let mut plain = self::broker();
        let mut entry = order(OrderKind::Entry, "L", true);
        entry.limit = Some(97.0);
        plain.place(entry);
        plain.process(candle(0, 100.0, 103.0, 95.0, 97.5), 0, 0, 0.01);
        assert_eq!(plain.open_trades[0].entry_price, 97.0);
    }

    #[test]
    fn a_short_is_called_at_the_minute_that_leaves_it_short_of_margin() {
        // All the equity short at 100, which any rise calls: the bar's own path falls to 80 first,
        // where the minutes rose to 110 before that.
        let short = || {
            let mut broker = Broker::new(StrategySettings {
                initial_capital: 100.0,
                ..StrategySettings::default()
            });
            broker.place(order(OrderKind::Entry, "S", false));
            broker.process(candle(0, 100.0, 100.0, 100.0, 100.0), 0, 0, 0.01);
            broker
        };
        let bar = candle(60, 95.0, 110.0, 80.0, 90.0);
        let mut plain = short();
        plain.process(bar.clone(), 60, 1, 0.01);
        let mut magnified = short();
        let minutes: [SubBar; 2] = [[95.0, 110.0, 95.0, 105.0], [105.0, 105.0, 80.0, 90.0]];
        magnified.process_within(bar, 60, &minutes, 1, 0.01);
        for broker in [&plain, &magnified] {
            assert_eq!(broker.closed_trades[0].exit_price, 110.0);
        }
        // Called at 110 either way, but only the bar's own path had been to 80 by then.
        assert_eq!(
            plain.closed_trades[0].max_runup,
            20.0 * plain.closed_trades[0].quantity
        );
        assert_eq!(
            magnified.closed_trades[0].max_runup,
            5.0 * magnified.closed_trades[0].quantity
        );
    }

    /// A chart bar of `step`-long candles from `open` to `end`.
    fn bar(open: i64, end: i64, [o, h, l, c]: [f64; 4]) -> Kline {
        Kline {
            open_time: open,
            close_time: end,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: 0.0,
        }
    }

    fn opens(magnifier: &Magnifier, open_time: i64) -> Vec<f64> {
        magnifier
            .within(open_time)
            .iter()
            .map(|prices| prices[0])
            .collect()
    }

    #[test]
    fn candles_go_to_the_chart_bar_they_open_in() {
        let minutes: Vec<Kline> = (0..7)
            .map(|minute| candle(minute * 10, minute as f64, 10.0, 0.0, minute as f64))
            .collect();
        // Chart bars at 10 and 30, each 20 long: 0 is before them, 50 and 60 after.
        let bars = [
            bar(10, 30, [1.0, 10.0, 0.0, 2.0]),
            bar(30, 50, [3.0, 10.0, 0.0, 4.0]),
        ];
        let magnifier = Magnifier::new(&bars, 10, &minutes, false);
        assert_eq!(opens(&magnifier, 10), [1.0, 2.0]);
        assert_eq!(opens(&magnifier, 30), [3.0, 4.0]);
        assert!(opens(&magnifier, 0).is_empty());
        assert!(opens(&magnifier, 20).is_empty());
        assert_eq!((magnifier.bars_covered(), magnifier.candles()), (2, 4));
    }

    #[test]
    fn a_magnifier_carried_on_takes_the_newer_paths_from_where_they_start_within_the_cap() {
        let minutes: Vec<Kline> = (0..6)
            .map(|step| candle(step * 10, step as f64, 10.0, 0.0, step as f64))
            .collect();
        let bars = [
            bar(0, 20, [0.0, 10.0, 0.0, 1.0]),
            bar(20, 40, [2.0, 10.0, 0.0, 3.0]),
        ];
        let older = Magnifier::new(&bars, 10, &minutes[..3], false);
        assert_eq!(
            opens(&older, 20),
            [2.0],
            "the bar at 20 had half its candles"
        );
        // The bar at 20 is fetched again, whole, with the one after it.
        let later = [bars[1].clone(), bar(40, 60, [4.0, 10.0, 0.0, 5.0])];
        let newer = Magnifier::new(&later, 10, &minutes[2..], false);
        let (whole, trimmed) = older.extended(20, &newer, 100);
        assert!(!trimmed);
        assert_eq!(opens(&whole, 0), [0.0, 1.0]);
        assert_eq!(opens(&whole, 20), [2.0, 3.0]);
        assert_eq!(opens(&whole, 40), [4.0, 5.0]);
        assert_eq!(whole.first_open(), Some(0));

        let (newest, trimmed) = older.extended(20, &newer, 4);
        assert!(trimmed);
        assert_eq!(newest.first_open(), Some(20), "the oldest bar let go");
        assert_eq!(newest.candles(), 4);
    }

    #[test]
    fn a_gap_in_the_bars_keeps_later_candles_out_of_a_bar() {
        // Bars of 20 at 0 and 60: the candles at 20 and 40 lie in the hole between them.
        let minutes: Vec<Kline> = (0..8)
            .map(|step| candle(step * 10, step as f64, 10.0, 0.0, step as f64))
            .collect();
        let bars = [
            bar(0, 20, [0.0, 10.0, 0.0, 1.0]),
            bar(60, 80, [6.0, 10.0, 0.0, 7.0]),
        ];
        let magnifier = Magnifier::new(&bars, 10, &minutes, false);
        assert_eq!(opens(&magnifier, 0), [0.0, 1.0]);
        assert_eq!(opens(&magnifier, 60), [6.0, 7.0]);
    }

    #[test]
    fn candles_that_miss_the_bars_extremes_leave_it_on_its_own_path() {
        // The bar went to 120, but the candle that did is missing.
        let minutes = [candle(0, 100.0, 105.0, 95.0, 101.0)];
        let bars = [bar(0, 20, [100.0, 120.0, 95.0, 101.0])];
        let magnifier = Magnifier::new(&bars, 10, &minutes, false);
        assert!(magnifier.within(0).is_empty());
        assert_eq!(magnifier.candles(), 0);
    }

    #[test]
    fn another_markets_candles_are_mapped_into_the_bar() {
        // Spot ran from 200 to 210 and 190; the perpetual's bar from 100, between 95 and 110.
        let spot = [
            candle(0, 200.0, 201.0, 190.0, 192.0),
            candle(10, 192.0, 210.0, 191.0, 205.0),
        ];
        let bars = [bar(0, 20, [100.0, 110.0, 95.0, 107.0])];
        let magnifier = Magnifier::new(&bars, 10, &spot, true);
        let path = magnifier.within(0);
        assert_eq!(path.len(), 2);
        for prices in path {
            assert!(
                prices.iter().all(|price| (95.0..=110.0).contains(price)),
                "{path:?}"
            );
        }
        // Down to the bar's low first, then up to its high: the order spot took.
        assert_eq!(path[0][0], 100.0);
        assert_eq!(path[0][2], 95.0);
        assert_eq!(path[1][1], 110.0);
        assert_eq!(path[1][3], 107.0);
        // Spot missing a step of the bar: no magnifier for it.
        let partial = Magnifier::new(&bars, 10, &spot[..1], true);
        assert!(partial.within(0).is_empty());
    }
}
