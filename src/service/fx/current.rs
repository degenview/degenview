//! The rate now: fiat from Frankfurter, refreshed daily (or at once when what is kept lacks a
//! currency asked for) and served for five days when the refresh fails; bitcoin from Binance's
//! last price, kept for a minute.

use super::cache::{CURRENT_FILE, CurrentCache, save};
use super::day::DAY_MS;
use super::error::FxError;
use super::frankfurter::{QUOTES, RATES, parse_frankfurter};
use super::rate::{Conversion, covers, cross_rate, is_btc_or_usd};
use super::{FxRateService, State};
use crate::model::portfolio::PortfolioCurrency;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::Timeframe;
use std::collections::HashMap;

const CURRENT_REFRESH_MS: i64 = DAY_MS;
const CURRENT_MAX_AGE_MS: i64 = 5 * DAY_MS;
const BTC_SPOT_FRESH_MS: i64 = 60_000;

pub(super) fn binance_btc_spot() -> Option<f64> {
    let source = crate::service::for_source(degenview_market_core::DataSource::Binance);
    let bars = source
        .candles()
        .fetch(&CandleRequest::latest(
            &degenview_market_core::VenueSymbol::new(
                degenview_market_core::DataSource::Binance,
                "BTCUSDT",
            ),
            Timeframe::HOUR_1,
            1,
        ))
        .ok()?;
    bars.last().map(|bar| bar.close)
}

impl FxRateService {
    pub(super) fn current_conversion(
        &self,
        state: &mut State,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
    ) -> Result<Conversion, FxError> {
        let now = self.now();
        if is_btc_or_usd(from)
            && is_btc_or_usd(to)
            && let Some(btc) = self.current_bitcoin_usd(state)
            && let Some(rate) = cross_rate(from, to, &HashMap::new(), Some(btc))
        {
            return Ok(Conversion {
                rate,
                observation_ms: now,
                is_cached: false,
            });
        }
        let mut is_cached = true;
        // Rates kept by a version that asked for fewer currencies are young and still no answer.
        let stale = state.current.as_ref().is_none_or(|current| {
            now - current.fetched_at > CURRENT_REFRESH_MS
                || !(covers(&current.rates, from) && covers(&current.rates, to))
        });
        if stale {
            is_cached = !self.refresh_current_fiat(state)?;
        }
        let unavailable = FxError::RateUnavailable {
            from,
            to,
            date_ms: None,
        };
        let current = state
            .current
            .clone()
            .filter(|current| now - current.fetched_at <= CURRENT_MAX_AGE_MS)
            .ok_or_else(|| unavailable.clone())?;
        let btc = (from == PortfolioCurrency::Btc || to == PortfolioCurrency::Btc)
            .then(|| self.current_bitcoin_usd(state))
            .flatten();
        let rate = cross_rate(from, to, &current.rates, btc).ok_or(unavailable)?;
        Ok(Conversion {
            rate,
            observation_ms: current.fetched_at,
            is_cached,
        })
    }

    /// True when new rates arrived; false when the fetch failed but older rates remain.
    fn refresh_current_fiat(&self, state: &mut State) -> Result<bool, FxError> {
        let url = format!("{RATES}?base=USD&quotes={QUOTES}");
        let fetched = self.request(&url).and_then(|body| parse_frankfurter(&body));
        match fetched {
            Ok(items) => {
                let next = CurrentCache {
                    fetched_at: self.now(),
                    rates: items
                        .into_iter()
                        .map(|(_, quote, rate)| (quote, rate))
                        .collect(),
                };
                save(&self.directory, CURRENT_FILE, &next);
                state.current = Some(next);
                Ok(true)
            }
            Err(_) if state.current.is_some() => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn current_bitcoin_usd(&self, state: &mut State) -> Option<f64> {
        let now = self.now();
        if let Some((fetched, value)) = state.spot
            && now - fetched < BTC_SPOT_FRESH_MS
        {
            return Some(value);
        }
        let value = (self.btc_spot)().filter(|value| *value > 0.0)?;
        state.spot = Some((now, value));
        Some(value)
    }
}
