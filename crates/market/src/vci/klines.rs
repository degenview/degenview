//! Vietcap's candles: the chart endpoint answers `countBack` bars ending at `to`, oldest first,
//! at the three lengths it serves itself (a minute, an hour, a day); every other timeframe
//! folds from those on the Ho Chi Minh grid. Its `from` is ignored by the venue, so paging
//! back is a matter of moving `to`.

use super::wire::{granularity, parse_chart, post};
use super::{BASE_URL, Vci};
use crate::candles::normalize;
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::clock::Clock;
use crate::ports::http::Http;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::time::Duration;

/// The most bars one chart request returns.
const MAX_PER_REQUEST: usize = 5_000;

const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST,
    // Lengths folded from the minute need several pages of base bars (500 candles of 30m are
    // 15,030 one-minute bars), so one call may page past a single request.
    max_candles: 20_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

struct Klines<'a> {
    http: &'a dyn Http,
    clock: &'a dyn Clock,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Vci;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        // `to` is whole seconds and inclusive (live-verified 2026-12-14: the bar opening at
        // `to` comes back). A cursor therefore asks for the second before it, and one bar
        // further than needed, leaving the retain below to drop the cursor's own bar.
        let to = before.map_or_else(
            || self.clock.now_ms().div_euclid(1_000),
            |before| before.saturating_sub(1).div_euclid(1_000),
        );
        let asked = if before.is_some() {
            (limit + 1).min(MAX_PER_REQUEST)
        } else {
            limit
        };
        // The venue ignores `from` (live-verified 2026-12-14: a daily window asked with a
        // 10-day `from` still answers 10 bars), so `countBack` alone bounds the window; send 0.
        let body = serde_json::json!({
            "symbols": [id],
            "from": 0,
            "to": to,
            "timeFrame": granularity(base),
            "countBack": asked,
        })
        .to_string();
        let url = format!("{BASE_URL}/api/chart/OHLCChart/gap-chart");
        let text = post(self.http, &url, &body)?;
        let mut candles = normalize(parse_chart(&text, base)?);
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        if candles.len() > limit {
            candles.drain(..candles.len() - limit);
        }
        Ok(candles)
    }
}

/// The newest `count` daily bars of `id`, oldest first.
pub(super) fn recent_days(
    http: &dyn Http,
    clock: &dyn Clock,
    id: &str,
    count: usize,
) -> Result<Vec<Kline>, ProviderError> {
    Klines { http, clock }.page(id, Timeframe::DAY_1, count, None)
}

impl CandleSource for Vci {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(
            &Klines {
                http: self.http.as_ref(),
                clock: &*self.clock,
            },
            self.clock.now_ms(),
            request,
        )
    }
}
