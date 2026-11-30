//! Candles a venue keeps on this computer for good. A provider whose plan rations requests and
//! bytes (Tiingo's free plan: 50 requests an hour, 1 GB a month) cannot be asked for a market's
//! history every time a chart opens, so what it answered once is stored and charts are drawn from
//! there. Unlike the lookup cache this is not regenerable at will: clearing caches never touches it.
//!
//! A venue names what it stores as a [`Series`] and records what it downloaded of one as a
//! [`Coverage`]: a candle missing inside it is a gap of the market (a weekend, a quiet half hour),
//! not one of the archive. Candles a socket built stand beyond the coverage until a download
//! replaces them.

use degenview_market_core::{DataSource, Kline, Timeframe};

/// A market's candles of one length.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Series {
    pub source: DataSource,
    /// The market's id, as its venue's grammar writes it.
    pub symbol: String,
    pub length: Timeframe,
}

/// The span `[start_ms, end_ms)` whose every candle the provider has is stored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Coverage {
    pub start_ms: i64,
    pub end_ms: i64,
}

impl Coverage {
    /// The two spans as one when they meet or overlap; `other` alone when a gap lies between them.
    pub fn joined(self, other: Coverage) -> Coverage {
        if other.start_ms <= self.end_ms && self.start_ms <= other.end_ms {
            Coverage {
                start_ms: self.start_ms.min(other.start_ms),
                end_ms: self.end_ms.max(other.end_ms),
            }
        } else {
            other
        }
    }
}

/// The archive could not be read or written: its file, its disk or its schema.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub trait CandleArchive: Send + Sync {
    /// The stored candles of `series` that open in `[start_ms, end_ms)`, the newest `max` of them,
    /// oldest first.
    fn candles(
        &self,
        series: &Series,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, Error>;

    /// Stores `candles`, each replacing a stored one of its open time, and with them, when the
    /// candles are a download, the span that download covered (joined with what was covered).
    fn store(
        &self,
        series: &Series,
        candles: &[Kline],
        downloaded: Option<Coverage>,
    ) -> Result<(), Error>;

    /// What has been downloaded of `series`, if anything.
    fn coverage(&self, series: &Series) -> Result<Option<Coverage>, Error>;

    /// Records a request to `source` made at `at_ms`, by this process or another: a provider's
    /// plan counts the account's requests, so the count is kept where every process sees it.
    fn record_request(&self, source: DataSource, at_ms: i64) -> Result<(), Error>;

    /// How many requests to `source` were recorded from `since_ms` on.
    fn requests_since(&self, source: DataSource, since_ms: i64) -> Result<u64, Error>;

    /// Records that `candles` candles of `source` were downloaded at `at_ms`.
    fn record_download(&self, source: DataSource, at_ms: i64, candles: usize) -> Result<(), Error>;

    /// How many candles of `source` were downloaded from `since_ms` on.
    fn downloaded_since(&self, source: DataSource, since_ms: i64) -> Result<u64, Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_that_meet_join_and_a_span_past_a_gap_stands_alone() {
        let held = Coverage {
            start_ms: 10,
            end_ms: 20,
        };
        let older = Coverage {
            start_ms: 5,
            end_ms: 10,
        };
        assert_eq!(
            held.joined(older),
            Coverage {
                start_ms: 5,
                end_ms: 20
            }
        );
        let apart = Coverage {
            start_ms: 30,
            end_ms: 40,
        };
        assert_eq!(held.joined(apart), apart);
    }
}
