//! Bitvavo candles: `/{market}/candles` answers up to 1,440 rows newest first, `[open ms, open,
//! high, low, close, base volume]`, and pages back with `end`, the moment by which a candle must
//! have closed. A bucket nothing traded in has no row.
//!
//! A request does not always read back far enough to fill its `limit`: it holds the rows of a
//! window before `end` that grows with the `limit` (often `limit + 50` candle lengths), so a page
//! can be short, or empty for a small one, with years of history behind it (measured 2026-12-05).

use super::wire::MARKET_STATUSES;
use super::{BASE_URL, Bitvavo};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::market::bucket::{bucket_start_ms, next_bucket_start_ms};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// Before Bitvavo's first candle (2019). An `end` much further back is refused (HTTP 400) rather
/// than answered with nothing, so none is asked for.
const FIRST_END_MS: i64 = 1_500_000_000_000;

/// 1,440 rows a request, spaced so that a long history stays far from the address's limit.
const PAGING: Paging = Paging {
    page: 1_440,
    max_candles: 20_000,
    pause: Duration::from_millis(100),
    history_start: HistoryStart::EmptyPage,
};

/// Bitvavo's `interval` for a candle length asked of it: `1m` to `12h` and `1d`.
///
/// It has `1W` and `1M` too, which are not used (measured 2026-12-10): such a candle is built from
/// the days closed by `end`, or by `end` less a week or 30 days for an old `end`, so no `end` pages
/// them without losing the candle before the cursor or cutting it short. Days page exactly and add
/// up to the same weeks and months.
pub(crate) fn interval(timeframe: Timeframe) -> Option<String> {
    if !DataSource::Bitvavo.natives().contains(&timeframe) {
        return None;
    }
    let unit = match timeframe.unit() {
        TimeUnit::Minute => "m",
        TimeUnit::Hour => "h",
        TimeUnit::Day => "d",
        _ => return None,
    };
    Some(format!("{}{unit}", timeframe.count()))
}

/// The `end` of a request for the candles of `base` that open before `before_ms`, or for the
/// newest ones.
///
/// A candle is answered when it closes by `end`, so older candles are asked for with the close of
/// the last one wanted. The newest ones include the forming candle only with an `end` past its
/// close; that is written as one candle's length from `now_ms`, which also makes the address new
/// each time: Bitvavo's cache answers one address for about 30 s.
fn end_ms(base: Timeframe, before_ms: Option<i64>, now_ms: i64) -> i64 {
    match before_ms {
        Some(before) if before <= now_ms => next_bucket_start_ms(base, before - 1),
        _ => {
            let open = bucket_start_ms(base, now_ms);
            now_ms + (next_bucket_start_ms(base, now_ms) - open)
        }
    }
}

impl KlineEndpoint for Bitvavo {
    const SOURCE: DataSource = DataSource::Bitvavo;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(DataSource::Bitvavo, base))?;
        if before.is_some_and(|before| before <= FIRST_END_MS) {
            return Ok(Vec::new());
        }
        let end = end_ms(base, before, self.clock.now_ms());
        let id = encode_component(id);
        let url = format!("{BASE_URL}/{id}/candles?interval={interval}&limit={limit}&end={end}");
        parse_candles(&self.get(&url, MARKET_STATUSES)?, base)
    }
}

