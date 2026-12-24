//! Bybit's history of a perpetual's open interest: everything since the contract listed, 200
//! samples a request, newest first. A linear contract's is counted in the asset, an inverse one's
//! in its dollar contracts.

use super::wire::{Category, result_of};
use super::{BASE_URL, Bybit};
use crate::error::ProviderError;
use crate::open_interest::{Sample, Samples};
use crate::url::encode_component;
use degenview_market_core::Timeframe;
use degenview_market_core::exchange::Market;
use serde_json::Value;

const PAGE: usize = 200;
/// Far more than a chart asks for (60,000 samples): the loop's end if an answer never moves back.
const MAX_PAGES: usize = 300;

impl Samples for Bybit {
    fn samples(
        &self,
        perpetual: &str,
        period: Timeframe,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<Sample>, ProviderError> {
        let market = Market::Perpetual;
        let pair = perpetual.trim_end_matches(".P");
        let category = Category::of(market, pair).name();
        let pair = encode_component(pair);
        let period_name = match period.nominal_ms() / 60_000 {
            minutes @ ..60 => format!("{minutes}min"),
            minutes @ ..1_440 => format!("{}h", minutes / 60),
            minutes => format!("{}d", minutes / 1_440),
        };
        let mut end = to_ms;
        let mut samples = Vec::new();
        for _ in 0..MAX_PAGES {
            let url = format!(
                "{BASE_URL}/open-interest?category={category}&symbol={pair}&intervalTime={period_name}&startTime={from_ms}&endTime={end}&limit={PAGE}"
            );
            let page = parse(&self.get(market, &url)?)?;
            let Some(oldest) = page.iter().map(|sample| sample.time_ms).min() else {
                break;
            };
            let full = page.len() >= PAGE;
            samples.extend(page);
            if !full || oldest <= from_ms || oldest > end {
                break;
            }
            end = oldest - 1;
        }
        samples.sort_by_key(|sample| sample.time_ms);
        samples.dedup_by_key(|sample| sample.time_ms);
        Ok(samples)
    }
}

fn parse(body: &str) -> Result<Vec<Sample>, ProviderError> {
    let malformed =
        |detail: &str| ProviderError::malformed(super::wire::listing(Market::Perpetual), detail);
    let result = result_of(Market::Perpetual, body)?;
    result
        .get("list")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected an open interest list"))?
        .iter()
        .map(|row| {
            Some(Sample {
                time_ms: row.get("timestamp")?.as_str()?.parse().ok()?,
                value: row.get("openInterest")?.as_str()?.parse().ok()?,
            })
        })
        .collect::<Option<_>>()
        .ok_or_else(|| malformed("invalid open interest row"))
}
