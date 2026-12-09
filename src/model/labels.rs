//! The words for the market types, in the language in use. The types themselves
//! (`degenview_market_core::market`, `::exchange`, `::liquidation`) carry no text and import no `i18n`,
//! as the crate that owns them has no interface language; what a person reads about them is written
//! here, and every caller asks for it by function.

use crate::i18n::{tr, tr_c, tr_n};
use degenview_market_core::exchange::{ExchangeMarket, Market};
use degenview_market_core::liquidation::MinSize;
use degenview_market_core::market::ctrader::CTraderEnvironment;
use degenview_market_core::market::oanda::OandaEnvironment;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Listing, TimeUnit, Timeframe};
use std::time::Duration;

/// How a message names a listing: `Binance`, `Binance perp`.
pub fn listing(listing: Listing) -> String {
    let source = listing.source.display_name();
    match listing.market {
        Market::Spot => source.to_owned(),
        Market::Perpetual => tr!("{exchange} perp", exchange = source),
    }
}

/// How a panel names one market of an exchange: `Binance spot`, `Binance perp`.
pub fn exchange_market(venue: ExchangeMarket) -> String {
    let exchange = venue.exchange.name();
    match venue.market {
        Market::Spot => tr!("{exchange} spot", exchange = exchange),
        Market::Perpetual => tr!("{exchange} perp", exchange = exchange),
    }
}

/// A sentence-case name for tooltips: "Daily candles", "22-minute candles".
pub fn timeframe_description(timeframe: Timeframe) -> String {
    let count = timeframe.count();
    match (timeframe.unit(), count) {
        (TimeUnit::Second, 1) => tr!("One-second candles").to_owned(),
        (TimeUnit::Minute, 1) => tr!("One-minute candles").to_owned(),
        (TimeUnit::Hour, 1) => tr!("One-hour candles").to_owned(),
        (TimeUnit::Day, 1) => tr!("Daily candles").to_owned(),
        (TimeUnit::Week, 1) => tr!("Weekly candles").to_owned(),
        (TimeUnit::Month, 1) => tr!("Monthly candles").to_owned(),
        (TimeUnit::Month, 3) => tr!("Quarterly candles").to_owned(),
        (TimeUnit::Month, 12) => tr!("Yearly candles").to_owned(),
        (TimeUnit::Second, _) => tr!("{count}-second candles", count = count),
        (TimeUnit::Minute, _) => tr!("{count}-minute candles", count = count),
        (TimeUnit::Hour, _) => tr!("{count}-hour candles", count = count),
        (TimeUnit::Day, _) => tr!("{count}-day candles", count = count),
        (TimeUnit::Week, _) => tr!("{count}-week candles", count = count),
        (TimeUnit::Month, _) => tr!("{count}-month candles", count = count),
    }
}

/// How a chart of `timeframe` names where its bars come from: the market's exchange and, where
/// the data is not the exchange's own, what it is. The crypto market caps are CoinMarketCap's
/// website data, which it does not document.
pub fn chart_feed(
    source: DataSource,
    symbol: &str,
    timeframe: Timeframe,
    session: SessionMode,
) -> &'static str {
    match source {
        DataSource::CryptoCap => tr!("CoinMarketCap website data (unofficial)"),
        _ => source.chart_feed_label(symbol, timeframe, session),
    }
}

/// How late a market is published: `15 min delayed`.
pub fn data_delay(delay: Duration) -> String {
    let minutes = delay.as_secs().div_ceil(60);
    tr_n!(minutes, "{count} min delayed", "{count} min delayed")
}

/// The letter of the badge beside a late price, as TradingView marks one.
pub fn delay_badge() -> &'static str {
    tr_c!("badge beside a delayed price", "D")
}

pub fn oanda_environment(environment: OandaEnvironment) -> &'static str {
    match environment {
        OandaEnvironment::Live => tr_c!("Oanda environment", "Live"),
        OandaEnvironment::Practice => tr_c!("Oanda environment", "Practice"),
    }
}

pub fn ctrader_environment(environment: CTraderEnvironment) -> &'static str {
    match environment {
        CTraderEnvironment::Live => tr_c!("cTrader environment", "Live"),
        CTraderEnvironment::Demo => tr_c!("cTrader environment", "Demo"),
    }
}

