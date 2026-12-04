//! Which Alpaca data feed serves bars of a timeframe, and what a chart says about it.
//!
//! IEX is a single venue: real time, but its volume is 2-4% of the consolidated one, which skews
//! Volume, VWAP and every volume-based script. SIP carries every US venue, 15 minutes late on the
//! free (Basic) plan. The delay is invisible on a daily bar, so bars of a day and longer come from
//! SIP and intraday bars stay on IEX. The app does not know the account's plan.

use crate::market::session;
use crate::{DataSource, Timeframe};
use std::time::Duration;

/// How long after the regular close a stock's bars may still change: a Basic account gets the
/// consolidated tape 15 minutes late, and late trades follow.
const SETTLING_MS: i64 = 20 * 60_000;

/// How often a source is asked for candles that cannot change but for a late correction. Well
/// under the 30 seconds after which paper trading refuses an order's price, the strictest of the
/// ages a stock's data is held to.
pub const SETTLED_POLL: Duration = Duration::from_secs(20);

/// An Alpaca stock data feed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlpacaFeed {
    Iex,
    Sip,
}

impl AlpacaFeed {
    /// The feed bars of `bar` (the length asked of Alpaca, not a folded one) come from.
    pub const fn for_bars(bar: Timeframe) -> Self {
        if bar.is_intraday() {
            Self::Iex
        } else {
            Self::Sip
        }
    }

    /// The `feed` query parameter.
    pub const fn query(self) -> &'static str {
        match self {
            Self::Iex => "iex",
            Self::Sip => "sip",
        }
    }
}

