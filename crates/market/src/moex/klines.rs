//! The exchange's candles. A `candles` request answers the rows between two times, oldest first,
//! 500 to a page (`start` is the offset of the next one) and never the newest ones alone, so the
//! newest `limit` candles before a time are read by asking for a window ending there and widening
//! it into the past until it holds enough or the security's history has begun.

use super::wire::{interval, parse_candles, table};
use super::{BASE_URL, MARKET_PATH, Moex};
use crate::candles::normalize;
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::clock::Clock;
use crate::ports::http::{Http, Request, Retry};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::json;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::MOSCOW_ZONE;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;

/// The rows the service answers a page with.
const PAGE_ROWS: usize = 500;

/// No candle is older than this (2007-01-01): its daily history begins in July of that year.
const HISTORY_START_MS: i64 = 1_167_609_600_000;

/// The most requests one page of candles may make, however long the window is: a chart's first
/// page of minutes is a handful, a page past the start of history a few more.
const MAX_REQUESTS: usize = 120;

const PAGING: Paging = Paging {
    page: 5_000,
    // Lengths folded from the minute need many base candles (500 of 15m are 7,500), and a security
    // trades in 17 hours of a weekday.
    max_candles: 30_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

struct Klines<'a> {
    http: &'a dyn Http,
    clock: &'a dyn Clock,
}

/// What a candle of `base` takes of the calendar, in days: a day of minutes holds 17 hours of
/// them, a calendar month 31 days.
fn days_per_candle(base: Timeframe) -> f64 {
    match base {
        Timeframe::MINUTE_1 => 1.0 / 1_020.0,
        Timeframe::MINUTE_10 => 1.0 / 102.0,
        Timeframe::HOUR_1 => 1.0 / 17.0,
        Timeframe::DAY_1 => 1.0,
        Timeframe::WEEK_1 => 7.0,
        Timeframe::MONTH_1 => 31.0,
        _ => 92.0,
    }
}

/// A time as the service takes it: the Moscow clock, `2026-12-14 06:00:00`.
fn written(ms: i64) -> String {
    let local = MOSCOW_ZONE.local_ms(ms);
    let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
    let second = local.rem_euclid(DAY_MS) / 1_000;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        second / 3_600,
        second / 60 % 60,
        second % 60
    )
}

impl Klines<'_> {
    /// Every candle that opens in `[from_ms, to_ms]`, paged, in the order the service answers.
    fn window(
        &self,
        id: &str,
        base: Timeframe,
        from_ms: i64,
        to_ms: Option<i64>,
        budget: &mut usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let id = encode_component(id);
        let mut candles = Vec::new();
        let mut start = 0;
        loop {
            if *budget == 0 {
                return Ok(candles);
            }
            *budget -= 1;
            let mut url = format!(
                "{BASE_URL}/{MARKET_PATH}/securities/{id}/candles.json?iss.meta=off&interval={}&from={}&start={start}",
                interval(base),
                written(from_ms).replace(' ', "%20"),
            );
            if let Some(to_ms) = to_ms {
                url.push_str(&format!("&till={}", written(to_ms).replace(' ', "%20")));
            }
            let body = self.http.fetch(
                DataSource::Moex,
                &Request::get(&url).retry(Retry::Transient),
            )?;
            let page = parse_candles(&body, base)?;
            candles.extend(page.candles);
            if page.rows < PAGE_ROWS {
                return Ok(candles);
            }
            start += page.rows;
        }
    }

    /// When the security's candles of `base` begin, `None` for a security the exchange does not
    /// list.
    fn first_open(&self, id: &str, base: Timeframe) -> Result<Option<i64>, ProviderError> {
        let id = encode_component(id);
        let url =
            format!("{BASE_URL}/{MARKET_PATH}/securities/{id}/candleborders.json?iss.meta=off");
        let body = self.http.fetch(DataSource::Moex, &Request::get(&url))?;
        let value = json(DataSource::Moex, &body)?;
        let borders = table(&value, "borders");
        Ok(borders
            .rows()
            .find(|row| row.number("interval") == Some(f64::from(interval(base))))
            .and_then(|row| row.text("begin").and_then(super::wire::instant)))
    }
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Moex;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        // The window ends at the cursor, or reaches past now for the newest, and starts where a
        // little more than `limit` candles would be: a weekend or a holiday holds none, so one
        // that comes up short reads further back.
        let end_ms = before.map_or_else(|| self.clock.now_ms() + DAY_MS, |before| before - 1_000);
        if end_ms <= HISTORY_START_MS {
            return Ok(Vec::new());
        }
        let mut span_days = (limit as f64 * days_per_candle(base) * 1.5).ceil().max(2.0) as i64;
        let mut upper = before.map(|_| end_ms);
        let mut cursor = end_ms;
        let mut candles: Vec<Kline> = Vec::new();
        let mut budget = MAX_REQUESTS;
        let mut first_open = None;
        loop {
            let from_ms = (cursor - span_days * DAY_MS).max(HISTORY_START_MS);
            let found = self.window(id, base, from_ms, upper, &mut budget)?;
            candles.extend(found);
            candles = normalize(candles);
            if let Some(before) = before {
                candles.retain(|candle| candle.open_time < before);
            }
            if candles.len() >= limit || from_ms <= HISTORY_START_MS || budget == 0 {
                break;
            }
            // Short: read on, unless the security's own history has begun inside what was read.
            let begun = match first_open {
                Some(known) => known,
                None => {
                    let known = self.first_open(id, base)?;
                    first_open = Some(known);
                    known
                }
            };
            match begun {
                None => {
                    if before.is_none() && candles.is_empty() {
                        return Err(ProviderError::new(
                            DataSource::Moex,
                            ErrorKind::UnknownSymbol,
                        ));
                    }
                    break;
                }
                Some(begun) if from_ms <= begun => break,
                Some(_) => {}
            }
            cursor = from_ms;
            upper = Some(from_ms);
            span_days = span_days.saturating_mul(3);
        }
        if candles.len() > limit {
            candles.drain(..candles.len() - limit);
        }
        Ok(candles)
    }
}

impl CandleSource for Moex {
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
