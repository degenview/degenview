//! Yahoo candles: `chart/{symbol}?interval=&period1=&period2=` answers parallel arrays, `timestamp`
//! and `indicators.quote[0].{open,high,low,close,volume}`, oldest first, with `null` where a row
//! has no trade. Adapted from yfinance-rs (MIT), see `NOTICE.md`.
//!
//! Yahoo serves a window, not a count, and bounds it by how fine the bars are: 1 minute reaches back
//! 30 days and is answered 8 days at a time, 5 to 30 minutes reach back 60 days. Always asked with a
//! `period1` and `period2`: `range=max` is silently coarsened by Yahoo. Prices are split-adjusted
//! only (the `quote` arrays, never `adjclose`), as TradingView shows a stock and as Alpaca's bars are
//! asked for.
//!
//! The first bar of an intraday answer is not to be trusted (measured 2026-12-05). With `period1`
//! at or shortly before it, it has no volume or only part of it: `AAPL` needs a minute of lead,
//! `SPY` more than a quarter hour before an open, a thinly traded share more than two hours; one
//! `period1` falls inside is cut off there, prices included. Any bar with another before it in the
//! answer is whole. So a request starts days before the first bar wanted and what opens before
//! that bar is dropped ([`lead_ms`]). Where Yahoo's reach leaves no room for that, the answer's
//! first bar is dropped. `period2` cuts the bar it falls in too, so where a fetch is split into
//! windows they are cut between bars. Days are answered whole.
//!
//! A `period1` is never in a weekend: Yahoo answers `^VIX`'s days with a 500 ("Server caught an
//! exception") for one on the Sunday US daylight saving time begins.

use super::Yahoo;
use super::auth::Auth;
use super::wire::{
    CHART_STATUSES, CHART_URL, api_error, is_charted, is_empty_range, is_symbol, json,
    path_segment, price,
};
use crate::candles::market_plan;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, CandleSource, Span};
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::{index, session};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::ops::Range;

const DAY_MS: i64 = 86_400_000;
/// The most bars one fetch keeps.
const MAX_BARS: usize = 20_000;

/// The `interval` Yahoo takes for a length it serves natively.
fn token(timeframe: Timeframe) -> String {
    match timeframe.unit() {
        TimeUnit::Minute => format!("{}m", timeframe.count()),
        TimeUnit::Day => format!("{}d", timeframe.count()),
        unit => unreachable!("Yahoo's natives hold no {unit:?} bars"),
    }
}

/// How far back from now Yahoo serves bars of this length (it answers an error for a `period1`
/// older). A little under its documented 30 and 60 days, which are counted from a moment of its
/// own. Days go back to the start of trading.
fn reach_ms(timeframe: Timeframe) -> Option<i64> {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => Some(29 * DAY_MS),
        (TimeUnit::Minute, _) => Some(59 * DAY_MS),
        _ => None,
    }
}

/// The longest stretch of wanted bars one request is asked for: Yahoo refuses a 1 minute request
/// over 8 days, [`lead_ms`] included.
fn window_ms(timeframe: Timeframe) -> i64 {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => 3 * DAY_MS,
        _ => i64::MAX / 4,
    }
}

/// How far before the first bar wanted a request for bars of this length starts, so that the
/// answer holds a bar before it: four days reach past a weekend with a holiday to a day that
/// traded, also when the `period1` they give falls in a weekend and moves to the Monday. 0 for
/// days, which come whole from anywhere.
fn lead_ms(timeframe: Timeframe) -> i64 {
    if timeframe.is_intraday() {
        4 * DAY_MS
    } else {
        0
    }
}

/// How much wall-clock time a bar's worth of data spans on average: a session is 6.5 of 24 hours and
/// five days of seven.
fn gap_factor(timeframe: Timeframe) -> f64 {
    if timeframe.is_intraday() { 6.0 } else { 2.0 }
}

