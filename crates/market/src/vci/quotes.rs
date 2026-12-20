//! Vietcap's prices for a watchlist. A share is read from the board, one request a round that
//! carries every share asked for; its change is measured from the board's own reference price
//! (the previous close), which the answer brings with the price. The board knows no index (it
//! answers an index with zeros and no reference), so an index is read from the chart's last two
//! days: the newest close against the one before it.

use super::klines::recent_days;
use super::wire::{parse_quotes, post};
use super::{BASE_URL, Vci};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::vci::is_index;
use degenview_market_core::market::quote::SourceQuote;

impl QuoteSource for Vci {
    fn batch_size(&self, _: Market) -> usize {
        500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let (indices, shares): (Vec<&QuoteRequest>, Vec<&QuoteRequest>) = requests
            .iter()
            .partition(|request| is_index(request.symbol.as_str()));
        let mut outcome = Outcome::default();
        if !shares.is_empty() {
            self.read_board(&shares, &mut outcome);
        }
        for request in indices {
            self.read_index(request.symbol.as_str(), &mut outcome);
        }
        outcome.complete = true;
        Ok(Fetched::from(outcome))
    }
}

impl Vci {
    fn read_board(&self, shares: &[&QuoteRequest], outcome: &mut Outcome) {
        let symbols: Vec<&str> = shares.iter().map(|r| r.symbol.as_str()).collect();
        let body = serde_json::json!({ "symbols": symbols }).to_string();
        let url = format!("{BASE_URL}/api/price/symbols/getList");
        let answered = post(self.http.as_ref(), &url, &body).and_then(|text| parse_quotes(&text));
        match answered {
            Ok(answered) => {
                for symbol in symbols {
                    match answered.get(&symbol.to_uppercase()) {
                        Some((price, reference)) => {
                            outcome.quotes.insert(
                                symbol.to_owned(),
                                SourceQuote {
                                    price: *price,
                                    previous_day_price: *reference,
                                    ..SourceQuote::default()
                                },
                            );
                        }
                        None => {
                            outcome.rejected.insert(symbol.to_owned());
                        }
                    }
                }
            }
            Err(error) => outcome
                .failed
                .push((symbols.iter().map(|s| (*s).to_owned()).collect(), error)),
        }
    }

    fn read_index(&self, symbol: &str, outcome: &mut Outcome) {
        match recent_days(self.http.as_ref(), self.clock.as_ref(), symbol, 2) {
            Ok(days) => match days.last() {
                Some(newest) => {
                    let previous = days.len().checked_sub(2).map(|i| days[i].close);
                    outcome.quotes.insert(
                        symbol.to_owned(),
                        SourceQuote {
                            price: newest.close,
                            previous_day_price: previous,
                            ..SourceQuote::default()
                        },
                    );
                }
                None => {
                    outcome.rejected.insert(symbol.to_owned());
                }
            },
            Err(error) if matches!(error.kind, ErrorKind::UnknownSymbol) => {
                outcome.rejected.insert(symbol.to_owned());
            }
            Err(error) => outcome.failed.push((vec![symbol.to_owned()], error)),
        }
    }
}
