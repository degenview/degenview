//! Kalshi candles: a market's candlesticks as a line of its probability, ending on the
//! executable ask.

use super::wire::probability;
use super::{BASE_URL, Kalshi};
use crate::model::market::{grammar, line};
use crate::model::{DataSource, Kline, Timeframe};
use crate::service::market::error::ErrorKind;
use crate::service::market::ports::http::Request;
use crate::service::market::venue::candles::{CandleRequest, CandleSource};
use crate::service::{ProviderError, downsample, replace_last_price};
use serde_json::Value;

/// The candlestick periods Kalshi serves, in minutes.
const PERIODS: [i64; 3] = [1, 60, 1_440];

/// `(period minutes, span seconds)` for the candlestick endpoint at `timeframe`: the longest
/// period that is no longer than a point of the line (`line::window`), and the line's span, cut
/// to the points that period gives a line of a thousand.
fn kalshi_window(timeframe: Timeframe) -> (i64, i64) {
    let window = line::window(timeframe);
    let period = PERIODS
        .into_iter()
        .rev()
        .find(|period| *period <= window.step_minutes())
        .unwrap_or(PERIODS[0]);
    let span_ms = window.span_ms.min(period * 60_000 * line::MAX_POINTS);
    (period, span_ms / 1_000)
}

impl CandleSource for Kalshi {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        let limit = span.count() as u32;
        let (series, market) = grammar::kalshi::split(symbol.as_str())
            .ok_or_else(|| ProviderError::new(DataSource::Kalshi, ErrorKind::UnknownSymbol))?;
        let (period, span) = kalshi_window(timeframe);
        let now = self.clock.now_ms() / 1_000;
        let url = format!(
            "{BASE_URL}/series/{series}/markets/{market}/candlesticks?start_ts={}&end_ts={now}&period_interval={period}",
            now - span
        );
        let body = self.http.fetch(DataSource::Kalshi, &Request::get(&url))?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::Kalshi, error))?;

        let mut rows: Vec<(i64, &Value)> = value
            .get("candlesticks")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|candle| {
                candle
                    .get("end_period_ts")
                    .and_then(Value::as_f64)
                    .map(|t| ((t * 1_000.0) as i64, candle))
            })
            .collect();
        rows.sort_by_key(|(t, _)| *t);

        let mut last_known: Option<f64> = None;
        let mut candles = Vec::new();
        for (t, candle) in rows {
            let price = probability(&candle["price"]["close_dollars"])
                .or_else(|| probability(&candle["price"]["previous_dollars"]))
                .or(last_known);
            let Some(price) = price else {
                continue;
            };
            last_known = Some(price);
            candles.push(Kline {
                open_time: t,
                close_time: t,
                open: price,
                high: price,
                low: price,
                close: price,
                volume: 0.0,
            });
        }
        if candles.is_empty() {
            return Err(ProviderError::new(DataSource::Kalshi, ErrorKind::NoData));
        }

        let thinned = downsample(&candles, limit as usize);
        Ok(match self.fetch_current_ask(market) {
            Some(price) => replace_last_price(thinned, price),
            None => thinned,
        })
    }
}

impl Kalshi {
    /// The executable YES ask, matching the market page's headline.
    fn fetch_current_ask(&self, market: &str) -> Option<f64> {
        let url = format!("{BASE_URL}/markets/{market}");
        let body = self
            .http
            .fetch(DataSource::Kalshi, &Request::get(&url))
            .ok()?;
        let value: Value = serde_json::from_str(&body).ok()?;
        let market = &value["market"];
        probability(&market["yes_ask_dollars"])
            .filter(|p| *p > 0.0)
            .or_else(|| probability(&market["last_price_dollars"]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Timeframe, VenueSymbol};
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http::{self, Retry};
    use crate::service::market::venue::candles::{CandleRequest, CandleSource};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Kalshi, text)
    }

    fn window_of(timeframe: &str) -> (i64, i64) {
        kalshi_window(Timeframe::parse(timeframe).unwrap())
    }

    fn venue(rig: &Rig) -> Kalshi {
        Kalshi::new(&rig.context())
    }

