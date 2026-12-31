//! Watchlist prices: the program's latest trade of each share and the close before it, one call
//! for a round. A share it has no price for (not listed, or no subscription) is left out of the
//! answer, so it is shown as having none.

use super::Ibkr;
use super::wire::{self, provider_error};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::cme::{self, Term};
use degenview_market_core::market::quote::SourceQuote;
use std::collections::HashMap;

/// The most shares priced in one round: the program lets a connection hold some 100 prices.
const BATCH: usize = 50;

impl QuoteSource for Ibkr {
    fn batch_size(&self, _market: Market) -> usize {
        BATCH
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        // A front month is asked as the month it is today; one whose months the program does not
        // answer is left without a price.
        let tickers: Vec<String> = requests
            .iter()
            .map(|request| {
                let id = request.symbol.as_str();
                match cme::parse(id) {
                    Some((product, Term::Continuous)) => self
                        .front_month(product)
                        .map(|month| product.month_id(month))
                        .unwrap_or_else(|_| id.to_owned()),
                    _ => wire::ticker(id),
                }
            })
            .collect();
        let asked: Vec<&str> = tickers.iter().map(String::as_str).collect();
        let prices = self.gateway.prices(&asked).map_err(provider_error)?;
        let by_ticker: HashMap<String, _> = prices
            .into_iter()
            .map(|price| (price.ticker.clone(), price))
            .collect();
        let quotes = requests
            .iter()
            .zip(&tickers)
            .filter_map(|(request, ticker)| {
                let price = by_ticker.get(ticker)?;
                Some((
                    request.symbol.as_str().to_owned(),
                    SourceQuote {
                        price: price.last,
                        previous_day_price: price.previous_close,
                        timestamp_ms: Some(price.at_ms),
                        market_closed: price.closed,
                        ..SourceQuote::default()
                    },
                ))
            })
            .collect();
        Ok(Fetched::from_quotes(quotes))
    }
}
