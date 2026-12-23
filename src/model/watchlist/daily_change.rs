//! Which day a market's change in a watchlist is measured over.
//!
//! Crypto exchanges and forex brokers quote a rolling 24 hours, so the figure moves with the
//! clock. TradingView lists the same markets against the previous daily close: a crypto market's
//! day is the UTC day, a currency pair's the trading day that turns at 17:00 New York. The choice
//! is one app-wide setting (Settings ▸ Appearance), kept in `model` like the chart time zone so the
//! quote engine can read it without importing a view.

use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// What a market's daily change is measured against.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DailyChange {
    /// The price 24 hours ago, as the exchange's own ticker gives it.
    #[default]
    Rolling24h,
    /// The previous daily close, as TradingView lists crypto and forex.
    PreviousClose,
}

impl DailyChange {
    pub const ALL: [Self; 2] = [Self::Rolling24h, Self::PreviousClose];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rolling24h => crate::i18n::tr!("Last 24 hours"),
            Self::PreviousClose => crate::i18n::tr!("Since the previous close"),
        }
    }

    /// The grid whose days `source`'s change is measured over, or `None` where the choice does
    /// not reach it: stocks already change from the previous close, and the price aggregators,
    /// the DEX pools and the prediction markets have no TradingView day to follow.
    pub fn day_grid(source: DataSource) -> Option<Grid> {
        match source {
            DataSource::Binance
            | DataSource::Coinbase
            | DataSource::Okx
            | DataSource::Kraken
            | DataSource::Bybit
            | DataSource::Bitget
            | DataSource::KuCoin
            | DataSource::BingX
            | DataSource::Gate
            | DataSource::Mexc
            | DataSource::Bitvavo
            | DataSource::Bitstamp
            | DataSource::Bitpanda
            | DataSource::Robinhood
            | DataSource::Hyperliquid
            | DataSource::Deriv
            | DataSource::CryptoCap => Some(Grid::Utc),
            DataSource::Oanda | DataSource::Tiingo | DataSource::CTrader => Some(Grid::Forex),
            _ => None,
        }
    }
}

static PREVIOUS_CLOSE: AtomicBool = AtomicBool::new(false);

/// The choice in force, set at startup and when the Settings page changes it.
pub fn active() -> DailyChange {
    if PREVIOUS_CLOSE.load(Ordering::Relaxed) {
        DailyChange::PreviousClose
    } else {
        DailyChange::Rolling24h
    }
}

pub fn set_active(choice: DailyChange) {
    PREVIOUS_CLOSE.store(choice == DailyChange::PreviousClose, Ordering::Relaxed);
}

/// The day of `grid` that `now_ms` counts for, as its daily candles are dated (days since the
/// epoch): the UTC date, or a currency pair's trading day. While the forex market is shut the
/// day is the last one that traded, so a weekend still shows Friday's move.
pub fn day_of(grid: Grid, now_ms: i64) -> i64 {
    match grid {
        Grid::Forex if !forex::is_open(now_ms) => forex::closed_since(now_ms).map_or_else(
            || forex::trading_day(now_ms),
            |closed| forex::trading_day(closed - 1),
        ),
        Grid::Forex => forex::trading_day(now_ms),
        _ => now_ms.div_euclid(DAY_MS),
    }
}

/// Which candles a market's reference is read from, and how many: two daily candles for a day
/// that turns at UTC midnight, and for a currency pair the hours since the close before its day,
/// because Oanda cuts its daily candles at UTC midnight and TradingView's day turns at 17:00 New
/// York.
pub fn reference_candles(grid: Grid, now_ms: i64) -> (Timeframe, usize) {
    match grid {
        Grid::Forex => {
            let open = forex::day_open_ms(day_of(grid, now_ms));
            let hours = (now_ms - open).max(0) / HOUR_MS + FOREX_LEAD_HOURS + 1;
            (Timeframe::HOUR_1, hours as usize)
        }
        _ => (Timeframe::DAY_1, 2),
    }
}

/// Hours asked for beyond those since the rollover, so the hour that ends on it is among them.
const FOREX_LEAD_HOURS: i64 = 2;

/// The price a day's change is measured from, read from the candles [`reference_candles`] names
/// (oldest first): the previous day's close, or for a market that has none before today, the
/// day's own open. `None` when the market has not traded today, or has no candle to read it from.
pub fn day_reference(grid: Grid, candles: &[Kline], now_ms: i64) -> Option<f64> {
    let price = match grid {
        Grid::Forex => close_before_rollover(candles, now_ms),
        _ => close_of_previous_day(candles, now_ms),
    }?;
    (price.is_finite() && price > 0.0).then_some(price)
}

