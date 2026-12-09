//! Which day a crypto market's change in a watchlist is measured over.
//!
//! Crypto exchanges quote a rolling 24 hours, so the figure moves with the clock. TradingView
//! lists the same markets against the UTC day: the change since 00:00 UTC, set against the
//! previous daily close. The choice is one app-wide setting (Settings ▸ Appearance), kept in
//! `model` like the chart time zone so the quote engine can read it without importing a view.

use degenview_market_core::{DataSource, Kline};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

const DAY_MS: i64 = 86_400_000;

/// What a crypto market's daily change is measured against.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DailyChange {
    /// The price 24 hours ago, as the exchange's own ticker gives it.
    #[default]
    Rolling24h,
    /// The close of the previous UTC day, as TradingView lists crypto.
    UtcMidnight,
}

impl DailyChange {
    pub const ALL: [Self; 2] = [Self::Rolling24h, Self::UtcMidnight];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rolling24h => crate::i18n::tr!("Last 24 hours"),
            Self::UtcMidnight => crate::i18n::tr!("Since 00:00 UTC"),
        }
    }

    /// Whether the choice reaches `source`: the exchanges whose day is the UTC day. Forex, the
    /// price aggregators and the DEX pools have no such day, and stocks already change from the
    /// previous close.
    pub fn applies_to(source: DataSource) -> bool {
        matches!(
            source,
            DataSource::Binance
                | DataSource::Coinbase
                | DataSource::Okx
                | DataSource::Kraken
                | DataSource::Bybit
                | DataSource::Bitget
                | DataSource::KuCoin
                | DataSource::Gate
                | DataSource::Mexc
                | DataSource::Bitvavo
                | DataSource::Bitstamp
                | DataSource::Hyperliquid
        )
    }
}

static UTC_MIDNIGHT: AtomicBool = AtomicBool::new(false);

/// The choice in force, set at startup and when the Settings page changes it.
pub fn active() -> DailyChange {
    if UTC_MIDNIGHT.load(Ordering::Relaxed) {
        DailyChange::UtcMidnight
    } else {
        DailyChange::Rolling24h
    }
}

pub fn set_active(choice: DailyChange) {
    UTC_MIDNIGHT.store(choice == DailyChange::UtcMidnight, Ordering::Relaxed);
}

/// The UTC day `time_ms` falls on, counted from 1970-01-01.
pub fn utc_day(time_ms: i64) -> i64 {
    time_ms.div_euclid(DAY_MS)
}

/// The price a UTC day's change is measured from, read from the market's newest daily candles
/// (oldest first): the previous day's close, or the day's own open when no candle precedes it.
/// `None` when the newest candle is not today's, a market that has not traded since 00:00 UTC.
pub fn utc_day_reference(candles: &[Kline], now_ms: i64) -> Option<f64> {
    let today = candles
        .last()
        .filter(|candle| utc_day(candle.open_time) == utc_day(now_ms))?;
    let price = candles
        .iter()
        .rev()
        .nth(1)
        .filter(|previous| utc_day(previous.open_time) == utc_day(now_ms) - 1)
        .map_or(today.open, |previous| previous.close);
    (price.is_finite() && price > 0.0).then_some(price)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: i64 = 20_000 * DAY_MS + 12 * 3_600_000;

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
            day(19_998, 1.0, 2.0),
            day(19_999, 2.1, 3.0),
            day(20_000, 3.2, 3.5),
        ];
        assert_eq!(utc_day_reference(&candles, NOON), Some(3.0));
    }

    #[test]
    fn a_market_with_one_candle_is_measured_from_its_open() {
        assert_eq!(utc_day_reference(&[day(20_000, 3.2, 3.5)], NOON), Some(3.2));
    }

    #[test]
    fn a_gap_before_today_leaves_the_open_not_an_older_close() {
        let candles = [day(19_990, 1.0, 2.0), day(20_000, 3.2, 3.5)];
        assert_eq!(utc_day_reference(&candles, NOON), Some(3.2));
    }

    #[test]
    fn a_market_silent_since_yesterday_has_no_reference() {
        assert_eq!(utc_day_reference(&[day(19_999, 2.1, 3.0)], NOON), None);
        assert_eq!(utc_day_reference(&[], NOON), None);
    }

    #[test]
    fn the_day_turns_at_midnight_utc() {
        assert_eq!(utc_day(20_000 * DAY_MS - 1), 19_999);
        assert_eq!(utc_day(20_000 * DAY_MS), 20_000);
        assert_eq!(utc_day(-1), -1);
    }

    #[test]
    fn only_exchanges_on_the_utc_day_take_the_choice() {
        assert!(DailyChange::applies_to(DataSource::Binance));
        assert!(DailyChange::applies_to(DataSource::Hyperliquid));
        for source in [
            DataSource::Oanda,
            DataSource::Alpaca,
            DataSource::CoinGecko,
            DataSource::DexScreener,
            DataSource::Polymarket,
        ] {
            assert!(!DailyChange::applies_to(source), "{source:?}");
        }
    }

    #[test]
    fn the_saved_names_are_stable() {
        assert_eq!(
            serde_json::to_string(&DailyChange::UtcMidnight).unwrap(),
            "\"utc_midnight\""
        );
        assert_eq!(
            serde_json::from_str::<DailyChange>("\"rolling24h\"").unwrap(),
            DailyChange::Rolling24h
        );
    }
}
