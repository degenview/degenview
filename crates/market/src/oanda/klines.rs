//! Oanda candles. Oanda aligns its hourly, daily and weekly bars to 5pm New York by default,
//! which puts an H12 bar across two UTC days. Every request here instead asks for UTC alignment
//! (`alignmentTimezone=UTC&dailyAlignment=0&weeklyAlignment=Monday`), so the seconds, minutes,
//! hours, days and weeks it returns open exactly on the app's UTC grid. Its monthly candle is
//! stamped on the last day of the previous month even then, off that grid, so months are folded
//! from days rather than asked for.

use super::Oanda;
use super::wire::{Api, MARKET_STATUSES, api_request};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Retry;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::market::oanda::OandaCredentials;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// The most candles one Oanda request returns.
const MAX_PER_REQUEST: usize = 5_000;

// Reserve one row for a candle returned at the cursor boundary. Forty pages can
// fill a standard 500-bar chart even when a yearly view folds daily candles.
const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST - 1,
    max_candles: 40 * (MAX_PER_REQUEST - 1),
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

impl Api {
    /// The candles `request` names, as one login, as of `now_ms`.
    pub(super) fn candles(
        &self,
        login: &OandaCredentials,
        now_ms: i64,
        request: &CandleRequest<'_>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let endpoint = Klines {
            api: self,
            login,
            now_ms,
        };
        kline_endpoint::candles(&endpoint, now_ms, request)
    }
}

/// The `granularity` value Oanda takes for a native length: `S5`, `M1`, `H4`, `D`, `W`, `M`.
fn granularity(bar: Timeframe) -> String {
    let count = bar.count();
    match bar.unit() {
        TimeUnit::Second => format!("S{count}"),
        TimeUnit::Minute => format!("M{count}"),
        TimeUnit::Hour => format!("H{count}"),
        TimeUnit::Day => "D".to_owned(),
        TimeUnit::Week => "W".to_owned(),
        TimeUnit::Month => "M".to_owned(),
    }
}

pub(super) struct Klines<'a> {
    api: &'a Api,
    login: &'a OandaCredentials,
    now_ms: i64,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Oanda;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        // Oanda refuses an end that is still to come ("Time is in the future"), as a chart's is
        // while its last bar forms. Its newest candles are all that opened before one.
        let to = before.filter(|before| *before <= self.now_ms);
        let fetch = |count| {
            let path = candles_path(id, base, to, count);
            let body = self.api.send(
                &api_request(self.login, &path),
                MARKET_STATUSES,
                Retry::Transient,
            )?;
            parse_candles(&body, base)
        };
        match before {
            Some(before) => candle_page(before, limit, fetch),
            None => fetch(limit),
        }
    }
}

impl CandleSource for Oanda {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        self.api
            .candles(&self.login()?, self.clock.now_ms(), request)
    }
}

/// Mid prices aligned to the UTC grid. An end cursor asks for a count of
/// candles leading up to that time, including when the market was closed.
fn candles_path(instrument: &str, bar: Timeframe, to_ms: Option<i64>, count: usize) -> String {
    let mut path = format!(
        "/instruments/{instrument}/candles?price=M&granularity={}&alignmentTimezone=UTC&dailyAlignment=0&weeklyAlignment=Monday&count={}",
        granularity(bar),
        count.clamp(1, MAX_PER_REQUEST),
    );
    if let Some(to) = to_ms {
        path.push_str(&format!(
            "&to={}",
            degenview_market_core::calendar::iso8601(to)
        ));
    }
    path
}

/// Convert the provider's end cursor into the pager's exclusive cursor. Asking
/// for one additional row lets a candle at the boundary be discarded without
/// mistaking a full page for the start of history.
fn candle_page(
    before: i64,
    wanted: usize,
    fetch: impl FnOnce(usize) -> Result<Vec<Kline>, ProviderError>,
) -> Result<Vec<Kline>, ProviderError> {
    let mut candles = fetch(wanted + 1)?;
    candles.retain(|candle| candle.open_time < before);
    let extra = candles.len().saturating_sub(wanted);
    candles.drain(..extra);
    Ok(candles)
}

/// `{"candles": [{"time": ISO, "volume": n, "complete": bool, "mid": {"o","h","l","c"}}]}`, oldest
/// first. The forming (incomplete) last candle is kept, as Binance's is.
fn parse_candles(body: &str, bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Oanda, error))?;
    let rows = value
        .get("candles")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Oanda, "expected a candles object"))?;
    rows.iter().map(|row| parse_candle(row, bar)).collect()
}

