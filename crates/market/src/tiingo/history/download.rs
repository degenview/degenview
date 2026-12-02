//! How half hours are asked for: one window of days, the days since a download ended, or the
//! window before what is kept.
//!
//! A request of half-hour bars answers at most 10,000 half hours from its start date (208 days,
//! weekends included; measured 2026-11-30), so a window of 200 days always comes whole. Tiingo also
//! quotes while the market is closed (all of Sunday UTC and the hours after Friday's close, from
//! 2026 on): those half hours are no candles of a currency pair and are not kept.

use super::retries::is_the_pairs_own;
use super::{DAY_MS, HISTORY_START_MS, History, WINDOW_DAYS};
use crate::error::ProviderError;
use crate::ports::archive::{Coverage, Series};
use degenview_market_core::calendar::iso8601;
use degenview_market_core::market::session::forex;

impl History {
    /// Downloads the half hours of `series` on the UTC days `first_day` to `last_day`, as of
    /// `now_ms`, and stores them with the span they cover. Every download goes through here, so
    /// none is made while Tiingo is paused, and one that fails for Tiingo's sake pauses it.
    pub(super) fn download(
        &self,
        token: &str,
        series: &Series,
        first_day: i64,
        last_day: i64,
        now_ms: i64,
    ) -> Result<(), ProviderError> {
        if let Some(paused) = self.retries.pause(now_ms) {
            return Err(paused);
        }
        let result = self.request(token, series, first_day, last_day, now_ms);
        if let Err(failure) = &result {
            let paused = !is_the_pairs_own(failure);
            // A pause keeps this to one line, however many ask while it lasts.
            self.note(&format!(
                "download of {} ({}) failed: {failure:?}{}",
                series.symbol,
                span(first_day, last_day),
                if paused { "; downloads paused" } else { "" },
            ));
            if paused {
                self.retries.pause_for(failure, now_ms);
            }
        }
        result
    }

    fn request(
        &self,
        token: &str,
        series: &Series,
        first_day: i64,
        last_day: i64,
        now_ms: i64,
    ) -> Result<(), ProviderError> {
        self.budget.spend_request(now_ms)?;
        let mut candles = self
            .api
            .half_hours(token, &series.symbol, first_day, last_day)?;
        // The plan counts every row that was sent, the ones not kept included.
        let rows = candles.len();
        candles.retain(|candle| forex::is_open(candle.open_time));
        let covered = Coverage {
            start_ms: first_day * DAY_MS,
            end_ms: ((last_day + 1) * DAY_MS).min(now_ms),
        };
        self.archived(self.archive.store(series, &candles, Some(covered)))?;
        self.budget.record_download(now_ms, rows)
    }

    /// Downloads `series` from where its download ended (its newest window when nothing is kept)
    /// up to today.
    pub(super) fn download_since(
        &self,
        token: &str,
        series: &Series,
        now_ms: i64,
    ) -> Result<(), ProviderError> {
        let today = now_ms.div_euclid(DAY_MS);
        let Some(coverage) = self.coverage(series)? else {
            return self.download(token, series, today - WINDOW_DAYS + 1, today, now_ms);
        };
        let mut first = coverage.end_ms.div_euclid(DAY_MS);
        while first <= today {
            let last = (first + WINDOW_DAYS - 1).min(today);
            self.download(token, series, first, last, now_ms)?;
            first = last + 1;
        }
        Ok(())
    }

    /// The window of `series` just before what `coverage` holds, back to the start of history.
    pub(super) fn download_older(
        &self,
        token: &str,
        series: &Series,
        coverage: Coverage,
    ) -> Result<(), ProviderError> {
        let last = coverage.start_ms.div_euclid(DAY_MS) - 1;
        let first = (last - WINDOW_DAYS + 1).max(HISTORY_START_MS.div_euclid(DAY_MS));
        self.download(token, series, first, last, self.clock.now_ms())
    }
}

/// `2026-05-01 to 2026-11-16`, the days `first_day` to `last_day` since the epoch.
fn span(first_day: i64, last_day: i64) -> String {
    let date = |day: i64| iso8601(day * DAY_MS)[..10].to_owned();
    format!("{} to {}", date(first_day), date(last_day))
}
