//! Watchlist prices asked for, where the quote connection has not said: the newest hourly candles
//! of each market, whose last close is the price and whose close a day before is what the change is
//! measured against. The bridge keeps the candles, so asking costs cTrader little.

use super::CTrader;
use super::wire::{candle, malformed};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::Timeframe;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use serde_json::{Value, json};
use std::collections::HashMap;

/// A day of hourly candles and the one before it.
const HOURS: usize = 25;
const HOUR: Timeframe = Timeframe::HOUR_1;
const DAY_MS: i64 = 86_400_000;

impl QuoteSource for CTrader {
    fn batch_size(&self, _: Market) -> usize {
        20
    }

    fn fetch_quotes(&self, _: Market, requests: &[QuoteRequest]) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome::from_quotes(HashMap::new());
        // A round that only closed markets answered holds its refusals.
        outcome.complete = true;
        for request in requests {
            let symbol = request.symbol.as_str();
            match self.quote_of(symbol) {
                Ok(Some(quote)) => {
                    outcome.quotes.insert(symbol.to_owned(), quote);
                }
                Ok(None) => {}
                Err(error) if error.kind == ErrorKind::UnknownSymbol => {
                    outcome.rejected.insert(symbol.to_owned());
                }
                // The bridge or the login is at fault, not this market: the rest would fail too.
                Err(error) => return Err(error),
            }
        }
        Ok(outcome.into())
    }
}

impl CTrader {
    fn quote_of(&self, symbol: &str) -> Result<Option<SourceQuote>, ProviderError> {
        let answer = self.ask(
            "history",
            json!({"symbol": symbol, "timeframe": HOUR.to_string(), "limit": HOURS}),
            Some(HOUR),
        )?;
        let candles = answer
            .get("candles")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("expected candles"))?
            .iter()
            .map(|row| candle(row, HOUR).ok_or_else(|| malformed("unreadable candle")))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(last) = candles.last() else {
            return Ok(None);
        };
        // The close a day before the newest candle's: of the last one that had opened by then.
        let day_before = candles
            .iter()
            .rev()
            .find(|candle| candle.open_time <= last.open_time - DAY_MS)
            .or_else(|| candles.first().filter(|_| candles.len() > 1));
        Ok(Some(SourceQuote {
            price: last.close,
            previous_day_price: day_before.map(|candle| candle.close),
            // When the price was set is not told, only the hour it is of.
            timestamp_ms: Some(self.clock.now_ms().min(last.close_time)),
            ..SourceQuote::default()
        }))
    }
}
