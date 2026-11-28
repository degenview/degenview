//! The rate on a day: the newest stored one within a week before it, fetched by range when none is.

use super::bitcoin::close_on;
use super::cache::{HISTORICAL_FILE, save};
use super::day::{DAY_MS, day_key, start_of_day};
use super::error::FxError;
use super::frankfurter::{QUOTES, RATES, parse_frankfurter};
use super::rate::{Conversion, cross_rate, is_btc_or_usd};
use super::{FxRateService, State};
use crate::model::portfolio::PortfolioCurrency;
use std::collections::HashMap;

impl FxRateService {
    pub(super) fn historical_conversion(
        &self,
        state: &mut State,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        date: i64,
    ) -> Result<Conversion, FxError> {
        let requested = start_of_day(date);
        let involves_btc = from == PortfolioCurrency::Btc || to == PortfolioCurrency::Btc;
        let btc = if involves_btc {
            let history = self.refresh_bitcoin(state, false)?;
            close_on(&history, requested)
        } else {
            None
        };
        if involves_btc
            && is_btc_or_usd(from)
            && is_btc_or_usd(to)
            && let Some(rate) = cross_rate(from, to, &HashMap::new(), btc)
        {
            return Ok(Conversion {
                rate,
                observation_ms: requested,
                is_cached: false,
            });
        }
        if let Some(found) = self.cached_historical(state, from, to, requested, btc) {
            return Ok(found);
        }
        self.fetch_historical_fiat(state, requested - 7 * DAY_MS, requested)?;
        match self.cached_historical(state, from, to, requested, btc) {
            Some(found) => Ok(Conversion {
                is_cached: false,
                ..found
            }),
            None => Err(FxError::RateUnavailable {
                from,
                to,
                date_ms: Some(date),
            }),
        }
    }

    /// The newest stored rate within a week before `requested` that covers both currencies.
    pub(super) fn cached_historical(
        &self,
        state: &State,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        requested: i64,
        btc_usd: Option<f64>,
    ) -> Option<Conversion> {
        (0..=7).find_map(|offset| {
            let candidate = requested - offset * DAY_MS;
            let rates = state.historical.rates_by_day.get(&day_key(candidate))?;
            cross_rate(from, to, rates, btc_usd).map(|rate| Conversion {
                rate,
                observation_ms: candidate,
                is_cached: true,
            })
        })
    }

    pub(super) fn fetch_historical_fiat(
        &self,
        state: &mut State,
        start: i64,
        end: i64,
    ) -> Result<(), FxError> {
        let url = format!(
            "{RATES}?base=USD&quotes={QUOTES}&from={}&to={}",
            day_key(start),
            day_key(end)
        );
        let items = parse_frankfurter(&self.request(&url)?)?;
        for (date, quote, rate) in items {
            let Some(day) = date else {
                continue;
            };
            state
                .historical
                .rates_by_day
                .entry(day)
                .or_default()
                .insert(quote, rate);
        }
        save(&self.directory, HISTORICAL_FILE, &state.historical);
        Ok(())
    }
}