impl CandleSource for Bitvavo {
    // As far as its paging goes: a short page is not taken for the start of the history
    // (`HistoryStart::EmptyPage`), so where a request stops does not depend on where it began.
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Bitvavo, error))?;
    let mut candles = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitvavo, "expected a candle array"))?
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// One row, as the REST answer and the candle channel both write it. Numbers may be written in
/// scientific notation (`"5.31E+4"`).
pub(super) fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let invalid = |index: usize| {
        ProviderError::malformed(DataSource::Bitvavo, format!("invalid field {index}"))
    };
    let number = |index: usize| -> Result<f64, ProviderError> {
        row.get(index)
            .and_then(Value::as_str)
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| invalid(index))
    };
    let open_time = row
        .get(0)
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid(0))?;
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
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;
    use degenview_market_core::VenueSymbol;

    fn symbol() -> VenueSymbol {
        VenueSymbol::new(DataSource::Bitvavo, "BTC-EUR")
    }

    #[test]
    fn every_native_has_its_interval_and_nothing_else_does() {
        let intervals: Vec<String> = DataSource::Bitvavo
            .natives()
            .iter()
            .map(|native| interval(*native).expect("a native has an interval"))
            .collect();
        assert_eq!(
            intervals,
            [
                "1m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1d"
            ]
        );
        for other in ["1s", "3m", "3h", "3D", "1W", "1M", "3M"] {
            assert_eq!(interval(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    #[test]
    fn rows_come_newest_first_and_are_answered_oldest_first() {
        let body = r#"[[1796086800000,"5.31E+4","54735","54359","54497","25.2"],
                       [1796083200000,"54816","55479","53100","54701","1005.6"]]"#;
        let candles = parse_candles(body, Timeframe::HOUR_1).unwrap();
        assert_eq!(candles[0].open_time, 1_796_083_200_000);
        assert_eq!(candles[0].close_time, 1_796_086_799_999);
        assert_eq!(candles[1].open, 53_100.0);
        assert_eq!(candles[1].volume, 25.2);
        assert!(parse_candles(r#"{"errorCode":205}"#, Timeframe::HOUR_1).is_err());
        assert!(parse_candles(r#"[[1,"x","1","1","1","1"]]"#, Timeframe::HOUR_1).is_err());
    }

    /// 2026-11-16 00:00 UTC, a Monday: the rig's clock is at its noon.
    const MONDAY: i64 = 1_794_787_200_000;
    const HOUR: i64 = 3_600_000;

    #[test]
    fn older_candles_end_at_the_close_of_the_last_one_wanted() {
        let now = MONDAY + 100 * HOUR;
        let end = |before| end_ms(Timeframe::HOUR_1, Some(before), now);
        // Those that open before 05:00 have closed by 05:00; before 05:30, the 05:00 one too.
        assert_eq!(end(MONDAY + 5 * HOUR), MONDAY + 5 * HOUR);
        assert_eq!(end(MONDAY + 5 * HOUR + HOUR / 2), MONDAY + 6 * HOUR);
    }

    #[test]
    fn weeks_and_months_are_made_of_days() {
        const DAY: i64 = 24 * HOUR;
        // The Monday before the rig's, and the Sunday that ends its week.
        let days: Vec<String> = [-7, -6, -1]
            .iter()
            .rev()
            .map(|day| format!(r#"[{},"1","1","1","1","1"]"#, MONDAY + day * DAY))
            .collect();
        for (timeframe, volume) in [(Timeframe::WEEK_1, 3.0), (Timeframe::MONTH_1, 3.0)] {
            let rig = Rig::new();
            rig.http
                .on("/candles", &format!("[{}]", days.join(",")))
                .on("/candles", "[]");
            let candles = Bitvavo::new(&rig.context())
                .fetch_candles(&CandleRequest::between(&symbol(), timeframe, 0, MONDAY, 5))
                .unwrap();
            assert_eq!(candles.len(), 1, "{timeframe}");
            assert_eq!(candles[0].volume, volume, "{timeframe}");
            let urls = rig.http.urls();
            assert!(urls[0].contains("?interval=1d&"), "{}", urls[0]);
            // The page ends where the days wanted do.
            assert!(urls[0].ends_with(&format!("&end={MONDAY}")), "{}", urls[0]);
        }
    }

    #[test]
    fn the_newest_candles_are_asked_a_candle_past_now_so_no_cached_answer_serves_them() {
        let now = MONDAY + HOUR / 4;
        assert_eq!(end_ms(Timeframe::HOUR_1, None, now), now + HOUR);
        // Paging back from just after now is the newest page too.
        assert_eq!(end_ms(Timeframe::HOUR_1, Some(now + 1), now), now + HOUR);
        assert_ne!(
            end_ms(Timeframe::HOUR_1, None, now),
            end_ms(Timeframe::HOUR_1, None, now + 1_000)
        );
    }

    #[test]
    fn a_request_names_the_market_the_interval_and_the_end() {
        let rig = Rig::new();
        rig.http.on("/BTC-EUR/candles", "[]");
        let venue = Bitvavo::new(&rig.context());
        venue
            .page("BTC-EUR", Timeframe::HOUR_1, 5, Some(MONDAY - HOUR))
            .unwrap();
        assert_eq!(
            rig.http.urls(),
            [format!(
                "https://api.bitvavo.com/v2/BTC-EUR/candles?interval=1h&limit=5&end={}",
                MONDAY - HOUR
            )]
        );
    }

    #[test]
    fn nothing_is_asked_for_from_before_the_exchange_had_candles() {
        let rig = Rig::new();
        let venue = Bitvavo::new(&rig.context());
        let older = venue.page("BTC-EUR", Timeframe::DAY_1, 5, Some(FIRST_END_MS));
        assert!(older.unwrap().is_empty());
        assert!(rig.http.urls().is_empty());
    }

    /// An answer holding the hourly candles that open `hours` after `MONDAY`, newest first.
    fn rows(hours: &[i64]) -> String {
        let rows: Vec<String> = hours
            .iter()
            .rev()
            .map(|hour| format!(r#"[{},"1","1","1","1","1"]"#, MONDAY + hour * HOUR))
            .collect();
        format!("[{}]", rows.join(","))
    }

    #[test]
    fn a_short_page_with_history_behind_it_is_paged_past() {
        let rig = Rig::new();
        // As Bitvavo answers: a page short of its limit, then an older one, then no more.
        rig.http
            .on("/candles", &rows(&[8, 9, 10]))
            .on("/candles", &rows(&[3, 4]))
            .on("/candles", "[]");
        let candles = Bitvavo::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(&symbol(), Timeframe::HOUR_1, 5))
            .unwrap();
        let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
        assert_eq!(opens, [3, 4, 8, 9, 10].map(|hour| MONDAY + hour * HOUR));
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls[0].contains("&limit=5&"), "{}", urls[0]);
        assert!(
            urls[1].ends_with(&format!("&limit=1440&end={}", MONDAY + 8 * HOUR)),
            "{}",
            urls[1]
        );
    }

    #[test]
    fn only_an_empty_page_of_the_full_size_ends_a_markets_history() {
        let rig = Rig::new();
        rig.http.on("/candles", &rows(&[8, 9])).on("/candles", "[]");
        let candles = Bitvavo::new(&rig.context())
            .fetch_candles(&CandleRequest::between(
                &symbol(),
                Timeframe::HOUR_1,
                0,
                MONDAY + 10 * HOUR,
                100,
            ))
            .unwrap();
        assert_eq!(candles.len(), 2);
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls[1].contains("&limit=1440&"), "{}", urls[1]);
    }

    #[test]
    fn a_400_is_a_market_it_does_not_list() {
        let rig = Rig::new();
        rig.http.fail("/candles", Error::Status(400));
        let venue = Bitvavo::new(&rig.context());
        let symbol = symbol();
        let request = CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5);
        assert_eq!(
            venue.fetch_candles(&request).unwrap_err().kind,
            ErrorKind::UnknownSymbol
        );
    }
}
