//! biquote's candles, `/{symbol}/ohlc`: built from the mid price, cut on the UTC clock, answered
//! newest first with the forming bar among them. It keeps a few hundred bars of each length (300
//! one-minute bars, a week of hours, 500 days), so an older page runs out quickly. Only the USDT
//! markets carry a traded amount (turnover in USDT); every other market's volume is its tick
//! count, how many times its price changed, as Oanda's is.

use super::{BASE_URL, Biquote};
use crate::candles::normalize;
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::{Http, Request};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::calendar::{iso8601, parse_iso8601};
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// The most bars one request returns, which is more than biquote keeps of any length.
const MAX_PER_REQUEST: usize = 1_000;

const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST,
    max_candles: MAX_PER_REQUEST,
    pause: Duration::ZERO,
    history_start: HistoryStart::Rolling,
};

pub(super) fn bars_url(id: &str, bar: Timeframe, limit: usize, before: Option<i64>) -> String {
    let mut url = format!(
        "{BASE_URL}/{}/ohlc?interval={}&limit={limit}",
        encode_component(id),
        bar.interval(),
    );
    // `to` takes the bar that opens at it and is written in whole seconds, so ask for the second
    // the millisecond before the cursor falls in.
    if let Some(before) = before {
        url.push_str("&to=");
        url.push_str(&encode_component(&iso8601(before.saturating_sub(1))));
    }
    url
}

/// `{"symbol","interval","bars":[{"openTime":ISO,"open","high","low","close","volume",…}]}`,
/// oldest first.
pub(super) fn parse_bars(
    body: &str,
    id: &str,
    bar: Timeframe,
) -> Result<Vec<Kline>, ProviderError> {
    // A traded market's bar with nothing traded stays at none: its ticks are not an amount.
    let volume = match DataSource::Biquote.quote_asset(id).as_deref() {
        Some("USDT") => "volume",
        _ => "tickVolume",
    };
    let value = json(DataSource::Biquote, body)?;
    let bars = value
        .get("bars")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Biquote, "expected a list of bars"))?;
    let candles = bars
        .iter()
        .filter_map(|row| {
            let open_time = parse_iso8601(row.get("openTime")?.as_str()?)?;
            Some(Kline {
                open_time,
                close_time: open_time + bar.nominal_ms() - 1,
                open: number(row.get("open"))?,
                high: number(row.get("high"))?,
                low: number(row.get("low"))?,
                close: number(row.get("close"))?,
                volume: number(row.get(volume)).unwrap_or(0.0),
            })
        })
        .collect();
    Ok(normalize(candles))
}

struct Klines<'a> {
    http: &'a dyn Http,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Biquote;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let url = bars_url(id, base, limit, before);
        let body = self.http.fetch(DataSource::Biquote, &Request::get(&url))?;
        let mut candles = parse_bars(&body, id, base)?;
        // The newest page can hold one bar more than it was asked for.
        if candles.len() > limit {
            candles.drain(..candles.len() - limit);
        }
        Ok(candles)
    }
}

impl CandleSource for Biquote {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        // The clock only bounds what an exchange can reach, which biquote's answer says itself.
        kline_endpoint::candles(
            &Klines {
                http: self.http.as_ref(),
            },
            0,
            request,
        )
    }
}
