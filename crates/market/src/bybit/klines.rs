//! Bybit candles: the kline endpoint, its interval tokens and the shape of a row.
//!
//! `/market/kline` answers up to 1,000 rows newest first, `[start ms, open, high, low, close,
//! volume, turnover]`, and pages back with an `end` cursor.

use super::wire::{Category, listing, result_of};
use super::{BASE_URL, Bybit};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// 1,000 rows a request and 60 pages (a 22-minute chart of 500 candles is 12). Bybit allows 600
/// requests per 5 seconds per IP, far more than a chart asks for, so the pages are not spaced.
const PAGING: Paging = Paging {
    page: 1_000,
    max_candles: 60_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// Bybit's `interval` for a candle length it serves itself: minutes (`"1"`, `"60"`, `"720"`), or
/// `"D"`, `"W"` and `"M"`.
pub(crate) fn interval(timeframe: Timeframe) -> Option<String> {
    if !DataSource::Bybit.natives().contains(&timeframe) {
        return None;
    }
    Some(if timeframe == Timeframe::DAY_1 {
        "D".to_owned()
    } else if timeframe == Timeframe::WEEK_1 {
        "W".to_owned()
    } else if timeframe == Timeframe::MONTH_1 {
        "M".to_owned()
    } else {
        (timeframe.nominal_ms() / 60_000).to_string()
    })
}

/// Bybit's `/market/kline` endpoint.
impl KlineEndpoint for Bybit {
    const SOURCE: DataSource = DataSource::Bybit;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        // `end` includes the candle that opens at it; `before` is exclusive.
        self.fetch_page(id, base, limit, before.map(|before| before - 1))
    }
}

