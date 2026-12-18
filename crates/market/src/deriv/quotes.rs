//! Watchlist prices. Deriv has no ticker, so a market is priced by its 15-minute candles: the last
//! close, and the open of the newest that began a day ago or earlier as the price then. Three days
//! are asked, so that a basket just reopened still has one from before its weekend.

use super::Deriv;
use super::klines::parse_candles;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Pace;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use serde_json::{Value, json};

const STEP_SECS: i64 = 900;
const STEP_MS: i64 = STEP_SECS * 1_000;
const DAY_MS: i64 = 86_400_000;

const CANDLES: i64 = 3 * DAY_MS / STEP_MS + 1;

/// The price `answer` ends on, and the one a day before `now_ms`: none for a market whose answer
/// begins later than that. A market that `shuts` and has had no candle for one is shut.
fn day_quote(
    answer: &Value,
    now_ms: i64,
    shuts: bool,
) -> Result<Option<SourceQuote>, ProviderError> {
    let candles = parse_candles(answer, STEP_MS)?;
    Ok(candles.last().map(|last| SourceQuote {
        price: last.close,
        previous_day_price: candles
            .iter()
            .rfind(|candle| candle.open_time <= now_ms - DAY_MS)
            .map(|candle| candle.open),
        market_closed: shuts && last.open_time + 2 * STEP_MS <= now_ms,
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
            match answer.and_then(|answer| day_quote(&answer, self.clock.now_ms(), shuts)) {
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