/// The shortest window worth asking for: a long weekend or a holiday holds no bar, a day's
/// included (the newest daily bar, asked for after a Monday holiday, is a Friday's).
fn min_lookback_ms(_: Timeframe) -> i64 {
    7 * DAY_MS
}

/// 1970-01-01: Yahoo's days begin well after it, and an earlier `period1` costs it nothing.
const EARLIEST_MS: i64 = 0;

fn lookback_start_ms(timeframe: Timeframe, requested: i64, now_ms: i64) -> i64 {
    let span =
        (timeframe.nominal_ms() as f64 * requested.max(1) as f64 * gap_factor(timeframe)) as i64;
    (now_ms - span.max(min_lookback_ms(timeframe))).max(EARLIEST_MS)
}

/// `start_ms`, or the Monday after it when it falls in a weekend (UTC). No market charted here
/// trades at one, so a window that opens on the Monday holds the same bars.
fn skip_weekend(start_ms: i64) -> i64 {
    let mut day = start_ms.div_euclid(DAY_MS);
    if session::is_weekday(day) {
        return start_ms;
    }
    while !session::is_weekday(day) {
        day += 1;
    }
    day * DAY_MS
}

/// The earliest time a request for bars of `timeframe` may start at.
fn earliest_start_ms(timeframe: Timeframe, now_ms: i64) -> i64 {
    reach_ms(timeframe).map_or(EARLIEST_MS, |reach| now_ms - reach)
}

impl CandleSource for Yahoo {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        let plan = market_plan(symbol, timeframe)?;
        let requested = plan.base_count(span.count()).min(MAX_BARS);
        let now = self.clock.now_ms();
        let base = plan.base();
        let earliest = earliest_start_ms(base, now);
        match span {
            Span::Latest(_) => {
                let since = lookback_start_ms(base, requested as i64, now).max(earliest);
                let bars =
                    self.fetch_bars(symbol.as_str(), base, since..now, i64::MAX, requested)?;
                // A market with no bar in the newest window has nothing to chart.
                if bars.is_empty() {
                    return Err(ProviderError::new(DataSource::Yahoo, ErrorKind::NoData));
                }
                Ok(plan.shape_since(bars, requested, since, span.count()))
            }
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => {
                let start = start_ms.max(earliest);
                if start >= end_ms {
                    return Ok(Vec::new());
                }
                let bars =
                    self.fetch_bars(symbol.as_str(), base, start..end_ms, end_ms, requested)?;
                Ok(plan.shape_since(bars, requested, start, max))
            }
        }
    }
}

impl Yahoo {
    /// The newest `limit` bars of `bar` that open from `asked.start` and before `until`, oldest
    /// first, asked for in windows Yahoo serves over `asked`, newest window first.
    fn fetch_bars(
        &self,
        symbol: &str,
        bar: Timeframe,
        asked: Range<i64>,
        until: i64,
        limit: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        if !is_symbol(symbol) {
            return Err(ProviderError::new(
                DataSource::Yahoo,
                ErrorKind::UnknownSymbol,
            ));
        }
        let window = window_ms(bar);
        let mut bars: Vec<Kline> = Vec::new();
        let mut hi = asked.end;
        while hi > asked.start && bars.len() < limit {
            // Between two bars: `period2` cuts off the bar it falls in.
            let cut = hi - window;
            let lo = (cut - cut.rem_euclid(bar.nominal_ms())).max(asked.start);
            bars.extend(self.fetch_window(symbol, bar, lo, hi)?);
            hi = lo;
        }
        // Yahoo ends an answer with the price now, past `period2` too: it is no bar of a range
        // that ends before it, and must not take the place of one under `limit`.
        bars.retain(|candle| candle.open_time < until);
        bars.sort_by_key(|candle| candle.open_time);
        bars.dedup_by_key(|candle| candle.open_time);
        let excess = bars.len().saturating_sub(limit);
        bars.drain(..excess);
        Ok(bars)
    }

