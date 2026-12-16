//! The crypto market-cap indices are named by TradingView's tickers (`TOTAL2`, `BTC.D`), filed and
//! requested in capitals, whichever of their tickers was typed.

use super::SymbolGrammar;
use crate::market::crypto_cap;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        crypto_cap::find(symbol).map_or_else(|| symbol.to_uppercase(), |cap| cap.symbol.to_owned())
    }

    fn display(&self, symbol: &str) -> String {
        self.id(symbol)
    }

    /// The index is the asset: `BTC.D` is no pair, and not the coin `BTC`. A search hit's label
    /// (`TOTAL — Crypto Total Market Cap`) is read as its ticker.
    fn base_asset(&self, symbol: &str) -> String {
        let ticker = symbol
            .split_once(" — ")
            .map_or(symbol, |(ticker, _)| ticker);
        self.id(ticker.trim())
    }

    /// No index is a pair, whatever its name ends in.
    fn split_pair<'a>(&self, _symbol: &'a str) -> Option<(&'a str, &'static str)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::market::crypto_cap::CRYPTO_CAPS;
    use crate::{DataSource, InstrumentId, VenueSymbol};

    const SOURCE: DataSource = DataSource::CryptoCap;

    #[test]
    fn every_ticker_of_an_index_is_filed_and_asked_for_as_its_own() {
        for cap in &CRYPTO_CAPS {
            for typed in std::iter::once(cap.symbol).chain(cap.aliases.iter().copied()) {
                for text in [typed.to_owned(), typed.to_lowercase(), format!(" {typed} ")] {
                    let instrument = InstrumentId::new(SOURCE, &text);
                    assert_eq!(
                        instrument.key(),
                        format!("CRYPTOCAP:{}", cap.symbol),
                        "{text:?}"
                    );
                    assert_eq!(VenueSymbol::new(SOURCE, &text).as_str(), cap.symbol);
                    assert_eq!(SOURCE.display_symbol(&text), cap.symbol);
                    assert_eq!(SOURCE.base_asset(&text), cap.symbol);
                }
            }
        }
    }

    #[test]
    fn a_search_labels_asset_is_its_ticker() {
        for cap in &CRYPTO_CAPS {
            let label = format!("{} — {}", cap.symbol, cap.name);
            assert_eq!(SOURCE.base_asset(&label), cap.symbol);
        }
    }

    #[test]
    fn an_index_is_no_pair_and_no_perpetual() {
        for cap in &CRYPTO_CAPS {
            assert_eq!(SOURCE.quote_asset(cap.symbol), None, "{}", cap.symbol);
            let instrument = InstrumentId::new(SOURCE, cap.symbol);
            assert_eq!(instrument.market(), crate::exchange::Market::Spot);
            assert_eq!(instrument.short_name(cap.symbol), cap.symbol);
        }
    }

    #[test]
    fn a_name_that_is_no_index_is_kept_in_capitals() {
        assert_eq!(SOURCE.display_symbol("total4"), "TOTAL4");
        assert_eq!(
            InstrumentId::new(SOURCE, "usdt.d").key(),
            "CRYPTOCAP:USDT.D"
        );
    }

    #[test]
    fn a_stored_key_is_read_back_as_the_same_market() {
        for cap in &CRYPTO_CAPS {
            let key = format!("CRYPTOCAP:{}", cap.symbol);
            assert_eq!(InstrumentId::rekey(&key), Some(key.clone()));
            assert_eq!(
                InstrumentId::rekey(&key.to_lowercase().replace("cryptocap", "CRYPTOCAP")),
                Some(key.clone())
            );
            assert_eq!(InstrumentId::current_key(&key), None);
        }
        let stored = InstrumentId::new(SOURCE, "BTC.D");
        let json = serde_json::to_string(&stored).unwrap();
        assert_eq!(json, r#"{"source":"crypto_cap","symbol":"BTC.D"}"#);
        assert_eq!(serde_json::from_str::<InstrumentId>(&json).unwrap(), stored);
        assert!(stored.is_same_market(&InstrumentId::new(SOURCE, "btcd")));
    }
}
