//! Candles: `history` answers the newest `limit` candles of a symbol that open before `before`,
//! oldest first. An answer may hold fewer than asked while `more` says there are older ones, and a
//! bridge takes at least 1,000 per request, so a page is that.

use super::CTrader;
use super::wire::{candle, malformed};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::{Kline, Timeframe};
use serde_json::{Value, json};
use std::time::Duration;

const AHEAD_MS: i64 = 86_400_000;

const PAGING: Paging = Paging {
    page: 1_000,
    max_candles: 20_000,
    pause: Duration::ZERO,
    // A short page says nothing of where the history starts; a full request answered with nothing
    // older does.
    history_start: HistoryStart::EmptyPage,
};

impl KlineEndpoint for CTrader {
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        if before.is_some_and(|before| before <= 0) {
            return Ok(Vec::new());
        }
        let mut params = json!({
            "symbol": id,
            "timeframe": base.to_string(),
            "limit": limit,
        });
        // A moment past now names the newest candles, which a request without `before` asks for:
        // only that one may end with the forming candle.
        if let Some(before) = before.filter(|before| *before <= self.clock.now_ms()) {
            params["before"] = json!(before);
        }
        let answer = self.ask("history", params, Some(base))?;
        let rows = answer
            .get("candles")
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("expected candles"))?;
        let mut candles = rows
            .iter()
            .map(|row| candle(row, base).ok_or_else(|| malformed("unreadable candle")))
            .collect::<Result<Vec<_>, _>>()?;
        if candles
            .windows(2)
            .any(|pair| pair[0].open_time >= pair[1].open_time)
        {
            return Err(malformed("candles out of order"));
        }
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

impl CandleSource for CTrader {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        // The newest candles are those before a moment past now, by a margin for a clock that
        // runs behind the bridge's.
        kline_endpoint::candles(self, self.clock.now_ms().saturating_add(AHEAD_MS), request)
    }
}
