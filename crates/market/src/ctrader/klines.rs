//! cTrader historical and live trendbar loading via `ProtoOAGetTrendbarsReq` (`2137`).

use super::CTrader;
use super::wire::{
    classify_error_payload, decode_trendbar, is_error_payload, is_incorrect_boundaries,
    payload_type, period_name, trendbars_request,
};
use crate::error::{Asked, ErrorKind, ProviderError};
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
/// How long an already-rolled live candle stays bridged if Spotware has not emitted its finalized
/// historical bar yet on the next `GET_TRENDBARS_REQ` refresh.
const LIVE_BAR_ROLLOVER_GRACE_MS: i64 = 120_000;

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
        let (account_id, symbol_id, digits) = self.venue.resolve_symbol(self.login, id)?;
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
            let req = trendbars_request(account_id, symbol_id, period, from_ms, cursor_to, ask_req);
            let (res_type, payload) =
                self.venue
                    .port
                    .request(self.login, payload_type::GET_TRENDBARS_REQ, req)?;

            if is_error_payload(res_type) {
                if is_incorrect_boundaries(&payload) && window_ms > DAY_MS {
                    window_ms = (window_ms / 2).max(DAY_MS);
                    continue;
                }
                if is_incorrect_boundaries(&payload) {
                    break;
                }
                return Err(classify_error_payload(Asked::Markets, &payload));
            }

            let mut batch = parse_trendbars(&payload, base, digits)?;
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
        if before.is_none()
            && let Some(live) = self
                .venue
                .live_bars
                .get(self.login.environment, symbol_id, base)
            && should_append_live_bar(&live, id, base, self.now_ms, collected.last())
        {
            collected.push(live.kline);
        }
        if collected.len() > wanted {
            collected.drain(..collected.len() - wanted);
        }
        Ok(collected)
    }
}

fn should_append_live_bar(
    live: &super::CachedLiveBar,
    symbol: &str,
    base: Timeframe,
    now_ms: i64,
    last_closed: Option<&Kline>,
) -> bool {
    let last_open = last_closed.map_or(i64::MIN, |bar| bar.open_time);
    if live.kline.open_time <= last_open {
        return false;
    }
    let grid = DataSource::CTrader.market_grid(symbol);
    let current_bucket = grid.bucket_start_ms(base, now_ms);
    let next_bucket = grid.next_bucket_start_ms(base, now_ms);
    if live.kline.open_time == current_bucket || live.kline.open_time == next_bucket {
        return true;
    }
    now_ms.saturating_sub(live.cached_at_ms) <= LIVE_BAR_ROLLOVER_GRACE_MS
        && live.kline.open_time >= current_bucket.saturating_sub(base.nominal_ms())
        && live.kline.open_time <= next_bucket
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

fn parse_trendbars(
    payload: &Value,
    bar: Timeframe,
    digits: Option<u8>,
) -> Result<Vec<Kline>, ProviderError> {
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
        .filter_map(|row| decode_trendbar(row, bar, digits))
        .collect())
}
