//! Vietcap's prices for a watchlist. A share is read from the board, one request a round that
//! carries every share asked for; its change is measured from the board's own reference price
//! (the previous close), which the answer brings with the price. The board knows no index (it
//! answers an index with zeros and no reference), so an index is read from the chart's last two
//! days: the newest close against the one before it.
//!
//! An index future is on the board too, but under its contract's code (`41I1H1000`): asked for
//! as `VN30F1M` it answers a reference price and never a trade. So the listed codes are read
//! first, and each row is matched by the rolling name it carries. Which contract a name means
//! changes at every expiry, so the codes are read each round and never kept.

use super::klines::recent_days;
use super::wire::{BoardKey, HEADERS, parse_group, parse_quotes, post};
use super::{BASE_URL, Vci};
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::{Request, Retry};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::contract;
use degenview_market_core::market::grammar::vci::is_index;
use degenview_market_core::market::quote::SourceQuote;
use std::collections::HashMap;

impl QuoteSource for Vci {
    fn batch_size(&self, _: Market) -> usize {
        500
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let (indices, traded): (Vec<&QuoteRequest>, Vec<&QuoteRequest>) = requests
            .iter()
            .partition(|request| is_index(request.symbol.as_str()));
        let (futures, shares): (Vec<&QuoteRequest>, Vec<&QuoteRequest>) =
            traded.into_iter().partition(|request| {
                contract::find(DataSource::Vci, request.symbol.as_str()).is_some()
            });
        let mut outcome = Outcome::default();
        if !shares.is_empty() {
            let symbols = names(&shares);
            let answered = self.read_board(&symbols, BoardKey::Symbol);
            settle(&symbols, answered, &mut outcome);
        }
        if !futures.is_empty() {
            let answered = self.future_codes().and_then(|codes| {
                let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
                self.read_board(&codes, BoardKey::RollingName)
            });
            settle(&names(&futures), answered, &mut outcome);
        }
        for request in indices {
            self.read_index(request.symbol.as_str(), &mut outcome);
        }
        outcome.complete = true;
        Ok(Fetched::from(outcome))
    }
}

/// What the board answered, by upper-case name: `(last price, reference price)`.
type Board = HashMap<String, (f64, Option<f64>)>;

fn names<'a>(requests: &[&'a QuoteRequest]) -> Vec<&'a str> {
    requests.iter().map(|r| r.symbol.as_str()).collect()
}

/// Files the board's answer for `symbols`: a quote for each it names, else a rejection, or all of
/// them as failed.
fn settle(symbols: &[&str], answered: Result<Board, ProviderError>, outcome: &mut Outcome) {
    match answered {
        Ok(answered) => {
            for &symbol in symbols {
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

impl Vci {
    fn read_board(&self, symbols: &[&str], key: BoardKey) -> Result<Board, ProviderError> {
        let body = serde_json::json!({ "symbols": symbols }).to_string();
        let url = format!("{BASE_URL}/api/price/symbols/getList");
        post(self.http.as_ref(), &url, &body).and_then(|text| parse_quotes(&text, key))
    }

    fn future_codes(&self) -> Result<Vec<String>, ProviderError> {
        let url = format!("{BASE_URL}/api/price/symbols/getByGroup?group=FU_INDEX");
        let request = Request::get(&url).headers(&HEADERS).retry(Retry::Never);
        parse_group(&self.http.fetch(DataSource::Vci, &request)?)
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
