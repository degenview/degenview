//! Candles from `ProtoOAGetTrendbarsReq`, with the forming bar of a live subscription.

use super::CTrader;
use super::wire::{
    INCORRECT_BOUNDARIES, decode_live_trendbar, decode_trendbar, payload_type, period_name,
    trendbars_request,
};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;
const MAX_PER_REQUEST: usize = 4_000;
const EMPTY_WINDOW_LIMIT: usize = 2;
const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST,
    max_candles: 40 * MAX_PER_REQUEST,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// Conservative maximum time-window per `ProtoOAGetTrendbarsReq` to avoid Spotware's
/// `INCORRECT_BOUNDARIES` range limits while covering weekends in a single step.
fn max_window_ms(bar: Timeframe) -> i64 {
    match bar.unit() {
        TimeUnit::Minute if bar.count() <= 4 => 5 * DAY_MS,
        TimeUnit::Minute => 35 * DAY_MS,
        TimeUnit::Hour => 180 * DAY_MS,
        TimeUnit::Day => 3_650 * DAY_MS,
        _ => 365 * DAY_MS,
    }
}

pub(super) struct Klines<'a> {
    pub venue: &'a CTrader,
    pub login: &'a CTraderCredentials,
    pub now_ms: i64,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::CTrader;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let period = period_name(base)
            .ok_or_else(|| ProviderError::unsupported(DataSource::CTrader, base))?;
        let symbol_id = self.venue.symbol_id(self.login, id)?;
        let wanted = limit.clamp(1, MAX_PER_REQUEST);
        let mut cursor_to = before.unwrap_or(self.now_ms + 1);
        let mut window_ms = max_window_ms(base);
        let mut collected: Vec<Kline> = Vec::new();
        let mut empty_windows = 0usize;

        while collected.len() < wanted && cursor_to > 0 {
            let from_ms = cursor_to.saturating_sub(window_ms).max(0);
            let ask = wanted - collected.len();
            // Spotware excludes the forming bar slot from `count` on open markets (returning
            // `count - 1` closed bars when `count > 1`). Ask for one extra so single-page
            // refreshes do not fall one bar short and trigger extra tail requests.
            let ask_req = ask.saturating_add(1).min(MAX_PER_REQUEST);
            let req = trendbars_request(symbol_id, period, from_ms, cursor_to, ask_req);
            let payload =
                match self
                    .venue
                    .client
                    .call(self.login, payload_type::GET_TRENDBARS_REQ, req)
                {
                    Ok(payload) => payload,
                    Err(rejection) if rejection.code == INCORRECT_BOUNDARIES => {
                        if window_ms <= DAY_MS {
                            break;
                        }
                        window_ms = (window_ms / 2).max(DAY_MS);
                        continue;
                    }
                    Err(rejection) => return Err(rejection.error),
                };

            let mut batch = parse_trendbars(&payload, base)?;
            if let Some(cutoff) = before {
                batch.retain(|bar| bar.open_time < cutoff);
            }
            batch.retain(|bar| bar.open_time < cursor_to);
            batch.sort_by_key(|bar| bar.open_time);
            batch.dedup_by_key(|bar| bar.open_time);

            let has_more = payload
                .get("hasMore")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if batch.is_empty() {
                empty_windows += 1;
                if empty_windows >= EMPTY_WINDOW_LIMIT || from_ms == 0 {
                    break;
                }
                cursor_to = from_ms.saturating_sub(1);
                continue;
            }

            empty_windows = 0;
            let oldest_open = batch[0].open_time;
            let got = batch.len();
            collected.splice(0..0, batch);

            if collected.len() >= wanted || from_ms == 0 {
                break;
            }
            // Spotware's `toTimestamp` is inclusive: step 1 ms before `oldest_open` (or `from_ms`)
            // so the boundary bar itself is not re-fetched and filtered out on the next page.
            let next_to = if has_more || got >= ask {
                oldest_open.saturating_sub(1)
            } else {
                from_ms.saturating_sub(1)
            };
            if next_to >= cursor_to {
                break;
            }
            cursor_to = next_to;
        }

        collected.sort_by_key(|bar| bar.open_time);
        collected.dedup_by_key(|bar| bar.open_time);
        // History stops at the last closed bar: the forming one is what a live feed holds.
        if before.is_none()
            && let Some((raw, bid)) = self.venue.client.live_bar(self.login, symbol_id, period)
            && let Some(live) = decode_live_trendbar(&raw, bid, base)
            && collected
                .last()
                .is_none_or(|last| live.open_time > last.open_time)
        {
            collected.push(live);
        }
        if collected.len() > wanted {
            collected.drain(..collected.len() - wanted);
        }
        Ok(collected)
    }
}

impl CandleSource for CTrader {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let login = self.login()?;
        let now_ms = self.clock.now_ms();
        kline_endpoint::candles(
            &Klines {
                venue: self,
                login: &login,
                now_ms,
            },
            now_ms,
            request,
        )
    }
}

fn parse_trendbars(payload: &Value, bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let Some(rows) = payload.get("trendbar") else {
        return Ok(Vec::new());
    };
    let rows = rows.as_array().ok_or_else(|| {
        ProviderError::new(
            DataSource::CTrader,
            ErrorKind::Malformed("expected trendbar array".to_owned()),
        )
    })?;
    Ok(rows
        .iter()
        .filter_map(|row| decode_trendbar(row, bar))
        .collect())
}
