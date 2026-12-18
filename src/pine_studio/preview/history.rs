//! How much history the script is run over, and paging it in behind the newest candles. The rules
//! of when to ask and how pages merge are the chart tabs' (`market::history`).

use super::{CANDLE_LIMIT, PreviewState, RANGE_KEY};
use crate::host::pine::chart::magnifier::MagnifierNote;
use crate::i18n::tr;
use crate::service;
use crate::service::work_queue::{self, Pending};
use degenview_market::error::ProviderError;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::history::{
    self, FULL_CANDLES, OlderHistory, PAGE, SCRIPT_DEPTH,
};
use degenview_market_core::{Kline, VenueSymbol};
use degenview_pine::compiler::program::VisualOutput;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::time::Instant;

/// The older candles collected before they are put in front of the chart's: several pages, so that
/// a long backtest does not run the script once for each.
const CHUNK: usize = 5 * PAGE;

/// The most requests collected before then. A source that folds many of its candles into one
/// brings a few bars a request, and the chart should not wait minutes for the first of them.
const STRETCH_PAGES: usize = 10;

/// A stretch of older candles being collected. Each page is a job of its own, so the provider's
/// workers serve others between pages, and dropping the stretch ends the paging.
#[derive(Default)]
pub(super) struct Backfill {
    /// Collected so far, oldest first.
    older: Vec<Kline>,
    wanted: usize,
    pages: usize,
    /// The feed revision of the candles the stretch goes in front of.
    pub(super) feed: u64,
    /// The page on its way.
    inbox: Option<Pending<Result<Vec<Kline>, ProviderError>>>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(in crate::pine_studio) enum BacktestRange {
    /// The newest candles of each fetch and no more, moving on as the market does.
    #[default]
    Recent,
    Medium,
    Long,
    Maximum,
}

impl BacktestRange {
    pub const ALL: [Self; 4] = [Self::Recent, Self::Medium, Self::Long, Self::Maximum];

    pub fn bars(self) -> usize {
        match self {
            Self::Recent => CANDLE_LIMIT as usize,
            Self::Medium => SCRIPT_DEPTH,
            Self::Long => 20_000,
            Self::Maximum => FULL_CANDLES,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => tr!("500 bars"),
            Self::Medium => tr!("5,000 bars"),
            Self::Long => tr!("20,000 bars"),
            Self::Maximum => tr!("99,000 bars"),
        }
    }

    /// Whether older candles are loaded behind the fetched ones and kept.
    pub(super) fn keeps_history(self) -> bool {
        self != Self::Recent
    }
}

/// What the script is running over: the report says it, since a source may hold less than was
/// asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Coverage {
    pub bars: usize,
    /// When the first and the last bar opened.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Older bars are on their way.
    pub loading: bool,
    /// What a strategy's orders filled along inside the bars, when it has a bar magnifier.
    pub magnifier: Option<MagnifierNote>,
}

impl Coverage {
    /// The bars behind a strategy's figures: those of `bars` the run that made `output` got
    /// through. `None` when the output is not a strategy's or covers no bar.
    pub(crate) fn of(output: &VisualOutput, bars: &[Kline], loading: bool) -> Option<Self> {
        let ran = output.strategy.as_ref()?.equity.len();
        let bars = &bars[..ran.min(bars.len())];
        Some(Self {
            bars: bars.len(),
            from_ms: bars.first()?.open_time,
            to_ms: bars.last()?.open_time,
            loading,
            magnifier: None,
        })
    }

