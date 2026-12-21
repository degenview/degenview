//! The rate on a day: the newest stored one within a week before it, fetched by range when none is
//! stored or the newest was stored without a currency asked for.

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
        if let Some(found) = self.stored_historical(state, from, to, requested, btc) {
            return Ok(found);
        }
        if let Err(error) = self.fetch_historical_fiat(state, requested - 7 * DAY_MS, requested) {
            // Offline, an older day of the week may still answer.
            return self
                .cached_historical(state, from, to, requested, btc)
                .ok_or(error);
        }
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

    /// What needs no fetch: the rate of the newest day stored within a week before `requested`.
    /// `None` also when that day lacks one of the currencies (stored by a version that asked for
    /// fewer), so an older day that has it does not stand in without the newer one being asked for,
    /// and when an earlier day would stand in for one no fetch has asked about yet: the week back
    /// is for weekends and holidays, not for days after the last range fetched.
    pub(super) fn stored_historical(
        &self,
        state: &State,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        requested: i64,
        btc_usd: Option<f64>,
    ) -> Option<Conversion> {
        let (observation_ms, rates) = (0..=7).find_map(|offset| {
            let candidate = requested - offset * DAY_MS;
            let rates = state.historical.rates_by_day.get(&day_key(candidate))?;
            Some((candidate, rates))
        })?;
        if observation_ms != requested && !self.asked_about(state, requested) {
            return None;
        }
        cross_rate(from, to, rates, btc_usd).map(|rate| Conversion {
            rate,
            observation_ms,
            is_cached: true,
        })
    }

    /// Whether a range fetch has asked about the day starting at `day` and its answer still
    /// stands: a day that was over when it was asked for has its rate published (or none, on a
    /// holiday), and a later one is asked for again after an hour.
    fn asked_about(&self, state: &State, day: i64) -> bool {
        const HOUR_MS: i64 = 3_600_000;
        let cache = &state.historical;
        cache.asked_through_ms.is_some_and(|through| day <= through)
            && (day <= start_of_day(cache.asked_at_ms) - DAY_MS
                || self.now() - cache.asked_at_ms < HOUR_MS)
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
        let through = start_of_day(end);
        let cache = &mut state.historical;
        if cache.asked_through_ms.is_none_or(|known| through >= known) {
            cache.asked_through_ms = Some(through);
            cache.asked_at_ms = self.now();
        }
        save(&self.directory, HISTORICAL_FILE, &state.historical);
        Ok(())
    }
}
