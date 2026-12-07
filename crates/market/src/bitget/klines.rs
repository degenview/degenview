//! Bitget candles. Rows are `[open ms, open, high, low, close, base volume, …]`, oldest first, all
//! texts. Two turnover columns follow, in one order on the socket and the other over REST; neither
//! is read.
//!
//! Two endpoints answer them (measured 2026-12-04). `candles` holds the forming candle but only
//! recent history. `history-candles` reaches years back, answers at most 200 candles that had
//! **closed** by its `endTime`, and for a perpetual no more than 90 days of them in one request,
//! so a page shorter than asked is not the start of history: only an empty one is.

use super::wire::{MARKET_STATUSES, data_of, endpoint, listing};
use super::{BASE_URL, Bitget};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::{DataSource, Kline, Listing, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// 200 rows a request (the history endpoint's most) and 120 pages. Bitget allows 20 requests a
/// second per IP.
const PAGING: Paging = Paging {
    page: 200,
    max_candles: 24_000,
    pause: Duration::from_millis(50),
    history_start: HistoryStart::ShortPage,
};

/// Bitget's name for a candle length it serves, as its socket channels and the perpetuals'
/// `granularity` write it. From six hours up the plain names are cut at UTC+8, so the `utc`
/// ones are asked for.
pub(super) fn channel_interval(timeframe: Timeframe) -> Option<String> {
    if !DataSource::Bitget.natives().contains(&timeframe) {
        return None;
    }
    let count = timeframe.count();
    Some(match timeframe.unit() {
        TimeUnit::Minute => format!("{count}m"),
        TimeUnit::Hour if count < 6 => format!("{count}H"),
        TimeUnit::Hour => format!("{count}Hutc"),
        TimeUnit::Day => format!("{count}Dutc"),
        TimeUnit::Week => format!("{count}Wutc"),
        TimeUnit::Month => format!("{count}Mutc"),
        TimeUnit::Second => return None,
    })
}

/// The `granularity` of `market`'s candle endpoints: spot writes its minutes `min` and its hours
/// below six `h`.
fn granularity(market: Market, timeframe: Timeframe) -> Option<String> {
    let interval = channel_interval(timeframe)?;
    Some(match (market, timeframe.unit()) {
        (Market::Spot, TimeUnit::Minute) => format!("{}min", timeframe.count()),
        (Market::Spot, TimeUnit::Hour) if timeframe.count() < 6 => {
            format!("{}h", timeframe.count())
        }
        _ => interval,
    })
}

/// Bitget's candle endpoints.
impl KlineEndpoint for Bitget {
    const SOURCE: DataSource = DataSource::Bitget;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        // The close of the bucket holding the last instant asked for. The history endpoint has
        // that bucket only once it is over.
        let closed_by = before
            .map(|before| next_bucket_start_ms(base, before - 1))
            .filter(|close| *close <= self.clock.now_ms());
        let mut candles = self.fetch_page(id, base, limit, closed_by)?;
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        // A request Bitget cut short (its 90 days) is filled from further back.
        while let Some(oldest) = candles.first().map(|candle| candle.open_time) {
            if candles.len() >= limit {
                break;
            }
            let mut older = self.fetch_page(id, base, limit - candles.len(), Some(oldest))?;
            older.retain(|candle| candle.open_time < oldest);
            if older.is_empty() {
                break;
            }
            candles.splice(0..0, older);
        }
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

impl CandleSource for Bitget {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

impl Bitget {
    /// One request: the newest candles when `end_ms` is `None`, otherwise those closed by it.
    fn fetch_page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        end_ms: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let (pair, market) = split_market(id);
        let granularity = granularity(market, base)
            .ok_or_else(|| ProviderError::unsupported(listing(market), base))?;
        let (path, product) = endpoint(market);
        let pair = encode_component(pair);
        let name = match end_ms {
            Some(_) => "history-candles",
            None => "candles",
        };
        let mut url = format!(
            "{BASE_URL}/{path}/market/{name}?symbol={pair}&granularity={granularity}&limit={limit}"
        );
        if !product.is_empty() {
            url.push('&');
            url.push_str(product);
        }
        if let Some(end_ms) = end_ms {
            url.push_str(&format!("&endTime={end_ms}"));
        }
        parse_candles(market, &self.get(market, &url, MARKET_STATUSES)?, base)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(market: Market, body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let data = data_of(market, body)?;
    let mut candles = data
        .as_array()
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a candle list"))?
        .iter()
        .map(|row| parse_row(listing(market), row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// One row, of a REST answer or of a socket push (`candle_stream.rs`).
pub(super) fn parse_row(
    venue: Listing,
    row: &Value,
    base: Timeframe,
) -> Result<Kline, ProviderError> {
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
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http;
    use degenview_market_core::VenueSymbol;

    const MINUTE: i64 = 60_000;
    const NOON: i64 = Rig::NOON;
    const API: &str = "https://api.bitget.com/api/v2";

    fn venue(rig: &Rig) -> Bitget {
        Bitget::new(&rig.context())
    }

    fn answer(opens: &[i64]) -> String {
        let rows: Vec<String> = opens
            .iter()
            .map(|open| format!(r#"["{open}","1","3","0.5","2","10","20","20"]"#))
            .collect();
        format!(
            r#"{{"code":"00000","msg":"success","data":[{}]}}"#,
            rows.join(",")
        )
    }

    fn urls(rig: &Rig) -> Vec<String> {
        rig.http.sent().into_iter().map(|sent| sent.url).collect()
    }

    fn latest(rig: &Rig, symbol: &str, timeframe: Timeframe, count: usize) -> Vec<Kline> {
        let symbol = VenueSymbol::new(DataSource::Bitget, symbol);
        venue(rig)
            .fetch_candles(&CandleRequest::latest(&symbol, timeframe, count))
            .expect("candles")
    }

    #[test]
    fn every_native_has_a_name_on_both_markets() {
        let names = |market| -> Vec<String> {
            DataSource::Bitget
                .natives()
                .iter()
                .map(|timeframe| granularity(market, *timeframe).expect("named"))
                .collect()
        };
        assert_eq!(
            names(Market::Spot),
            [
                "1min", "3min", "5min", "15min", "30min", "1h", "4h", "6Hutc", "12Hutc", "1Dutc",
                "1Wutc", "1Mutc"
            ]
        );
        assert_eq!(
            names(Market::Perpetual),
            [
                "1m", "3m", "5m", "15m", "30m", "1H", "4H", "6Hutc", "12Hutc", "1Dutc", "1Wutc",
                "1Mutc"
            ]
        );
        assert!(granularity(Market::Spot, Timeframe::SECOND_1).is_none());
    }

    #[test]
    fn the_newest_candles_are_one_request_that_holds_the_forming_one() {
        let rig = Rig::new();
        rig.http
            .on("/market/candles", &answer(&[NOON - MINUTE, NOON]));
        let candles = latest(&rig, "btcusdt", Timeframe::MINUTE_1, 2);
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/spot/market/candles?symbol=BTCUSDT&granularity=1min&limit=2"
            )]
        );
        assert_eq!(candles.len(), 2);
        assert_eq!(candles[1].close_time, NOON + MINUTE - 1);
        assert_eq!(
            (
                candles[1].open,
                candles[1].high,
                candles[1].low,
                candles[1].close,
                candles[1].volume
            ),
            (1.0, 3.0, 0.5, 2.0, 10.0)
        );
    }

    #[test]
    fn a_perpetual_is_asked_of_the_futures_endpoint_without_its_suffix() {
        let rig = Rig::new();
        rig.http.on("/market/candles", &answer(&[NOON]));
        latest(&rig, "BTCUSDT.P", Timeframe::HOUR_1, 1);
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/mix/market/candles?symbol=BTCUSDT&granularity=1H&limit=1&productType=USDT-FUTURES"
            )]
        );
    }

    #[test]
    fn a_short_answer_is_filled_from_further_back_until_one_is_empty() {
        let rig = Rig::new();
        rig.http
            .on("/market/candles?", &answer(&[NOON - MINUTE, NOON]));
        rig.http.on(
            &format!("endTime={}", NOON - MINUTE),
            &answer(&[NOON - 2 * MINUTE]),
        );
        rig.http
            .on(&format!("endTime={}", NOON - 2 * MINUTE), &answer(&[]));
        let candles = latest(&rig, "BTCUSDT", Timeframe::MINUTE_1, 5);
        assert_eq!(candles.len(), 3);
        assert_eq!(candles[0].open_time, NOON - 2 * MINUTE);
        let asked = urls(&rig);
        assert_eq!(asked.len(), 3);
        assert!(asked[1].contains("/history-candles?"));
        assert!(asked[1].contains("&limit=3&"));
    }

    #[test]
    fn older_candles_come_from_history_closed_by_the_cursor() {
        let rig = Rig::new();
        let before = NOON - 100 * MINUTE;
        rig.http.on(
            "/history-candles",
            &answer(&[before - 2 * MINUTE, before - MINUTE]),
        );
        let symbol = VenueSymbol::new(DataSource::Bitget, "BTCUSDT");
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol,
                Timeframe::MINUTE_1,
                0,
                before,
                2,
            ))
            .expect("candles");
        assert_eq!(candles.len(), 2);
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/spot/market/history-candles?symbol=BTCUSDT&granularity=1min&limit=2&endTime={before}"
            )]
        );
    }

    #[test]
    fn a_market_bitget_does_not_have_is_unknown() {
        let rig = Rig::new();
        rig.http.fail("/market/candles", http::Error::Status(400));
        let symbol = VenueSymbol::new(DataSource::Bitget, "NOPEUSDT");
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
