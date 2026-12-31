//! Polymarket candles: a market's price history as a line, ending on the executable ask.

use super::wire::probability;
use super::{CLOB_BASE, DATA_BASE, Polymarket};
use crate::candles::downsample;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Request;
use crate::venue::candles::NewestCandles;
use crate::venue::prediction::replace_last_price;
use degenview_market_core::market::line;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use serde_json::Value;

/// The history windows the data API's `/v2/prices-history` endpoint takes, shortest first: its
/// `interval` token, the minutes it covers and the finest `fidelity` (minutes between points, sent
/// as `bucketSeconds`) it allows. `max` is the whole history, but only for a fidelity of twelve
/// hours or more; finer, it is the last month.
const WINDOWS: [(&str, i64, i64); 6] = [
    ("1h", 60, 1),
    ("6h", 360, 1),
    ("1d", 1_440, 1),
    ("1w", 10_080, 5),
    ("1m", 43_200, 10),
    ("max", i64::MAX, 720),
];

/// The longest `bucketSeconds` the endpoint takes, in minutes: a longer one is a 400.
const MAX_FIDELITY: i64 = 1_440;

/// What a request for a line asks the endpoint, and how far back the line then reaches.
#[derive(Debug, PartialEq)]
struct PmWindow {
    token: &'static str,
    fidelity: i64,
    span_ms: i64,
}

/// The window of a line at `timeframe`: a point every timeframe, at most a day apart
/// ([`MAX_FIDELITY`]), in the shortest window that holds the line's span and allows that
/// fidelity. When none both holds the span and allows the fidelity, the longest that allows it,
/// and the line is shorter.
fn pm_window(timeframe: Timeframe) -> PmWindow {
    let line = line::window(timeframe);
    let step = line.step_minutes().min(MAX_FIDELITY);
    let allowed = || WINDOWS.iter().filter(|(_, _, floor)| *floor <= step);
    let (token, minutes, _) = allowed()
        .find(|(_, minutes, _)| *minutes >= line.span_ms / 60_000)
        .or_else(|| allowed().next_back())
        .unwrap_or(&WINDOWS[0]);
    PmWindow {
        token,
        fidelity: step,
        span_ms: line.span_ms.min(minutes.saturating_mul(60_000)),
    }
}

impl NewestCandles for Polymarket {
    fn fetch_newest(
        &self,
        symbol: &VenueSymbol,
        timeframe: Timeframe,
        count: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        let limit = count as u32;
        let window = pm_window(timeframe);
        let url = format!(
            "{DATA_BASE}/v2/prices-history?tokenId={}&interval={}&bucketSeconds={}",
            symbol.as_str(),
            window.token,
            window.fidelity * 60
        );
        let body = self
            .http
            .fetch(DataSource::Polymarket, &Request::get(&url))?;
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| ProviderError::malformed(DataSource::Polymarket, error))?;

        let mut points: Vec<(i64, f64)> = value
            .get("data")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|point| {
                let t = point.get("timestamp").and_then(Value::as_f64)?;
                let p = point.get("price").and_then(Value::as_f64)?;
                Some(((t * 1_000.0) as i64, p))
            })
            .collect();
        points.sort_by_key(|(t, _)| *t);
        // A window can reach back past the line (`max` is the whole history).
        let since = self.clock.now_ms() - window.span_ms;
        points.retain(|(t, _)| *t >= since);

        let candles: Vec<Kline> = points
            .into_iter()
            .map(|(t, p)| Kline {
                open_time: t,
                close_time: t,
                open: p,
                high: p,
                low: p,
                close: p,
                volume: 0.0,
            })
            .collect();
        if candles.is_empty() {
            return Err(ProviderError::new(
                DataSource::Polymarket,
                ErrorKind::NoData,
            ));
        }

        let thinned = downsample(&candles, limit as usize);
        Ok(match self.fetch_current_ask(symbol.as_str()) {
            Some(price) => replace_last_price(thinned, price, self.clock.now_ms()),
            None => thinned,
        })
    }
}

