//! Binance's history of a perpetual's open interest: the last 30 days from its API, 500 samples a
//! request, and what is older from its public files, for
//! candles of an hour or longer.

use super::{Binance, MARKET_STATUSES, open_interest_files};
use crate::error::ProviderError;
use crate::open_interest::{Sample, SampleCache, Samples, paged};
use crate::ports::archive::CandleArchive;
use crate::ports::http::{Pace, Request};
use crate::url::encode_component;
use degenview_market_core::{Listing, Timeframe};
use serde_json::Value;

const URL: &str = "https://fapi.binance.com/futures/data/openInterestHist";
const CURRENT_URL: &str = "https://fapi.binance.com/fapi/v1/openInterest";
const PAGE: i64 = 500;
/// What Binance keeps. A request that starts before it is refused, so none does; the hour is the
/// margin for a clock that runs behind.
const KEPT_MS: i64 = 30 * 86_400_000 - 3_600_000;

impl Samples for Binance {
    fn archive(&self) -> &dyn CandleArchive {
        self.archive.as_ref()
    }

    fn cache(&self) -> &SampleCache {
        &self.open_interest
    }

    fn reading(&self, perpetual: &str) -> Result<Sample, ProviderError> {
        let pair = encode_component(perpetual.trim_end_matches(".P"));
        let url = format!("{CURRENT_URL}?symbol={pair}");
        let request = Request::get(&url)
            .statuses(MARKET_STATUSES)
            .paced(Pace::Binance {
                futures: true,
                weight: 1,
            });
        let body = self.http.fetch(Listing::BINANCE_PERPETUAL, &request)?;
        parse_reading(&body)
    }

    fn kept_from(&self, now_ms: i64) -> Option<i64> {
        Some(now_ms - KEPT_MS)
    }

    fn older(
        &self,
        perpetual: &str,
        period: Timeframe,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<Sample>, ProviderError> {
        // What the files are kept as is too coarse for candles under an hour, the ones made from
        // five-minute samples.
        if period == Timeframe::MINUTE_5 {
            return Ok(Vec::new());
        }
        let samples = open_interest_files::samples(self, perpetual, (from_ms, to_ms))?;
        Ok(open_interest_files::thinned(samples, period))
    }

    fn samples(
        &self,
        perpetual: &str,
        period: Timeframe,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<Sample>, ProviderError> {
        let listing = Listing::BINANCE_PERPETUAL;
        let pair = encode_component(perpetual.trim_end_matches(".P"));
        let period_name = period.interval();
        let from = from_ms.max(self.clock.now_ms() - KEPT_MS);
        let inherit = self.http.inherit();
        paged(
            listing,
            (from, to_ms),
            period.nominal_ms() * PAGE,
            inherit,
            |from, to| {
                let url = format!(
                    "{URL}?symbol={pair}&period={period_name}&limit={PAGE}&startTime={from}&endTime={to}"
                );
                let request = Request::get(&url)
                    .statuses(MARKET_STATUSES)
                    .paced(Pace::BinanceOpenInterest);
                parse(&self.http.fetch(listing, &request)?)
            },
        )
    }
}

fn parse_reading(body: &str) -> Result<Sample, ProviderError> {
    let read = || {
        let row: Value = serde_json::from_str(body).ok()?;
        Some(Sample {
            time_ms: row.get("time")?.as_i64()?,
            value: row.get("openInterest")?.as_str()?.parse().ok()?,
        })
    };
    read().ok_or_else(|| {
        ProviderError::malformed(Listing::BINANCE_PERPETUAL, "invalid open interest")
    })
}

fn parse(body: &str) -> Result<Vec<Sample>, ProviderError> {
    let malformed = |detail: &str| ProviderError::malformed(Listing::BINANCE_PERPETUAL, detail);
    let value: Value = serde_json::from_str(body).map_err(|_| malformed("not JSON"))?;
    value
        .as_array()
        .ok_or_else(|| malformed("expected an open interest array"))?
        .iter()
        .map(|row| {
            Some(Sample {
                time_ms: row.get("timestamp")?.as_i64()?,
                value: row.get("sumOpenInterest")?.as_str()?.parse().ok()?,
            })
        })
        .collect::<Option<_>>()
        .ok_or_else(|| malformed("invalid open interest row"))
}
