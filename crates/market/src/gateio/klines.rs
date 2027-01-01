//! Gate.io candles. `/spot/candlesticks` answers up to 1,000 rows oldest first, `[start s, quote
//! volume, close, high, low, open, base volume, window closed]`, all strings, and pages back with
//! a `to` cursor (inclusive, in seconds).

use super::wire::MARKET_STATUSES;
use super::{BASE_URL, Gate};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::Value;
use std::time::Duration;

impl Gate {
    /// The candles endpoint as of now.
    fn klines(&self) -> Klines<'_> {
        Klines {
            gate: self,
            now_ms: self.clock.now_ms(),
        }
    }
}

/// 1,000 rows a request. Gate.io refuses (HTTP 400, "Candlestick too long ago") a request that
/// reaches 10,000 points back from now in the interval asked for, and counts the rows the
/// request holds: the newest 8,900 keep clear of it, which is a week of 1-minute candles, a
/// month of 5-minute ones, a year of hours and 24 years of days. It allows 200 requests per 10
/// seconds per IP, far more than a chart asks for, so the pages are not spaced.
const PAGING: Paging = Paging {
    page: 1_000,
    max_candles: 8_900,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// How many more candles of `base` a request ending just before `after_ms` may hold and stay
/// within what Gate.io reaches back to; none once the request would pass it.
fn reach_left(now_ms: i64, after_ms: i64, base: Timeframe) -> usize {
    let step = base.nominal_ms().max(1);
    let points_ago = ((now_ms - after_ms).max(0) / step) as usize + 1;
    PAGING.max_candles.saturating_sub(points_ago)
}

/// Gate.io's `/spot/candlesticks` endpoint, as of `now_ms`: where its reach ends moves with it.
struct Klines<'a> {
    gate: &'a Gate,
    now_ms: i64,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Gate;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        self.gate.fetch_page(id, base, limit, before.map(cursor_s))
    }

    fn reach(&self, base: Timeframe, before_ms: i64) -> usize {
        reach_left(self.now_ms, before_ms, base)
    }
}

/// The `to` cursor, in seconds, of a page of the candles that open before `before_ms`: `to`
/// includes the candle that opens at it.
fn cursor_s(before_ms: i64) -> i64 {
    (before_ms - 1) / 1_000
}

/// Gate.io's `interval` for a candle length it serves itself: `10s`, `1m`, `4h`, `1d`, `7d` (weeks,
/// from Monday) and `30d` (the calendar month).
pub(crate) fn interval(timeframe: Timeframe) -> Option<&'static str> {
    if !DataSource::Gate.natives().contains(&timeframe) {
        return None;
    }
    [
        (Timeframe::SECOND_10, "10s"),
        (Timeframe::MINUTE_1, "1m"),
        (Timeframe::MINUTE_5, "5m"),
        (Timeframe::MINUTE_15, "15m"),
        (Timeframe::MINUTE_30, "30m"),
        (Timeframe::HOUR_1, "1h"),
        (Timeframe::HOUR_4, "4h"),
        (Timeframe::HOUR_8, "8h"),
        (Timeframe::DAY_1, "1d"),
        (Timeframe::WEEK_1, "7d"),
        (Timeframe::MONTH_1, "30d"),
    ]
    .into_iter()
    .find_map(|(native, token)| (native == timeframe).then_some(token))
}

impl CandleSource for Gate {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let klines = self.klines();
        kline_endpoint::candles(&klines, klines.now_ms, request)
    }
}

