//! Hyperliquid's candles. A request answers a window of time, not a count, so a page is a window
//! of the span its candles take, widened to everything kept when the market has gaps. A request
//! weighs 20 and one more for every sixty candles it answers, out of 1,200 a minute for the
//! address, so a window is no wider than what is wanted.
//!
//! A window's `endTime` takes the candles that open by it, but candles older than 2023 only once it
//! is past their close (measured 2026-12-10), so it is set one candle further than wanted.
//!
//! A candle is an object, `{"t":open ms,"T":close ms,"s":"BTC","i":"1h","o":"…","c":"…","h":"…",
//! "l":"…","v":"…","n":trades}`, prices and volume as strings.

use super::Hyperliquid;
use crate::candles::plan;
use crate::error::ProviderError;
use crate::paging::{HistoryStart, Paging};
use crate::venue::candles::{CandleRequest, CandleSource, Span, TAIL_LIMIT};
use crate::venue::ticker::number;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

/// One request answers every candle Hyperliquid keeps (~5,000), so a chart is one page: the
/// first fetch leaves the rest for its first older page, and the next one is empty.
const PAGING: Paging = Paging {
    page: 5_000,
    max_candles: 5_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// Bars a window holds beyond those wanted, besides a sixteenth: Hyperliquid answers a flat
/// candle for an interval nobody traded, so only a market that stopped, or months longer than the
/// nominal thirty days, leave a window short.
const SPARE_BARS: usize = 4;

/// How much further back a refresh looks when its window holds nothing: a market that stopped
/// trading for some hours.
const GAP_ROOM_MS: i64 = 6 * 3_600_000;

/// A market whose whole history holds fewer candles than this at an interval is thin: its history
/// weighs no more than a window, and a window of it may well hold nothing.
const THIN_BARS: usize = 100;

/// How many thin markets are remembered.
const MAX_THIN_MARKETS: usize = 512;

/// Hyperliquid's `interval` for a candle length it serves itself: `1m`, `4h`, `1d`, `3d`.
pub(super) fn interval(timeframe: Timeframe) -> Option<String> {
    DataSource::Hyperliquid
        .natives()
        .contains(&timeframe)
        .then(|| timeframe.interval())
}

/// The markets (`id/interval`) whose whole history is thin, so that a page asks for it in one
/// request instead of a window and then everything.
#[derive(Default)]
pub(super) struct ThinMarkets(Mutex<HashSet<String>>);

impl ThinMarkets {
    fn contains(&self, key: &str) -> bool {
        lock(&self.0).contains(key)
    }

    fn note(&self, key: String, thin: bool) {
        let mut markets = lock(&self.0);
        if !thin {
            markets.remove(&key);
        } else if markets.len() < MAX_THIN_MARKETS {
            markets.insert(key);
        }
    }
}

impl CandleSource for Hyperliquid {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        // Hyperliquid refuses a time before 1970, and lists nothing that old.
        let (start_ms, end_ms, max) = match span {
            Span::Latest(count) => (0, self.clock.now_ms() + 1, count),
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => (start_ms.max(0), end_ms, max),
        };
        let plan = plan(DataSource::Hyperliquid, timeframe)?;
        let requested = PAGING.requested(plan, max);
        let candles = PAGING.back(start_ms, end_ms, requested, |after, wanted| {
            self.page_before(symbol, plan.base(), start_ms, after, wanted)
        })?;
        Ok(plan.shape_since(candles, requested, start_ms, max))
    }
}

impl Hyperliquid {
    /// The candles that open in `[start_ms, before_ms)`, oldest first. A window that reaches
    /// further back than Hyperliquid keeps answers from the oldest it has.
    fn window(
        &self,
        symbol: &VenueSymbol,
        base: Timeframe,
        start_ms: i64,
        before_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let listing = Listing::new(DataSource::Hyperliquid, symbol.market());
        let interval = interval(base).ok_or_else(|| ProviderError::unsupported(listing, base))?;
        let query = json!({
            "type": "candleSnapshot",
            "req": {
                "coin": symbol.as_str(),
                "interval": interval,
                "startTime": start_ms,
                "endTime": before_ms.saturating_add(base.nominal_ms() - 1),
            },
        });
        let mut candles = parse_candles(
            symbol.market(),
            &self.info(symbol.market(), &query, true)?,
            base,
        )?;
        candles.retain(|candle| candle.open_time < before_ms);
        Ok(candles)
    }

    /// The newest `wanted` candles that open before `after_ms` and not before `start_ms`, oldest
    /// first; fewer only when the market has no more.
    ///
    /// A window of the span `wanted` candles take is asked first. A refresh whose window holds
    /// nothing looks [`GAP_ROOM_MS`] further back and no more: asking for a stopped market's
    /// history every few seconds would spend the allowance. A longer page that comes up short (the
    /// market began later, or stopped a while) asks for everything from `start_ms`. A market whose
    /// history held fewer than [`THIN_BARS`] candles is asked for in one request.
    fn page_before(
        &self,
        symbol: &VenueSymbol,
        base: Timeframe,
        start_ms: i64,
        after_ms: i64,
        wanted: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let key = format!("{}/{}", symbol.as_str(), base.interval());
        let refresh = wanted <= TAIL_LIMIT as usize;
        let mut window_start = if self.thin.contains(&key) {
            start_ms
        } else {
            (after_ms - span_ms(base, wanted)).max(start_ms)
        };
        let mut candles = self.window(symbol, base, window_start, after_ms)?;
        let short = if refresh {
            candles.is_empty()
        } else {
            candles.len() < wanted
        };
        if short && window_start > start_ms {
            window_start = if refresh {
                (window_start - GAP_ROOM_MS).max(start_ms)
            } else {
                start_ms
            };
            candles = self.window(symbol, base, window_start, after_ms)?;
        }
        if start_ms <= 0 && window_start <= start_ms {
            self.thin.note(key, candles.len() < THIN_BARS);
        }
        if candles.len() > wanted {
            candles.drain(..candles.len() - wanted);
        }
        Ok(candles)
    }
}

/// The span of time that holds `wanted` candles of `base`.
fn span_ms(base: Timeframe, wanted: usize) -> i64 {
    let bars = wanted + wanted / 16 + SPARE_BARS;
    base.nominal_ms().saturating_mul(bars as i64)
}

/// One candle of length `base`. It closes where this app's bucket does, a millisecond before the
/// next opens.
pub(super) fn parse_candle(
    market: Market,
    row: &Value,
    base: Timeframe,
) -> Result<Kline, ProviderError> {
    let venue = Listing::new(DataSource::Hyperliquid, market);
    let field = |key: &str| {
        number(row.get(key))
            .ok_or_else(|| ProviderError::malformed(venue, format!("invalid field {key}")))
    };
    let open_time = row
        .get("t")
        .and_then(Value::as_i64)
        .ok_or_else(|| ProviderError::malformed(venue, "invalid timestamp"))?;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: field("o")?,
        high: field("h")?,
        low: field("l")?,
        close: field("c")?,
        volume: field("v")?,
    })
}

/// The candles of a `candleSnapshot` answer, oldest first.
fn parse_candles(market: Market, body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let venue = Listing::new(DataSource::Hyperliquid, market);
    let value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))?;
    let mut candles = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(venue, "expected a candle list"))?
        .iter()
        .map(|row| parse_candle(market, row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}
