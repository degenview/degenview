//! Watchlist prices. Deriv has no ticker, so a market is priced by its 15-minute candles: the last
//! close, and the open of the newest that began a day ago or earlier as the price then. Three days
//! are asked, so that a basket just reopened still has one from before its weekend.
//!
//! Whether a basket is shut is what Deriv's list of markets says (`exchange_is_open`), asked once a
//! round that has one. A candle of fifteen minutes would only tell twenty minutes after the close,
//! so their age is what is left when the list cannot be had.

use super::Deriv;
use super::klines::parse_candles;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Pace;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use serde_json::{Value, json};
use std::collections::HashMap;

const STEP_SECS: i64 = 900;
const STEP_MS: i64 = STEP_SECS * 1_000;
const DAY_MS: i64 = 86_400_000;

const CANDLES: i64 = 3 * DAY_MS / STEP_MS + 1;

/// Which markets `answer`, an `active_symbols` one, says are trading.
fn trading(answer: &Value) -> HashMap<String, bool> {
    answer
        .get("active_symbols")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            Some((
                row.get("underlying_symbol")?.as_str()?.to_owned(),
                row.get("exchange_is_open")?.as_i64()? != 0,
            ))
        })
        .collect()
}

/// The price `answer` ends on, and the one a day before `now_ms`: none for a market whose answer
/// begins later than that. A market that `shuts` is shut when Deriv says it is not `open`, or,
/// where it says nothing, when it has had no candle for one.
fn day_quote(
    answer: &Value,
    now_ms: i64,
    shuts: bool,
    open: Option<bool>,
) -> Result<Option<SourceQuote>, ProviderError> {
    let candles = parse_candles(answer, STEP_MS)?;
    Ok(candles.last().map(|last| SourceQuote {
        price: last.close,
        previous_day_price: candles
            .iter()
            .rfind(|candle| candle.open_time <= now_ms - DAY_MS)
            .map(|candle| candle.open),
        market_closed: shuts && !open.unwrap_or(last.open_time + 2 * STEP_MS > now_ms),
        ..SourceQuote::default()
    }))
}

impl QuoteSource for Deriv {
    fn batch_size(&self, _market: Market) -> usize {
        50
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome::default();
        let shutting = requests
            .iter()
            .any(|request| DataSource::Deriv.is_shutting_synthetic(request.symbol.as_str()));
        let trading = shutting
            .then(|| self.ask(&json!({"active_symbols": "brief"}), Some(Pace::Deriv)))
            .and_then(Result::ok)
            .map(|answer| trading(&answer))
            .unwrap_or_default();
        for (index, request) in requests.iter().enumerate() {
            let symbol = request.symbol.as_str();
            let answer = self.ask(
                &json!({
                    "ticks_history": symbol,
                    "style": "candles",
                    "granularity": STEP_SECS,
                    "count": CANDLES,
                    "end": "latest",
                    "adjust_start_time": 1,
                }),
                Some(Pace::Deriv),
            );
            let shuts = DataSource::Deriv.is_shutting_synthetic(symbol);
            let open = trading.get(symbol).copied();
            match answer.and_then(|answer| day_quote(&answer, self.clock.now_ms(), shuts, open)) {
                Ok(Some(quote)) => {
                    outcome.quotes.insert(symbol.to_owned(), quote);
                }
                Ok(None) => {}
                Err(error) if error.kind == ErrorKind::UnknownSymbol => {
                    outcome.rejected.insert(symbol.to_owned());
                }
                Err(error) => {
                    // Deriv said no, or cannot be reached: the rest would be refused too.
                    let left = requests[index..]
                        .iter()
                        .map(|request| request.symbol.as_str().to_owned())
                        .collect();
                    outcome.failed.push((left, error));
                    break;
                }
            }
        }
        Ok(outcome.into())
    }
}
