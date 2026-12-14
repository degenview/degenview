//! Vietcap's prices for a watchlist: one board request a round, carrying every symbol asked
//! for. The change column is measured from the board's own reference price (the previous
//! close), which the answer brings with the price.

use super::wire::{parse_quotes, post};
use super::{BASE_URL, Vci};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::symbols_of;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use std::collections::HashMap;

impl QuoteSource for Vci {
    fn batch_size(&self, _: Market) -> usize {
        500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let symbols: Vec<&str> = requests.iter().map(|r| r.symbol.as_str()).collect();
        let body = serde_json::json!({ "symbols": symbols }).to_string();
        let url = format!("{BASE_URL}/api/price/symbols/getList");
        let text = post(self.http.as_ref(), &url, &body)?;
        let answered = parse_quotes(&text)?;
        let quotes: HashMap<String, SourceQuote> = requests
            .iter()
            .filter_map(|request| {
                let symbol = request.symbol.as_str();
                let (price, reference) = answered.get(&symbol.to_uppercase())?;
                Some((
                    symbol.to_owned(),
                    SourceQuote {
                        price: *price,
                        previous_day_price: *reference,
                        ..SourceQuote::default()
                    },
                ))
            })
            .collect();
        let mut outcome = Outcome::from_quotes(quotes);
        outcome.rejected = symbols_of(requests)
            .into_iter()
            .filter(|symbol| !outcome.quotes.contains_key(symbol))
            .collect();
        outcome.complete = true;
        Ok(Fetched::from(outcome))
    }
}
