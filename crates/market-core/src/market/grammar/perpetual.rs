//! Binance, Bybit, Bitget, BingX and Pionex write base and quote together, `BTCUSDT`, and share one namespace
//! between their two markets: `BTCUSDT` is the spot pair and `BTCUSDT.P` the perpetual of it. The
//! suffix is read and written here and nowhere else. A bare asset is quoted in USDT.
//!
//! On Binance and Bybit `BTCUSDT.P_OI` is the perpetual's open interest, as TradingView writes it:
//! a series of its own, filed under its own key, served by the perpetual's venue.

use super::joined::{quoted_in_usdt, requoted_pair, split_binance_pair};
use super::{SymbolGrammar, head_of};
use crate::exchange::Market;

pub struct Grammar {
    /// Whether releases that quoted ids in USDT again saved keys of this venue. Only those keys
    /// are read back as the pair's: on a venue added since, a key that looks requoted is a
    /// market of its own (Bitget's `BGSOLUSDT` is BGSOL/USDT).
    pub(super) requoted: bool,
    /// Whether the venue serves a perpetual's open interest (`BTCUSDT.P_OI`).
    pub(super) open_interest: bool,
}

impl Grammar {
    /// `symbol` as the market it is of: the perpetual of an open interest series, any other
    /// symbol itself.
    fn market_of<'a>(&self, symbol: &'a str) -> &'a str {
        split_open_interest(symbol)
            .filter(|_| self.open_interest)
            .unwrap_or(symbol)
    }
}

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase().replace(['/', '-'], "");
        let market_id = self.market_of(&upper);
        let (pair, market) = split_market(market_id);
        let mut id = join_market(&quoted_in_usdt(pair), market);
        if market_id.len() < upper.len() {
            id.push_str(OPEN_INTEREST_SUFFIX);
        }
        id
    }

    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.to_uppercase();
        // Before `head_of`, which cuts at the `_` of `_OI`.
        let head = split_market(head_of(self.market_of(&upper))).0;
        split_binance_pair(head)
            .map(|(base, _)| base)
            .unwrap_or(head)
            .to_owned()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.to_uppercase();
        split_binance_pair(split_market(self.market_of(&upper)).0)
            .map(|(_, quote)| quote.to_owned())
    }

    fn market(&self, id: &str) -> Market {
        split_market(self.market_of(id)).1
    }

    fn short_name(&self, asset: &str, market: Market) -> String {
        join_market(asset, market)
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        split_binance_pair(symbol)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}{quote}"))
    }

    fn requoted_pair<'a>(&self, symbol: &'a str) -> Option<&'a str> {
        requoted_pair(symbol).filter(|_| self.requoted)
    }
}

const PERPETUAL_SUFFIX: &str = ".P";

/// What follows a perpetual's symbol to name its open interest.
pub const OPEN_INTEREST_SUFFIX: &str = "_OI";

/// The perpetual whose open interest `symbol` names (`BTCUSDT.P` of `BTCUSDT.P_OI`); `None` for
/// any other symbol. Only a perpetual has open interest.
pub fn split_open_interest(symbol: &str) -> Option<&str> {
    let at = symbol.len().checked_sub(OPEN_INTEREST_SUFFIX.len())?;
    let (perpetual, suffix) = symbol.split_at_checked(at)?;
    (suffix.eq_ignore_ascii_case(OPEN_INTEREST_SUFFIX)
        && split_market(perpetual).1 == Market::Perpetual)
        .then_some(perpetual)
}

/// The pair `symbol` names, as the venue's APIs spell it when `symbol` is an id, and which of
/// its two markets.
pub fn split_market(symbol: &str) -> (&str, Market) {
    let split = symbol.len().checked_sub(PERPETUAL_SUFFIX.len());
    match split.and_then(|at| symbol.split_at_checked(at)) {
        Some((pair, suffix)) if suffix.eq_ignore_ascii_case(PERPETUAL_SUFFIX) => {
            (pair, Market::Perpetual)
        }
        _ => (symbol, Market::Spot),
    }
}

/// The app's symbol for `pair` on `market`: the inverse of [`split_market`].
pub fn join_market(pair: &str, market: Market) -> String {
    match market {
        Market::Spot => pair.to_owned(),
        Market::Perpetual => format!("{pair}{PERPETUAL_SUFFIX}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_interest_is_a_series_of_a_perpetual_on_the_venues_that_serve_it() {
        use crate::{DataSource, InstrumentId};
        for source in [DataSource::Binance, DataSource::Bybit] {
            for typed in ["BTCUSDT.P_OI", "btc.p_oi", "BTC/USDT.P_oi"] {
                let market = InstrumentId::new(source, typed);
                assert_eq!(market.canonical_symbol(), "BTCUSDT.P_OI", "{typed}");
                assert_eq!(market.market(), Market::Perpetual);
                assert_eq!(source.base_asset(typed), "BTC", "{typed}");
                assert_eq!(
                    source.open_interest_of(&market.canonical_symbol()),
                    Some("BTCUSDT.P")
                );
            }
            assert_eq!(source.open_interest_of("BTCUSDT.P"), None);
            // A spot pair has none.
            assert_eq!(source.open_interest_of("BTCUSDT_OI"), None);
        }
        assert_eq!(DataSource::Bitget.open_interest_of("BTCUSDT.P_OI"), None);
        assert_eq!(
            InstrumentId::new(DataSource::Bitget, "BTCUSDT.P_OI").market(),
            Market::Spot
        );
    }

    #[test]
    fn the_suffix_names_the_perpetual_and_round_trips() {
        for (symbol, pair, market) in [
            ("BTCUSDT", "BTCUSDT", Market::Spot),
            ("BTCUSDT.P", "BTCUSDT", Market::Perpetual),
            ("btc.p", "btc", Market::Perpetual),
            ("P", "P", Market::Spot),
            ("", "", Market::Spot),
            ("龙虾USDT.P", "龙虾USDT", Market::Perpetual),
            ("龙", "龙", Market::Spot),
        ] {
            assert_eq!(split_market(symbol), (pair, market), "{symbol}");
        }
        assert_eq!(join_market("BTCUSDT", Market::Perpetual), "BTCUSDT.P");
        assert_eq!(join_market("BTCUSDT", Market::Spot), "BTCUSDT");
    }
}
