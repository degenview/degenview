//! Pionex candles (measured 2026-12-31), the same for both of its markets: rows of texts with the
//! open time in milliseconds, newest first, the forming candle among them, in the units of the
//! base asset. A bar nothing traded in has a row. Days are cut at UTC.
//!
//! `endTime` answers the candles that open at or before it, and one still to come is refused. Only
//! the newest 10,000 candles of a length can be read (a week of one minute, thirteen months of an
//! hour): a page that begins before them is short, and one that ends before them is refused
//! (`wire::Answer::PastTheHistory`).

use super::wire::{listing, native, rows};
use super::{BASE_URL, Pionex};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::number;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

const PAGING: Paging = Paging {
    page: 500,
    max_candles: 10_000,
    // The budget spaces them (`Pace::Pionex`).
    pause: Duration::ZERO,
    history_start: HistoryStart::Rolling,
};

/// Pionex's name of a candle length it serves. `M` is the minute.
fn interval(timeframe: Timeframe) -> Option<String> {
    if !DataSource::Pionex.natives().contains(&timeframe) {
        return None;
    }
    let count = timeframe.count();
    match timeframe.unit() {
        TimeUnit::Minute => Some(format!("{count}M")),
        TimeUnit::Hour if count == 1 => Some("60M".to_owned()),
        TimeUnit::Hour => Some(format!("{count}H")),
        TimeUnit::Day => Some(format!("{count}D")),
        TimeUnit::Second | TimeUnit::Week | TimeUnit::Month => None,
    }
}

impl KlineEndpoint for Pionex {
    const SOURCE: DataSource = DataSource::Pionex;
    const PAGING: Paging = PAGING;

    /// The newest 10,000 candles are kept and a bar without trades has one too, so rows that begin
    /// well inside that stretch began with the market. A twentieth of it is left for the time a
    /// long read takes.
    fn begins_market(&self, base: Timeframe, first_ms: i64) -> bool {
        let kept = base.nominal_ms() * PAGING.max_candles as i64;
        first_ms > self.clock.now_ms() - kept + kept / 20
    }

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let Some((symbol, market)) = native(id) else {
            return Err(ProviderError::new(
                listing(split_market(id).1),
                ErrorKind::UnknownSymbol,
            ));
        };
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(listing(market), base))?;
        let symbol = encode_component(&symbol);
        let mut url =
            format!("{BASE_URL}/market/klines?symbol={symbol}&interval={interval}&limit={limit}");
        // An end still to come is refused, and means the newest candles.
        if let Some(before) = before.filter(|before| *before <= self.clock.now_ms()) {
            url.push_str(&format!("&endTime={}", before - 1));
        }
        let body = self.get(market, &url, 1, Retry::Transient)?;
        let mut candles = rows(market, &body, "klines")?
            .iter()
            .map(|row| candle(market, row, base))
            .collect::<Result<Vec<_>, _>>()?;
        candles.sort_by_key(|candle| candle.open_time);
        Ok(candles)
    }
}

impl CandleSource for Pionex {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

/// `{"time":1691649240000,"open":"1851.27","close":"1851.32","high":…,"low":…,"volume":"0.542"}`.
fn candle(market: Market, row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let bad = |key: &str| ProviderError::malformed(listing(market), format!("invalid {key}"));
    let field = |key: &str| number(row.get(key)).ok_or_else(|| bad(key));
    let open_time = row
        .get("time")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad("time"))?;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: field("open")?,
        high: field("high")?,
        low: field("low")?,
        close: field("close")?,
        volume: field("volume")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use degenview_market_core::VenueSymbol;

    const MINUTE: i64 = 60_000;
    const NOON: i64 = Rig::NOON;
    const API: &str = "https://api.pionex.com/api/v1/market/klines";

    fn answer(opens: impl DoubleEndedIterator<Item = i64>) -> String {
        let rows: Vec<String> = opens
            .rev()
            .map(|open| {
                format!(
                    r#"{{"time":{open},"open":"1","close":"2","high":"3","low":"0.5","volume":"10"}}"#
                )
            })
            .collect();
        format!(
            r#"{{"result":true,"data":{{"klines":[{}]}}}}"#,
            rows.join(",")
        )
    }

    fn fetch(
        rig: &Rig,
        id: &str,
        end: Option<i64>,
        count: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let symbol = VenueSymbol::new(DataSource::Pionex, id);
        let minute = Timeframe::MINUTE_1;
        Pionex::new(&rig.context()).fetch_candles(&match end {
            None => CandleRequest::latest(&symbol, minute, count),
            Some(end) => CandleRequest::between(&symbol, minute, 0, end, count),
        })
    }

