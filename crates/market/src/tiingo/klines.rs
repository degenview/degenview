//! Tiingo charts, drawn from the archive. A chart of any length is folded from the pair's kept half
//! hours on the forex trading day (`Grid::Forex`): the 4h candles open at 17:00 New York and every
//! four hours after, the days, weeks and months roll over at 17:00 New York. A chart first brings
//! the pair up to date and, for a page older than what is kept, downloads the windows it needs
//! (`history`); a download that fails (the hour's requests are spent, the network is down) still
//! draws what is kept. A glance (`KeptCandles`) draws what is kept and downloads nothing.

use super::Tiingo;
use super::history::{HISTORY_START_MS, series};
use crate::candles::plan;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, CandleSource, KeptCandles, Span};
use degenview_market_core::{DataSource, Kline};

/// Whether an answer may download what it lacks.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Downloads {
    Allowed,
    None,
}

impl CandleSource for Tiingo {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        self.answer(request, Downloads::Allowed)
    }
}

impl KeptCandles for Tiingo {
    fn kept_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        self.answer(request, Downloads::None)
    }
}

impl Tiingo {
    fn answer(
        &self,
        request: &CandleRequest<'_>,
        downloads: Downloads,
    ) -> Result<Vec<Kline>, ProviderError> {
        let plan = plan(DataSource::Tiingo, request.timeframe)?;
        let series = series(request.symbol.as_str());
        let history = &self.history;
        let (start_ms, end_ms, limit) = match request.span {
            Span::Latest(count) => (HISTORY_START_MS, i64::MAX, count),
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => (start_ms, end_ms, max),
        };
        let wanted = plan.base_count(limit);
        let downloaded = match downloads {
            Downloads::None => Ok(()),
            Downloads::Allowed => {
                let token = self.token()?;
                history
                    .bring_up_to_date(&token, &series)
                    .and_then(|()| match request.span {
                        Span::Between { .. } => history.reach_back(&token, &series, end_ms, wanted),
                        Span::Latest(_) => Ok(()),
                    })
            }
        };
        let candles = history.stored(&series, start_ms, end_ms, wanted)?;
        if candles.is_empty() {
            // Nothing kept to draw: why the downloads failed, else that there is nothing.
            downloaded?;
            return match request.span {
                Span::Latest(_) => Err(ProviderError::new(DataSource::Tiingo, ErrorKind::NoData)),
                Span::Between { .. } => Ok(Vec::new()),
            };
        }
        let since = history
            .coverage(&series)?
            .map_or(start_ms, |coverage| coverage.start_ms.max(start_ms));
        Ok(plan.shape_since(candles, wanted, since, limit))
    }
}
