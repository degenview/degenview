//! What the user's own markets are, as far as the rest of the app asks of a market.
//!
//! Every other source's facts are written in this crate. A user's are their own: the host publishes
//! them here when it loads or changes them, and the methods of [`crate::DataSource`] read them as
//! they read the tables of indices and futures. A code not published reads as a plain series: UTC
//! days, no volume, no currency, never stale.

use crate::Timeframe;
use crate::market::bucket::Grid;
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};

/// The facts of one series.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomMarket {
    /// Where its bars are cut.
    pub grid: Grid,
    /// The length of the candles it is made of; `None` for single points, which make candles of
    /// any length.
    pub candles: Option<Timeframe>,
    /// Decimal places to write; by the size of the value when absent.
    pub decimals: Option<u8>,
    /// The currency its values are money in; `None` where they are bare numbers.
    pub currency: Option<String>,
    /// What a script's `syminfo.type` reads.
    pub syminfo_kind: &'static str,
    /// Whether its bars carry traded amounts.
    pub has_volume: bool,
    /// How old its newest value may be and still read as current; `None`: it does not age.
    pub stale_after_secs: Option<u64>,
    /// Whether a value stands until the next one (figures, ticks, trades), rather than being of
    /// its own bar only.
    pub holds_value: bool,
    /// Whether its values are prices a strategy may simulate orders on.
    pub simulates_orders: bool,
    /// Whether a value can have been published after the time it describes.
    pub point_in_time: bool,
    /// The smallest step between two of its values, where it says one.
    pub min_tick: Option<f64>,
}

impl Default for CustomMarket {
    fn default() -> Self {
        Self {
            grid: Grid::Utc,
            candles: None,
            decimals: None,
            currency: None,
            syminfo_kind: "custom",
            has_volume: false,
            stale_after_secs: None,
            holds_value: false,
            simulates_orders: false,
            point_in_time: false,
            min_tick: None,
        }
    }
}

/// The most decimal places a tick is read to.
const MAX_TICK_PLACES: u8 = 12;

impl CustomMarket {
    /// The decimal places to write: the ones declared, else those the smallest price step needs
    /// (0.25 is written with two), else none, and the price is written by its size. Without this a
    /// future priced at 28,000 with a step of 0.25 was written as whole numbers.
    pub fn quoted_decimals(&self) -> Option<u8> {
        self.decimals.or_else(|| places_of_step(self.min_tick?))
    }

    /// Whether it has candles of `timeframe`: they are only ever joined into longer ones.
    pub fn serves(&self, timeframe: Timeframe) -> bool {
        self.candles
            .is_none_or(|base| Grid::Utc.fold_base(timeframe, &[base]).is_some())
    }
}

/// The least places that write `step` exactly: `0.25` is two, `5` none.
pub(super) fn places_of_step(step: f64) -> Option<u8> {
    if !step.is_finite() || step <= 0.0 {
        return None;
    }
    (0..=MAX_TICK_PLACES).find(|places| {
        let scaled = step * 10f64.powi(i32::from(*places));
        (scaled - scaled.round()).abs() < 1e-6 * scaled
    })
}

static MARKETS: RwLock<BTreeMap<String, Arc<CustomMarket>>> = RwLock::new(BTreeMap::new());

/// The code of `symbol`, which may name one field of a series (`CPI.YOY`), as it is filed.
fn code_of(symbol: &str) -> String {
    let symbol = symbol.trim();
    symbol
        .split_once('.')
        .map_or(symbol, |(code, _)| code)
        .to_ascii_uppercase()
}

/// Replaces what is known of every series: those left out are forgotten.
pub fn publish(markets: impl IntoIterator<Item = (String, CustomMarket)>) {
    let markets = markets
        .into_iter()
        .map(|(code, market)| (code_of(&code), Arc::new(market)))
        .collect();
    *MARKETS.write().unwrap_or_else(PoisonError::into_inner) = markets;
}

/// Adds or changes what is known of one series.
pub fn set(code: &str, market: CustomMarket) {
    MARKETS
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(code_of(code), Arc::new(market));
}