    #[test]
    fn every_native_has_pionexs_name() {
        let names: Vec<String> = DataSource::Pionex
            .natives()
            .iter()
            .map(|timeframe| interval(*timeframe).expect("named"))
            .collect();
        assert_eq!(
            names,
            ["1M", "5M", "15M", "30M", "60M", "4H", "8H", "12H", "1D"]
        );
        assert!(interval(Timeframe::MONTH_1).is_none());
    }

    #[test]
    fn the_newest_candles_come_oldest_first() {
        let rig = Rig::new();
        rig.http
            .on("/market/klines", &answer([NOON - MINUTE, NOON].into_iter()));
        let candles = fetch(&rig, "BTCUSDT.P", None, 2).expect("candles");
        assert_eq!(
            rig.http.sent()[0].url,
            format!("{API}?symbol=BTC_USDT_PERP&interval=1M&limit=2")
        );
        assert_eq!(candles[0].open_time, NOON - MINUTE);
        let last = &candles[1];
        assert_eq!((last.open_time, last.close_time), (NOON, NOON + MINUTE - 1));
        assert_eq!(
            (last.open, last.high, last.low, last.close, last.volume),
            (1.0, 3.0, 0.5, 2.0, 10.0)
        );
    }

    #[test]
    fn an_end_is_asked_for_only_once_it_has_come() {
        let rig = Rig::new();
        for _ in 0..2 {
            rig.http
                .on("/market/klines", &answer([NOON - MINUTE, NOON].into_iter()));
        }
        fetch(&rig, "BTCUSDT", Some(NOON + MINUTE), 2).expect("candles");
        fetch(&rig, "BTCUSDT", Some(NOON - 5 * MINUTE), 2).expect("candles");
        let ends: Vec<bool> = rig
            .http
            .sent()
            .iter()
            .map(|sent| sent.url.contains("endTime"))
            .collect();
        assert_eq!(ends, [false, true]);
        assert!(
            rig.http.sent()[1]
                .url
                .ends_with(&format!("&endTime={}", NOON - 5 * MINUTE - 1))
        );
    }

    /// The oldest page Pionex keeps may be a full one, and the next is refused: what was read
    /// stays.
    #[test]
    fn a_page_past_what_is_kept_ends_the_history_without_an_error() {
        let rig = Rig::new();
        rig.http.on(
            "endTime",
            r#"{"result":false,"code":"MARKET_INVALID_TIME","message":"time error"}"#,
        );
        rig.http.on(
            "limit=500",
            &answer((0..500).map(|back| NOON - (499 - back) * MINUTE)),
        );
        let candles = fetch(&rig, "BTCUSDT", None, 800).expect("candles");
        assert!(rig.http.sent().len() > 1, "a second page was asked for");
        assert_eq!(candles.last().unwrap().open_time, NOON);
        assert!(candles.len() >= 499);
    }

    /// A market listed this year has its first weeks and months, which a fold otherwise drops as
    /// the edge of what is kept.
    #[test]
    fn a_new_markets_first_fold_is_whole_and_an_old_ones_is_dropped() {
        const DAY: i64 = 86_400_000;
        let today = NOON - NOON.rem_euclid(DAY);
        let rig = Rig::new();
        rig.http.on(
            "interval=1D",
            &answer((0..20).map(|back| today - (19 - back) * DAY)),
        );
        let symbol = VenueSymbol::new(DataSource::Pionex, "NEWUSDT.P");
        let venue = Pionex::new(&rig.context());
        let weeks = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::WEEK_1, 60))
            .expect("candles");
        let traded: f64 = weeks.iter().map(|week| week.volume).sum();
        assert_eq!(traded, 200.0, "every day is in a week");

        let minute = Timeframe::MINUTE_1;
        assert!(venue.begins_market(minute, NOON - 9_000 * MINUTE));
        assert!(!venue.begins_market(minute, NOON - 9_990 * MINUTE));
    }

    #[test]
    fn a_market_pionex_does_not_have_is_unknown() {
        let rig = Rig::new();
        rig.http.on(
            "/market/klines",
            r#"{"result":false,"code":"MARKET_INVALID_SYMBOL","message":"symbol error"}"#,
        );
        let error = fetch(&rig, "NOPEUSDT", None, 5).unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
