//! Candles: a subscription from a start time, which dxFeed answers with everything since, newest
//! first, and marks the oldest. There is no end time to ask, so an older page is read from its
//! start and cut; dxFeed keeps about 8,000 candles of a length within reach.

use super::{DxFeed, failed, wire};
use crate::error::{ErrorKind, ProviderError};
use crate::ports::dxlink::Error;
use crate::venue::candles::{CandleRequest, CandleSource, Span};
use degenview_market_core::market::bucket::FoldPlan;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(15);

/// A market shut nights, weekends and holidays fills about a fifth of the clock; this many times
/// the candles' own length covers that, with [`SPARE_MS`] for a long weekend.
const CLOCK_PER_CANDLE: i64 = 6;
const SPARE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

impl DxFeed {
    /// The candles since `from_ms`, oldest first, and whether they all came: a snapshot comes
    /// newest first, so one cut off by the deadline lacks its oldest.
    fn read(
        &self,
        symbol: &str,
        base: Timeframe,
        from_ms: i64,
    ) -> Result<(Vec<Kline>, bool), ProviderError> {
        let connection = self.link.connection().map_err(failed)?;
        let ask = json!({
            "type": "Candle",
            "symbol": wire::candle_symbol(symbol, base),
            "fromTime": from_ms.max(0),
        });
        let session = wire::session(&connection, vec![ask]);
        let length = base.nominal_ms();
        let mut rows = BTreeMap::new();
        let mut refused = None;
        let mut refusals = wire::Refusals::default();
        let mut whole = false;
        let answered = self.link.converse(&session, DEADLINE, &mut |text| {
            if let Some(error) = refusals.read(text) {
                refused = Some(error);
                return true;
            }
            for event in wire::events(text) {
                if let Some((open_time, [open, high, low, close], volume)) = wire::candle(&event) {
                    // The first one heard of a time is the newest version of it.
                    rows.entry(open_time).or_insert(Kline {
                        open_time,
                        close_time: open_time + length - 1,
                        open,
                        high,
                        low,
                        close,
                        volume,
                    });
                }
                whole |= wire::ends_snapshot(&event);
            }
            whole
        });
        if let Some(error) = refused {
            return Err(failed(error));
        }
        match answered {
            // A busy market's snapshot may still be coming: what came is its newest part.
            Err(Error::Silent) if !rows.is_empty() => {}
            other => other.map_err(failed)?,
        }
        Ok((rows.into_values().collect(), whole))
    }
}

impl CandleSource for DxFeed {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let symbol = request.symbol.as_str();
        let timeframe = request.timeframe;
        let plan = FoldPlan::in_grid(
            DataSource::DxFeed.market_grid(symbol),
            timeframe,
            DataSource::DxFeed.natives(),
        )
        .ok_or_else(|| {
            ProviderError::new(DataSource::DxFeed, ErrorKind::Unsupported { timeframe })
        })?;
        let back = |count: usize| {
            (count as i64)
                .saturating_mul(plan.base().nominal_ms())
                .saturating_mul(CLOCK_PER_CANDLE)
                .saturating_add(SPARE_MS)
        };
        match request.span {
            Span::Latest(count) => {
                let wanted = plan.base_count(count);
                let from = self.clock.now_ms().saturating_sub(back(wanted));
                let (mut rows, _) = self.read(symbol, plan.base(), from)?;
                if rows.is_empty() {
                    return Err(ProviderError::new(DataSource::DxFeed, ErrorKind::NoData));
                }
                let full = rows.len() >= wanted;
                rows.drain(..rows.len().saturating_sub(wanted));
                let requested = if full { wanted } else { rows.len() };
                Ok(plan.shape(rows, requested.max(1), count))
            }
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => {
                let wanted = plan.base_count(max);
                let from = start_ms.max(end_ms.saturating_sub(back(wanted)));
                let (mut rows, whole) = self.read(symbol, plan.base(), from)?;
                rows.retain(|row| row.open_time >= start_ms && row.open_time < end_ms);
                let full = rows.len() >= wanted;
                // Short of a page because the rest had not come, not because there is no more.
                if !whole && !full {
                    return Err(failed(Error::Unreachable));
                }
                rows.drain(..rows.len().saturating_sub(wanted));
                Ok(if start_ms <= 0 {
                    plan.shape(rows, wanted, max)
                } else {
                    let requested = if full { rows.len() } else { wanted };
                    plan.shape_since(rows, requested, start_ms, max)
                })
            }
        }
    }
}
