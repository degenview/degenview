//! Hyperliquid's candles. A request answers a window of time, not a count, so a page is a window
//! of the span its candles take, widened to everything kept when the market has gaps.
//!
//! A candle is an object, `{"t":open ms,"T":close ms,"s":"BTC","i":"1h","o":"…","c":"…","h":"…",
//! "l":"…","v":"…","n":trades}`, prices and volume as strings.

use super::Hyperliquid;
use crate::candles::plan;
use crate::error::ProviderError;
use crate::paging::Paging;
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
};

/// Room a window leaves for bars the market did not trade in, which have no row.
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
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        let (start_ms, end_ms, max) = match span {
            Span::Latest(count) => (0, self.clock.now_ms() + 1, count),
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => (start_ms, end_ms, max),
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
    /// The candles that open in `[start_ms, end_ms]`, oldest first. A window that reaches further
    /// back than Hyperliquid keeps answers from the oldest it has.
    fn window(
        &self,
        symbol: &VenueSymbol,
        base: Timeframe,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let listing = Listing::new(DataSource::Hyperliquid, symbol.market());
        let interval = interval(base).ok_or_else(|| ProviderError::unsupported(listing, base))?;
        let query = json!({
            "type": "candleSnapshot",
            "req": {
                "coin": symbol.as_str(),
                "interval": interval,
                "startTime": start_ms,
                "endTime": end_ms,
            },
        });
        parse_candles(
            symbol.market(),
            &self.info(symbol.market(), &query, true)?,
            base,
        )
    }

    /// The newest `wanted` candles that open before `after_ms` and not before `start_ms`, oldest
    /// first; fewer only when the market has no more.
    ///
    /// A window of the span `wanted` candles take is asked first, which is all a refresh needs.
    /// When it holds fewer and the page is more than a refresh (a chart's first fetch, an older
    /// page: the market missed bars or began later) everything from `start_ms` is asked. A refresh
    /// never is: a market quiet for hours has no bar to find, and asking for its history every few
    /// seconds would spend the allowance. A market whose history held fewer than [`THIN_BARS`]
    /// candles is asked for in one request.
    fn page_before(
        &self,
        symbol: &VenueSymbol,
        base: Timeframe,
        start_ms: i64,
        after_ms: i64,
        wanted: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let key = format!("{}/{}", symbol.as_str(), base.interval());
        let end_ms = after_ms - 1;
        let window_start = if self.thin.contains(&key) {
            start_ms
        } else {
            (end_ms - span_ms(base, wanted)).max(start_ms)
        };
        let mut candles = self.window(symbol, base, window_start, end_ms)?;
        let mut whole = window_start <= start_ms;
        if candles.len() < wanted && !whole && wanted > TAIL_LIMIT as usize {
            candles = self.window(symbol, base, start_ms, end_ms)?;
            whole = true;
        }
        if start_ms <= 0 && whole {
            self.thin.note(key, candles.len() < THIN_BARS);
        }
        if candles.len() > wanted {
            candles.drain(..candles.len() - wanted);
        }
        Ok(candles)
    }
}

/// The span of time that holds `wanted` candles of `base` with room for gaps.
fn span_ms(base: Timeframe, wanted: usize) -> i64 {
    base.nominal_ms()
        .saturating_mul(wanted as i64)
        .saturating_mul(2)
        .saturating_add(GAP_ROOM_MS)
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