    /// The same bars, said to have been run with the bar magnifier `note` tells of.
    pub(crate) fn with_magnifier(self, note: Option<MagnifierNote>) -> Self {
        Self {
            magnifier: note,
            ..self
        }
    }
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
        let shorter = range.bars() < self.range.bars();
        self.range = range;
        self.save(RANGE_KEY, &range);
        if !shorter {
            return;
        }
        // What was on its way was wanted for the longer range.
        self.forget_older();
        if self.candles.len() > range.bars() {
            let candles = std::mem::take(&mut self.candles);
            self.set_history(candles);
        }
    }

    /// The market's grid where the preview's bars are days or longer: they are named by their
    /// trading date, whatever the script does.
    pub(in crate::pine_studio) fn daily_grid(&self) -> Option<Grid> {
        (!self.timeframe.is_intraday()).then(|| {
            self.market
                .source
                .session_grid(&self.market.ticker, self.card.session())
        })
    }

    /// The bars behind the strategy figures on screen: those of the run that made them, which is
    /// not always over the candles now held.
    pub(in crate::pine_studio) fn coverage(&self) -> Option<Coverage> {
        let (output, bars) = self.card.pine_computed()?;
        Coverage::of(output, bars, self.backfill.is_some())
    }

    /// The page of older candles to ask for now, if one is: the open time it ends before, and how
    /// many. A new stretch is begun when the range is not held.
    pub(super) fn next_page(&mut self, now: Instant) -> Option<(i64, usize)> {
        let oldest = history::page_end(&self.candles)?;
        if !self.range.keeps_history() {
            return None;
        }
        let feed = self.market.source.feed_revision(&self.market.ticker);
        if self.candles_feed.is_some_and(|held| held != feed) {
            return None;
        }
        if self.backfill.is_none() {
            let held = self.candles.len();
            let missing = self.range.bars().saturating_sub(held);
            let supported = service::pages_back(self.market.source, self.timeframe);
            if !self.older.should_request(supported, missing > 0, held, now) {
                return None;
            }
            self.older.started();
            self.backfill = Some(Backfill {
                wanted: missing.min(CHUNK),
                feed,
                ..Backfill::default()
            });
        }
        let stretch = self.backfill.as_ref()?;
        if stretch.inbox.is_some() {
            return None;
        }
        let end = history::page_end(&stretch.older).unwrap_or(oldest);
        Some((
            end,
            (stretch.wanted - stretch.older.len()).min(history::page(self.market.source)),
        ))
    }

    pub(super) fn request_older(&mut self, ctx: &egui::Context) {
        // Unit tests draw the pane headlessly and must not touch the network.
        if cfg!(test) {
            return;
        }
        let Some((end, count)) = self.next_page(Instant::now()) else {
            return;
        };
        let source = self.market.source;
        let symbol = VenueSymbol::new(source, &self.market.ticker);
        let timeframe = self.timeframe;
        if let Some(stretch) = &mut self.backfill {
            stretch.inbox = Some(work_queue::start_for_older(
                source,
                &self.market.ticker,
                Some(ctx.into()),
                move || {
                    service::fetch_candles(&CandleRequest::between(
                        &symbol, timeframe, 0, end, count,
                    ))
                },
            ));
        }
    }

    pub(super) fn receive_older(&mut self) {
        let source = self.market.source;
        let Some(result) = self
            .backfill
            .as_mut()
            .and_then(|stretch| stretch.inbox.as_mut())
            .and_then(|page| page.poll_or(|| Err(ProviderError::interrupted(source))))
        else {
            return;
        };
        self.take_page(result);
    }

    /// Adds a page to the stretch, and puts the stretch in front of the chart's candles once it
    /// is long enough or can get no longer. What was collected before a failure is kept: the next
    /// request meets the failure again and waits it out.
    pub(super) fn take_page(&mut self, result: Result<Vec<Kline>, ProviderError>) {
        let Some(stretch) = &mut self.backfill else {
            return;
        };
        // A page of another feed than the candles it was to go in front of is dropped, with
        // what was collected.
        if stretch.feed != self.market.source.feed_revision(&self.market.ticker) {
            self.forget_older();
            return;
        }
        stretch.inbox = None;
        stretch.pages += 1;
        let failed = result.is_err();
        let added = result.map_or(0, |page| history::prepend(&mut stretch.older, page));
        if added > 0 && stretch.older.len() < stretch.wanted && stretch.pages < STRETCH_PAGES {
            return;
        }
        let older = self.backfill.take().map_or_else(Vec::new, |s| s.older);
        if older.is_empty() && failed {
            self.older.failed(Instant::now());
            return;
        }
        let mut candles = std::mem::take(&mut self.candles);
        let added = history::prepend(&mut candles, older);
        self.older.arrived(added);
        self.set_history(candles);
    }

    /// Takes a series of loaded history, which is never longer than the range.
    fn set_history(&mut self, mut candles: Vec<Kline>) {
        candles.drain(..candles.len().saturating_sub(self.range.bars()));
        self.set_candles(candles);
    }

    /// Drops what was learnt of the history behind the candles held, with any request for it.
    pub(super) fn forget_older(&mut self) {
        self.older = OlderHistory::default();
        self.backfill = None;
    }
}
