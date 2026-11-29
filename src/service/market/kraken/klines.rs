//! Kraken candles. `OHLC` answers the newest 720 candles of an interval and cannot page back:
//! `since` only moves the end this side of them. Rows are `[open time s, open, high, low, close,
//! vwap, volume, trades]`, the last one still forming.

use super::wire::result_of;
use super::{BASE_URL, Kraken};
use crate::model::market::bucket::{FoldPlan, bucket_start_ms, next_bucket_start_ms};
use crate::model::market::natives::KRAKEN_BARS;
use crate::model::{DataSource, Kline, Timeframe, VenueSymbol};
use crate::service::market::candles::plan;
use crate::service::market::error::Asked;
use crate::service::market::error::ProviderError;
use crate::service::market::venue::candles::{CandleRequest, CandleSource, Span};
use serde_json::Value;

/// Kraken's `interval` (minutes) for a candle length it serves itself.
pub(crate) fn interval(timeframe: Timeframe) -> Option<u32> {
    DataSource::Kraken
        .natives()
        .contains(&timeframe)
        .then(|| (timeframe.nominal_ms() / 60_000) as u32)
}

impl CandleSource for Kraken {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        let plan = plan(DataSource::Kraken, timeframe)?;
        match span {
            Span::Latest(count) => {
                let requested = plan.base_count(count).min(KRAKEN_BARS);
                let candles = self.fetch_ohlc(symbol, plan.base(), Some(requested))?;
                Ok(plan.shape(newest(candles, requested), requested, count))
            }
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => {
                let rows = self.fetch_ohlc(symbol, plan.base(), None)?;
                Ok(window(plan, rows, start_ms, end_ms, max))
            }
        }
    }
}

/// The candles of `plan`'s target that open in `[start_ms, end_ms)` out of everything Kraken holds
/// of the base candle (`rows`), the newest `max`. A full window of `rows` was cut short of the
/// market's beginning, so its first fold is a fragment and goes, even when the range leaves fewer
/// candles than that: otherwise the page before what a chart shows would bring that fragment back
/// as a candle of its own.
fn window(plan: FoldPlan, rows: Vec<Kline>, start_ms: i64, end_ms: i64, max: usize) -> Vec<Kline> {
    let cut = rows.len() >= KRAKEN_BARS;
    let requested = plan.base_count(max).min(KRAKEN_BARS);
    let mut candles = rows;
    candles.retain(|candle| candle.open_time >= start_ms && candle.open_time < end_ms);
    let candles = newest(candles, requested);
    let first_open = candles.first().map(|candle| candle.open_time);
    let mut shown = plan.fold(candles, cut);
    // A fold keeps a lone bucket, whatever it is: a lone fragment is not a candle.
    if cut
        && shown.len() == 1
        && first_open.is_some_and(|open| open > bucket_start_ms(plan.target(), open))
    {
        shown.clear();
    }
    let skip = shown.len().saturating_sub(max);
    shown.drain(..skip);
    shown
}

/// The last `count` candles.
fn newest(mut candles: Vec<Kline>, count: usize) -> Vec<Kline> {
    if candles.len() > count {
        candles.drain(..candles.len() - count);
    }
    candles
}

impl Kraken {
    /// The candles Kraken holds for `symbol`, oldest first. `recent` asks only for that many of
    /// the newest (and a little more), which keeps a tail refresh small; `None` asks for all 720.
    fn fetch_ohlc(
        &self,
        symbol: &VenueSymbol,
        base: Timeframe,
        recent: Option<usize>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let minutes =
            interval(base).ok_or_else(|| ProviderError::unsupported(DataSource::Kraken, base))?;
        let mut url = format!(
            "{BASE_URL}/OHLC?pair={}&interval={minutes}",
            symbol.as_str()
        );
        if let Some(count) = recent.filter(|count| *count < KRAKEN_BARS) {
            let since = self.clock.now_ms() / 1_000 - (count as i64 + 1) * i64::from(minutes) * 60;
            url.push_str(&format!("&since={since}"));
        }
        parse_ohlc(&self.get(&url)?, base)
    }
}

