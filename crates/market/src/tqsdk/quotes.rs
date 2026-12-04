//! Watchlist prices through `subscribe_quote`.

use super::TqSdk;
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;

impl QuoteSource for TqSdk {
    fn batch_size(&self, _: Market) -> usize {
        50
    }

    fn fetch_quotes(
        &self,
        _: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        if requests.is_empty() {
            return Ok(Fetched::default());
        }
        let session = self.session()?;
        let symbols: Vec<String> = requests.iter().map(|r| r.symbol.as_str().to_owned()).collect();
        let quotes = self.md.quotes(&session.access_token, &session.md_url, &symbols)?;
        Ok(Fetched::from_quotes(quotes))
    }
}