impl DataSource {
    /// How a chart of `timeframe` names where its bars come from: the exchange, and for Alpaca
    /// the feed that carries the timeframe. [`DataSource::display_name`] stays the venue's stable
    /// name; portfolio and paper keys are built from it.
    pub fn chart_feed_label(self, timeframe: Timeframe) -> &'static str {
        match (self, AlpacaFeed::for_bars(timeframe)) {
            (Self::Alpaca, AlpacaFeed::Sip) => "Alpaca (SIP · 15 min delay on Basic)",
            (source, _) => source.display_name(),
        }
    }

    /// Whether no bar of `symbol` is expected to change at `now_ms`: a market that trades in sessions, from
    /// shortly after a close to the next open. Its candles cover the regular session only, so
    /// asking for them as often as inside it spends the account's requests on the same answer.
    pub fn bars_are_settled(self, symbol: &str, now_ms: i64) -> bool {
        let grid = self.market_grid(symbol);
        if !grid.is_us_session() {
            return false;
        }
        let day = session::local_day(now_ms);
        let moving = grid.day_open_ms(day)..grid.day_close_ms(day) + SETTLING_MS;
        !(session::is_trading_day(day) && moving.contains(&now_ms))
    }

    /// Whether this source answers from what is kept on this computer (Tiingo's archive): the
    /// answer arriving says nothing of how old its price is, only the price's own time does.
    pub fn answers_from_kept_prices(self) -> bool {
        self == Self::Tiingo
    }

    /// Whether the last close of a chart of `timeframe` is a price of this moment on every
    /// account. False for Alpaca bars from SIP, which a Basic account gets 15 minutes late, and
    /// for bars read from what is kept, which may end long ago.
    pub fn bars_are_real_time(self, timeframe: Timeframe) -> bool {
        !(self.answers_from_kept_prices()
            || self == Self::Alpaca && AlpacaFeed::for_bars(timeframe) == AlpacaFeed::Sip)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::parse_iso8601;

    #[test]
    fn a_stocks_bars_are_settled_outside_the_session_and_its_late_data() {
        let settled =
            |text: &str| DataSource::Alpaca.bars_are_settled("AAPL", parse_iso8601(text).unwrap());
        // Monday 30 November 2026: the session is 14:30 to 21:00 UTC.
        assert!(settled("2026-11-30T14:29:59Z"));
        assert!(!settled("2026-11-30T14:30:00Z"));
        assert!(
            !settled("2026-11-30T21:19:59Z"),
            "late data is still coming"
        );
        assert!(settled("2026-11-30T21:20:00Z"));
        // The half day after Thanksgiving closes at 18:00 UTC.
        assert!(!settled("2026-11-27T18:19:00Z"));
        assert!(settled("2026-11-27T18:20:00Z"));
        // Thanksgiving and a Saturday, at what would be midsession.
        assert!(settled("2026-11-26T17:00:00Z"));
        assert!(settled("2026-11-28T17:00:00Z"));
        // The clocks differ in summer: 09:30 New York is 13:30 UTC.
        assert!(!settled("2026-07-06T13:30:00Z"));
    }

    #[test]
    fn a_market_that_never_shuts_is_never_settled() {
        let saturday = parse_iso8601("2026-11-28T17:00:00Z").unwrap();
        for source in [
            DataSource::Binance,
            DataSource::Oanda,
            DataSource::Polymarket,
        ] {
            assert!(!source.bars_are_settled("X", saturday), "{source:?}");
        }
    }

    #[test]
    fn days_and_longer_come_from_sip_minutes_and_hours_from_iex() {
        for timeframe in [Timeframe::DAY_1, Timeframe::WEEK_1, Timeframe::MONTH_1] {
            assert_eq!(AlpacaFeed::for_bars(timeframe).query(), "sip");
        }
        for timeframe in [Timeframe::MINUTE_1, Timeframe::HOUR_1] {
            assert_eq!(AlpacaFeed::for_bars(timeframe).query(), "iex");
        }
    }

    #[test]
    fn a_charts_feed_is_the_feed_of_the_bars_it_is_folded_from() {
        let timeframes = Timeframe::PRESETS.into_iter().chain(
            ["2d", "3h", "22m", "24h", "3M", "1Y"].map(|text| Timeframe::parse(text).unwrap()),
        );
        for timeframe in timeframes {
            let Some(plan) = DataSource::Alpaca.plan(timeframe) else {
                continue;
            };
            assert_eq!(
                AlpacaFeed::for_bars(timeframe),
                AlpacaFeed::for_bars(plan.base()),
                "{timeframe}"
            );
        }
    }

    #[test]
    fn a_chart_names_the_feed_that_carries_its_timeframe() {
        assert_eq!(
            DataSource::Alpaca.chart_feed_label(Timeframe::HOUR_1),
            "Alpaca (IEX)"
        );
        assert_eq!(
            DataSource::Alpaca.chart_feed_label(Timeframe::DAY_1),
            "Alpaca (SIP · 15 min delay on Basic)"
        );
        assert_eq!(
            DataSource::Binance.chart_feed_label(Timeframe::DAY_1),
            "Binance"
        );
    }

    #[test]
    fn the_venue_name_stays_put_because_portfolio_and_paper_keys_use_it() {
        assert_eq!(DataSource::Alpaca.display_name(), "Alpaca (IEX)");
    }

    #[test]
    fn only_alpaca_sip_bars_may_be_late() {
        assert!(DataSource::Alpaca.bars_are_real_time(Timeframe::HOUR_1));
        assert!(!DataSource::Alpaca.bars_are_real_time(Timeframe::DAY_1));
        assert!(DataSource::Binance.bars_are_real_time(Timeframe::DAY_1));
        assert!(!DataSource::Tiingo.bars_are_real_time(Timeframe::HOUR_1));
    }

    /// At 06:00 New York `^VIX` is being calculated and a stock is not; its candles settle twenty
    /// minutes after 16:15.
    #[test]
    fn vix_bars_move_on_its_own_hours() {
        let settled = |symbol, text: &str| {
            DataSource::Yahoo.bars_are_settled(symbol, parse_iso8601(text).unwrap())
        };
        // Wednesday 2 December 2026, New York five hours behind UTC.
        assert!(!settled("^VIX", "2026-12-02T11:00:00Z"));
        assert!(settled("^GSPC", "2026-12-02T11:00:00Z"));
        assert!(settled("^VIX", "2026-12-02T08:14:59Z"));
        assert!(!settled("^VIX", "2026-12-02T21:34:59Z"));
        assert!(settled("^VIX", "2026-12-02T21:35:00Z"));
    }
}