impl CandleSource for Bybit {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let symbol = request.symbol;
        if symbol.source().open_interest_of(symbol.as_str()).is_some() {
            return crate::open_interest::candles(self, self.clock.now_ms(), request);
        }
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

impl Bybit {
    fn fetch_page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        end_ms: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let (pair, market) = split_market(id);
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(listing(market), base))?;
        let category = Category::of(market, pair).name();
        let pair = encode_component(pair);
        let mut url = format!(
            "{BASE_URL}/kline?category={category}&symbol={pair}&interval={interval}&limit={limit}"
        );
        if let Some(end_ms) = end_ms {
            url.push_str(&format!("&end={end_ms}"));
        }
        parse_candles(market, &self.get(market, &url)?, base)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(market: Market, body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let result = result_of(market, body)?;
    let mut candles = result
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a candle list"))?
        .iter()
        .map(|row| parse_row(listing(market), row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// One kline of a push (`start`, `open`, …) is the same row as an object: see `candle_stream.rs`.
fn parse_row(venue: Listing, row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let text = |index: usize| -> Result<&str, ProviderError> {
        row.get(index)
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::malformed(venue, format!("invalid field {index}")))
    };
    let number = |index: usize| -> Result<f64, ProviderError> {
        text(index)?
            .parse()
            .map_err(|_| ProviderError::malformed(venue, format!("invalid field {index}")))
    };
    let open_time: i64 = text(0)?
        .parse()
        .map_err(|_| ProviderError::malformed(venue, "invalid timestamp"))?;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: number(1)?,
        high: number(2)?,
        low: number(3)?,
        close: number(4)?,
        volume: number(5)?,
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
        VenueSymbol::new(DataSource::Bybit, text)
    }

    const MINUTE: i64 = 60_000;
    const NOON: i64 = Rig::NOON;

    fn venue(rig: &Rig) -> Bybit {
        Bybit::new(&rig.context())
    }

    /// An answer of `count` one-minute rows, newest first, the newest opening at `newest`.
    fn minute_rows(newest: i64, count: usize) -> String {
        let rows: Vec<String> = (0..count as i64)
            .map(|back| {
                format!(
                    r#"["{}","10","12","9","11","1.5","15"]"#,
                    newest - back * MINUTE
                )
            })
            .collect();
        format!(
            r#"{{"retCode":0,"retMsg":"OK","result":{{"category":"spot","symbol":"BTCUSDT","list":[{}]}}}}"#,
            rows.join(",")
        )
    }

    fn opens(candles: &[Kline]) -> Vec<i64> {
        candles.iter().map(|candle| candle.open_time).collect()
    }

    #[test]
    fn every_native_has_its_interval_and_nothing_else_does() {
        let intervals: Vec<String> = DataSource::Bybit
            .natives()
            .iter()
            .map(|native| interval(*native).expect("a native has an interval"))
            .collect();
        assert_eq!(
            intervals,
            [
                "1", "3", "5", "15", "30", "60", "120", "240", "360", "720", "D", "W", "M"
            ]
        );
        for other in ["2m", "10m", "45m", "8h", "2D", "2W", "3M", "1Y"] {
            assert_eq!(interval(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    fn base_of(timeframe: &str) -> (String, usize) {
        let plan = plan(DataSource::Bybit, Timeframe::parse(timeframe).unwrap()).unwrap();
        (interval(plan.base()).unwrap(), plan.base_count(500))
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A request for 500 candles also asks for the one the start cuts.
        assert_eq!(base_of("1h"), ("60".to_owned(), 500));
        assert_eq!(base_of("22m"), ("1".to_owned(), 501 * 22));
        assert_eq!(base_of("8h"), ("240".to_owned(), 501 * 2));
        assert_eq!(base_of("3D"), ("D".to_owned(), 501 * 3));
        assert_eq!(base_of("3M"), ("M".to_owned(), 501 * 3));
        assert_eq!(base_of("1Y"), ("M".to_owned(), 501 * 12));
    }

    const ROWS: &str = r#"{"retCode":0,"retMsg":"OK","result":{"category":"spot","symbol":"BTCUSDT","list":[
        ["1700002800000","11","13","10","12","5.5","60"],
        ["1699999200000","10","12","9","11","42.5","450"]
    ]}}"#;

    #[test]
    fn rows_come_newest_first_and_leave_oldest_first_with_the_close_of_their_bucket() {
        let candles = parse_candles(Market::Spot, ROWS, Timeframe::HOUR_1).expect("valid response");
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
    fn a_row_that_is_not_numbers_is_malformed() {
        let bad_field =
            r#"{"retCode":0,"result":{"list":[["1700000000000","x","1","1","1","1","1"]]}}"#;
        assert!(parse_candles(Market::Spot, bad_field, Timeframe::HOUR_1).is_err());
        assert!(
            parse_candles(
                Market::Spot,
                r#"{"retCode":0,"result":{}}"#,
                Timeframe::HOUR_1
            )
            .is_err()
        );
    }

    #[test]
    fn a_month_closes_when_the_next_calendar_month_opens() {
        // 2026-02-01 00:00 UTC.
        let row = serde_json::json!(["1769904000000", "1", "2", "0.5", "1.5", "3", "4"]);
        let candle = parse_row(listing(Market::Spot), &row, Timeframe::MONTH_1).expect("row");
        assert_eq!(candle.close_time, 1_772_323_200_000 - 1);
    }

    #[test]
    fn the_newest_candles_are_one_request_and_come_back_oldest_first() {
        let rig = Rig::new();
        rig.http.on("/kline?", ROWS);
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("btc/usdt"),
                Timeframe::HOUR_1,
                2,
            ))
            .expect("candles");
        assert_eq!(
            rig.http
                .sent()
                .iter()
                .map(|sent| (sent.url.as_str(), sent.retry))
                .collect::<Vec<_>>(),
            [(
                "https://api.bybit.com/v5/market/kline?category=spot&symbol=BTCUSDT&interval=60&limit=2",
                Retry::Transient
            )]
        );
        assert_eq!(opens(&candles), [1_699_999_200_000, 1_700_002_800_000]);
    }

    #[test]
    fn a_range_is_paged_back_by_the_end_cursor_of_each_page() {
        let rig = Rig::new();
        let end = NOON;
        rig.http
            .on("&limit=1000&end=", &minute_rows(end - MINUTE, 1_000));
        rig.http
            .on("&limit=500&end=", &minute_rows(end - 1_001 * MINUTE, 500));
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("BTCUSDT"),
                Timeframe::MINUTE_1,
                0,
                end,
                1_500,
            ))
            .expect("candles");
        // `end` includes the candle that opens at it, so each cursor is a millisecond before the
        // oldest candle held.
        let base = "https://api.bybit.com/v5/market/kline?category=spot&symbol=BTCUSDT&interval=1";
        assert_eq!(
            rig.http.urls(),
            [
                format!("{base}&limit=1000&end={}", end - 1),
                format!("{base}&limit=500&end={}", end - 1_000 * MINUTE - 1),
            ]
        );
        assert_eq!(candles.len(), 1_500);
        assert_eq!(candles[0].open_time, end - 1_500 * MINUTE);
        assert_eq!(candles[1_499].open_time, end - MINUTE);
    }

