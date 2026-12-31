//! A venue's candles: one call, for the newest ones or for a span of time.

use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::{Kline, Timeframe, VenueSymbol};

/// Candles a refresh asks for when it only needs the end of a held series. Four is at least two
/// whole buckets of a folded interval, so the oldest (cut by the request) can be dropped. A venue
/// answers them in one request, whatever the interval it folds from (its tests hold it to that),
/// unless its history leaves out the forming candle: Robinhood reads finer rows beside it.
pub const TAIL_LIMIT: u32 = 4;

/// Which candles of a market are asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Span {
    /// The newest `count`.
    Latest(usize),
    /// Those that open in `[start_ms, end_ms)`, the newest `max` of them if there are more: a
    /// page of history older than what is held starts at the beginning of time. `start_ms` is
    /// before 1970 where a chart is (an index's history begins in 1927), so a venue whose API takes
    /// no such time asks from 0.
    Between {
        start_ms: i64,
        end_ms: i64,
        max: usize,
    },
}

impl Span {
    /// The most candles the span holds.
    pub fn count(self) -> usize {
        match self {
            Self::Latest(count) => count,
            Self::Between { max, .. } => max,
        }
    }
}

/// What a venue is asked for: candles of `timeframe` of one market.
#[derive(Clone, Copy, Debug)]
pub struct CandleRequest<'a> {
    pub symbol: &'a VenueSymbol,
    pub timeframe: Timeframe,
    pub span: Span,
}

impl<'a> CandleRequest<'a> {
    /// The newest `count` candles.
    pub fn latest(symbol: &'a VenueSymbol, timeframe: Timeframe, count: usize) -> Self {
        Self {
            symbol,
            timeframe,
            span: Span::Latest(count),
        }
    }

    /// The newest `max` candles that open in `[start_ms, end_ms)`.
    pub fn between(
        symbol: &'a VenueSymbol,
        timeframe: Timeframe,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Self {
        Self {
            symbol,
            timeframe,
            span: Span::Between {
                start_ms,
                end_ms,
                max,
            },
        }
    }
}

/// A venue that serves any span: the newest candles, older pages and a time range.
pub trait CandleSource: Send + Sync {
    /// The candles `request` names, oldest first.
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError>;

    /// The most candles of one of the venue's own lengths one request reaches back to, however
    /// many it asks for: `usize::MAX` where it pages to any count. None where that is not one
    /// number (the venue serves a window of its own). Whoever puts the answers of two requests
    /// together stays within it, so as never to hold what one request would not give.
    fn request_reach(&self) -> Option<usize> {
        None
    }
}

/// A venue that keeps the candles it downloads for good (`ports::archive`) and can answer from
/// them alone. A glance (a sparkline, the symbol picker's preview) asks this, so that resting on a
/// market never spends a rationed plan's requests: what is not kept yet is `ErrorKind::NoData`.
pub trait KeptCandles: Send + Sync {
    /// The kept candles `request` names, oldest first, without asking the provider.
    fn kept_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError>;
}

/// A venue that serves the newest candles only (a price line it samples itself), so that it has
/// no time range to be asked for and takes none.
pub trait NewestCandles: Send + Sync {
    /// The newest `count` candles of `symbol`, oldest first.
    fn fetch_newest(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        count: usize,
    ) -> Result<Vec<Kline>, ProviderError>;
}

/// How a venue serves candles. A venue that has no time range is never asked for one and nothing
/// pages back from it: that is read from which of the two it offers.
#[derive(Clone, Copy)]
pub enum Candles<'a> {
    /// Only the newest candles.
    Newest(&'a dyn NewestCandles),
    /// The newest, older pages and a time range.
    Ranged(&'a dyn CandleSource),
}

impl Candles<'_> {
    /// Whether a time range can be asked of the venue.
    pub fn serves_ranges(&self) -> bool {
        matches!(self, Self::Ranged(_))
    }

    /// The candles `request` names, oldest first; `ErrorKind::NoTimeRange` for a time range asked
    /// of a venue that serves the newest only.
    pub fn fetch(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        match (self, request.span) {
            (Self::Ranged(source), _) => source.fetch_candles(request),
            (Self::Newest(source), Span::Latest(count)) => {
                source.fetch_newest(request.symbol, request.timeframe, count)
            }
            (Self::Newest(_), Span::Between { .. }) => Err(ProviderError::new(
                request.symbol.source(),
                ErrorKind::NoTimeRange,
            )),
        }
    }
}