impl Gate {
    fn fetch_page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        to_s: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(DataSource::Gate, base))?;
        let id = encode_component(id);
        let mut url =
            format!("{BASE_URL}/candlesticks?currency_pair={id}&interval={interval}&limit={limit}");
        if let Some(to_s) = to_s {
            url.push_str(&format!("&to={to_s}"));
        }
        parse_candles(&self.get(&url, MARKET_STATUSES)?, base)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Gate, error))?;
    let mut candles = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Gate, "expected a candle array"))?
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let text = |index: usize| -> Result<&str, ProviderError> {
        row.get(index).and_then(Value::as_str).ok_or_else(|| {
            ProviderError::malformed(DataSource::Gate, format!("invalid field {index}"))
        })
    };
    let number = |index: usize| -> Result<f64, ProviderError> {
        text(index)?.parse().map_err(|_| {
            ProviderError::malformed(DataSource::Gate, format!("invalid field {index}"))
        })
    };
    let seconds: i64 = text(0)?
        .parse()
        .map_err(|_| ProviderError::malformed(DataSource::Gate, "invalid timestamp"))?;
    let open_time = seconds * 1_000;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: number(5)?,
        high: number(3)?,
        low: number(4)?,
        close: number(2)?,
        volume: number(6)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candles::plan;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http::{self, Retry};
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Gate, text)
    }

    #[test]
    fn every_native_has_its_interval_and_nothing_else_does() {
        let intervals: Vec<&str> = DataSource::Gate
            .natives()
            .iter()
            .map(|native| interval(*native).expect("a native has an interval"))
            .collect();
        assert_eq!(
            intervals,
            [
                "10s", "1m", "5m", "15m", "30m", "1h", "4h", "8h", "1d", "7d", "30d"
            ]
        );
        // Gate.io also answers 3m, 2h, 6h and 12h, but documents none of them.
        for other in ["3m", "2h", "6h", "12h", "2D", "2W", "3M", "1Y"] {
            assert_eq!(interval(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    fn base_of(timeframe: &str) -> (&'static str, usize) {
        let plan = plan(DataSource::Gate, Timeframe::parse(timeframe).unwrap()).unwrap();
        (interval(plan.base()).unwrap(), plan.base_count(500))
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A request for 500 candles also asks for the one the start cuts.
        assert_eq!(base_of("1h"), ("1h", 500));
        assert_eq!(base_of("22m"), ("1m", 501 * 22));
        assert_eq!(base_of("30s"), ("10s", 501 * 3));
        assert_eq!(base_of("2h"), ("1h", 501 * 2));
        assert_eq!(base_of("12h"), ("4h", 501 * 3));
        assert_eq!(base_of("3D"), ("1d", 501 * 3));
        assert_eq!(base_of("3M"), ("30d", 501 * 3));
        assert_eq!(base_of("1Y"), ("30d", 501 * 12));
    }

    #[test]
    fn a_request_stops_where_gate_stops_reaching_back() {
        let hour = 3_600_000;
        let now = 100_000 * hour;
        let base = Timeframe::HOUR_1;
        // The page right behind the newest candles has nearly all the reach left.
        assert_eq!(reach_left(now, now - 500 * hour, base), 8_399);
        // Near the end only what is left may be asked for, and past it nothing.
        assert_eq!(reach_left(now, now - 8_000 * hour, base), 899);
        assert_eq!(reach_left(now, now - 8_899 * hour, base), 0);
        assert_eq!(reach_left(now, now - 20_000 * hour, base), 0);
        // A cursor in the future (a clock that is behind) has all of it.
        assert_eq!(reach_left(now, now + hour, base), 8_899);
    }

    /// 12:00:30 UTC on 2026-11-16: the forming one-minute candle opened at 12:00:00.
    const NOW_MS: i64 = 1_794_830_430_000;
    const MINUTE: i64 = 60_000;
    /// Where the fake clock of a [`Rig`] stands.
    const NOW: i64 = Rig::NOON;

    /// A fake Gate.io: a market whose one-minute candles (volume 1) reach back `depth` minutes
    /// from the forming one, answering a page as the API does and refusing, as the real service
    /// does with a 400, a request that reaches 9,000 points back from now.
    struct Fake {
        now_ms: i64,
        depth: i64,
        asked: std::cell::Cell<usize>,
    }

    impl Fake {
        fn new(depth: i64) -> Self {
            Self::at(depth, NOW_MS)
        }

        /// The same market `now` milliseconds into the day: where the reach ends moves with it.
        fn at(depth: i64, now: i64) -> Self {
            Self {
                now_ms: now,
                depth,
                asked: std::cell::Cell::new(0),
            }
        }

        fn answer(&self, to_s: i64, limit: usize) -> Result<Vec<Kline>, ProviderError> {
            self.asked.set(self.asked.get() + 1);
            let newest = self.now_ms / MINUTE * MINUTE;
            let oldest = newest - (self.depth - 1) * MINUTE;
            let points_ago = (self.now_ms - to_s * 1_000) / MINUTE + limit as i64;
            assert!(
                points_ago <= 9_000,
                "Gate.io refuses: too long ago ({points_ago})"
            );
            let last = (to_s * 1_000 / MINUTE * MINUTE).min(newest);
            Ok((0..limit as i64)
                .rev()
                .map(|back| last - back * MINUTE)
                .filter(|open| *open >= oldest)
                .map(|open_time| Kline {
                    open_time,
                    close_time: open_time + MINUTE - 1,
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                    volume: 1.0,
                })
                .collect())
        }
    }

    impl KlineEndpoint for Fake {
        const SOURCE: DataSource = DataSource::Gate;
        const PAGING: Paging = PAGING;

        fn page(
            &self,
            id: &str,
            _base: Timeframe,
            limit: usize,
            before: Option<i64>,
        ) -> Result<Vec<Kline>, ProviderError> {
            assert_eq!(id, "BTC_USDT");
            self.answer(before.map_or(self.now_ms / 1_000, cursor_s), limit)
        }

        fn reach(&self, base: Timeframe, before_ms: i64) -> usize {
            reach_left(self.now_ms, before_ms, base)
        }
    }

    /// Whether `candle` holds every minute of its bucket: nothing was cut off it.
    fn is_whole(candle: &Kline, base: Timeframe) -> bool {
        (candle.volume * MINUTE as f64) as i64
            == next_bucket_start_ms(base, candle.open_time) - candle.open_time
    }

    #[test]
    fn a_22_minute_chart_cut_short_by_the_reach_drops_its_partial_first_candle() {
        let target = Timeframe::parse("22m").unwrap();
        // Where the reach ends against the 22-minute grid depends on the minute it is asked in.
        for minute in 0..22 {
            let now = NOW_MS + minute * MINUTE;
            let market = Fake::at(20_000, now);
            let shown = kline_endpoint::candles(
                &market,
                market.now_ms,
                &CandleRequest::between(&symbol("btc_usdt"), target, 0, now + 1, 500),
            )
            .expect("candles");
            assert!(shown.len() > 300, "{}", shown.len());
            assert!(
                is_whole(&shown[0], target),
                "minute {minute}: the oldest candle holds {} minutes of {}",
                shown[0].volume,
                (next_bucket_start_ms(target, shown[0].open_time) - shown[0].open_time) / MINUTE
            );
        }
    }

    #[test]
    fn an_older_page_near_the_reach_is_cut_short_and_the_one_after_it_is_empty() {
        let target = Timeframe::parse("22m").unwrap();
        let market = Fake::new(20_000);
        let newest = NOW_MS / MINUTE * MINUTE;
        let end = newest - 8_400 * MINUTE;
        let page = kline_endpoint::candles(
            &market,
            market.now_ms,
            &CandleRequest::between(&symbol("btc_usdt"), target, 0, end, 1_000),
        )
        .expect("an older page");
        assert!(!page.is_empty());
        assert!(is_whole(&page[0], target), "{}", page[0].volume);

        let asked = market.asked.get();
        let end = newest - 8_899 * MINUTE;
        let past = kline_endpoint::candles(
            &market,
            market.now_ms,
            &CandleRequest::between(&symbol("btc_usdt"), target, 0, end, 1_000),
        )
        .expect("nothing past the reach");
        assert!(past.is_empty());
        assert_eq!(
            market.asked.get(),
            asked,
            "no request is made past the reach"
        );
    }

    #[test]
    fn a_market_that_began_inside_the_reach_keeps_its_first_candle_as_it_is() {
        let target = Timeframe::parse("22m").unwrap();
        let market = Fake::new(3_000);
        let shown = kline_endpoint::candles(
            &market,
            market.now_ms,
            &CandleRequest::between(&symbol("btc_usdt"), target, 0, NOW_MS + 1, 500),
        )
        .expect("candles");
        // Listed 3,000 minutes ago: its first bucket is genuinely short.
        assert!(!is_whole(&shown[0], target), "{}", shown[0].volume);
    }

    #[test]
    fn a_native_length_reaches_as_far_back_as_gate_lets_it() {
        let market = Fake::new(20_000);
        let all = kline_endpoint::candles(
            &market,
            market.now_ms,
            &CandleRequest::between(
                &symbol("btc_usdt"),
                Timeframe::MINUTE_1,
                0,
                NOW_MS + 1,
                8_900,
            ),
        )
        .expect("candles");
        assert_eq!(all.len(), 8_899);
        assert!(
            all.windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time)
        );
    }

    #[test]
    fn a_cursor_is_the_last_second_the_page_may_open_in() {
        // `to` includes the candle that opens at it, and a page ends before `before_ms`.
        assert_eq!(cursor_s(1_700_000_000_000), 1_699_999_999);
        assert_eq!(cursor_s(1_700_000_000_001), 1_700_000_000);
    }

    // The close is the third field and the open the sixth; the base volume is the seventh.
    const ROWS: &str = r#"[
        ["1699999200","450","11","12","9","10","42.5","true"],
        ["1700002800","60","12","13","10","11","5.5","false"]
    ]"#;

    fn venue(rig: &Rig) -> Gate {
        Gate::new(&rig.context())
    }

    /// An answer of the `count` one-minute rows that open from `first`, oldest first.
    fn minute_rows(first: i64, count: usize) -> String {
        let rows: Vec<String> = (0..count as i64)
            .map(|index| {
                format!(
                    r#"["{}","15","11","12","9","10","1.5","true"]"#,
                    (first + index * MINUTE) / 1_000
                )
            })
            .collect();
        format!("[{}]", rows.join(","))
    }

    #[test]
    fn the_newest_candles_are_one_request_and_come_back_oldest_first() {
        let rig = Rig::new();
        rig.http.on("/candlesticks?", ROWS);
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("btc/usdt"),
                Timeframe::HOUR_1,
                2,
            ))
            .expect("candles");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://api.gateio.ws/api/v4/spot/candlesticks?currency_pair=BTC_USDT&interval=1h&limit=2"
        );
        assert_eq!(sent[0].retry, Retry::Transient);
        let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
        assert_eq!(opens, [1_699_999_200_000, 1_700_002_800_000]);
    }

    #[test]
    fn a_range_is_paged_back_by_the_to_cursor_in_seconds() {
        let rig = Rig::new();
        let end = NOW;
        let (first, second) = (end - 1_000 * MINUTE, end - 1_500 * MINUTE);
        rig.http.on("&limit=1000&to=", &minute_rows(first, 1_000));
        rig.http.on("&limit=500&to=", &minute_rows(second, 500));
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC_USDT"),
                Timeframe::MINUTE_1,
                0,
                end,
                1_500,
            ))
            .expect("candles");
        // `to` includes the candle that opens at it: the cursor is the last second before.
        let base =
            "https://api.gateio.ws/api/v4/spot/candlesticks?currency_pair=BTC_USDT&interval=1m";
        assert_eq!(
            rig.http.urls(),
            [
                format!("{base}&limit=1000&to={}", (end - 1) / 1_000),
                format!("{base}&limit=500&to={}", (first - 1) / 1_000),
            ]
        );
        assert_eq!(candles.len(), 1_500);
        assert_eq!(candles[0].open_time, second);
        assert_eq!(candles[1_499].open_time, end - MINUTE);
    }

    #[test]
    fn nothing_is_asked_for_past_what_gate_reaches_back_to_from_the_clock() {
        let rig = Rig::new();
        let gate = venue(&rig);
        let past = gate
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC_USDT"),
                Timeframe::MINUTE_1,
                0,
                NOW - 8_950 * MINUTE,
                100,
            ))
            .expect("nothing past the reach");
        assert!(past.is_empty());
        assert!(rig.http.urls().is_empty());

        // Later in the day the same instant is nearer the reach's end.
        rig.http
            .on("/candlesticks?", &minute_rows(NOW - 8_500 * MINUTE, 100));
        let end = NOW - 8_400 * MINUTE;
        gate.fetch_candles(&CandleRequest::between(
            &symbol("BTC_USDT"),
            Timeframe::MINUTE_1,
            0,
            end,
            100,
        ))
        .expect("candles");
        assert_eq!(rig.http.urls().len(), 1);
    }

    #[test]
    fn what_gate_refuses_is_told_by_kind() {
        let kind_of = |status| {
            let rig = Rig::new();
            rig.http.fail("/candlesticks?", http::Error::Status(status));
            venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &symbol("BTC_USDT"),
                    Timeframe::HOUR_1,
                    5,
                ))
                .unwrap_err()
                .kind
        };
        assert_eq!(kind_of(400), ErrorKind::UnknownSymbol);
        assert_eq!(kind_of(403), ErrorKind::Blocked);
        assert_eq!(kind_of(429), ErrorKind::RateLimited);
        assert_eq!(kind_of(500), ErrorKind::Transport(http::Error::Status(500)));
        let rig = Rig::new();
        rig.http
            .on("/candlesticks?", r#"{"label":"INVALID_CURRENCY_PAIR"}"#);
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC_USDT"),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{error:?}");
    }

    #[test]
    fn rows_are_candles_with_the_close_of_their_bucket() {
        let candles = parse_candles(ROWS, Timeframe::HOUR_1).expect("valid response");
        assert_eq!(candles.len(), 2);
        assert_eq!(
            candles[0],
            Kline {
                open_time: 1_699_999_200_000,
                close_time: 1_700_002_799_999,
                open: 10.0,
                high: 12.0,
                low: 9.0,
                close: 11.0,
                volume: 42.5,
            }
        );
        assert_eq!(candles[1].open_time, 1_700_002_800_000);
    }

    #[test]
    fn a_month_closes_when_the_next_calendar_month_opens() {
        // 2026-02-01 00:00 UTC.
        let row = serde_json::json!(["1769904000", "4", "1.5", "2", "0.5", "1", "3", "true"]);
        let candle = parse_row(&row, Timeframe::MONTH_1).expect("row");
        assert_eq!(candle.close_time, 1_772_323_200_000 - 1);
    }

    #[test]
    fn odd_answers_are_errors() {
        assert!(parse_candles("not json", Timeframe::HOUR_1).is_err());
        assert!(parse_candles(r#"{"label":"INVALID_PARAM_VALUE"}"#, Timeframe::HOUR_1).is_err());
        assert_eq!(parse_candles("[]", Timeframe::HOUR_1), Ok(Vec::new()));
        let bad_field = r#"[["1700000000","1","x","1","1","1","1","true"]]"#;
        assert!(parse_candles(bad_field, Timeframe::HOUR_1).is_err());
        assert!(
            parse_candles(
                r#"[["x","1","1","1","1","1","1","true"]]"#,
                Timeframe::HOUR_1
            )
            .is_err()
        );
    }
}