    /// The bars of `bar` that open from `start_ms`, as far as `end_ms`.
    fn fetch_window(
        &self,
        symbol: &str,
        bar: Timeframe,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        // Nothing but a weekend: no bar to ask for.
        if skip_weekend(start_ms) >= end_ms {
            return Ok(Vec::new());
        }
        let lead = lead_ms(bar);
        let wanted_from = start_ms - lead;
        let from = wanted_from.max(earliest_start_ms(bar, self.clock.now_ms()));
        let url = format!(
            "{CHART_URL}/{}?interval={}&period1={}&period2={}&includePrePost=false",
            path_segment(symbol),
            token(bar),
            skip_weekend(from).div_euclid(1000),
            (end_ms + 999).div_euclid(1000),
        );
        let answer = self.send_answer(&url, Auth::Cookie)?;
        // A window with no bar (older than the listing) is an empty range, not a failure.
        if is_empty_range(answer.status, &answer.body) {
            return Ok(Vec::new());
        }
        if !(200..=299).contains(&answer.status) {
            return Err(ProviderError::http_with(
                DataSource::Yahoo,
                CHART_STATUSES,
                crate::ports::http::Error::Status(answer.status),
            ));
        }
        let mut bars = parse_bars(&answer.body, bar)?;
        // A day opens here at its date's midnight, before the moment Yahoo stamps and picks it by,
        // so a day's answer is kept as it is.
        if lead > 0 {
            // Too near the end of Yahoo's reach for the lead: the first bar may be a wanted one.
            if from > wanted_from && !bars.is_empty() {
                bars.remove(0);
            }
            bars.retain(|candle| candle.open_time >= start_ms);
        }
        Ok(bars)
    }
}

/// Where a bar of `timeframe` that opens at `open_ms` ends: a millisecond before the next opens.
fn close_ms(timeframe: Timeframe, open_ms: i64) -> i64 {
    open_ms + timeframe.nominal_ms() - 1
}

/// Where Yahoo's bar stamped `stamp_ms` opens here: an intraday bar where it is stamped, a day's at
/// the UTC midnight of its trading date (Yahoo stamps it at the session's open, 09:30 New York).
///
/// While a session trades, Yahoo ends an intraday answer with the price now, stamped at the moment
/// it was read (not on a bar's boundary) with no volume. It is the forming bar's only figure, so it
/// is put in the bar it falls in, and the next answer's finished bar takes its place.
fn open_ms(timeframe: Timeframe, stamp_ms: i64) -> i64 {
    if timeframe.is_intraday() {
        stamp_ms - stamp_ms.rem_euclid(timeframe.nominal_ms())
    } else {
        session::local_day(stamp_ms) * DAY_MS
    }
}

/// Yahoo stamps `^VIX`'s closing value at the very moment its day shuts (seen on a half day:
/// 13:15, one price, which its daily candle closes at). No candle opens there, so it closes the
/// day's last one, as TradingView's does from 30 minutes up. Below that TradingView draws a candle
/// of its own for it; Yahoo's past full days carry no such value, so none is drawn here.
fn take_closing_print(bars: &mut Vec<Kline>, grid: Grid) {
    if grid != Grid::CboeFull {
        return;
    }
    let mut kept: Vec<Kline> = Vec::with_capacity(bars.len());
    for bar in bars.drain(..) {
        let day = session::local_day(bar.open_time);
        match kept.last_mut() {
            Some(last)
                if bar.open_time == grid.day_close_ms(day)
                    && session::local_day(last.open_time) == day =>
            {
                last.high = last.high.max(bar.high);
                last.low = last.low.min(bar.low);
                last.close = bar.close;
            }
            _ => kept.push(bar),
        }
    }
    *bars = kept;
}