pub fn min_size(size: MinSize) -> &'static str {
    match size {
        MinSize::Any => tr!("Any size"),
        MinSize::Thousand => tr!("$1K and up"),
        MinSize::TenThousand => tr!("$10K and up"),
        MinSize::HundredThousand => tr!("$100K and up"),
        MinSize::Million => tr!("$1M and up"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use degenview_market_core::exchange::Exchange;
    use degenview_market_core::{DataSource, InstrumentId};

    fn tf(count: u16, unit: TimeUnit) -> Timeframe {
        Timeframe::new(count, unit).expect("a timeframe")
    }

    #[test]
    fn a_charts_feed_is_named_by_its_exchange_and_the_market_caps_say_their_data_is_unofficial() {
        for timeframe in [Timeframe::MINUTE_5, Timeframe::DAY_1] {
            assert_eq!(
                chart_feed(
                    DataSource::CryptoCap,
                    "TOTAL",
                    timeframe,
                    SessionMode::default()
                ),
                "CoinMarketCap website data (unofficial)"
            );
            assert_eq!(
                chart_feed(
                    DataSource::Binance,
                    "BTCUSDT",
                    timeframe,
                    SessionMode::default()
                ),
                "Binance"
            );
        }
        assert_eq!(
            chart_feed(
                DataSource::Alpaca,
                "AAPL",
                Timeframe::DAY_1,
                SessionMode::default()
            ),
            "Alpaca (SIP · 15 min delay on Basic)"
        );
        with_locale(Locale::PSEUDO, || {
            assert_ne!(
                chart_feed(
                    DataSource::CryptoCap,
                    "TOTAL",
                    Timeframe::HOUR_1,
                    SessionMode::default()
                ),
                "CoinMarketCap website data (unofficial)"
            );
        });
    }

    #[test]
    fn a_listing_is_named_by_its_source_and_a_perpetual_says_so() {
        let spot = InstrumentId::new(DataSource::Binance, "BTCUSDT").listing();
        let perp = InstrumentId::new(DataSource::Binance, "BTCUSDT.P").listing();
        assert_eq!(listing(perp), "Binance perp");
        assert_eq!(listing(spot), "Binance");
    }

    #[test]
    fn every_venue_has_a_label() {
        let labels: Vec<String> = ExchangeMarket::TAKER_FLOW
            .iter()
            .map(|venue| exchange_market(*venue))
            .collect();
        assert_eq!(
            labels,
            [
                "Binance spot",
                "Binance perp",
                "Bybit spot",
                "Bybit perp",
                "Bitvavo spot"
            ]
        );
        assert_eq!(
            exchange_market(ExchangeMarket::new(Exchange::Bybit, Market::Spot)),
            "Bybit spot"
        );
    }

    #[test]
    fn every_size_has_a_label() {
        assert!(MinSize::ALL.iter().all(|size| !min_size(*size).is_empty()));
        assert_eq!(min_size(MinSize::HundredThousand), "$100K and up");
    }

    #[test]
    fn the_oanda_environments_are_named() {
        assert_eq!(oanda_environment(OandaEnvironment::Live), "Live");
        assert_eq!(oanda_environment(OandaEnvironment::Practice), "Practice");
        with_locale(Locale::PSEUDO, || {
            assert_ne!(oanda_environment(OandaEnvironment::Live), "Live");
        });
    }

    #[test]
    fn the_ctrader_environments_are_named() {
        assert_eq!(ctrader_environment(CTraderEnvironment::Live), "Live");
        assert_eq!(ctrader_environment(CTraderEnvironment::Demo), "Demo");
        with_locale(Locale::PSEUDO, || {
            assert_ne!(ctrader_environment(CTraderEnvironment::Demo), "Demo");
        });
    }

    #[test]
    fn legacy_timeframes_are_described() {
        for (timeframe, description) in [
            (Timeframe::HOUR_1, "One-hour candles"),
            (Timeframe::DAY_1, "Daily candles"),
            (Timeframe::WEEK_1, "Weekly candles"),
            (Timeframe::MONTH_1, "Monthly candles"),
            (Timeframe::MONTH_3, "Quarterly candles"),
            (Timeframe::YEAR_1, "Yearly candles"),
        ] {
            assert_eq!(timeframe_description(timeframe), description);
        }
    }

    #[test]
    fn other_lengths_are_described_generically() {
        let described = |timeframe| timeframe_description(timeframe);
        assert_eq!(described(tf(22, TimeUnit::Minute)), "22-minute candles");
        assert_eq!(described(Timeframe::MINUTE_1), "One-minute candles");
        assert_eq!(described(tf(2, TimeUnit::Day)), "2-day candles");
        assert_eq!(described(tf(3, TimeUnit::Hour)), "3-hour candles");
        assert_eq!(described(tf(2, TimeUnit::Week)), "2-week candles");
        assert_eq!(described(tf(6, TimeUnit::Month)), "6-month candles");
        assert_eq!(described(tf(30, TimeUnit::Second)), "30-second candles");
        assert_eq!(described(Timeframe::SECOND_1), "One-second candles");
    }
}
