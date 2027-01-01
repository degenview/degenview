//! Twelve Data candles: `/time_series?symbol=&interval=&outputsize=&end_date=&timezone=UTC&order=asc`,
//! up to 5,000 rows a request, the newest ones up to `end_date`, whose bars carry the volume
//! where the market has one (a currency pair has none).
//!
//! Read 2026-12-22: `datetime` is `YYYY-MM-DD HH:MM:SS` in UTC for a bar of a day or less (the
//! `timezone` parameter), and a plain date for a day, a week (its Monday) and a month (its 1st),
//! which has no clock and is the day of the exchange. `end_date` counts a bar of a day or more as
//! closing at the end of its day: `2026-12-18` leaves out that day's bar, `2026-12-18 23:59:59`
//! has it. A request is one credit, however many rows it holds.

use super::TwelveData;
use super::wire::{Api, DATED_STATUSES, MARKET_STATUSES, symbol};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// The most rows one request returns.
const MAX_PER_REQUEST: usize = 5_000;

/// Twenty requests deep: a credit each, on a plan that has 800 a day.
const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST,
    max_candles: 20 * MAX_PER_REQUEST,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// The `interval` Twelve Data takes for a native length.
fn interval(bar: Timeframe) -> Option<&'static str> {
    Some(match (bar.count(), bar.unit()) {
        (1, TimeUnit::Minute) => "1min",
        (5, TimeUnit::Minute) => "5min",
        (15, TimeUnit::Minute) => "15min",
        (30, TimeUnit::Minute) => "30min",
        (1, TimeUnit::Hour) => "1h",
        (4, TimeUnit::Hour) => "4h",
        (1, TimeUnit::Day) => "1day",
        (1, TimeUnit::Week) => "1week",
        (1, TimeUnit::Month) => "1month",
        _ => return None,
    })
}

/// Whether a bar of `base` is dated by a day and not a clock.
fn is_dated(base: Timeframe) -> bool {
    matches!(
        base.unit(),
        TimeUnit::Day | TimeUnit::Week | TimeUnit::Month
    )
}

/// `end_date` for the candles that open before `before_ms`: the last second a bar of `base` that
/// opens in time can be had by.
fn end_date(base: Timeframe, before_ms: i64) -> String {
    let last = (before_ms - 1).div_euclid(1000);
    let (year, month, day) = civil_from_days(last.div_euclid(86_400));
    let second = last.rem_euclid(86_400);
    let clock = if is_dated(base) {
        (23, 59, 59)
    } else {
        (second / 3_600, second % 3_600 / 60, second % 60)
    };
    format!(
        "{year:04}-{month:02}-{day:02}%20{:02}:{:02}:{:02}",
        clock.0, clock.1, clock.2
    )
}

impl Api {
    /// The candles `request` names, signed with `key`, as of `now_ms`.
    pub(super) fn candles(
        &self,
        key: &str,
        now_ms: i64,
        request: &CandleRequest<'_>,
    ) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(&Klines { api: self, key }, now_ms, request)
    }
}

struct Klines<'a> {
    api: &'a Api,
    key: &'a str,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::TwelveData;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let length = interval(base)
            .ok_or_else(|| ProviderError::unsupported(DataSource::TwelveData, base))?;
        let mut path = format!(
            "/time_series?symbol={}&interval={length}&outputsize={}&timezone=UTC&order=asc",
            encode_component(&symbol(id)?),
            limit.clamp(1, MAX_PER_REQUEST),
        );
        let statuses = match before {
            Some(before) => {
                path.push_str(&format!("&end_date={}", end_date(base, before)));
                DATED_STATUSES
            }
            None => MARKET_STATUSES,
        };
        let body = match self.api.get(self.key, &path, statuses, Retry::Transient) {
            Err(error) if error.kind == ErrorKind::NoData => return Ok(Vec::new()),
            answer => answer?,
        };
        let mut candles = parse(&body, base)?;
        candles.retain(|candle| before.is_none_or(|before| candle.open_time < before));
        Ok(candles)
    }
}

impl CandleSource for TwelveData {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        self.api.candles(&self.key()?, self.clock.now_ms(), request)
    }
}

/// When a bar written `text` opens, in milliseconds: its clock in UTC, or the midnight of its day.
fn opens(text: &str) -> Option<i64> {
    let (date, clock) = match text.trim().split_once(' ') {
        Some((date, clock)) => (date, Some(clock)),
        None => (text.trim(), None),
    };
    let mut parts = date.splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut seconds = days_from_civil(year, month, day) * 86_400;
    if let Some(clock) = clock {
        let mut parts = clock.splitn(3, ':').map(|part| part.parse::<i64>().ok());
        let (hour, minute, second) = (parts.next()??, parts.next()??, parts.next()??);
        if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
            return None;
        }
        seconds += hour * 3_600 + minute * 60 + second;
    }
    Some(seconds * 1000)
}

