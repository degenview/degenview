//! Candles: the terminal's own periods as they are, other lengths folded from them on the
//! broker's clock.

use super::{MetaTrader, failed};
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, CandleSource, KeptCandles, Span};
use degenview_market_core::market::bucket::FoldPlan;
use degenview_market_core::{DataSource, Kline};

impl CandleSource for MetaTrader {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let symbol = request.symbol.as_str();
        let timeframe = request.timeframe;
        // The source's own grid is UTC; the broker's days open elsewhere.
        let plan = FoldPlan::in_grid(
            DataSource::MetaTrader.market_grid(symbol),
            timeframe,
            DataSource::MetaTrader.natives(),
        )
        .ok_or_else(|| {
            ProviderError::new(DataSource::MetaTrader, ErrorKind::Unsupported { timeframe })
        })?;
        match request.span {
            Span::Latest(count) => {
                let wanted = plan.base_count(count);
                let rows = self
                    .terminal
                    .newest(symbol, plan.base(), wanted)
                    .map_err(failed)?;
                if rows.is_empty() {
                    return Err(ProviderError::new(
                        DataSource::MetaTrader,
                        ErrorKind::Downloading,
                    ));
                }
                Ok(plan.shape(rows, wanted, count))
            }
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => {
                let wanted = plan.base_count(max);
                let mut rows = self
                    .terminal
                    .before(symbol, plan.base(), end_ms, wanted)
                    .map_err(failed)?;
                let full = rows.len() >= wanted;
                rows.retain(|row| row.open_time >= start_ms);
                Ok(if start_ms <= 0 {
                    plan.shape(rows, wanted, max)
                } else {
                    // Bars older than the range were left out, or the read stopped inside it.
                    let cut = full || rows.len() < wanted;
                    let requested = if cut { rows.len() } else { wanted };
                    plan.shape_since(rows, requested, start_ms, max)
                })
            }
        }
    }
}

/// A glance (a preview in the symbol picker) reads only symbols the user already watches: reading
/// another would add it to the terminal's Market Watch.
impl KeptCandles for MetaTrader {
    fn kept_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        if !self.terminal.watches(request.symbol.as_str()) {
            return Err(ProviderError::new(
                DataSource::MetaTrader,
                ErrorKind::NoData,
            ));
        }
        self.fetch_candles(request)
    }
}