    const MARKET: &str = "KXBTC/KXBTC-26NOV16-T100";

    #[test]
    fn a_line_is_the_candlesticks_since_the_span_ago_ending_on_the_executable_ask() {
        let rig = Rig::new();
        let now = Rig::NOON / 1_000;
        rig.http.on(
            "/candlesticks?",
            &format!(
                r#"{{"candlesticks":[
                    {{"end_period_ts":{},"price":{{"close_dollars":"0.5600"}}}},
                    {{"end_period_ts":{},"price":{{"previous_dollars":"0.5400"}}}},
                    {{"end_period_ts":{},"price":{{"close_dollars":"0.5500"}}}}
                ]}}"#,
                now - 600,
                now - 1_200,
                now - 1_800
            ),
        );
        rig.http.on(
            "/markets/KXBTC-26NOV16-T100",
            r#"{"market":{"yes_ask_dollars":"0.5800"}}"#,
        );
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol(MARKET),
                Timeframe::HOUR_1,
                10,
            ))
            .expect("a line");
        let (period, span) = kalshi_window(Timeframe::HOUR_1);
        let sent = rig.http.sent();
        assert_eq!(
            sent.iter()
                .map(|sent| sent.url.as_str())
                .collect::<Vec<_>>(),
            [
                format!(
                    "https://external-api.kalshi.com/trade-api/v2/series/KXBTC/markets/KXBTC-26NOV16-T100/candlesticks?start_ts={}&end_ts={now}&period_interval={period}",
                    now - span
                ),
                "https://external-api.kalshi.com/trade-api/v2/markets/KXBTC-26NOV16-T100"
                    .to_owned(),
            ]
        );
        assert!(sent.iter().all(|sent| sent.retry == Retry::Transient));
        // Oldest first, a point with no close taking the one before it, the last on the ask.
        let closes: Vec<f64> = candles.iter().map(|candle| candle.close).collect();
        assert_eq!(closes, [0.55, 0.54, 0.58]);
    }

    #[test]
    fn a_line_without_points_or_a_market_name_is_an_error_before_it_asks_for_more() {
        let rig = Rig::new();
        rig.http.on("/candlesticks?", r#"{"candlesticks":[]}"#);
        let kalshi = venue(&rig);
        assert_eq!(
            kalshi
                .fetch_candles(&CandleRequest::latest(
                    &symbol(MARKET),
                    Timeframe::HOUR_1,
                    10
                ))
                .unwrap_err()
                .kind,
            ErrorKind::NoData
        );
        assert_eq!(rig.http.urls().len(), 1, "no ask is looked up for nothing");
        assert_eq!(
            kalshi
                .fetch_candles(&CandleRequest::latest(
                    &symbol("KXBTC"),
                    Timeframe::HOUR_1,
                    10
                ))
                .unwrap_err()
                .kind,
            ErrorKind::UnknownSymbol
        );
        let rig = Rig::new();
        rig.http.fail("/candlesticks?", http::Error::Status(429));
        assert_eq!(
            venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &symbol(MARKET),
                    Timeframe::HOUR_1,
                    10
                ))
                .unwrap_err()
                .kind,
            ErrorKind::RateLimited
        );
    }

    #[test]
    fn the_period_is_the_longest_that_fits_a_point_of_the_line() {
        assert_eq!(window_of("1h"), (60, 30 * 86_400));
        assert_eq!(window_of("3h"), (60, 30 * 86_400));
        assert_eq!(window_of("1d"), (1_440, 60 * 86_400));
        assert_eq!(window_of("1Y"), (1_440, 364 * 86_400));
        // Between the periods the finer one serves, over fewer hours.
        assert_eq!(window_of("22m"), (1, 1_000 * 60));
        assert_eq!(window_of("1m"), (1, 1_000 * 60));
    }

    #[test]
    fn every_timeframe_has_a_period_and_a_span() {
        for timeframe in Timeframe::PRESETS {
            let (period, span) = kalshi_window(timeframe);
            assert!(PERIODS.contains(&period), "{timeframe}");
            assert!(span >= period * 60, "{timeframe}");
        }
    }
}