/// `{"values":[{"datetime","open","high","low","close","volume"}],"status":"ok"}`, the numbers
/// written as text and the newest row last (`order=asc`). A currency pair has no `volume`.
fn parse(body: &str, bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let malformed = |what: &str| ProviderError::malformed(DataSource::TwelveData, what);
    let value = json(DataSource::TwelveData, body)?;
    let rows = value
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a candle list"))?;
    let mut candles = rows
        .iter()
        .map(|row| {
            let field = |key: &str| {
                number(row.get(key)).ok_or_else(|| malformed("expected candle numbers"))
            };
            let open_time = row
                .get("datetime")
                .and_then(Value::as_str)
                .and_then(opens)
                .ok_or_else(|| malformed("invalid candle time"))?;
            Ok(Kline {
                open_time,
                close_time: open_time + bar.nominal_ms() - 1,
                open: field("open")?,
                high: field("high")?,
                low: field("low")?,
                close: field("close")?,
                volume: number(row.get("volume")).unwrap_or(0.0),
            })
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use degenview_market_core::VenueSymbol;

    const HOURS: &str = r#"{"meta":{"symbol":"AAPL"},"status":"ok","values":[
        {"datetime":"2026-12-21 19:30:00","open":"340.86","high":"341.79","low":"340.75","close":"341.61","volume":"2629860"},
        {"datetime":"2026-12-21 20:30:00","open":"341.60","high":"342.59","low":"341.52","close":"341.91","volume":"4381755"}]}"#;

    fn venue(rig: &Rig) -> TwelveData {
        rig.credentials.save_twelvedata("k");
        TwelveData::new(&rig.context())
    }

    #[test]
    fn a_bar_opens_at_its_clock_in_utc_or_at_the_midnight_of_its_day() {
        assert_eq!(opens("2026-12-21 19:30:00"), Some(1_797_881_400_000));
        assert_eq!(opens("2026-12-21"), Some(1_797_811_200_000));
        assert_eq!(opens("soon"), None);
    }

    #[test]
    fn the_last_second_a_bar_can_open_in_is_what_end_date_says() {
        let midnight = 1_797_811_200_000;
        assert_eq!(
            end_date(Timeframe::HOUR_1, midnight),
            "2026-12-20%2023:59:59"
        );
        assert_eq!(
            end_date(Timeframe::DAY_1, midnight),
            "2026-12-20%2023:59:59",
            "the day before is the newest a day's bar may be"
        );
        // A moment in the middle of a day still has that day's own bar in reach.
        assert_eq!(
            end_date(Timeframe::DAY_1, midnight + 43_200_000),
            "2026-12-21%2023:59:59"
        );
        assert_eq!(
            end_date(Timeframe::MINUTE_1, midnight + 43_200_000),
            "2026-12-21%2011:59:59"
        );
    }

    #[test]
    fn candles_are_asked_for_in_utc_with_the_key_in_a_header() {
        let rig = Rig::new();
        rig.http.on("/time_series", HOURS);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::TwelveData, "EUR/USD");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 2))
            .expect("candles");
        assert_eq!(candles.len(), 2);
        assert_eq!(candles[0].open, 340.86);
        assert_eq!(candles[1].volume, 4_381_755.0);
        let sent = rig.http.sent();
        let asked = sent
            .iter()
            .find(|request| request.url.contains("/time_series"))
            .expect("a candle request");
        assert_eq!(
            asked.url,
            "https://api.twelvedata.com/time_series?symbol=EUR%2FUSD&interval=1h&outputsize=2&timezone=UTC&order=asc"
        );
        assert!(!asked.url.contains("apikey"), "the key is in no address");
    }

    #[test]
    fn a_pair_has_no_volume_and_an_unknown_market_says_so() {
        let rig = Rig::new();
        rig.http.on(
            "/time_series",
            r#"{"values":[{"datetime":"2026-12-21","open":"1.07","high":"1.08","low":"1.06","close":"1.07"}],"status":"ok"}"#,
        );
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::TwelveData, "EUR/USD");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect("candles");
        assert_eq!(candles[0].volume, 0.0);

        let bad = VenueSymbol::new(DataSource::TwelveData, "A&B");
        let error = venue
            .fetch_candles(&CandleRequest::latest(&bad, Timeframe::DAY_1, 1))
            .expect_err("no market");
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }

    #[test]
    fn nothing_older_than_the_first_candle_is_an_empty_page_not_an_unknown_market() {
        const NOTHING: &str = r#"{"code":404,"message":"Data not found","status":"error"}"#;
        let rig = Rig::new();
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::TwelveData, "BTC/USD");
        rig.http.on_raw("/time_series", 404, NOTHING, &[]);
        let older = venue
            .fetch_candles(&CandleRequest::between(
                &symbol,
                Timeframe::WEEK_1,
                0,
                946_684_800_000,
                500,
            ))
            .expect("the end of history");
        assert!(older.is_empty());

        rig.http.on_raw("/time_series", 404, NOTHING, &[]);
        let error = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::WEEK_1, 500))
            .expect_err("no candles at all");
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