/// What is known of the series `symbol` names.
pub fn find(symbol: &str) -> Option<Arc<CustomMarket>> {
    MARKETS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&code_of(symbol))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataSource, InstrumentId};

    #[test]
    fn candles_make_only_lengths_that_are_multiples_of_their_own() {
        set(
            "CORE_HOURS",
            CustomMarket {
                candles: Some(Timeframe::HOUR_1),
                ..CustomMarket::default()
            },
        );
        set("CORE_POINTS", CustomMarket::default());
        let served = |code: &str| {
            let market = InstrumentId::new(DataSource::Custom, code);
            ["1m", "30m", "1h", "90m", "4h", "1D"]
                .into_iter()
                .filter(|text| market.serves(Timeframe::parse(text).unwrap()))
                .collect::<Vec<_>>()
        };
        assert_eq!(served("core_hours"), ["1h", "4h", "1D"]);
        assert_eq!(served("CORE_POINTS").len(), 6);
        // Its venue will say.
        assert_eq!(served("CORE_UNPUBLISHED").len(), 6);
    }

    #[test]
    fn a_price_step_says_the_places_where_none_are_declared() {
        let with = |decimals, min_tick| CustomMarket {
            decimals,
            min_tick,
            ..CustomMarket::default()
        };
        assert_eq!(with(None, None).quoted_decimals(), None);
        assert_eq!(with(None, Some(0.25)).quoted_decimals(), Some(2));
        assert_eq!(with(None, Some(0.5)).quoted_decimals(), Some(1));
        assert_eq!(with(None, Some(0.0001)).quoted_decimals(), Some(4));
        assert_eq!(with(None, Some(5.0)).quoted_decimals(), Some(0));
        assert_eq!(with(None, Some(0.000_000_5)).quoted_decimals(), Some(7));
        // Not a step at all.
        assert_eq!(with(None, Some(0.0)).quoted_decimals(), None);
        assert_eq!(with(None, Some(f64::NAN)).quoted_decimals(), None);
        // What was declared wins.
        assert_eq!(with(Some(3), Some(0.25)).quoted_decimals(), Some(3));
        set("core_stepped", with(None, Some(0.25)));
        assert_eq!(DataSource::Custom.quoted_decimals("CORE_STEPPED"), Some(2));
    }

    #[test]
    fn a_series_answers_as_a_market_with_what_was_published_of_it() {
        let custom = DataSource::Custom;
        // Codes of this test's own: the table is shared by every test of the process.
        set(
            "core_priced",
            CustomMarket {
                decimals: Some(3),
                currency: Some("EUR".to_owned()),
                syminfo_kind: "index",
                has_volume: true,
                grid: Grid::UsEquities,
                ..CustomMarket::default()
            },
        );
        for symbol in ["CORE_PRICED", "core_priced.bid"] {
            assert_eq!(custom.quoted_decimals(symbol), Some(3), "{symbol}");
            assert_eq!(custom.price_currency(symbol), "EUR");
            assert_eq!(custom.written_currency(symbol).as_deref(), Some("EUR"));
            assert_eq!(custom.syminfo_kind(symbol), "index");
            assert!(custom.is_index(symbol));
            assert!(custom.provides_volume(symbol, Timeframe::HOUR_1));
            assert_eq!(custom.market_grid(symbol), Grid::UsEquities);
            // It keeps the stock session without being a stock.
            assert!(!custom.is_stock(symbol));
            assert!(!custom.has_extended_hours(symbol));
            assert!(!custom.bars_are_settled(
                symbol,
                crate::market::session::SessionMode::Regular,
                0
            ));
        }
    }

    #[test]
    fn a_series_nobody_described_is_a_bare_number() {
        let custom = DataSource::Custom;
        let symbol = "CORE_UNKNOWN";
        assert_eq!(find(symbol), None);
        assert_eq!(custom.market_grid(symbol), Grid::Utc);
        assert_eq!(custom.written_currency(symbol), None);
        assert_eq!(custom.price_currency(symbol), "");
        assert_eq!(custom.syminfo_kind(symbol), "custom");
        assert!(!custom.provides_volume(symbol, Timeframe::HOUR_1));
        assert!(!custom.has_tradable_price());
        assert!(custom.takes_indicators());
    }
}
