//! Deriv's candles: `ticks_history` with `"style":"candles"`, the candles that open within `count`
//! lengths before `end` (epoch seconds, or `latest`), oldest first:
//! `{"candles":[{"epoch":s,"open":…,"high":…,"low":…,"close":…}]}`, numbers as numbers, no volume.
//!
//! `count` is a stretch of time, not a number of rows: a basket answers fewer where the stretch
//! crosses its weekend. A stretch that lies wholly within shut hours answers nothing unless
//! `adjust_start_time` is set, which then reaches back to the candles before it.
//!
//! An `end` before the history begins is ignored and answers the newest candles again, which the
//! pager drops as not older than asked. The candle at the edge of what an answer covers may be a
//! fragment stamped off the grid; it is left out.

use super::Deriv;
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Pace;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::number;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::{Value, json};
use std::time::Duration;

const PAGING: Paging = Paging {
    page: 2_000,
    // Ten answers: two weeks of 1-minute candles, or all there is from 1 hour up.
    max_candles: 20_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::RollingWindow,
};

/// How far back an `end` may lie and still count against the larger allowance. How far the
/// candles reach from it, and a request for the `latest`, do not count.
const RECENT_MS: i64 = 60 * 86_400_000;

/// The fewest candles asked for: a `count` of one answers a fragment stamped now less a candle.
const FEWEST: usize = 2;

impl KlineEndpoint for Deriv {
    const SOURCE: DataSource = DataSource::Deriv;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let step_ms = base.nominal_ms();
        let now_ms = self.clock.now_ms();
        // `count` is a stretch of time: a market that shuts needs a longer one for as many
        // candles (five days of seven, the gold basket less a daily hour), or a first look asks
        // a second page on the small allowance for old history.
        let stretch = if DataSource::Deriv.is_shutting_synthetic(id) {
            (limit * 3 / 2).min(PAGING.page)
        } else {
            limit
        };
        let asked = stretch.max(FEWEST);
        // `end` takes the candle that opens at it, `before` does not.
        let end = match before {
            Some(before_ms) if before_ms < 1_000 => return Ok(Vec::new()),
            // Past the clock is the newest there is, whatever this computer's clock says.
            Some(before_ms) if before_ms <= now_ms => ((before_ms - 1) / 1_000).to_string(),
            _ => "latest".to_owned(),
        };
        let pace = if before.is_some_and(|before_ms| before_ms < now_ms - RECENT_MS) {
            Pace::DerivHistory
        } else {
            Pace::Deriv
        };
        let answer = self.ask(
            &json!({
                "ticks_history": id,
                "style": "candles",
                "granularity": step_ms / 1_000,
                "count": asked,
                "end": end,
                "adjust_start_time": 1,
            }),
            Some(pace),
        )?;
        let mut candles = parse_candles(&answer, step_ms)?;
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

/// The candles of an answer that are on the grid of `step_ms`.
pub(super) fn parse_candles(answer: &Value, step_ms: i64) -> Result<Vec<Kline>, ProviderError> {
    let rows = answer
        .get("candles")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Deriv, "expected candles"))?;
    rows.iter()
        .map(|row| {
            parse_candle(row, "epoch", step_ms)
                .ok_or_else(|| ProviderError::malformed(DataSource::Deriv, "unreadable candle"))
        })
        .filter(|candle| {
            candle
                .as_ref()
                .map_or(true, |candle| candle.open_time % step_ms == 0)
        })
        .collect()
}

/// A candle object whose open, in epoch seconds, is under `opens`: `epoch` in an answer,
/// `open_time` in a pushed one, whose prices are strings.
pub(super) fn parse_candle(row: &Value, opens: &str, step_ms: i64) -> Option<Kline> {
    let open_time = row.get(opens)?.as_i64()?.checked_mul(1_000)?;
    let price = |name: &str| number(row.get(name));
    Some(Kline {
        open_time,
        close_time: open_time.checked_add(step_ms - 1)?,
        open: price("open")?,
        high: price("high")?,
        low: price("low")?,
        close: price("close")?,
        volume: 0.0,
    })
}

impl CandleSource for Deriv {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}