/// Candles of length `base`, oldest first.
fn parse_ohlc(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let result = result_of(body, Asked::Markets)?;
    let rows = result
        .as_object()
        .and_then(|result| result.iter().find(|(key, _)| key.as_str() != "last"))
        .and_then(|(_, rows)| rows.as_array())
        .ok_or_else(|| ProviderError::malformed(DataSource::Kraken, "expected a candle array"))?;
    let mut candles = rows
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let number = |index: usize| -> Result<f64, ProviderError> {
        row.get(index)
            .and_then(Value::as_str)
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| {
                ProviderError::malformed(DataSource::Kraken, format!("invalid field {index}"))
            })
    };
    let open_time = row
        .get(0)
        .and_then(Value::as_i64)
        .ok_or_else(|| ProviderError::malformed(DataSource::Kraken, "invalid timestamp"))?
        * 1_000;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: number(1)?,
        high: number(2)?,
        low: number(3)?,
        close: number(4)?,
        volume: number(6)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Timeframe, VenueSymbol};
    use crate::service::market::candles::plan;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::kraken::INFO;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http;
    use crate::service::market::venue::candles::{CandleRequest, CandleSource};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Kraken, text)
    }

    #[test]
    fn every_native_has_its_interval_in_minutes_and_nothing_else_does() {
        let minutes: Vec<u32> = DataSource::Kraken
            .natives()
            .iter()
            .map(|native| interval(*native).expect("a native has an interval"))
            .collect();
        assert_eq!(minutes, [1, 5, 15, 30, 60, 240, 1440]);
        for other in ["2m", "3m", "2h", "8h", "1W", "1M", "1Y"] {
            assert_eq!(interval(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    fn base_of(timeframe: &str) -> (u32, usize) {
        let plan = plan(DataSource::Kraken, Timeframe::parse(timeframe).unwrap()).unwrap();
        (interval(plan.base()).unwrap(), plan.base_count(500))
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A request for 500 candles also asks for the one the start cuts.
        assert_eq!(base_of("1h"), (60, 500));
        assert_eq!(base_of("22m"), (1, 501 * 22));
        assert_eq!(base_of("3h"), (60, 501 * 3));
        assert_eq!(base_of("12h"), (240, 501 * 3));
        // Kraken's own week starts on a Thursday and its month is not offered.
        assert_eq!(base_of("1W"), (1440, 501 * 7));
        assert_eq!(base_of("1M"), (1440, 501 * 31));
    }

    #[test]
    fn a_request_is_capped_at_the_candles_kraken_answers_with() {
        let plan = plan(DataSource::Kraken, Timeframe::parse("1W").unwrap()).unwrap();
        assert!(plan.base_count(500).min(KRAKEN_BARS) == KRAKEN_BARS);
        // A tail refresh stays small.
        assert!(
            plan.base_count(crate::service::market::venue::candles::TAIL_LIMIT as usize)
                < KRAKEN_BARS
        );
    }

    const OHLC: &str = r#"{"error":[],"result":{"BTC/USD":[
        [1699999200,"10.0","12.0","9.0","11.0","10.5","42.5",7],
        [1700002800,"11.0","13.0","10.0","12.0","11.5","5.5",3]
    ],"last":1699999200}}"#;

    fn venue(rig: &Rig) -> Kraken {
        Kraken::new(&rig.context())
    }

    #[test]
    fn the_newest_candles_are_one_request_that_starts_just_before_them_on_the_hosts_schedule() {
        let rig = Rig::new();
        rig.http.on("/OHLC?", OHLC);
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("btc-usd"),
                Timeframe::HOUR_1,
                2,
            ))
            .expect("candles");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        // Three hours before the clock, for the two candles and the one the start cuts.
        let since = Rig::NOON / 1_000 - 3 * 3_600;
        assert_eq!(
            sent[0].url,
            format!("https://api.kraken.com/0/public/OHLC?pair=BTC/USD&interval=60&since={since}")
        );
        assert_eq!(sent[0].pace, INFO.pace);
        let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
        assert_eq!(opens, [1_699_999_200_000, 1_700_002_800_000]);
    }

    #[test]
    fn a_range_is_cut_out_of_the_one_answer_kraken_holds() {
        let rig = Rig::new();
        rig.http.on("/OHLC?", OHLC);
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC/USD"),
                Timeframe::HOUR_1,
                1_700_000_000_000,
                i64::MAX,
                10,
            ))
            .expect("candles");
        assert_eq!(
            rig.http.urls(),
            ["https://api.kraken.com/0/public/OHLC?pair=BTC/USD&interval=60"]
        );
        let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
        assert_eq!(opens, [1_700_002_800_000]);
    }

    #[test]
    fn what_kraken_refuses_is_told_by_kind() {
        let kind_of = |answer: Result<&str, http::Error>| {
            let rig = Rig::new();
            match answer {
                Ok(body) => rig.http.on("/OHLC?", body),
                Err(error) => rig.http.fail("/OHLC?", error),
            };
            venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &symbol("BTC/USD"),
                    Timeframe::HOUR_1,
                    5,
                ))
                .unwrap_err()
                .kind
        };
        assert_eq!(
            kind_of(Ok(r#"{"error":["EQuery:Unknown asset pair"]}"#)),
            ErrorKind::UnknownSymbol
        );
        assert_eq!(
            kind_of(Ok(r#"{"error":["EGeneral:Too many requests"]}"#)),
            ErrorKind::RateLimited
        );
        assert_eq!(
            kind_of(Ok(r#"{"error":["EService:Unavailable"]}"#)),
            ErrorKind::Refused(Some("Unavailable".to_owned()))
        );
        assert_eq!(
            kind_of(Err(http::Error::Status(429))),
            ErrorKind::RateLimited
        );
    }

    #[test]
    fn an_answer_without_candles_or_with_a_bad_row_is_malformed() {
        assert!(parse_ohlc(r#"{"error":[],"result":{"last":1}}"#, Timeframe::HOUR_1).is_err());
        let bad_field =
            r#"{"error":[],"result":{"BTC/USD":[[1699999200,"x","1","1","1","1","1",1]]}}"#;
        assert!(parse_ohlc(bad_field, Timeframe::HOUR_1).is_err());
    }

    #[test]
    fn rows_are_candles_with_the_close_of_their_bucket_and_the_last_key_is_not_a_pair() {
        let candles = parse_ohlc(OHLC, Timeframe::HOUR_1).expect("valid response");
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

    const DAY: i64 = 86_400_000;
    /// 2026-11-17 00:00 UTC.
    const TODAY: i64 = 1_794_873_600_000;

    /// `count` daily candles of volume 1 with the last one opening at `last_open`.
    fn days(count: usize, last_open: i64) -> Vec<Kline> {
        (0..count as i64)
            .rev()
            .map(|back| {
                let open_time = last_open - back * DAY;
                Kline {
                    open_time,
                    close_time: open_time + DAY - 1,
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                    volume: 1.0,
                }
            })
            .collect()
    }

    #[test]
    fn the_first_older_page_brings_the_rest_of_the_candles_kraken_holds() {
        // 721 hourly candles: the chart showed the newest 500, the page before them is the rest.
        let plan = plan(DataSource::Kraken, Timeframe::HOUR_1).unwrap();
        let hour = 3_600_000;
        let rows: Vec<Kline> = (0..721)
            .map(|index| Kline {
                open_time: index * hour,
                close_time: index * hour + hour - 1,
                ..days(1, 0)[0].clone()
            })
            .collect();
        let end = rows[721 - 500].open_time;
        let page = window(plan, rows, 0, end, 1_000);
        assert_eq!(page.len(), 221);
        assert_eq!(page[0].open_time, 0);
        assert_eq!(page.last().unwrap().open_time, end - hour);
    }

    #[test]
    fn an_older_page_of_a_fold_does_not_bring_back_the_fragment_the_window_cut() {
        // Kraken's 720 days begin mid-week: the first weekly candle the chart showed is the first
        // whole one, and what lies before it is only that fragment, which is not a week.
        let plan = plan(DataSource::Kraken, Timeframe::WEEK_1).unwrap();
        let rows = days(721, TODAY);
        let shown = plan.shape(newest(rows.clone(), 720), 720, 500);
        let end = shown.first().unwrap().open_time;
        assert!(window(plan, rows, 0, end, 1_000).is_empty());
    }

    #[test]
    fn a_market_that_began_inside_the_window_keeps_its_first_partial_week() {
        let plan = plan(DataSource::Kraken, Timeframe::WEEK_1).unwrap();
        // Ten days of history that start on a Wednesday: the first week genuinely began then.
        let rows = days(10, TODAY);
        let weeks = window(plan, rows, 0, TODAY + DAY, 500);
        assert!(weeks.first().is_some_and(|week| week.volume < 7.0));
    }

    #[test]
    fn a_range_keeps_the_candles_that_open_in_it() {
        let candles = parse_ohlc(OHLC, Timeframe::HOUR_1).unwrap();
        let mut inside = candles.clone();
        inside.retain(|candle| candle.open_time >= 1_700_000_000_000);
        assert_eq!(inside.len(), 1);
        assert_eq!(newest(candles, 1)[0].open_time, 1_700_002_800_000);
    }
}