/// The previous date's daily close, or today's open when no candle precedes today's.
fn close_of_previous_day(candles: &[Kline], now_ms: i64) -> Option<f64> {
    let today = day_of(Grid::Utc, now_ms);
    let newest = candles
        .last()
        .filter(|candle| candle.open_time.div_euclid(DAY_MS) == today)?;
    Some(
        candles
            .iter()
            .rev()
            .nth(1)
            .filter(|previous| previous.open_time.div_euclid(DAY_MS) == today - 1)
            .map_or(newest.open, |previous| previous.close),
    )
}

/// The close of the hour candle that ends at today's trading day's open, 17:00 New York: the one
/// the day before closed on. After the weekend it is Friday's last hour, since nothing trades
/// between.
///
/// It is only that close once the candles reach past the rollover: a source that is behind (an
/// archive an hour old) or an hour built from its first half alone would otherwise give the price
/// of 16:00 or 16:30, which is then kept for the whole day. Until then there is no reference and
/// the look-up is asked again.
fn close_before_rollover(candles: &[Kline], now_ms: i64) -> Option<f64> {
    let open = forex::day_open_ms(day_of(Grid::Forex, now_ms));
    candles.last().filter(|candle| candle.open_time >= open)?;
    let before = candles
        .iter()
        .rev()
        .find(|candle| candle.open_time + HOUR_MS <= open)?;
    let missing = forex::open_between(before.open_time + HOUR_MS, open);
    (missing == 0).then_some(before.close)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2023-10-04, a Wednesday (day 19_634 since the epoch), at noon UTC.
    const NOON: i64 = 19_634 * DAY_MS + 12 * 3_600_000;

    fn day(index: i64, open: f64, close: f64) -> Kline {
        Kline {
            open_time: index * DAY_MS,
            close_time: (index + 1) * DAY_MS - 1,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            volume: 1.0,
        }
    }

    #[test]
    fn the_reference_is_the_previous_days_close() {
        let candles = [
            day(19_632, 1.0, 2.0),
            day(19_633, 2.1, 3.0),
            day(19_634, 3.2, 3.5),
        ];
        assert_eq!(day_reference(Grid::Utc, &candles, NOON), Some(3.0));
    }

    #[test]
    fn a_market_with_one_candle_is_measured_from_its_open() {
        let candles = [day(19_634, 3.2, 3.5)];
        assert_eq!(day_reference(Grid::Utc, &candles, NOON), Some(3.2));
    }

    #[test]
    fn a_gap_before_today_leaves_the_open_not_an_older_close() {
        let candles = [day(19_620, 1.0, 2.0), day(19_634, 3.2, 3.5)];
        assert_eq!(day_reference(Grid::Utc, &candles, NOON), Some(3.2));
    }

    #[test]
    fn a_market_silent_since_yesterday_has_no_reference() {
        assert_eq!(
            day_reference(Grid::Utc, &[day(19_633, 2.1, 3.0)], NOON),
            None
        );
        assert_eq!(day_reference(Grid::Utc, &[], NOON), None);
    }

    #[test]
    fn the_utc_day_turns_at_midnight_utc() {
        assert_eq!(day_of(Grid::Utc, 19_634 * DAY_MS - 1), 19_633);
        assert_eq!(day_of(Grid::Utc, 19_634 * DAY_MS), 19_634);
        assert_eq!(day_of(Grid::Utc, -1), -1);
    }

    #[test]
    fn a_pairs_day_turns_at_17_00_new_york() {
        // 2023-10-04 20:59 UTC is 16:59 in New York (daylight time): still Wednesday's day.
        let before = 19_634 * DAY_MS + (20 * 60 + 59) * 60_000;
        assert_eq!(day_of(Grid::Forex, before), 19_634);
        assert_eq!(day_of(Grid::Forex, before + 60_000), 19_635);
    }

    fn hour(open_time: i64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + HOUR_MS - 1,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        }
    }

    /// 2023-10-04 21:00 UTC is 17:00 New York (daylight time).
    const WEDNESDAY_ROLLOVER: i64 = 19_634 * DAY_MS + 21 * HOUR_MS;

    #[test]
    fn a_pair_is_measured_from_the_hour_that_closed_at_the_rollover() {
        let candles: Vec<Kline> = (-4..3)
            .map(|offset| {
                hour(
                    WEDNESDAY_ROLLOVER + offset * HOUR_MS,
                    1.0 + offset as f64 / 10.0,
                )
            })
            .collect();
        // The candle that opens an hour before the rollover closes at 0.9 and ends on it.
        let now = WEDNESDAY_ROLLOVER + 2 * HOUR_MS + 600_000;
        assert_eq!(day_reference(Grid::Forex, &candles, now), Some(0.9));
        // Before the rollover, the day is the one before: its reference is a day earlier.
        let before = WEDNESDAY_ROLLOVER - 30 * 60_000;
        assert_eq!(day_of(Grid::Forex, before), 19_634);
        assert_eq!(day_reference(Grid::Forex, &candles, before), None);
    }

    #[test]
    fn a_source_that_has_not_reached_the_rollover_gives_no_reference_yet() {
        // 17:20 New York, the archive is an hour behind: its newest hour opened at 15:00.
        let now = WEDNESDAY_ROLLOVER + 20 * 60_000;
        let behind: Vec<Kline> = (-6..-1)
            .map(|offset| hour(WEDNESDAY_ROLLOVER + offset * HOUR_MS, 1.0))
            .collect();
        assert_eq!(day_reference(Grid::Forex, &behind, now), None);
        // The hour that ends on the rollover is there but nothing after it: not proof that the
        // hour is whole (a fold of its first half alone looks the same), so it waits.
        let mut nothing_after = behind;
        nothing_after.push(hour(WEDNESDAY_ROLLOVER - HOUR_MS, 0.9));
        assert_eq!(day_reference(Grid::Forex, &nothing_after, now), None);
        nothing_after.push(hour(WEDNESDAY_ROLLOVER, 0.95));
        assert_eq!(day_reference(Grid::Forex, &nothing_after, now), Some(0.9));
    }

    #[test]
    fn a_stale_price_before_the_rollover_is_no_reference() {
        let candles = [hour(WEDNESDAY_ROLLOVER - 10 * HOUR_MS, 1.0)];
        let now = WEDNESDAY_ROLLOVER + HOUR_MS;
        assert_eq!(day_reference(Grid::Forex, &candles, now), None);
    }

    #[test]
    fn monday_is_measured_from_fridays_last_hour_and_a_weekend_from_thursdays() {
        // 2023-10-06 is a Friday: its close, 17:00 New York, is 21:00 UTC. Sunday's open is 21:00 UTC.
        let friday_close = 19_636 * DAY_MS + 21 * HOUR_MS;
        let friday_last = hour(friday_close - HOUR_MS, 2.5);
        let monday = 19_639 * DAY_MS + 12 * HOUR_MS;
        let sunday_open = hour(19_638 * DAY_MS + 21 * HOUR_MS, 2.6);
        assert_eq!(
            day_reference(Grid::Forex, &[friday_last.clone(), sunday_open], monday),
            Some(2.5)
        );
        let thursday_close = friday_close - DAY_MS;
        let thursday_last = hour(thursday_close - HOUR_MS, 2.0);
        // Saturday noon: shut, and the day is still Friday's, measured from Thursday's close.
        let saturday = 19_637 * DAY_MS + 12 * HOUR_MS;
        assert_eq!(day_of(Grid::Forex, saturday), 19_636);
        let candles = [thursday_last, friday_last];
        assert_eq!(day_reference(Grid::Forex, &candles, saturday), Some(2.0));
    }

    #[test]
    fn a_pair_asks_for_the_hours_since_its_rollover_and_a_crypto_market_for_two_days() {
        assert_eq!(reference_candles(Grid::Utc, NOON), (Timeframe::DAY_1, 2));
        let now = WEDNESDAY_ROLLOVER + 5 * HOUR_MS + 1;
        assert_eq!(reference_candles(Grid::Forex, now), (Timeframe::HOUR_1, 8));
    }

    #[test]
    fn only_markets_with_a_tradingview_day_take_the_choice() {
        assert_eq!(DailyChange::day_grid(DataSource::Binance), Some(Grid::Utc));
        assert_eq!(
            DailyChange::day_grid(DataSource::CryptoCap),
            Some(Grid::Utc)
        );
        assert_eq!(DailyChange::day_grid(DataSource::Oanda), Some(Grid::Forex));
        assert_eq!(DailyChange::day_grid(DataSource::Tiingo), Some(Grid::Forex));
        assert_eq!(
            DailyChange::day_grid(DataSource::CTrader),
            Some(Grid::Forex)
        );
        for source in [
            DataSource::Alpaca,
            DataSource::Yahoo,
            DataSource::CoinGecko,
            DataSource::DexScreener,
            DataSource::Polymarket,
        ] {
            assert_eq!(DailyChange::day_grid(source), None, "{source:?}");
        }
    }

    #[test]
    fn the_saved_names_are_stable() {
        assert_eq!(
            serde_json::to_string(&DailyChange::PreviousClose).unwrap(),
            "\"previous_close\""
        );
        assert_eq!(
            serde_json::from_str::<DailyChange>("\"rolling24h\"").unwrap(),
            DailyChange::Rolling24h
        );
    }
}
