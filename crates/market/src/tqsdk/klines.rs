//! Chart candles through Shinny's `set_chart` DIFF requests.

use super::TqSdk;
use crate::candles::normalize;
use crate::error::ProviderError;
use crate::venue::candles::NewestCandles;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};

impl NewestCandles for TqSdk {
    fn fetch_newest(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        count: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let session = self.session()?;
        let plan = DataSource::TqSdk
            .plan(timeframe)
            .ok_or_else(|| ProviderError::unsupported(DataSource::TqSdk, timeframe))?;
        let base = plan.base();
        let duration_ms = base.nominal_ms();
        let limit = count.try_into().unwrap_or(u32::MAX);
        let bars = self.md.chart_klines(
            &session.access_token,
            &session.md_url,
            symbol.as_str(),
            duration_ms,
            limit,
        )?;
        Ok(normalize(plan.fold(bars, false)))
    }
}