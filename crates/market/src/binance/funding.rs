//! Binance perpetual funding rates: the payments a long and a short exchange every few hours.

use super::Binance;
use crate::error::ProviderError;
use crate::url::encode_component;
use degenview_market_core::{FundingRate, Listing};
use serde_json::Value;

const ENDPOINT: &str = "https://fapi.binance.com/fapi/v1/fundingRate";
/// The most rows one request returns.
const PAGE: usize = 1_000;
/// Binance names no weight for it (it has a limit of its own, 500 requests in five minutes).
const WEIGHT: u16 = 1;

impl Binance {
    /// The funding payments of the perpetual `pair_symbol` (`BTCUSDT`, without the `.P`) with a
    /// time in `[start_ms, end_ms]`, oldest first. Pages of 1000 are asked for by `startTime`;
    /// a failed page fails the whole call.
    pub fn funding_rates(
        &self,
        pair_symbol: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<FundingRate>, ProviderError> {
        let listing = Listing::BINANCE_PERPETUAL;
        let pair = encode_component(pair_symbol);
        let mut rates: Vec<FundingRate> = Vec::new();
        let mut from = start_ms;
        while from <= end_ms {
            let url =
                format!("{ENDPOINT}?symbol={pair}&startTime={from}&endTime={end_ms}&limit={PAGE}");
            let page = parse_rates(listing, &self.get(listing, &url, WEIGHT)?)?;
            let count = page.len();
            let Some(last) = page.iter().map(|rate| rate.time_ms).max() else {
                break;
            };
            rates.extend(page);
            if count < PAGE || last < from {
                break;
            }
            from = last + 1;
        }
        rates.sort_by_key(|rate| rate.time_ms);
        rates.dedup_by_key(|rate| rate.time_ms);
        Ok(rates)
    }
}

fn parse_rates(listing: Listing, body: &str) -> Result<Vec<FundingRate>, ProviderError> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(listing, error))?;
    let rows = value
        .as_array()
        .ok_or_else(|| ProviderError::malformed(listing, "expected a funding rate array"))?;
    rows.iter()
        .map(|row| {
            let number = |field: &str| row.get(field).and_then(Value::as_str)?.parse::<f64>().ok();
            let time_ms = row
                .get("fundingTime")
                .and_then(Value::as_i64)
                .ok_or_else(|| ProviderError::malformed(listing, "invalid fundingTime"))?;
            let rate = number("fundingRate")
                .filter(|rate| rate.is_finite())
                .ok_or_else(|| ProviderError::malformed(listing, "invalid fundingRate"))?;
            // An empty or zero mark is no mark.
            let mark_price = number("markPrice").filter(|mark| mark.is_finite() && *mark > 0.0);
            Ok(FundingRate {
                time_ms,
                rate,
                mark_price,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    const HOUR: i64 = 3_600_000;

    fn rows(first: i64, count: usize) -> String {
        let rows: Vec<String> = (0..count as i64)
            .map(|index| {
                format!(
                    r#"{{"symbol":"BTCUSDT","fundingTime":{},"fundingRate":"0.0001","markPrice":"100.5"}}"#,
                    first + index * HOUR
                )
            })
            .collect();
        format!("[{}]", rows.join(","))
    }

    #[test]
    fn parses_funding_rows_with_and_without_mark_price() {
        let body = r#"[
            {"symbol":"BTCUSDT","fundingTime":1000,"fundingRate":"-0.00012000","markPrice":"42000.5"},
            {"symbol":"BTCUSDT","fundingTime":2000,"fundingRate":"0.0001","markPrice":""},
            {"symbol":"BTCUSDT","fundingTime":3000,"fundingRate":"0.0002","markPrice":"0"},
            {"symbol":"BTCUSDT","fundingTime":4000,"fundingRate":"0.0003"}
        ]"#;
        let rates = parse_rates(Listing::BINANCE_PERPETUAL, body).expect("valid");
        assert_eq!(
            rates,
            vec![
                FundingRate {
                    time_ms: 1000,
                    rate: -0.00012,
                    mark_price: Some(42000.5)
                },
                FundingRate {
                    time_ms: 2000,
                    rate: 0.0001,
                    mark_price: None
                },
                FundingRate {
                    time_ms: 3000,
                    rate: 0.0002,
                    mark_price: None
                },
                FundingRate {
                    time_ms: 4000,
                    rate: 0.0003,
                    mark_price: None
                },
            ]
        );
        assert!(parse_rates(Listing::BINANCE_PERPETUAL, r#"{"code":-1}"#).is_err());
    }

    #[test]
    fn pages_until_the_end_time() {
        let rig = Rig::new();
        let first = 1_000 * HOUR;
        let second = first + 1_000 * HOUR;
        let third = second + 1_000 * HOUR;
        let end = third + 500 * HOUR;
        rig.http
            .on(&format!("startTime={first}&"), &rows(first, 1_000));
        rig.http.on(
            &format!("startTime={}&", second - HOUR + 1),
            &rows(second, 1_000),
        );
        rig.http.on(
            &format!("startTime={}&", third - HOUR + 1),
            &rows(third, 300),
        );
        let binance = Binance::new(&rig.context());
        let rates = binance.funding_rates("BTCUSDT", first, end).expect("rates");
        assert_eq!(rates.len(), 2_300);
        assert_eq!(rates[0].time_ms, first);
        assert_eq!(rates[2_299].time_ms, third + 299 * HOUR);
        assert!(
            rates
                .windows(2)
                .all(|pair| pair[0].time_ms < pair[1].time_ms)
        );
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 3, "{urls:?}");
        assert_eq!(
            urls[0],
            format!(
                "https://fapi.binance.com/fapi/v1/fundingRate?symbol=BTCUSDT&startTime={first}&endTime={end}&limit=1000"
            )
        );
    }

    #[test]
    fn a_failed_page_fails_the_call() {
        let rig = Rig::new();
        rig.http
            .fail("fundingRate", crate::ports::http::Error::Status(500));
        let binance = Binance::new(&rig.context());
        assert!(binance.funding_rates("BTCUSDT", 0, 10).is_err());
    }
}