/// `{"chart":{"result":[{"timestamp":[…],"indicators":{"quote":[{"open":[…],…}]}}],"error":null}}`.
/// A row with a missing price is left out, its neighbours kept.
fn parse_bars(body: &str, length: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value = json(body)?;
    let chart = value
        .get("chart")
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no chart"))?;
    if let Some(error) = chart.get("error").filter(|error| !error.is_null()) {
        return Err(api_error(error));
    }
    let Some(result) = chart.pointer("/result/0") else {
        return Ok(Vec::new());
    };
    // Which market this is, before its prices are taken for dollars on the New York session.
    let meta = |name: &str| {
        result
            .pointer(&format!("/meta/{name}"))
            .and_then(Value::as_str)
    };
    let symbol = meta("symbol").unwrap_or_default();
    if !is_charted(
        symbol,
        meta("exchangeName"),
        meta("instrumentType"),
        meta("currency"),
    ) {
        return Err(ProviderError::new(
            DataSource::Yahoo,
            ErrorKind::UnknownSymbol,
        ));
    }
    let stamps = result
        .get("timestamp")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let column = |name: &str| {
        result
            .pointer(&format!("/indicators/quote/0/{name}"))
            .and_then(Value::as_array)
    };
    let (open, high, low, close, volume) = (
        column("open"),
        column("high"),
        column("low"),
        column("close"),
        column("volume"),
    );
    let at = |column: Option<&Vec<Value>>, row: usize| column?.get(row)?.as_f64();
    // Some indices carry another market's turnover, or part of it: none is drawn for them.
    let has_volume = index::find(symbol).is_none_or(|index| index.has_volume(length.is_intraday()));
    let mut out = Vec::with_capacity(stamps.len());
    for (row, stamp) in stamps.iter().enumerate() {
        let (Some(stamp), Some(o), Some(h), Some(l), Some(c)) = (
            stamp.as_i64(),
            at(open, row),
            at(high, row),
            at(low, row),
            at(close, row),
        ) else {
            continue;
        };
        let opened = open_ms(length, stamp * 1000);
        out.push(Kline {
            open_time: opened,
            close_time: close_ms(length, opened),
            open: price(symbol, o),
            high: price(symbol, h),
            low: price(symbol, l),
            close: price(symbol, c),
            volume: at(volume, row).filter(|_| has_volume).unwrap_or(0.0),
        });
    }
    if length.is_intraday() {
        take_closing_print(&mut out, DataSource::Yahoo.market_grid(symbol));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::venue::candles::CandleRequest;
    use crate::yahoo::tests::{DAYS, MINUTES, venue};
    use degenview_market_core::VenueSymbol;

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Yahoo, text)
    }

    #[test]
    fn a_row_with_no_price_is_left_out_and_its_neighbours_kept() {
        let bars = parse_bars(MINUTES, Timeframe::MINUTE_5).expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].open_time, 1_794_580_200_000);
        assert_eq!(bars[0].close_time, 1_794_580_200_000 + 300_000 - 1);
        assert_eq!(
            (bars[0].open, bars[0].high, bars[0].low, bars[0].close),
            (100.0, 101.0, 99.0, 100.5)
        );
        assert_eq!(bars[0].volume, 1000.0);
        // A null volume is none traded.
        assert_eq!(bars[1].volume, 0.0);
    }

    #[test]
    fn the_price_now_that_ends_an_intraday_answer_is_the_forming_bar_not_a_bar_of_its_own() {
        // 1796222829 is nine seconds into the minute that opens at 1796222820.
        let body = r#"{"chart":{"result":[{"meta":{"currency":"USD","exchangeName":"NMS",
        "instrumentType":"EQUITY"},"timestamp":[1796222760,1796222829],
        "indicators":{"quote":[{"open":[350.12,350.99],"high":[350.87,350.99],"low":[350.12,350.99],
        "close":[350.795,350.99],"volume":[151098,0]}]}}],"error":null}}"#;
        let bars = parse_bars(body, Timeframe::MINUTE_1).expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[1].open_time, 1_796_222_820_000);
        assert_eq!(bars[1].close_time, 1_796_222_820_000 + 60_000 - 1);
        assert_eq!(bars[1].close, 350.99);
        assert_eq!(bars[0].open_time % 60_000, 0);
    }

    #[test]
    fn a_days_bar_opens_at_the_utc_midnight_of_its_trading_date() {
        let bars = parse_bars(DAYS, Timeframe::DAY_1).expect("bars");
        // Stamped 09:30 New York on 2026-11-13, 14:30 UTC.
        assert_eq!(bars[2].open_time, 1_794_528_000_000);
        assert_eq!(bars[0].open_time % DAY_MS, 0);
        assert_eq!(bars[0].close_time, bars[0].open_time + DAY_MS - 1);
    }

    #[test]
    fn a_listed_index_is_charted_and_one_with_no_volume_of_its_own_reports_none() {
        let body = |symbol: &str, kind: &str| {
            format!(
                r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
                "exchangeName":"SNP","instrumentType":"{kind}"}},"timestamp":[1794580200],
                "indicators":{{"quote":[{{"open":[1],"high":[2],"low":[1],"close":[2],
                "volume":[500]}}]}}}}],"error":null}}}}"#
            )
        };
        let volume = |symbol: &str| {
            parse_bars(&body(symbol, "INDEX"), Timeframe::DAY_1).expect("bars")[0].volume
        };
        assert_eq!(volume("^GSPC"), 500.0);
        assert_eq!(volume("^RUT"), 0.0);
        // The Nasdaq 100's daily figure is the Composite's: only its intraday bars keep theirs.
        assert_eq!(volume("^NDX"), 0.0);
        assert_eq!(
            parse_bars(&body("^NDX", "INDEX"), Timeframe::MINUTE_30).expect("bars")[0].volume,
            500.0
        );
        // Other hours, so not listed; and a listed symbol that is not what the list says.
        for (symbol, kind) in [("^TNX", "INDEX"), ("^GSPC", "EQUITY")] {
            assert_eq!(
                parse_bars(&body(symbol, kind), Timeframe::DAY_1)
                    .unwrap_err()
                    .kind,
                ErrorKind::UnknownSymbol,
                "{symbol} {kind}"
            );
        }
    }

    /// 27 November 2026, a half day: the 13:00 quarter hour and the closing value Yahoo stamps at
    /// 13:15 (18:15 UTC).
    #[test]
    fn vix_closing_print_closes_the_days_last_candle() {
        let body = |symbol: &str| {
            format!(
                r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
                "exchangeName":"CXI","instrumentType":"INDEX"}},"timestamp":[1795802400,1795803300],
                "indicators":{{"quote":[{{"open":[23.99,23.81],"high":[24.12,23.81],
                "low":[23.86,23.81],"close":[23.86,23.81],"volume":[0,0]}}]}}}}],"error":null}}}}"#
            )
        };
        let bars = parse_bars(&body("^VIX"), Timeframe::MINUTE_15).expect("bars");
        assert_eq!(bars.len(), 1);
        assert_eq!(
            (bars[0].open, bars[0].high, bars[0].low, bars[0].close),
            (23.99, 24.12, 23.81, 23.81)
        );
        // Another index's answer is left as it came.
        let other = parse_bars(&body("^GSPC"), Timeframe::MINUTE_15).expect("bars");
        assert_eq!(other.len(), 2);
    }

    /// Yahoo cuts half hours on the clock, which `^VIX`'s day (from 03:15) does not: its lengths
    /// fold from quarter hours, where a share's hours fold from half hours.
    #[test]
    fn vix_hours_are_asked_for_as_quarter_hours() {
        for (ticker, interval) in [("^VIX", "interval=15m&"), ("AAPL", "interval=30m&")] {
            let rig = Rig::new();
            rig.http.on("/v8/finance/chart/", MINUTES);
            let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
                &symbol(ticker),
                Timeframe::HOUR_1,
                3,
            ));
            let urls = rig.http.urls();
            assert!(urls[0].contains(interval), "{ticker}: {urls:?}");
        }
    }

    #[test]
    fn a_chart_error_is_an_unknown_symbol_or_a_refusal_in_yahoos_words() {
        let missing = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found"}}}"#;
        assert_eq!(
            parse_bars(missing, Timeframe::DAY_1).unwrap_err().kind,
            ErrorKind::UnknownSymbol
        );
        let other = r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"interval not served"}}}"#;
        assert_eq!(
            parse_bars(other, Timeframe::DAY_1).unwrap_err().kind,
            ErrorKind::Refused(Some("interval not served".to_owned()))
        );
        assert!(parse_bars("[", Timeframe::DAY_1).is_err());
    }

    #[test]
    fn the_newest_bars_are_one_window_with_both_ends_named() {
        let rig = Rig::new();
        rig.http.on("/v8/finance/chart/AAPL?", DAYS);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("aapl"), Timeframe::DAY_1, 3))
            .expect("bars");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        let now_s = Rig::NOON / 1000;
        // Three bars, looked for at least a week back (the weekends and holidays between sessions).
        assert_eq!(
            sent[0].url,
            format!(
                "https://query1.finance.yahoo.com/v8/finance/chart/AAPL?interval=1d&period1={}&period2={}&includePrePost=false",
                now_s - 7 * 86_400,
                now_s
            )
        );
        assert!(!bars.is_empty());
    }

    /// Yahoo fails `^VIX`'s days from 2024-03-10, the Sunday US daylight saving time began, which
    /// is where 500 of them asked for on 2026-12-05 start.
    #[test]
    fn a_window_that_opens_in_a_weekend_is_asked_for_from_the_monday() {
        // 2024-03-09, 10 and 11 (Saturday to Monday), and 2024-03-20.
        let (saturday, sunday, monday) = (19_791 * DAY_MS, 19_792 * DAY_MS, 19_793 * DAY_MS);
        let end = 19_802 * DAY_MS;
        let ten = 10 * 3_600_000;
        for (start, asked) in [
            (saturday + ten, monday),
            (sunday + ten, monday),
            (monday + ten, monday + ten),
        ] {
            let rig = Rig::new();
            rig.http.on("/v8/finance/chart/", DAYS);
            let _ = venue(&rig).fetch_candles(&CandleRequest::between(
                &symbol("^VIX"),
                Timeframe::DAY_1,
                start,
                end,
                500,
            ));
            let urls = rig.http.urls();
            let from = format!("period1={}&", asked / 1000);
            assert!(urls[0].contains(&from), "{from}: {urls:?}");
        }
        let rig = Rig::new();
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("^VIX"),
                Timeframe::DAY_1,
                saturday,
                sunday + ten,
                500,
            ))
            .expect("bars");
        assert!(bars.is_empty());
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn a_minute_request_is_asked_a_week_at_a_time_newest_first_and_stops_at_its_reach() {
        let rig = Rig::new();
        for _ in 0..12 {
            rig.http.on("/v8/finance/chart/AAPL?", MINUTES);
        }
        let start = Rig::NOON - 40 * DAY_MS;
        let end = Rig::NOON;
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_1,
                start,
                end,
                100_000,
            ))
            .expect("bars");
        let urls = rig.http.urls();
        // 29 days of reach, in 3-day windows (nine, and 2 days).
        assert_eq!(urls.len(), 10, "{urls:?}");
        assert!(urls[0].contains(&format!("period2={}", end / 1000)));
    }

    /// Five minute bars as Yahoo answers them from `first_ms` on.
    fn five_minutes(first_ms: i64, volumes: &[u32]) -> String {
        let column = |value: &dyn Fn(usize) -> String| {
            (0..volumes.len()).map(value).collect::<Vec<_>>().join(",")
        };
        let stamps = column(&|row| (first_ms / 1000 + 300 * row as i64).to_string());
        let ones = column(&|_| "1".to_owned());
        let volumes = column(&|row| volumes[row].to_string());
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"AAPL","currency":"USD",
            "exchangeName":"NMS","instrumentType":"EQUITY"}},"timestamp":[{stamps}],
            "indicators":{{"quote":[{{"open":[{ones}],"high":[{ones}],"low":[{ones}],
            "close":[{ones}],"volume":[{volumes}]}}]}}}}],"error":null}}}}"#
        )
    }

    /// The five minute bars from `start_ms` to `end_ms` of an answer whose rows are `volumes`,
    /// from `first_ms` on, as (open time, volume) with the address asked.
    fn ranged(
        start_ms: i64,
        end_ms: i64,
        first_ms: i64,
        volumes: &[u32],
        max: usize,
    ) -> (Vec<(i64, f64)>, String) {
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
        rig.http
            .on("/v8/finance/chart/AAPL?", &five_minutes(first_ms, volumes));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                start_ms,
                end_ms,
                max,
            ))
            .expect("bars");
        let read = bars.iter().map(|c| (c.open_time, c.volume)).collect();
        (read, rig.http.urls().remove(0))
    }

    /// 15:00 UTC on Monday 2026-11-16, half an hour into the US session.
    const IN_SESSION: i64 = Rig::NOON + 3 * 3_600_000;
    const FIVE: i64 = 300_000;

    /// A range is asked for from days before it, so that its first bar is not the answer's first.
    #[test]
    fn the_first_bar_of_a_range_is_not_the_first_bar_asked_for() {
        let (start, end) = (IN_SESSION, IN_SESSION + 3_600_000);
        let (bars, url) = ranged(start, end, start - FIVE, &[0, 585, 833], 500);
        // Four days before is the Thursday.
        let from = format!("period1={}&", (start - 4 * DAY_MS) / 1000);
        assert!(url.contains(&from), "{from}: {url}");
        assert_eq!(bars, [(start, 585.0), (start + FIVE, 833.0)]);
    }

    /// As near the end of Yahoo's reach as a request may start, nothing precedes the range: the
    /// answer's first bar is left out.
    #[test]
    fn at_the_end_of_the_reach_the_answers_first_bar_is_dropped() {
        // 59 days before the rig's 16:00.
        let earliest = Rig::NOON + 4 * 3_600_000 - 59 * DAY_MS;
        let (bars, url) = ranged(0, earliest + 3_600_000, earliest, &[0, 585, 833], 500);
        let from = format!("period1={}&", earliest / 1000);
        assert!(url.contains(&from), "{from}: {url}");
        assert_eq!(
            bars,
            [(earliest + FIVE, 585.0), (earliest + 2 * FIVE, 833.0)]
        );
    }

    /// Yahoo appends the price now to an answer that ends long before it.
    #[test]
    fn a_row_past_the_range_takes_no_bars_place() {
        let start = IN_SESSION;
        let (bars, _) = ranged(start, start + 2 * FIVE, start, &[585, 833, 7], 2);
        assert_eq!(bars, [(start, 585.0), (start + FIVE, 833.0)]);
    }

    /// Two windows meet between bars, and the newer one starts its lead before that: each bar is
    /// whole in the window it is taken from.
    #[test]
    fn windows_meet_between_bars() {
        let rig = Rig::new();
        for _ in 0..2 {
            rig.http.on("/v8/finance/chart/AAPL?", MINUTES);
        }
        let end = Rig::NOON + 12_000;
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_1,
                end - 5 * DAY_MS,
                end,
                100_000,
            ))
            .expect("bars");
        let seam = Rig::NOON - 3 * DAY_MS;
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        // Four days before the Friday seam is the Monday.
        let from = format!("period1={}&", (seam - 4 * DAY_MS) / 1000);
        assert!(urls[0].contains(&from), "{from}: {urls:?}");
        assert!(
            urls[1].contains(&format!("period2={}&", seam / 1000)),
            "{urls:?}"
        );
    }

    #[test]
    fn a_range_that_ends_before_the_reach_is_empty_without_a_request() {
        let rig = Rig::new();
        let now = Rig::NOON;
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                now - 200 * DAY_MS,
                now - 100 * DAY_MS,
                500,
            ))
            .expect("bars");
        assert!(bars.is_empty());
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn text_that_is_not_a_ticker_is_never_sent() {
        let rig = Rig::new();
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("A/../B"),
                Timeframe::DAY_1,
                3,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
        assert!(rig.http.sent().is_empty());
    }
}
