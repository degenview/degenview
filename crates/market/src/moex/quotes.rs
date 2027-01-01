//! The exchange's prices for a watchlist. The board's market data answers every security asked for
//! in one request: the last price, the day's turnover and whether trading is on; the change is
//! measured from the board's own previous price, which the same answer brings.

use super::wire::{Table, table};
use super::{BASE_URL, BOARD, MARKET_PATH, Moex};
use crate::error::ProviderError;
use crate::ports::http::{Request, Retry};
use crate::url::encode_list;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::{SourceQuote, VolumeKind};
use std::collections::HashMap;

impl QuoteSource for Moex {
    fn batch_size(&self, _: Market) -> usize {
        100
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let symbols: Vec<&str> = requests.iter().map(|r| r.symbol.as_str()).collect();
        let url = format!(
            "{BASE_URL}/{MARKET_PATH}/boards/{BOARD}/securities.json?iss.meta=off&iss.only=securities,marketdata&securities.columns=SECID,PREVPRICE&marketdata.columns=SECID,LAST,LCLOSEPRICE,VALTODAY,TRADINGSTATUS&securities={}",
            encode_list(symbols.iter().copied())
        );
        let mut outcome = Outcome::default();
        let answered = self
            .http
            .fetch(DataSource::Moex, &Request::get(&url).retry(Retry::Never))
            .and_then(|body| parse_quotes(&body));
        match answered {
            Ok(mut answered) => {
                for symbol in symbols {
                    match answered.remove(&symbol.to_uppercase()) {
                        Some(quote) => {
                            outcome.quotes.insert(symbol.to_owned(), quote);
                        }
                        None => {
                            outcome.rejected.insert(symbol.to_owned());
                        }
                    }
                }
                // The board lists what it trades: a security it leaves out of the answer is not on it.
                outcome.complete = true;
            }
            Err(error) => outcome
                .failed
                .push((symbols.iter().map(|s| (*s).to_owned()).collect(), error)),
        }
        Ok(Fetched::from(outcome))
    }
}

/// The answer keyed by upper-case ticker. A security that has not traded today is priced at the
/// last session's close, and failing that at the previous price; one with no price at all is left
/// out.
pub(super) fn parse_quotes(body: &str) -> Result<HashMap<String, SourceQuote>, ProviderError> {
    let value = json(DataSource::Moex, body)?;
    if value.get("securities").is_none() && value.get("marketdata").is_none() {
        return Err(ProviderError::malformed(
            DataSource::Moex,
            "expected a securities answer",
        ));
    }
    let securities = table(&value, "securities");
    let marketdata = table(&value, "marketdata");
    let previous = by_ticker(&securities, "PREVPRICE");
    let mut quotes = HashMap::new();
    for row in marketdata.rows() {
        let Some(ticker) = row.text("SECID").map(str::to_uppercase) else {
            continue;
        };
        let previous_day_price = previous.get(&ticker).copied().filter(|price| *price > 0.0);
        let Some(price) = [
            row.number("LAST"),
            row.number("LCLOSEPRICE"),
            previous_day_price,
        ]
        .into_iter()
        .flatten()
        .find(|price| *price > 0.0) else {
            continue;
        };
        quotes.insert(
            ticker,
            SourceQuote {
                price,
                previous_day_price,
                volume_24h: row.number("VALTODAY").filter(|turnover| *turnover > 0.0),
                volume_kind: Some(VolumeKind::QuoteCurrency),
                // `N`: no trading now, between its sessions or on a day it has none.
                market_closed: row.text("TRADINGSTATUS") == Some("N"),
                ..SourceQuote::default()
            },
        );
    }
    Ok(quotes)
}

fn by_ticker(table: &Table<'_>, column: &str) -> HashMap<String, f64> {
    table
        .rows()
        .filter_map(|row| Some((row.text("SECID")?.to_uppercase(), row.number(column)?)))
        .collect()
}