    #[test]
    fn a_perpetual_is_asked_of_the_linear_category_without_its_suffix() {
        let rig = Rig::new();
        rig.http.on("/kline?", ROWS);
        venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("btc.p"),
                Timeframe::HOUR_1,
                2,
            ))
            .expect("candles");
        assert_eq!(
            rig.http.urls(),
            [
                "https://api.bybit.com/v5/market/kline?category=linear&symbol=BTCUSDT&interval=60&limit=2"
            ]
        );
    }

    #[test]
    fn a_long_request_for_the_newest_pages_back_from_the_clock() {
        let rig = Rig::new();
        rig.http
            .on("&limit=1000&end=", &minute_rows(NOON - MINUTE, 1_000));
        rig.http
            .on("&limit=200&end=", &minute_rows(NOON - 1_001 * MINUTE, 200));
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTCUSDT"),
                Timeframe::MINUTE_1,
                1_200,
            ))
            .expect("candles");
        let urls = rig.http.urls();
        assert!(
            urls[0].ends_with(&format!("&limit=1000&end={NOON}")),
            "{urls:?}"
        );
        assert_eq!(urls.len(), 2);
        assert_eq!(candles.len(), 1_200);
    }

    #[test]
    fn a_length_bybit_cannot_serve_is_refused_before_any_request() {
        let rig = Rig::new();
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTCUSDT"),
                Timeframe::SECOND_1,
                10,
            ))
            .unwrap_err();
        assert!(error.is_unsupported_interval());
        assert!(rig.http.urls().is_empty());
    }

    #[test]
    fn what_bybit_refuses_is_told_by_kind() {
        let kind_of = |answer: Result<&str, http::Error>| {
            let rig = Rig::new();
            match answer {
                Ok(body) => rig.http.on("/kline?", body),
                Err(error) => rig.http.fail("/kline?", error),
            };
            venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &symbol("BTCUSDT"),
                    Timeframe::HOUR_1,
                    5,
                ))
                .unwrap_err()
                .kind
        };
        assert_eq!(
            kind_of(Ok(
                r#"{"retCode":10001,"retMsg":"Not supported symbols","result":{}}"#
            )),
            ErrorKind::Refused(Some("Not supported symbols".to_owned()))
        );
        assert_eq!(
            kind_of(Ok(
                r#"{"retCode":10006,"retMsg":"Too many visits!","result":{}}"#
            )),
            ErrorKind::RateLimited
        );
        assert_eq!(kind_of(Err(http::Error::Status(403))), ErrorKind::Blocked);
        assert_eq!(
            kind_of(Err(http::Error::Status(500))),
            ErrorKind::Transport(http::Error::Status(500))
        );
    }
}
