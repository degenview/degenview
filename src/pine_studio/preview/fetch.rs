//! The candles: when to fetch and refresh them, taking a fetch's answer, and switching the
//! market or timeframe.

use super::{
    CANDLE_LIMIT, MARKET_KEY, PreviewMarket, PreviewState, RECENTS_KEY, RECENTS_LIMIT,
    TIMEFRAME_KEY,
};
use crate::service::work_queue;
use crate::service::{self};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::market::history;
use degenview_market_core::{Kline, Timeframe};
use eframe::egui;
use std::time::Instant;

impl PreviewState {
    pub(super) fn want_fetch(&self) -> bool {
        let key = (self.market.clone(), self.timeframe);
        self.fetched_for.as_ref() != Some(&key) && self.inbox.is_none()
    }

    pub(super) fn fetch(&mut self, ctx: &egui::Context) {
        self.card
            .set_market(self.market.source, &self.market.ticker, self.timeframe);
        self.note_restated();
        // Unit tests draw the pane headlessly and must not touch the network.
        if cfg!(test) {
            self.fetched_for = Some((self.market.clone(), self.timeframe));
            return;
        }
        let market = self.market.clone();
        let timeframe = self.timeframe;
        let ticker = market.ticker.clone();
        // All that is held where any of it may have been rewritten.
        let count = history::refresh_count(
            market.source,
            &market.ticker,
            self.candles.len(),
            CANDLE_LIMIT,
        );
        self.inbox = Some(work_queue::start_for_market(
            market.source,
            &ticker,
            Some(ctx.into()),
            move || service::fetch_klines(market.source, &market.ticker, timeframe, count),
        ));
        self.loading = true;
        self.last_fetch = Some(Instant::now());
        self.fetched_for = Some((self.market.clone(), self.timeframe));
    }

    pub(super) fn receive_candles(&mut self) {
        let Some(fetch) = &mut self.inbox else {
            return;
        };
        let source = self.market.source;
        let Some(result) = fetch.poll_or(|| Err(ProviderError::interrupted(source))) else {
            return;
        };
        self.inbox = None;
        self.loading = false;
        match result {
            Ok(candles) => {
                self.take_newest(candles);
                self.error = None;
            }
            Err(error) => {
                // A series of the user's own that was cleared has nothing left to show.
                if source.restates_history(&self.market.ticker) && error.kind == ErrorKind::NoData {
                    self.set_candles(Vec::new());
                    self.forget_older();
                }
                self.error = Some(error);
            }
        }
    }

    /// Remembers, before a fetch is asked, how often the market's history had been rewritten.
    pub(super) fn note_restated(&mut self) {
        if self.market.source.restates_history(&self.market.ticker) {
            self.asked_restated = crate::service::custom::changes::version_of(
                self.market.source,
                &self.market.ticker,
            )
            .restated;
        }
    }

    /// Takes a fetch of the newest candles. A range that keeps history adds it to what is held;
    /// the shortest one is the fetch itself.
    pub(super) fn take_newest(&mut self, fresh: Vec<Kline>) {
        let rewritten = self.asked_restated != self.candles_restated;
        self.candles_restated = self.asked_restated;
        if !self.range.keeps_history() {
            self.set_candles(fresh);
            return;
        }
        let refreshed = history::refreshed(self.market.source, &self.candles, fresh, rewritten);
        let mut candles = refreshed.candles;
        // New candles add to the range's history, so a run goes on rather than starting over.
        if history::bound(&mut candles, self.range.bars()) || refreshed.restarted || rewritten {
            self.forget_older();
        }
        self.set_candles(candles);
    }

    pub(super) fn select_market(&mut self, market: PreviewMarket) {
        if market != self.market {
            self.forget_candles();
            self.market = market.clone();
        }
        self.recents.retain(|m| m != &market);
        self.recents.insert(0, market);
        self.recents.truncate(RECENTS_LIMIT);
        self.save(MARKET_KEY, &self.market);
        self.save(RECENTS_KEY, &self.recents);
    }

    pub(in crate::pine_studio) fn select_timeframe(&mut self, timeframe: Timeframe) {
        if timeframe != self.timeframe {
            self.forget_candles();
            self.timeframe = timeframe;
            self.save(TIMEFRAME_KEY, &timeframe);
        }
    }

    /// Drops the candles of the market or timeframe being left, with the fetch still on its way
    /// for it: its answer would be taken for the new one's.
    fn forget_candles(&mut self) {
        self.set_candles(Vec::new());
        self.forget_older();
        self.show_newest_bars();
        self.inbox = None;
        self.loading = false;
        self.fetched_for = None;
        self.error = None;
    }

    /// Back to the newest bars with the price axis on autoscale, as the workspace does when a
    /// chart's market or timeframe changes. A price range placed by dragging is in the old
    /// market's prices and would leave the new one off screen. The candle count and price zoom
    /// are the person's saved choices, so they stay.
    fn show_newest_bars(&mut self) {
        let (candles, zoom) = (self.card.visible_candles(), self.card.y_zoom());
        self.card.reset_view();
        self.card.set_visible_candles(candles);
        self.card.set_y_zoom(zoom);
    }

    /// The last close and the change across the candles on screen. The warm-up candles off the
    /// left edge are not counted: they would report a move nobody can see.
    pub(super) fn price_line(&self) -> Option<(String, f64)> {
        let last = self.candles.last()?;
        let change = self.card.visible_change(&self.candles)?;
        Some((self.card.price_format().format(last.close), change))
    }
}