fn parse_candle(row: &Value, bar: Timeframe) -> Result<Kline, ProviderError> {
    let open_time = row
        .get("time")
        .and_then(Value::as_str)
        .and_then(degenview_market_core::calendar::parse_iso8601)
        .ok_or_else(|| ProviderError::malformed(DataSource::Oanda, "invalid candle time"))?;
    let mid = row
        .get("mid")
        .ok_or_else(|| ProviderError::malformed(DataSource::Oanda, "expected mid prices"))?;
    let price = |key: &str| -> Result<f64, ProviderError> {
        mid.get(key)
            .and_then(Value::as_str)
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| {
                ProviderError::malformed(DataSource::Oanda, format!("invalid price {key}"))
            })
    };
    let volume = row.get("volume").and_then(Value::as_f64).unwrap_or(0.0);
    Ok(Kline {
        open_time,
        // The bars are asked for on the UTC grid, so a candle closes a millisecond before the
        // next one opens.
        close_time: open_time + bar.nominal_ms() - 1,
        open: price("o")?,
        high: price("h")?,
        low: price("l")?,
        close: price("c")?,
        volume,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candles::plan;
    use crate::error::ErrorKind;
    use crate::oanda::tests::{practice_login, venue};
    use crate::ports::fakes::Rig;
    use crate::ports::http;
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::{Timeframe, VenueSymbol};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Oanda, text)
    }

    const DAY_MS: i64 = 86_400_000;

    #[test]
    fn parses_oanda_candles_with_their_forming_one() {
        let body = r#"{
            "instrument": "EUR_USD",
            "granularity": "H1",
            "candles": [
                {"time":"2026-10-09T13:00:00.000000000Z","volume":812,"complete":true,
                 "mid":{"o":"1.10000","h":"1.10500","l":"1.09900","c":"1.10200"}},
                {"time":"2026-10-09T14:00:00.000000000Z","volume":120,"complete":false,
                 "mid":{"o":"1.10200","h":"1.10300","l":"1.10100","c":"1.10250"}}
            ]
        }"#;
        let candles = parse_candles(body, Timeframe::HOUR_1).expect("valid response");
        assert_eq!(candles.len(), 2, "the forming candle is kept");
        let open =
            degenview_market_core::calendar::days_from_civil(2026, 10, 9) * DAY_MS + 13 * 3_600_000;
        assert_eq!(
            candles[0],
            Kline {
                open_time: open,
                close_time: open + 3_600_000 - 1,
                open: 1.1,
                high: 1.105,
                low: 1.099,
                close: 1.102,
                volume: 812.0,
            }
        );
        assert_eq!(candles[1].open_time, open + 3_600_000);
        assert_eq!(candles[1].close_time, candles[1].open_time + 3_600_000 - 1);
    }

    #[test]
    fn rejects_error_objects() {
        let error = parse_candles(
            r#"{"errorCode":"some","errorMessage":"bad"}"#,
            Timeframe::HOUR_1,
        )
        .expect_err("object must fail");
        assert_eq!(
            error,
            ProviderError::malformed(DataSource::Oanda, "expected a candles object")
        );
        assert!(parse_candles("not json", Timeframe::HOUR_1).is_err());
    }

    /// An answer of the `count` one-minute candles that open before `to`, oldest first.
    fn minute_candles(to: i64, count: i64) -> String {
        let rows: Vec<String> = (1..=count)
            .rev()
            .map(|back| {
                format!(
                    r#"{{"time":"{}","volume":1,"complete":true,"mid":{{"o":"1","h":"1","l":"1","c":"1"}}}}"#,
                    degenview_market_core::calendar::iso8601(to - back * 60_000)
                )
            })
            .collect();
        format!(
            r#"{{"instrument":"EUR_USD","candles":[{}]}}"#,
            rows.join(",")
        )
    }

    #[test]
    fn every_page_of_a_history_is_asked_with_the_login_it_was_given_and_it_is_looked_up_once() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        let end_ms = degenview_market_core::calendar::days_from_civil(2026, 10, 9) * DAY_MS;
        // Every page is full (one row more than wanted, for the cursor), so the pager goes back
        // for a second one.
        let first_page = MAX_PER_REQUEST as i64;
        rig.http
            .on("&count=5000&", &minute_candles(end_ms, first_page));
        rig.http.on(
            "&count=102&",
            &minute_candles(end_ms - (first_page - 1) * 60_000, 102),
        );
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("EUR_USD"),
                Timeframe::MINUTE_1,
                0,
                end_ms,
                MAX_PER_REQUEST + 100,
            ))
            .expect("history");

        assert_eq!(candles.len(), MAX_PER_REQUEST + 100);
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 2);
        for request in &sent {
            assert!(
                request
                    .url
                    .starts_with("https://api-fxpractice.oanda.com/v3/instruments/EUR_USD/candles"),
                "{}",
                request.url
            );
            assert_eq!(
                request.headers,
                [("Authorization".to_owned(), "Bearer tok".to_owned())]
            );
            assert_eq!(request.retry, Retry::Transient);
        }
        assert!(sent[0].url.ends_with(&format!(
            "&to={}",
            degenview_market_core::calendar::iso8601(end_ms)
        )));
        assert_eq!(rig.credentials.oanda_lookups(), 1);
    }

    #[test]
    fn an_end_still_to_come_is_not_sent_since_oanda_refuses_it() {
        let ask = |end_ms: i64, count: usize| {
            let rig = Rig::new();
            rig.credentials.save_oanda(practice_login());
            rig.http.on("&to=", &minute_candles(end_ms, 4));
            rig.http
                .on("/candles?", &minute_candles(Rig::NOON + 60_000, 4));
            let candles = venue(&rig)
                .fetch_candles(&CandleRequest::between(
                    &symbol("EUR_USD"),
                    Timeframe::MINUTE_1,
                    0,
                    end_ms,
                    count,
                ))
                .expect("candles");
            let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
            (opens, rig.http.urls())
        };
        // The chart's last bar is forming: it opened at noon and closes in a minute.
        let (opens, urls) = ask(Rig::NOON + 60_000, 3);
        assert_eq!(
            opens,
            [Rig::NOON - 120_000, Rig::NOON - 60_000, Rig::NOON],
            "the forming candle is the last"
        );
        assert_eq!(urls.len(), 1);
        assert!(urls[0].ends_with("&count=4"), "{}", urls[0]);

        // An end that has come is sent.
        let (opens, urls) = ask(Rig::NOON, 3);
        assert_eq!(opens.last(), Some(&(Rig::NOON - 60_000)));
        assert!(
            urls[0].ends_with(&format!(
                "&count=4&to={}",
                degenview_market_core::calendar::iso8601(Rig::NOON)
            )),
            "{}",
            urls[0]
        );
    }

    #[test]
    fn the_newest_candles_are_one_request_signed_with_the_saved_login() {
        let rig = Rig::new();
        rig.credentials.save_oanda(practice_login());
        rig.http.on("/candles?", &minute_candles(Rig::NOON, 3));
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("EUR_USD"),
                Timeframe::MINUTE_1,
                3,
            ))
            .expect("candles");
        assert_eq!(
            rig.http.urls(),
            [
                "https://api-fxpractice.oanda.com/v3/instruments/EUR_USD/candles?price=M&granularity=M1&alignmentTimezone=UTC&dailyAlignment=0&weeklyAlignment=Monday&count=3"
            ]
        );
        assert_eq!(candles.len(), 3);
        assert_eq!(candles[2].open_time, Rig::NOON - 60_000);
        assert_eq!(rig.credentials.oanda_lookups(), 1);
    }

    #[test]
    fn what_oanda_refuses_is_told_by_kind() {
        let kind_of = |status| {
            let rig = Rig::new();
            rig.credentials.save_oanda(practice_login());
            rig.http.fail("/candles?", http::Error::Status(status));
            venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &symbol("EUR_USD"),
                    Timeframe::MINUTE_1,
                    3,
                ))
                .unwrap_err()
                .kind
        };
        assert_eq!(kind_of(400), ErrorKind::UnknownSymbol);
        assert_eq!(kind_of(401), ErrorKind::Unauthorized);
        assert_eq!(kind_of(403), ErrorKind::Unauthorized);
        assert_eq!(kind_of(429), ErrorKind::RateLimited);
    }

    #[test]
    fn a_candles_request_asks_for_mid_prices_of_the_granularity_on_the_utc_grid() {
        let to = degenview_market_core::calendar::days_from_civil(2026, 10, 9) * DAY_MS;
        assert_eq!(
            candles_path("EUR_USD", Timeframe::HOUR_4, None, 500),
            "/instruments/EUR_USD/candles?price=M&granularity=H4&alignmentTimezone=UTC&dailyAlignment=0&weeklyAlignment=Monday&count=500"
        );
        assert_eq!(
            candles_path("XAU_USD", Timeframe::DAY_1, Some(to), 5_000),
            format!(
                "/instruments/XAU_USD/candles?price=M&granularity=D&alignmentTimezone=UTC&dailyAlignment=0&weeklyAlignment=Monday&count=5000&to={}",
                degenview_market_core::calendar::iso8601(to)
            )
        );
        // The count is capped at what one request holds.
        assert!(candles_path("EUR_USD", Timeframe::MINUTE_1, None, 9_999).ends_with("count=5000"));
    }

    #[test]
    fn natives_map_to_oandas_granularities() {
        let tokens: Vec<String> = DataSource::Oanda
            .natives()
            .iter()
            .map(|native| granularity(*native))
            .collect();
        assert_eq!(
            tokens,
            [
                "S5", "S10", "S15", "S30", "M1", "M2", "M4", "M5", "M10", "M15", "M30", "H1", "H2",
                "H4", "H6", "H8", "H12", "D", "W"
            ]
        );
    }

    fn base_of(timeframe: &str) -> (String, usize) {
        let plan = plan(DataSource::Oanda, Timeframe::parse(timeframe).unwrap()).unwrap();
        (granularity(plan.base()), plan.base_count(500))
    }

    #[test]
    fn a_native_length_is_asked_for_as_it_is() {
        for (token, granularity) in [
            ("5s", "S5"),
            ("30s", "S30"),
            ("1m", "M1"),
            ("4m", "M4"),
            ("15m", "M15"),
            ("30m", "M30"),
            ("1h", "H1"),
            ("4h", "H4"),
            ("12h", "H12"),
            ("1d", "D"),
            ("1w", "W"),
        ] {
            assert_eq!(base_of(token), (granularity.to_owned(), 500), "{token}");
        }
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A request for 500 candles also asks for the one the start cuts.
        assert_eq!(base_of("22m"), ("M2".to_owned(), 501 * 11));
        assert_eq!(base_of("45m"), ("M15".to_owned(), 501 * 3));
        assert_eq!(base_of("3h"), ("H1".to_owned(), 501 * 3));
        assert_eq!(base_of("8h"), ("H8".to_owned(), 500));
        assert_eq!(base_of("2d"), ("D".to_owned(), 501 * 2));
        assert_eq!(base_of("2w"), ("W".to_owned(), 501 * 2));
        // Oanda's monthly candle is stamped off the UTC grid, so months fold from days, sized
        // for the longest month.
        assert_eq!(base_of("1M"), ("D".to_owned(), 501 * 31));
        assert_eq!(base_of("3M"), ("D".to_owned(), 501 * 93));
        assert_eq!(base_of("1Y"), ("D".to_owned(), 501 * 372));
        // Oanda has no second candles, so 1s cannot be folded to.
        assert!(plan(DataSource::Oanda, Timeframe::SECOND_1).is_err());
    }

    fn candle_at(t: i64) -> Kline {
        Kline {
            open_time: t,
            close_time: t,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    #[test]
    fn count_pages_cross_a_closed_market_and_exclude_the_cursor() {
        let paging = Paging {
            page: 3,
            max_candles: 9,
            pause: Duration::ZERO,
            history_start: HistoryStart::ShortPage,
        };
        for includes_cursor in [true, false] {
            let candles = paging
                .back(35, 61, 7, |before, wanted| {
                    candle_page(before, wanted, |count| {
                        Ok((0..70)
                            .filter(|&t| !(40..60).contains(&t))
                            .filter(|&t| t < before || (includes_cursor && t == before))
                            .map(candle_at)
                            .rev()
                            .take(count)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect())
                    })
                })
                .unwrap();
            let opens: Vec<_> = candles.iter().map(|candle| candle.open_time).collect();
            assert_eq!(opens, [35, 36, 37, 38, 39, 60]);
        }
    }

    #[test]
    fn a_series_of_more_than_one_requests_candles_is_paged_but_its_tail_is_not() {
        assert!(base_of("5m").1 <= MAX_PER_REQUEST);
        assert!(base_of("22m").1 > MAX_PER_REQUEST);
        let tail = plan(DataSource::Oanda, Timeframe::parse("22m").unwrap())
            .unwrap()
            .base_count(crate::venue::candles::TAIL_LIMIT as usize);
        assert!(tail <= MAX_PER_REQUEST);
    }
}
