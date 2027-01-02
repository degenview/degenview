//! The words for the market types, in the language in use. The types themselves
//! (`degenview_market_core::market`, `::exchange`, `::liquidation`) carry no text and import no `i18n`,
//! as the crate that owns them has no interface language; what a person reads about them is written
//! here, and every caller asks for it by function.

use crate::format::in_currency;
use crate::i18n::{tr, tr_c, tr_n};
use crate::model::watchlist::quote::compact_number;
use degenview_bars::kind::{
    ChartGroup, ChartType, ConstructionSource, LineDash, PriceSource, SizeMethod, Unsupported,
};
use degenview_market_core::exchange::{ExchangeMarket, Market};
use degenview_market_core::liquidation::MinSize;
use degenview_market_core::market::formula::{self, FormulaError};
use degenview_market_core::market::oanda::OandaEnvironment;
use degenview_market_core::market::quote::ExtendedSession;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Listing, TimeUnit, Timeframe, TimeframeParseError};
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

/// A timeframe's length in words, as a list of them says it: "5 minutes", "1 hour".
pub fn timeframe_length(timeframe: Timeframe) -> String {
    let count = timeframe.count();
    match timeframe.unit() {
        TimeUnit::Second => tr_n!(count, "{count} second", "{count} seconds"),
        TimeUnit::Minute => tr_n!(count, "{count} minute", "{count} minutes"),
        TimeUnit::Hour => tr_n!(count, "{count} hour", "{count} hours"),
        TimeUnit::Day => tr_n!(count, "{count} day", "{count} days"),
        TimeUnit::Week => tr_n!(count, "{count} week", "{count} weeks"),
        TimeUnit::Month => tr_n!(count, "{count} month", "{count} months"),
    }
}

/// Why some text, or a count and unit, is not a timeframe. The error's own words are English only.
pub fn timeframe_error(error: TimeframeParseError) -> String {
    match error {
        TimeframeParseError::Malformed => {
            tr!("Type a number and a unit: 30s, 22m, 3h, 2D, 1W, 3M").to_owned()
        }
        TimeframeParseError::Zero => tr!("A timeframe can't be zero").to_owned(),
        TimeframeParseError::OutOfRange { unit, max } => match unit {
            TimeUnit::Second => tr!("Seconds go from 1 to {max}", max = max),
            TimeUnit::Minute => tr!("Minutes go from 1 to {max}", max = max),
            TimeUnit::Hour => tr!("Hours go from 1 to {max}", max = max),
            TimeUnit::Day => tr!("Days go from 1 to {max}", max = max),
            TimeUnit::Week => tr!("Weeks go from 1 to {max}", max = max),
            TimeUnit::Month => tr!("Months go from 1 to {max}", max = max),
        },
        TimeframeParseError::YearsUnsupported => {
            tr!("Only 1Y is a year; use up to 12M for anything shorter").to_owned()
        }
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

/// What a session outside regular hours is called: beside its icon, or on the icon's hover.
pub fn extended_session(session: ExtendedSession) -> &'static str {
    match session {
        ExtendedSession::Pre => tr!("Pre-market"),
        ExtendedSession::Post => tr!("Post-market"),
        ExtendedSession::Overnight => tr!("Overnight"),
    }
}

/// The tag beside an extended-hours price on a chart's axis.
pub fn extended_tag(session: ExtendedSession) -> &'static str {
    match session {
        ExtendedSession::Pre => tr_c!("pre-market price tag", "Pre"),
        ExtendedSession::Post => tr_c!("post-market price tag", "Post"),
        ExtendedSession::Overnight => tr_c!("overnight price tag", "Overnight"),
    }
}

/// The words beside the highest and the lowest price in view on a chart's axis.
pub fn high_low_tags() -> [&'static str; 2] {
    [
        tr_c!("highest price tag", "High"),
        tr_c!("lowest price tag", "Low"),
    ]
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

/// A choice of the market flow panel's size filter, its amount written as the figures beside it.
pub fn min_size(size: MinSize) -> String {
    if size == MinSize::Any {
        return tr!("Any size").to_owned();
    }
    let amount = in_currency(&compact_number(size.notional()), Some("USD"));
    tr!("{amount} and up", amount = amount)
}

/// Why no price alert can be set at or under zero, which a spread's chart reaches.
pub fn alert_level_above_zero() -> &'static str {
    tr!("An alert level must be above zero.")
}

