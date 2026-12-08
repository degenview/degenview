//! How much history the script is run over, and paging it in behind the newest candles. The rules
//! of when to ask and how pages merge are the chart tabs' (`market::history`).

use super::{PreviewState, RANGE_KEY};
use crate::i18n::tr;
use crate::service::{self, work_queue};
use degenview_market::error::ProviderError;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::market::history::{
    self, FULL_CANDLES, OlderHistory, PAGE, SCRIPT_DEPTH,
};
use degenview_market_core::{Kline, VenueSymbol};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// The older candles one request brings: several pages, so that a long backtest does not run the
/// script again for each of them.
const CHUNK: usize = 5 * PAGE;

/// How many candles the preview holds for the script to run over, where its source has them.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(in crate::pine_studio) enum BacktestRange {
    #[default]
    Standard,
    Long,
    Maximum,
}

impl BacktestRange {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Long, Self::Maximum];

    pub fn bars(self) -> usize {
        match self {
            Self::Standard => SCRIPT_DEPTH,
            Self::Long => 20_000,
            Self::Maximum => FULL_CANDLES,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => tr!("5,000 bars"),
            Self::Long => tr!("20,000 bars"),
            Self::Maximum => tr!("99,000 bars"),
        }
    }
}

/// What the script is running over: the report says it, since a source may hold less than was
/// asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::pine_studio) struct Coverage {
    pub bars: usize,
    /// When the first and the last bar opened.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Older bars are on their way.
    pub loading: bool,
}

impl PreviewState {
    #[cfg(test)]
    pub(in crate::pine_studio) fn range(&self) -> BacktestRange {
        self.range
    }

    /// Takes another range. A shorter one drops the older candles at once; a longer one is paged
    /// in by the frames that follow.
    pub(in crate::pine_studio) fn select_range(&mut self, range: BacktestRange) {
        if range == self.range {
            return;
        }
        self.range = range;
        self.save(RANGE_KEY, &range);
        let excess = self.candles.len().saturating_sub(range.bars());
        if excess > 0 {
            let mut candles = std::mem::take(&mut self.candles);
            candles.drain(..excess);
            self.set_candles(candles);
            self.forget_older();
        }
    }

    pub(in crate::pine_studio) fn coverage(&self) -> Option<Coverage> {
        let (bars, from_ms, to_ms) = self.bar_key()?;
        Some(Coverage {
            bars,
            from_ms,
            to_ms,
            loading: self.older_inbox.is_some(),
        })
    }

    /// The older candles to ask for now: the open time they end before, and how many.
    pub(super) fn wanted_older(&self, now: Instant) -> Option<(i64, usize)> {
        let end = history::page_end(&self.candles)?;
        let held = self.candles.len();
        let missing = self.range.bars().saturating_sub(held);
        self.older
            .should_request(
                service::pages_back(self.market.source, self.timeframe),
                missing > 0,
                held,
                now,
            )
            .then_some((end, missing.min(CHUNK)))
    }

    pub(super) fn request_older(&mut self, ctx: &egui::Context) {
        // Unit tests draw the pane headlessly and must not touch the network.
        if cfg!(test) {
            return;
        }
        let Some((end, wanted)) = self.wanted_older(Instant::now()) else {
            return;
        };
        let source = self.market.source;
        let symbol = VenueSymbol::new(source, &self.market.ticker);
        let timeframe = self.timeframe;
        self.older.started();
        self.older_inbox = Some(work_queue::start_for(source, Some(ctx.into()), move || {
            older_candles(end, wanted, |end, count| {
                service::fetch_candles(&CandleRequest::between(&symbol, timeframe, 0, end, count))
            })
        }));
    }

    pub(super) fn receive_older(&mut self) {
        let Some(fetch) = &mut self.older_inbox else {
            return;
        };
        let source = self.market.source;
        let Some(result) = fetch.poll_or(|| Err(ProviderError::interrupted(source))) else {
            return;
        };
        self.older_inbox = None;
        self.take_older(result);
    }

    pub(super) fn take_older(&mut self, result: Result<Vec<Kline>, ProviderError>) {
        match result {
            Ok(page) => {
                let mut candles = std::mem::take(&mut self.candles);
                let added = history::prepend(&mut candles, page);
                self.older.arrived(added);
                self.set_candles(candles);
            }
            Err(_) => self.older.failed(Instant::now()),
        }
    }

    /// Drops what was learnt of the history behind the candles held, with any request for it.
    pub(super) fn forget_older(&mut self) {
        self.older = OlderHistory::default();
        self.older_inbox = None;
    }
}

/// Up to `wanted` candles before `end`, oldest first, a page at a time until the source has no
/// more. What was loaded before a failure is kept: the next request meets the failure again and
/// waits it out.
fn older_candles(
    end: i64,
    wanted: usize,
    mut page: impl FnMut(i64, usize) -> Result<Vec<Kline>, ProviderError>,
) -> Result<Vec<Kline>, ProviderError> {
    let mut older = Vec::new();
    while older.len() < wanted {
        let before = history::page_end(&older).unwrap_or(end);
        match page(before, (wanted - older.len()).min(PAGE)) {
            Ok(candles) => {
                if history::prepend(&mut older, candles) == 0 {
                    break;
                }
            }
            Err(error) if older.is_empty() => return Err(error),
            Err(_) => break,
        }
    }
    Ok(older)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

    fn candle(open_time: i64) -> Kline {
        Kline {
            open_time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
            close_time: open_time + 1,
        }
    }

    /// A source holding the candles opening at `first..end`.
    fn holding(first: i64) -> impl FnMut(i64, usize) -> Result<Vec<Kline>, ProviderError> {
        move |end, count| {
            let from = (end - count as i64).max(first);
            Ok((from..end).map(candle).collect())
        }
    }

    fn times(candles: &[Kline]) -> (usize, i64, i64) {
        (
            candles.len(),
            candles.first().map_or(0, |c| c.open_time),
            candles.last().map_or(0, |c| c.open_time),
        )
    }

    #[test]
    fn a_chunk_is_paged_until_it_holds_what_was_wanted() {
        let mut asked = Vec::new();
        let mut source = holding(0);
        let older = older_candles(10_000, 2_500, |end, count| {
            asked.push((end, count));
            source(end, count)
        })
        .unwrap();
        assert_eq!(asked, [(10_000, 1_000), (9_000, 1_000), (8_000, 500)]);
        assert_eq!(times(&older), (2_500, 7_500, 9_999));
    }

    #[test]
    fn a_chunk_stops_where_the_source_has_nothing_older() {
        let older = older_candles(10_000, 5_000, holding(8_800)).unwrap();
        assert_eq!(times(&older), (1_200, 8_800, 9_999));
        assert!(
            older_candles(8_800, 5_000, holding(8_800))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn what_arrived_before_a_failure_is_kept() {
        let failure = || ProviderError::interrupted(DataSource::Binance);
        let mut pages = 0;
        let mut source = holding(0);
        let older = older_candles(10_000, 5_000, |end, count| {
            pages += 1;
            if pages > 2 {
                return Err(failure());
            }
            source(end, count)
        })
        .unwrap();
        assert_eq!(times(&older), (2_000, 8_000, 9_999));
        assert!(older_candles(10_000, 5_000, |_, _| Err(failure())).is_err());
    }
}
