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

/// How long a range of days whose fetch failed is not asked for again.
const RETRY_PAUSE_MS: i64 = 60_000;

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
        let fetches = self.needs_fetch(state, from, to, requested, btc);
        if fetches
            && let Err(error) = self.fetch_historical_fiat(state, requested - 7 * DAY_MS, requested)
        {
            // Offline, an older day of the week may still answer.
            return self
                .cached_historical(state, from, to, requested, btc)
                .ok_or(error);
        }
        match self.cached_historical(state, from, to, requested, btc) {
            Some(found) => Ok(Conversion {
                is_cached: !fetches,
                ..found
            }),
            None => Err(FxError::RateUnavailable {
                from,
                to,
                date_ms: Some(date),
            }),
        }
    }

    /// Whether the rate on `requested` has yet to be asked for: that very day has none stored, and
    /// no fetch has asked about it whose answer still stands. Until one has, an earlier day does
    /// not stand in: the week back is for weekends, holidays and currencies not quoted every day.
    pub(super) fn needs_fetch(
        &self,
        state: &State,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        requested: i64,
        btc_usd: Option<f64>,
    ) -> bool {
        let on_the_day = state
            .historical
            .rates_by_day
            .get(&day_key(requested))
            .and_then(|rates| cross_rate(from, to, rates, btc_usd));
        if on_the_day.is_some() {
            return false;
        }
        let answered = self
            .cached_historical(state, from, to, requested, btc_usd)
            .is_some();
        !self.asked_about(state, requested, answered)
    }

    /// Whether a range fetch has asked about the day starting at `day` and its answer still
    /// stands: for a day that was over when it was asked for, the rate is published (or none, on a
    /// holiday). A later day, and one the answer left without any rate to use (`answered`), is
    /// asked for again after an hour.
    fn asked_about(&self, state: &State, day: i64, answered: bool) -> bool {
        const HOUR_MS: i64 = 3_600_000;
        state
            .historical
            .asked_at_ms
            .get(&day_key(day))
            .is_some_and(|&at| {
                (answered && day <= start_of_day(at) - DAY_MS) || self.now() - at < HOUR_MS
            })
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

    /// Fetches and keeps the rates from the day `start` through the day `end`. A range that just
    /// failed fails again without a request for [`RETRY_PAUSE_MS`]: a valuation asks every few
    /// seconds, and each try takes seconds and holds up every other rate.
    pub(super) fn fetch_historical_fiat(
        &self,
        state: &mut State,
        start: i64,
        end: i64,
    ) -> Result<(), FxError> {
        let pauses = |at: i64, now: i64| (0..RETRY_PAUSE_MS).contains(&(now - at));
        if let Some((at, error)) = state.failed_ranges.get(&(start, end))
            && pauses(*at, self.now())
        {
            return Err(error.clone());
        }
        let url = format!(
            "{RATES}?base=USD&quotes={QUOTES}&from={}&to={}",
            day_key(start),
            day_key(end)
        );
        let answer = self.request(&url).and_then(|body| parse_frankfurter(&body));
        let now = self.now();
        state.failed_ranges.retain(|_, (at, _)| pauses(*at, now));
        let items = match answer {
            Ok(items) => items,
            Err(error) => {
                state
                    .failed_ranges
                    .insert((start, end), (now, error.clone()));
                return Err(error);
            }
        };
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
        let mut day = start_of_day(start);
        while day <= start_of_day(end) {
            state.historical.asked_at_ms.insert(day_key(day), now);
            day += DAY_MS;
        }
        save(&self.directory, HISTORICAL_FILE, &state.historical);
        Ok(())
    }
}