/// Why `text` is no formula, as the picker and an import say it.
pub fn formula_problem(text: &str, error: &FormulaError) -> String {
    match error {
        FormulaError::Syntax { at } => match text.get(*at..) {
            Some(rest) if !rest.is_empty() => tr!("Check the formula at “{text}”.", text = rest),
            _ => tr!("The formula is not finished.").to_owned(),
        },
        FormulaError::UnknownVenue(prefix) => tr!("{prefix} isn't supported.", prefix = prefix),
        FormulaError::NoCandles(source) => tr!(
            "{venue} has no candles to calculate with.",
            venue = source.display_name()
        ),
        FormulaError::Nested => tr!("A formula can't hold another formula.").to_owned(),
        FormulaError::NoSymbol => tr!("A formula needs at least one market.").to_owned(),
        FormulaError::TooLong => tr!("This formula is too long.").to_owned(),
        FormulaError::TooManySymbols => tr_n!(
            formula::MAX_SYMBOLS,
            "A formula can hold at most {count} market.",
            "A formula can hold at most {count} markets."
        ),
    }
}

// MARK: Chart kinds and sessions (`degenview_bars`)

/// A group in the chart-type menu.
pub fn chart_group(group: ChartGroup) -> &'static str {
    match group {
        ChartGroup::Standard => tr!("Standard"),
        ChartGroup::LinesAndAreas => tr!("Lines & Areas"),
        ChartGroup::PriceBased => tr!("Price-Based"),
    }
}

/// A chart type in the menu.
pub fn chart_type(chart_type: ChartType) -> &'static str {
    match chart_type {
        ChartType::Candles => tr!("Candles"),
        ChartType::HollowCandles => tr!("Hollow Candles"),
        ChartType::Bars => tr!("Bars"),
        ChartType::HighLowBars => tr!("High-Low Bars"),
        ChartType::VolumeCandles => tr!("Volume Candles"),
        ChartType::HeikinAshi => tr!("Heikin Ashi"),
        ChartType::Renko => tr!("Renko"),
        ChartType::Kagi => tr!("Kagi"),
        ChartType::LineBreak => tr!("Line Break"),
        ChartType::PointAndFigure => tr!("Point & Figure"),
        ChartType::Range => tr!("Range"),
        ChartType::Line => tr_c!("chart type", "Line"),
        ChartType::LineWithMarkers => tr!("Line with Markers"),
        ChartType::StepLine => tr!("Step Line"),
        ChartType::Area => tr!("Area"),
        ChartType::HlcArea => tr!("HLC Area"),
        ChartType::Baseline => tr!("Baseline"),
        ChartType::Columns => tr!("Columns"),
    }
}

/// Why a source cannot show a chart type, for a screen. MCP clients get the English
/// `ChartType::unsupported_reason`.
pub fn unsupported_reason(reason: Unsupported) -> &'static str {
    match reason {
        Unsupported::DrawnAsLine => tr!("This market is drawn as a line"),
        Unsupported::NoVolume => tr!("This source reports no volume"),
        Unsupported::NoVolumeHere => tr!("This market has no volume at this timeframe"),
    }
}

/// The series a line, area, baseline or column chart follows.
pub fn price_source(source: PriceSource) -> &'static str {
    match source {
        PriceSource::Open => tr_c!("price", "Open"),
        PriceSource::High => tr!("High"),
        PriceSource::Low => tr!("Low"),
        PriceSource::Close => tr_c!("price", "Close"),
        // Pine's own names for the series, the same in every language.
        PriceSource::Hl2 => "HL2",
        PriceSource::Hlc3 => "HLC3",
        PriceSource::Ohlc4 => "OHLC4",
    }
}

/// How a line is dashed.
pub fn line_dash(dash: LineDash) -> &'static str {
    match dash {
        LineDash::Solid => tr!("Solid"),
        LineDash::Dashed => tr!("Dashed"),
        LineDash::Dotted => tr!("Dotted"),
    }
}

/// How a Renko or Point & Figure box is sized.
pub fn size_method(method: SizeMethod) -> &'static str {
    match method {
        SizeMethod::Traditional => tr!("Traditional"),
        SizeMethod::Atr => "ATR",
        SizeMethod::Percent => tr!("Percent of price"),
    }
}

/// What a constructed bar reads.
pub fn construction_source(source: ConstructionSource) -> &'static str {
    match source {
        ConstructionSource::Close => tr_c!("price", "Close"),
        ConstructionSource::HighLow => tr!("High/Low"),
    }
}

