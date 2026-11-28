//! A venue's candles: one call, for the newest ones or for a span of time.

use crate::model::{Kline, Timeframe, VenueSymbol};
use crate::service::ProviderError;

/// Which candles of a market are asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Span {
    /// The newest `count`.
    Latest(usize),
    /// The `count` that open before `end_ms`: the page of history older than what is held.
    Before { end_ms: i64, count: usize },
    /// Those that open in `[start_ms, end_ms)`, the newest `max` of them if there are more.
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
            Self::Latest(count) | Self::Before { count, .. } => count,
            Self::Between { max, .. } => max,
        }
    }

    /// `(start_ms, end_ms, max)` of a span of time; `None` for the newest candles, which have no
    /// end but now.
    pub fn range(self) -> Option<(i64, i64, usize)> {
        match self {
            Self::Latest(_) => None,
            Self::Before { end_ms, count } => Some((0, end_ms, count)),
            Self::Between {
                start_ms,
                end_ms,
                max,
            } => Some((start_ms, end_ms, max)),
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

    /// The `count` candles that open before `end_ms`.
    pub fn before(
        symbol: &'a VenueSymbol,
        timeframe: Timeframe,
        end_ms: i64,
        count: usize,
    ) -> Self {
        Self {
            symbol,
            timeframe,
            span: Span::Before { end_ms, count },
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

/// What spans of candles a venue's API can be asked for. Which of the two it is says so up front,
/// so that a venue that cannot serve a time range is never asked for one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Spans {
    /// Only the newest candles (a price line the venue samples itself).
    Latest,
    /// The newest, older pages and a time range.
    Any,
}

pub trait CandleSource: Send + Sync {
    /// The candles `request` names, oldest first. A venue whose `Spans` are `Latest` is only
    /// ever asked for the newest.
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError>;
}