impl Polymarket {
    /// The executable YES ask, matching the market page's headline.
    fn fetch_current_ask(&self, token_id: &str) -> Option<f64> {
        let url = format!("{CLOB_BASE}/price?token_id={token_id}&side=SELL");
        let body = self
            .http
            .fetch(DataSource::Polymarket, &Request::get(&url))
            .ok()?;
        let value: Value = serde_json::from_str(&body).ok()?;
        probability(&value["price"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http::{self, Retry};
    use crate::venue::candles::NewestCandles;
    use degenview_market_core::{Timeframe, VenueSymbol};

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Polymarket, text)
    }

    fn venue(rig: &Rig) -> Polymarket {
        Polymarket::new(&rig.context())
    }

    #[test]
    fn a_line_keeps_the_points_inside_its_span_and_ends_on_the_executable_ask() {
        let rig = Rig::new();
        let now = Rig::NOON / 1_000;
        let window = pm_window(Timeframe::HOUR_1);
        let before_the_span = now - window.span_ms / 1_000 - 3_600;
        rig.http.on(
            "/prices-history?",
            &format!(
                r#"{{"data":[{{"timestamp":{before_the_span},"price":0.10,"resolution_seconds":3600}},{{"timestamp":{},"price":0.50,"resolution_seconds":3600}},{{"timestamp":{},"price":0.55,"resolution_seconds":0}}]}}"#,
                now - 1_200,
                now - 600
            ),
        );
        rig.http.on("/price?token_id=123", r#"{"price":"0.61"}"#);
        let candles = venue(&rig)
            .fetch_newest(&symbol("123"), Timeframe::HOUR_1, 100)
            .expect("a line");
        let sent = rig.http.sent();
        assert_eq!(
            sent.iter()
                .map(|sent| sent.url.as_str())
                .collect::<Vec<_>>(),
            [
                format!(
                    "https://data-api.polymarket.com/v2/prices-history?tokenId=123&interval={}&bucketSeconds={}",
                    window.token,
                    window.fidelity * 60
                ),
                "https://clob.polymarket.com/price?token_id=123&side=SELL".to_owned(),
            ]
        );
        assert!(sent.iter().all(|sent| sent.retry == Retry::Transient));
        let closes: Vec<f64> = candles.iter().map(|candle| candle.close).collect();
        assert_eq!(closes, [0.50, 0.61]);
    }

    #[test]
    fn a_market_with_no_history_is_no_data_and_a_failure_is_its_kind() {
        let rig = Rig::new();
        rig.http.on("/prices-history?", r#"{"data":[]}"#);
        assert_eq!(
            venue(&rig)
                .fetch_newest(&symbol("123"), Timeframe::HOUR_1, 100)
                .unwrap_err()
                .kind,
            ErrorKind::NoData
        );
        let rig = Rig::new();
        rig.http.fail("/prices-history?", http::Error::Status(429));
        assert_eq!(
            venue(&rig)
                .fetch_newest(&symbol("123"), Timeframe::HOUR_1, 100)
                .unwrap_err()
                .kind,
            ErrorKind::RateLimited
        );
    }

    #[test]
    fn the_retired_clob_history_endpoint_is_not_called() {
        let rig = Rig::new();
        rig.http.on(
            "/v2/prices-history?",
            &format!(
                r#"{{"data":[{{"timestamp":{},"price":0.5,"resolution_seconds":3600}}]}}"#,
                Rig::NOON / 1_000 - 600
            ),
        );
        rig.http.fail(
            "clob.polymarket.com/prices-history",
            http::Error::Status(410),
        );
        venue(&rig)
            .fetch_newest(&symbol("123"), Timeframe::HOUR_1, 100)
            .expect("a line");
        assert!(
            rig.http
                .urls()
                .iter()
                .all(|url| !url.contains("clob.polymarket.com/prices-history"))
        );
    }

    fn window_of(timeframe: &str) -> (&'static str, i64) {
        let window = pm_window(Timeframe::parse(timeframe).unwrap());
        (window.token, window.fidelity)
    }

    #[test]
    fn the_window_holds_the_span_and_the_fidelity_is_the_timeframe() {
        assert_eq!(window_of("1h"), ("1m", 60), "a month of hourly points");
        assert_eq!(window_of("3h"), ("1m", 180));
        assert_eq!(window_of("12h"), ("1m", 720));
        assert_eq!(window_of("1d"), ("max", 1_440));
        // The endpoint takes no point further apart than a day.
        assert_eq!(window_of("2d"), ("max", 1_440));
        assert_eq!(window_of("1w"), ("max", 1_440));
        assert_eq!(window_of("1Y"), ("max", 1_440));
    }

    #[test]
    fn a_short_timeframe_reaches_back_hours_or_days_at_its_own_fidelity() {
        assert_eq!(window_of("1m"), ("1d", 1));
        assert_eq!(window_of("5m"), ("1w", 5));
        // The month window allows no finer than ten minutes: a 15-minute line fits it.
        assert_eq!(window_of("15m"), ("1m", 15));
    }

    #[test]
    fn a_fidelity_the_long_window_forbids_gets_a_shorter_line() {
        // Two-minute points are not allowed over a week, so the line stops at a day.
        let window = pm_window(Timeframe::parse("2m").unwrap());
        assert_eq!((window.token, window.fidelity), ("1d", 2));
        assert_eq!(window.span_ms, 86_400_000);
    }

    #[test]
    fn every_timeframe_asks_a_fidelity_the_endpoint_takes() {
        for timeframe in Timeframe::PRESETS {
            let window = pm_window(timeframe);
            let floor = WINDOWS
                .iter()
                .find(|(token, ..)| *token == window.token)
                .map(|(_, _, floor)| *floor);
            // Outside 60 to 86,400 seconds the endpoint answers 400, and finer than the
            // window's floor it has no points.
            assert!(
                floor.is_some_and(|floor| (floor..=1_440).contains(&window.fidelity)),
                "{timeframe}: {}",
                window.fidelity
            );
            assert!(window.span_ms > 0);
        }
    }
}
