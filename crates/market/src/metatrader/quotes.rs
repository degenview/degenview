//! Watchlist prices: the last tick, and the close of the day before.

use super::{MetaTrader, failed};
use crate::error::ProviderError;
use crate::venue::quotes::{Fetched, Outcome, QuoteRequest, QuoteSource};
use degenview_market_core::Timeframe;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;

/// How long after its last tick a market still counts as trading: a quiet symbol ticks every few
/// minutes.
const OPEN_FOR_MS: i64 = 10 * 60_000;

impl QuoteSource for MetaTrader {
    fn batch_size(&self, _market: Market) -> usize {
        50
    }

    fn glances(&self, symbol: &str) -> bool {
        self.terminal.watches(symbol)
    }

    fn fetch_quotes(
        &self,
        _market: Market,
        requests: &[QuoteRequest],
    ) -> Result<Fetched, ProviderError> {
        let mut outcome = Outcome {
            complete: true,
            ..Outcome::default()
        };
        for request in requests {
            let symbol = request.symbol.as_str();
            match self.quote(symbol) {
                Ok(Some(quote)) => {
                    outcome.quotes.insert(symbol.to_owned(), quote);
                }
                // Listed, and not traded yet.
                Ok(None) => {}
                Err(error) if error.kind == crate::error::ErrorKind::UnknownSymbol => {
                    outcome.rejected.insert(symbol.to_owned());
                }
                Err(error) => outcome.failed.push((vec![symbol.to_owned()], error)),
            }
        }
        Ok(outcome.into())
    }
}

impl MetaTrader {
    fn quote(&self, symbol: &str) -> Result<Option<SourceQuote>, ProviderError> {
        let Some(tick) = self.terminal.tick(symbol).map_err(failed)? else {
            return Ok(None);
        };
        let days = self
            .terminal
            .newest(symbol, Timeframe::DAY_1, 2)
            .map_err(failed)?;
        // The newest day bar is the tick's own day unless that day has not traded yet.
        let previous = match days.as_slice() {
            [.., before, last] if last.open_time <= tick.time_ms => Some(before.close),
            [.., last] => (last.open_time > tick.time_ms).then_some(last.close),
            [] => None,
        };
        Ok(Some(SourceQuote {
            price: tick.price,
            previous_day_price: previous,
            volume_24h: None,
            volume_kind: None,
            timestamp_ms: Some(tick.time_ms),
            trade_time_unknown: false,
            extended: None,
            market_closed: self.clock.now_ms() - tick.time_ms > OPEN_FOR_MS,
            ..SourceQuote::default()
        }))
    }
}