/// What the chart's session button says: TradingView's short names.
pub fn session_button(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => tr_c!("session button: regular trading hours", "RTH"),
        SessionMode::Extended => tr_c!("session button: extended trading hours", "ETH"),
        SessionMode::Hours24 => tr_c!("session button", "24h"),
        SessionMode::Hours23 => tr_c!("session button", "23h"),
    }
}

/// The name of a session choice in a menu.
pub fn session_name(session: SessionMode) -> &'static str {
    match session {
        SessionMode::Regular => tr_c!("trading session", "Regular"),
        SessionMode::Extended => tr_c!("trading session", "Extended"),
        SessionMode::Hours24 => tr_c!("trading session", "24 hours"),
        SessionMode::Hours23 => tr_c!("trading session", "23 hours"),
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

    /// Each variant's English name, as the methods these functions replaced wrote them: a name on
    /// the wrong arm would show a person the wrong thing in a menu and no catalog check would see it.
    #[test]
    fn every_chart_kind_name_is_the_one_the_menus_always_showed() {
        for (value, name) in [
            (ChartGroup::Standard, "Standard"),
            (ChartGroup::LinesAndAreas, "Lines & Areas"),
            (ChartGroup::PriceBased, "Price-Based"),
        ] {
            assert_eq!(chart_group(value), name, "{value:?}");
        }
        for (value, name) in [
            (ChartType::Candles, "Candles"),
            (ChartType::HollowCandles, "Hollow Candles"),
            (ChartType::Bars, "Bars"),
            (ChartType::HighLowBars, "High-Low Bars"),
            (ChartType::VolumeCandles, "Volume Candles"),
            (ChartType::HeikinAshi, "Heikin Ashi"),
            (ChartType::Renko, "Renko"),
            (ChartType::Kagi, "Kagi"),
            (ChartType::LineBreak, "Line Break"),
            (ChartType::PointAndFigure, "Point & Figure"),
            (ChartType::Range, "Range"),
            (ChartType::Line, "Line"),
            (ChartType::LineWithMarkers, "Line with Markers"),
            (ChartType::StepLine, "Step Line"),
            (ChartType::Area, "Area"),
            (ChartType::HlcArea, "HLC Area"),
            (ChartType::Baseline, "Baseline"),
            (ChartType::Columns, "Columns"),
        ] {
            assert_eq!(chart_type(value), name, "{value:?}");
        }
        for (value, name) in [
            (PriceSource::Open, "Open"),
            (PriceSource::High, "High"),
            (PriceSource::Low, "Low"),
            (PriceSource::Close, "Close"),
            (PriceSource::Hl2, "HL2"),
            (PriceSource::Hlc3, "HLC3"),
            (PriceSource::Ohlc4, "OHLC4"),
        ] {
            assert_eq!(price_source(value), name, "{value:?}");
        }
        for (value, name) in [
            (LineDash::Solid, "Solid"),
            (LineDash::Dashed, "Dashed"),
            (LineDash::Dotted, "Dotted"),
        ] {
            assert_eq!(line_dash(value), name, "{value:?}");
        }
        for (value, name) in [
            (SizeMethod::Traditional, "Traditional"),
            (SizeMethod::Atr, "ATR"),
            (SizeMethod::Percent, "Percent of price"),
        ] {
            assert_eq!(size_method(value), name, "{value:?}");
        }
        for (value, name) in [
            (ConstructionSource::Close, "Close"),
            (ConstructionSource::HighLow, "High/Low"),
        ] {
            assert_eq!(construction_source(value), name, "{value:?}");
        }
    }

    #[test]
    fn every_session_name_is_the_one_the_menus_always_showed() {
        for (session, button, name) in [
            (SessionMode::Regular, "RTH", "Regular"),
            (SessionMode::Extended, "ETH", "Extended"),
            (SessionMode::Hours24, "24h", "24 hours"),
            (SessionMode::Hours23, "23h", "23 hours"),
        ] {
            assert_eq!(session_button(session), button, "{session:?}");
            assert_eq!(session_name(session), name, "{session:?}");
        }
    }

    #[test]
    fn the_reasons_a_market_cannot_show_a_chart_type_are_worded_as_before() {
        for (reason, text) in [
            (Unsupported::DrawnAsLine, "This market is drawn as a line"),
            (Unsupported::NoVolume, "This source reports no volume"),
            (
                Unsupported::NoVolumeHere,
                "This market has no volume at this timeframe",
            ),
        ] {
            assert_eq!(unsupported_reason(reason), text, "{reason:?}");
        }
    }
}
