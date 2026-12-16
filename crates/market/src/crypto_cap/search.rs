//! The indices a search finds: a fixed list, so nothing is asked of CoinMarketCap.

use super::CryptoCap;
use crate::error::ProviderError;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::{self, CryptoCap as Index};

impl SymbolSearch for CryptoCap {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        Ok(self.known_tickers(query))
    }

    fn known_tickers(&self, query: &str) -> Found {
        let query = query.trim();
        if query.is_empty() {
            return Found::none();
        }
        let hits = crypto_cap::matching(query).map(hit).collect();
        Found::ranked(hits, query.to_uppercase(), Cut::All)
    }
}

/// A listed index as a hit, named as stocks are: `TOTAL — Crypto Total Market Cap`.
fn hit(index: &Index) -> SearchResult {
    SearchResult::new(
        DataSource::CryptoCap,
        format!("{}{NAME_SEPARATOR}{}", index.symbol, index.name),
        index.symbol,
    )
}
