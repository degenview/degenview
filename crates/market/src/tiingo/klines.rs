//! Tiingo charts, drawn from the archive. A chart of any length is folded from the pair's kept half
//! hours on the forex trading day (`Grid::Forex`): the 4h candles open at 17:00 New York and every
//! four hours after, the days, weeks and months roll over at 17:00 New York. A chart first brings
//! the pair up to date and, for a page older than what is kept, downloads the windows it needs
//! (`history`); a download that fails (the hour's requests are spent, the network is down) still
//! draws what is kept. A glance (`KeptCandles`) draws what is kept and downloads nothing.

use super::Tiingo;
use super::history::{CHART_GAP, HISTORY_START_MS, series};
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
                    .bring_up_to_date(&token, &series, CHART_GAP)
                    .and_then(|()| match request.span {
                        Span::Between { .. } => {
                            history.reach_back(&token, &series, end_ms, wanted, |held, from| {
                                if start_ms > HISTORY_START_MS {
                                    // A range that names its start is wanted back to there.
                                    from <= start_ms
                                } else {
                                    // A page older than what a chart holds: any candle will do,
                                    // the chart asks again when it gets near the next.
                                    !plan.shape_since(held, wanted, from, limit).is_empty()
                                }
                            })
                        }
                        Span::Latest(_) => Ok(()),
                    })
            }
        };
        let candles = history.stored(&series, start_ms, end_ms, wanted)?;
        let since = history
            .coverage(&series)?
            .map_or(start_ms, |coverage| coverage.start_ms.max(start_ms));
        let candles = plan.shape_since(candles, wanted, since, limit);
        if candles.is_empty() {
            // Nothing kept to draw: why the downloads failed, else that there is nothing.
            downloaded?;
            return match request.span {
                Span::Latest(_) => Err(ProviderError::new(DataSource::Tiingo, ErrorKind::NoData)),
                Span::Between { .. } => Ok(Vec::new()),
            };
        }
        Ok(candles)
    }
}
