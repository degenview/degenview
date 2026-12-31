//! Keeping the charts' candles current: fetches, and the live candle feeds, one per streamed
//! source on the workspace, folding its candles into the charts.

use crate::host::main_window_notify;
use crate::service;
use crate::service::live::LiveFeed;
use crate::service::live::trades::{self, Want, Wants};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use degenview_market_core::market;
use degenview_market_core::market::live::LiveMark;
use degenview_market_core::{DataSource, InstrumentId, Kline, Listing, Timeframe, VenueSymbol};
use eframe::egui;
use std::collections::HashMap;
use std::time::Instant;

impl ChartWorkspace {
    /// Takes the answers to what the charts have asked for, on a tab nothing draws too: an agent's
    /// or a linked tab's change of the market or timeframe loads there and then, not when the tab
    /// is next shown. It keeps nothing current: only [`Self::update_market_data`], for a tab on
    /// screen, asks again as time goes and follows the live feeds.
    pub fn take_answers(&mut self, ctx: &egui::Context) {
        self.receive_answers(ctx);
        let shared = self.shared_timeframe;
        let rebasing = self.replay.is_rebasing();
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(shared);
            // Shown first from candles kept or few, the request is only half answered; failed for the
            // moment, it is not answered at all.
            if chart.awaits_the_rest() || chart.must_ask_again() {
                chart.fetch(timeframe, ctx);
            }
            // A replay waiting to move onto the new bars may need older ones to reach its moment.
            let cut = self.replay.cut_for(chart, shared);
            if rebasing && chart.replay_wants_older(timeframe, cut) {
                chart.request_older(timeframe, cut, ctx);
            }
        }
        if rebasing {
            self.settle_replay();
            // A snapshot of the tab reads what its cards were told.
            for index in 0..self.charts.len() {
                self.apply_replay_cut(index);
            }
        }
    }

    /// Reads the finished fetches, and judges a market a linked tab asked for before anything is
    /// asked again: with a request under way its failure no longer shows.
    fn receive_answers(&mut self, ctx: &egui::Context) {
        let shared = self.shared_timeframe;
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(shared);
            chart.receive_fetch(timeframe);
            chart.receive_older(timeframe);
        }
        self.tick_link_probation(ctx);
    }

    /// Brings the charts' data up to date for a tab on screen: takes finished fetches, starts the
    /// ones due and reads the live feeds.
    pub fn update_market_data(&mut self, ctx: &egui::Context) {
        self.receive_answers(ctx);
        let shared = self.shared_timeframe;
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(shared);
            chart.mark_stale(crate::clock::now_ms());
            let cut = self.replay.cut_for(chart, shared);
            chart.request_older(timeframe, cut, ctx);
            if chart.refresh_due() {
                chart.fetch(timeframe, ctx);
            }
        }
        self.tick_overlays(ctx);
        self.update_live_feeds(ctx);
        self.update_trade_feeds(ctx);
        self.apply_trades();
        let now = Instant::now();
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(shared);
            chart.publish_series(timeframe, now);
        }
        self.publish_chart_prices();
    }

    fn update_live_feeds(&mut self, ctx: &egui::Context) {
        for listing in service::candle_stream_listings() {
            self.update_listing_feeds(listing, ctx);
        }
    }

    /// One feed per candle length the charts of `listing` are served from: the streams are of
    /// the length the source serves a timeframe from (one-minute klines for a 22-minute chart,
    /// monthly ones for a quarter), and a timeframe it cannot reach has none.
    fn update_listing_feeds(&mut self, listing: Listing, ctx: &egui::Context) {
        let wanted = self.wanted_feeds(listing);
        self.live_feeds.retain(|(of, base), _| {
            *of != listing || wanted.iter().any(|(wanted, _)| wanted == base)
        });
        for (base, symbols) in wanted {
            let key = (listing, base);
            let current = self
                .live_feeds
                .get(&key)
                .is_some_and(|feed| feed.signature().0 == symbols);
            if !current {
                // The new feed is asked for before the old one is dropped: the markets they
                // share keep their sockets, so they see no gap.
                let feed = service::for_source(listing.source)
                    .candle_stream()
                    .and_then(|stream| {
                        LiveFeed::connect(stream, listing, symbols, base, main_window_notify(ctx))
                    });
                match feed {
                    Some(feed) => {
                        self.live_feeds.insert(key, feed);
                    }
                    None => {
                        self.live_feeds.remove(&key);
                    }
                }
            }

            let (updates, partial, gaps) = self
                .live_feeds
                .get(&key)
                .map(|feed| (feed.inbox.drain(), feed.partial, feed.take_gaps()))
                .unwrap_or_default();
            if !gaps.is_empty() {
                let shared = self.shared_timeframe;
                for chart in &mut self.charts {
                    if chart.source == listing.source
                        && chart.venue_symbol().listing() == listing
                        && gaps.contains(&listing.source.id_key(chart.venue_symbol().as_str()))
                        && listing
                            .plan(chart.timeframe_in(shared))
                            .is_some_and(|plan| plan.base() == base)
                    {
                        chart.series_gap_since_ms = Some(crate::clock::now_ms());
                    }
                }
            }
            let now = Instant::now();
            for (symbol, kline) in updates {
                if partial {
                    self.overlay_hub.extend_live(listing, base, &symbol, &kline);
                    self.extend_live(listing, base, &symbol, &kline);
                } else {
                    self.overlay_hub
                        .apply_live(listing, base, &symbol, &kline, now);
                    self.apply_live_kline(listing, base, &symbol, kline, now);
                }
            }
        }
    }

    /// The candle lengths to stream for `listing`, each with its markets: the charts' own and
    /// the markets compared on them, once however many charts and overlays name them, and none
    /// the source lists no market for.
    fn wanted_feeds(&self, listing: Listing) -> Vec<(Timeframe, Vec<VenueSymbol>)> {
        let source = listing.source;
        let charts =
            self.charts
                .iter()
                .filter(|chart| chart.is_market() && chart.source == source && !chart.is_unlisted())
                .filter_map(|chart| {
                    let instrument = InstrumentId::new(source, chart.symbol.as_str());
                    (instrument.listing() == listing && source.streams_symbol(&instrument.symbol))
                        .then(|| {
                            (
                                chart.timeframe_in(self.shared_timeframe),
                                instrument.venue_symbol(),
                            )
                        })
                });
        let mut wanted: Vec<(Timeframe, Vec<VenueSymbol>)> = Vec::new();
        let overlays = self
            .overlay_hub
            .streamed(listing)
            .filter(|(_, symbol)| source.streams_symbol(symbol.as_str()));
        for (timeframe, symbol) in charts.chain(overlays) {
            let Some(base) = listing.plan(timeframe).map(|plan| plan.base()) else {
                continue;
            };
            let index = wanted
                .iter()
                .position(|(of, _)| *of == base)
                .unwrap_or_else(|| {
                    wanted.push((base, Vec::new()));
                    wanted.len() - 1
                });
            let symbols = &mut wanted[index].1;
            if !symbols.contains(&symbol) {
                symbols.push(symbol);
            }
        }
        wanted
    }

    /// The charts of `symbol` on the listing's source whose timeframe is served from `base`
    /// candles, whatever else they show. A chart's symbol may be spelled any way the source
    /// takes (`BTC`, `btc/usdt`): the feed names the market as the source does, so they are
    /// compared by `canonical_symbol`.
    fn streamed_charts<'a>(
        charts: &'a mut [Chart],
        shared: Timeframe,
        listing: Listing,
        base: Timeframe,
        symbol: &'a str,
    ) -> impl Iterator<Item = &'a mut Chart> {
        let source = listing.source;
        charts.iter_mut().filter(move |chart| {
            chart.source == source
                && listing
                    .plan(chart.timeframe_in(shared))
                    .is_some_and(|plan| plan.base() == base)
                && source.same_id(
                    &InstrumentId::new(source, chart.symbol.as_str()).canonical_symbol(),
                    symbol,
                )
        })
    }

    /// What a price socket saw of a bar extends the charts' forming candle. No [`LiveMark`]: the
    /// next refresh knows the candle better and replaces it.
    fn extend_live(&mut self, listing: Listing, base: Timeframe, symbol: &str, seen: &Kline) {
        let shared = self.shared_timeframe;
        for chart in Self::streamed_charts(&mut self.charts, shared, listing, base, symbol) {
            let timeframe = chart.timeframe_in(shared);
            let grid = chart.grid();
            if market::live::extend_live(grid, timeframe, &mut chart.candles, seen).is_some() {
                chart.note_live_arrival(timeframe, crate::clock::now_ms());
            }
        }
    }

    fn apply_live_kline(
        &mut self,
        listing: Listing,
        base: Timeframe,
        symbol: &str,
        kline: Kline,
        now: Instant,
    ) {
        let shared = self.shared_timeframe;
        for chart in Self::streamed_charts(&mut self.charts, shared, listing, base, symbol) {
            let timeframe = chart.timeframe_in(shared);
            if let Some(open_time) = chart.live_fold.apply(
                chart.grid(),
                timeframe,
                base,
                &mut chart.candles,
                kline.clone(),
            ) {
                chart.live = Some(LiveMark::new(open_time, now));
                chart.note_live_arrival(timeframe, crate::clock::now_ms());
            }
        }
    }

    /// Says which markets the charts want trades of: each source's shared trade socket
    /// (`service::live::trades`) carries the union of every open chart's and every watchlist's, and
    /// ends with its last reader. The focused chart is wanted before the others, as a plan that
    /// carries few symbols cuts the last first. Called on every frame the workspace is drawn, and
    /// only then: `TradeFeed::want` notes each call, and a workspace that stops calling it (a tab
    /// that is not shown) has its charts ranked after those of the tabs that are.
    fn update_trade_feeds(&mut self, ctx: &egui::Context) {
        let shared = self.shared_timeframe;
        let focused = self.resolved_focused_id();
        let mut wants: HashMap<DataSource, Wants> = HashMap::new();
        for chart in self
            .charts
            .iter()
            .filter(|chart| chart.follows_trades(shared))
        {
            let want = if Some(chart.id) == focused {
                Want::FocusedChart
            } else {
                Want::Chart
            };
            wants.entry(chart.source).or_default().push((
                want,
                InstrumentId::new(chart.source, chart.symbol.as_str()).venue_symbol(),
            ));
        }
        self.trade_feeds
            .retain(|source, _| wants.contains_key(source));
        for (source, wants) in wants {
            if !self.trade_feeds.contains_key(&source)
                && let Some(feed) = trades::feed(source, main_window_notify(ctx))
            {
                self.trade_feeds.insert(source, feed);
            }
            if let Some(feed) = self.trade_feeds.get(&source) {
                feed.want(wants);
            }
        }
    }

    /// Extends the forming candle of each chart from the trades of its market, where the bar is one
    /// the venue gives in real time. For Alpaca that is, on a Basic account, a stock's IEX bar
    /// inside its regular session (its days and extended hours are SIP, delayed there, and stay
    /// with the poll) and, on a paid one, every intraday bar but the 24 hour session's. Never
    /// options. A market whose connection broke may have missed trades, so its chart is
    /// fetched again before its candles are trusted.
    fn apply_trades(&mut self) {
        let shared = self.shared_timeframe;
        let now_ms = crate::clock::now_ms();
        for (source, feed) in &self.trade_feeds {
            let source = *source;
            let gaps = feed.take_gaps();
            if !gaps.is_empty() {
                for chart in &mut self.charts {
                    if chart.source == source
                        && chart.follows_trades(shared)
                        && gaps.contains(&source.id_key(chart.symbol.as_str()))
                    {
                        chart.series_gap_since_ms = Some(now_ms);
                    }
                }
            }
            for trade in feed.drain() {
                let Some(at_ms) = trade.quote.timestamp_ms else {
                    continue;
                };
                let price = trade.quote.price;
                if !price.is_finite() || price <= 0.0 {
                    continue;
                }
                let seen = Kline {
                    open_time: at_ms,
                    close_time: at_ms,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                    volume: 0.0,
                };
                for chart in &mut self.charts {
                    // A trade of the feed now served does not extend a candle of another.
                    if chart.source != source
                        || !chart.follows_trades(shared)
                        || chart.of_another_feed()
                        || !source.same_id(
                            &InstrumentId::new(source, chart.symbol.as_str()).canonical_symbol(),
                            &trade.product_id,
                        )
                    {
                        continue;
                    }
                    // A trade older than the newest drawn would roll the candle back, and so would
                    // one the fetch now out was begun after: its answer holds the trade. A trade
                    // of the same millisecond as the last is another trade (IEX stamps are cut
                    // to the millisecond, and each trade is handed over once), so it counts.
                    if chart.last_trade_ms.is_some_and(|drawn| at_ms < drawn)
                        || at_ms <= chart.fetch_began_ms
                    {
                        continue;
                    }
                    chart.last_trade_ms = Some(at_ms);
                    let timeframe = chart.timeframe_in(shared);
                    if market::live::extend_live(chart.grid(), timeframe, &mut chart.candles, &seen)
                        .is_some()
                    {
                        chart.note_arrival(timeframe, now_ms);
                    }
                }
            }
        }
    }
}

impl Chart {
    /// Whether this chart takes its forming candle from its market's trades on a shared socket: a
    /// stock whose bar is real time at its length (never an option, whose own quotes carry the
    /// delay, nor a crypto source, which has a socket or poll of its own), on a source that has
    /// such a socket and no candle stream to prefer.
    fn follows_trades(&self, shared: Timeframe) -> bool {
        if !self.is_market() || self.is_unlisted() || !self.source.is_stock(&self.symbol) {
            return false;
        }
        let timeframe = self.timeframe_in(shared);
        timeframe.is_intraday()
            && self
                .source
                .bars_are_real_time(&self.symbol, timeframe, self.shown_session)
            && !service::streams_candles(
                InstrumentId::new(self.source, self.symbol.as_str()).listing(),
            )
            && service::streams_trades(self.source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ReplayCommand, ReplayStart};
    use crate::service::metatrader::Opening;
    use crate::workspace::chart::{Chart, Fetched};
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market::error::{ErrorKind, ProviderError};
    use degenview_market::venue::streams::StreamTick;
    use degenview_market_core::market::quote::SourceQuote;
    use std::time::Duration;

    /// A chart whose request has been answered with `answer`, which nothing has read yet.
    fn answered(answer: Result<Fetched, ProviderError>) -> ChartWorkspace {
        let mut workspace = empty_workspace(1);
        // A source without a live stream or older pages. What a test makes it ask for again is only
        // queued: no test waits for an answer.
        let mut chart = Chart::blank(1, "pair", DataSource::DexScreener);
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(answer).expect("send");
        chart.inbox = Some(receiver);
        chart.loading = true;
        workspace.charts.push(chart);
        workspace
    }

    fn fetched(opening: Option<Opening>) -> Fetched {
        Fetched {
            candles: vec![candle(0, 5.0)],
            bars: Vec::new(),
            series: Vec::new(),
            opening,
            borrowed: false,
            provided_ms: crate::clock::now_ms(),
        }
    }

    /// A tab that is not on screen is never drawn; what it asked for must arrive all the same.
    #[test]
    fn a_chart_that_is_never_drawn_takes_its_answer_and_asks_for_no_more() {
        let ctx = egui::Context::default();
        let mut workspace = answered(Ok(fetched(None)));
        workspace.take_answers(&ctx);
        assert_eq!(workspace.charts[0].candles.len(), 1);
        assert!(!workspace.charts[0].loading);

        // Due for a refresh, which only a chart on screen is worth. (A machine started a moment ago
        // has no such time to go back to.)
        if let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(3_600)) {
            workspace.charts[0].last_fetch = long_ago;
            assert!(workspace.charts[0].refresh_due());
        }
        workspace.take_answers(&ctx);
        assert!(workspace.charts[0].inbox.is_none());

        let mut workspace = answered(Err(ProviderError::refused(DataSource::DexScreener, "No")));
        workspace.take_answers(&ctx);
        assert!(!workspace.charts[0].loading);
        assert!(workspace.charts[0].error.is_some());
        workspace.take_answers(&ctx);
        assert!(
            workspace.charts[0].inbox.is_none(),
            "a refusal is an answer"
        );
    }

    #[test]
    fn a_chart_that_is_never_drawn_asks_again_after_a_failure_that_passes() {
        let ctx = egui::Context::default();
        let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(3_600)) else {
            return;
        };
        // A terminal still downloading or not started yet passes as a busy provider does.
        for kind in [
            ErrorKind::RateLimited,
            ErrorKind::Downloading,
            ErrorKind::TerminalClosed,
        ] {
            let mut workspace = answered(Err(ProviderError::new(DataSource::DexScreener, kind)));
            workspace.charts[0].last_fetch = Instant::now();
            workspace.take_answers(&ctx);
            assert!(workspace.charts[0].error.is_some());
            assert!(workspace.charts[0].inbox.is_none(), "not at once");

            workspace.charts[0].last_fetch = long_ago;
            workspace.take_answers(&ctx);
            assert!(workspace.charts[0].inbox.is_some());

            // With its candles here, a failed refresh is left to a chart on screen.
            let chart = &mut workspace.charts[0];
            chart.inbox = None;
            chart.candles = vec![candle(0, 5.0)];
            chart.last_fetch = long_ago;
            workspace.take_answers(&ctx);
            assert!(workspace.charts[0].inbox.is_none());
        }
    }

    const HOUR: i64 = 3_600_000;

    /// A tab nothing draws, in a replay on the third of ten days, then moved to hourly candles
    /// whose first answer is `hours`.
    fn replaying_then_hourly(source: DataSource, hours: std::ops::Range<i64>) -> ChartWorkspace {
        let ctx = egui::Context::default();
        let mut workspace = answered(Ok(fetched(None)));
        workspace.take_answers(&ctx);
        let chart = &mut workspace.charts[0];
        chart.source = source;
        chart.candles = (0..10).map(|day| candle(day * 24 * HOUR, 5.0)).collect();
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(1),
                at: ReplayStart::At(2 * 24 * HOUR),
            })
            .expect("replay");
        assert!(workspace.set_timeframe_for_mcp(Timeframe::HOUR_1, &ctx));
        assert!(workspace.replay_view().preparing);

        let (sender, receiver) = std::sync::mpsc::channel();
        let answer = Fetched {
            candles: hours.map(|hour| candle(hour * HOUR, 5.0)).collect(),
            ..fetched(None)
        };
        sender.send(Ok(answer)).expect("send");
        workspace.charts[0].inbox = Some(receiver);
        workspace.take_answers(&ctx);
        workspace
    }

    /// Otherwise an agent reads "preparing" until somebody opens the tab.
    #[test]
    fn a_replay_that_is_never_drawn_moves_onto_the_new_bars() {
        let workspace = replaying_then_hourly(DataSource::DexScreener, 0..240);
        let view = workspace.replay_view();
        assert!(!view.preparing);
        assert_eq!(
            view.current_ms,
            Some(71 * HOUR),
            "the third day's last hour"
        );
    }

    #[test]
    fn a_replay_that_is_never_drawn_asks_for_the_older_bars_it_waits_for() {
        // The newest candles only, all of them after the replay's moment.
        let workspace = replaying_then_hourly(DataSource::Binance, 200..240);
        assert!(workspace.replay_view().preparing);
        assert!(workspace.charts[0].older_inbox.is_some());
    }

    #[test]
    fn a_chart_that_is_never_drawn_asks_for_the_rest_of_a_half_answer() {
        let mut workspace = answered(Ok(fetched(Some(Opening::Kept))));
        workspace.take_answers(&egui::Context::default());
        let chart = &workspace.charts[0];
        assert_eq!(chart.candles.len(), 1);
        assert!(
            chart.loading && chart.inbox.is_some(),
            "the rest is asked for"
        );
    }

    #[test]
    fn every_chart_of_the_symbol_takes_the_live_bar() {
        let mut workspace = empty_workspace(1);
        for id in 1..=2 {
            let mut chart = Chart::blank(id, "BTCUSDT", DataSource::Binance);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let mut other = Chart::blank(3, "ETHUSDT", DataSource::Binance);
        other.candles = vec![candle(1, 1.0)];
        workspace.charts.push(other);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            base,
            "btcusdt",
            candle(2, 5.0),
            Instant::now(),
        );

        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 2, 1]);
        assert!(workspace.charts[0].live.is_some() && workspace.charts[1].live.is_some());
    }

    /// A 1-minute kline of the bar that holds the clock now.
    fn minute_bar_now() -> Kline {
        let now = crate::clock::now_ms();
        let open = degenview_market_core::market::bucket::bucket_start_ms(Timeframe::MINUTE_1, now);
        let mut bar = candle(open, 1.0);
        bar.close_time = open + 60_000 - 1;
        bar
    }

    /// Puts a request out for the only chart as [`Chart::fetch`] does, answered by the test.
    fn ask(workspace: &mut ChartWorkspace) -> Answers {
        let (sender, receiver) = std::sync::mpsc::channel();
        let chart = &mut workspace.charts[0];
        chart.inbox = Some(receiver);
        chart.loading = true;
        chart.last_fetch = Instant::now();
        chart.fetch_began_ms = crate::clock::now_ms();
        sender
    }

    type Answers = std::sync::mpsc::Sender<Result<Fetched, ProviderError>>;

    fn ether_chart() -> ChartWorkspace {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        workspace
            .charts
            .push(Chart::blank(1, "ETHUSDT", DataSource::Binance));
        workspace
    }

    /// The socket delivers `bar` of the chart's market.
    fn tick(workspace: &mut ChartWorkspace, bar: Kline) {
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "ETHUSDT",
            bar,
            Instant::now(),
        );
    }

    /// The candles of an answer: the bar the clock is in and those before it.
    fn history(bars: i64) -> Vec<Kline> {
        let newest = minute_bar_now().open_time;
        (0..bars)
            .rev()
            .map(|back| candle(newest - back * 60_000, 2.0))
            .collect()
    }

    /// The sockets are shared, so one that already carries the market delivers at once, while a
    /// request can wait a minute for its provider's budget.
    #[test]
    fn a_live_bar_does_not_stand_in_for_the_history_still_out() {
        let mut workspace = ether_chart();
        let ctx = egui::Context::default();
        let answers = ask(&mut workspace);
        tick(&mut workspace, minute_bar_now());
        let chart = &workspace.charts[0];
        assert!(chart.candles.is_empty());
        assert!(
            chart.awaited_for().is_some(),
            "the chart says it is loading"
        );

        // The request fails: the chart says so, and a tab nobody looks at asks again.
        let error = ProviderError::interrupted(DataSource::Binance);
        answers.send(Err(error.clone())).expect("send");
        workspace.take_answers(&ctx);
        tick(&mut workspace, minute_bar_now());
        let chart = &mut workspace.charts[0];
        assert!(chart.candles.is_empty());
        assert_eq!(chart.error, Some(error));
        if let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(120)) {
            chart.last_fetch = long_ago;
            assert!(chart.must_ask_again());
        }

        let answers = ask(&mut workspace);
        let answer = Fetched {
            candles: history(500),
            ..fetched(None)
        };
        answers.send(Ok(answer)).expect("send");
        workspace.take_answers(&ctx);
        tick(&mut workspace, minute_bar_now());
        let chart = &workspace.charts[0];
        assert!(chart.candles.len() >= 500 && chart.error.is_none());
        assert!(chart.live.is_some(), "the socket continues the history");
    }

    /// Ticks, answers of every kind, lost requests and changes of the market in 2,000 orders:
    /// the chart holds candles only once an answer brought them, and without any it is waiting,
    /// says what failed, or was told there are none.
    #[test]
    fn in_no_order_is_a_chart_left_with_the_live_bar_alone() {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        enum Told {
            Nothing,
            NoCandles,
            History,
        }
        let ctx = egui::Context::default();
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        // One workspace for all: each opens a store and starts a thread.
        let mut workspace = ether_chart();
        for _ in 0..2_000 {
            workspace.charts[0] = Chart::blank(1, "ETHUSDT", DataSource::Binance);
            let mut answers = Some(ask(&mut workspace));
            let mut told = Told::Nothing;
            let mut steps = Vec::new();
            for _ in 0..10 {
                let step = next(8);
                steps.push(step);
                match step {
                    0..=2 => tick(&mut workspace, minute_bar_now()),
                    // The market or timeframe changes, with whatever is out for the old one.
                    3 => {
                        workspace.charts[0].forget_candles();
                        answers = Some(ask(&mut workspace));
                        told = Told::Nothing;
                    }
                    _ => {
                        let sender = answers.take().unwrap_or_else(|| ask(&mut workspace));
                        let answer = match step {
                            4 => Some(Ok(history(50))),
                            5 => Some(Ok(Vec::new())),
                            6 => Some(Err(ProviderError::refused(DataSource::Binance, "down"))),
                            // The worker ended without an answer.
                            _ => None,
                        };
                        match &answer {
                            Some(Ok(candles)) if !candles.is_empty() => told = Told::History,
                            Some(Ok(_)) if told == Told::Nothing => told = Told::NoCandles,
                            _ => {}
                        }
                        if let Some(answer) = answer {
                            let answer = answer.map(|candles| Fetched {
                                candles,
                                ..fetched(None)
                            });
                            sender.send(answer).expect("send");
                        }
                        drop(sender);
                        workspace.take_answers(&ctx);
                    }
                }
                let chart = &workspace.charts[0];
                let held = chart.candles.len();
                match told {
                    Told::History => assert!(held >= 50, "{steps:?}: {held}"),
                    _ => assert_eq!(held, 0, "{steps:?}"),
                }
                assert!(
                    told != Told::Nothing || chart.awaited_for().is_some() || chart.error.is_some(),
                    "{steps:?}: neither loading nor an error"
                );
            }
        }
    }

    #[test]
    fn a_live_bar_of_a_new_timeframe_counts_down_where_old_candles_do_not() {
        let mut workspace = empty_workspace(1);
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        // The chart was fetched on 5 minutes; the workspace has moved on to 1 minute.
        chart.candles = vec![candle(1, 1.0)];
        chart.note_arrival(Timeframe::MINUTE_5, crate::clock::now_ms());
        workspace.charts.push(chart);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        let at = |workspace: &ChartWorkspace| {
            workspace.charts[0].bar_countdown(Timeframe::MINUTE_1, false, crate::clock::now_ms())
        };
        assert!(
            at(&workspace).is_none(),
            "the old candles are not a bar of it"
        );

        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            minute_bar_now(),
            Instant::now(),
        );
        assert!(at(&workspace).is_some());
    }

    #[test]
    fn a_live_bar_the_chart_drops_records_no_arrival() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.candles = vec![candle(1_000_000_000_000, 1.0)];
        workspace.charts.push(chart);
        // Older than the newest candle: dropped.
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            candle(1, 1.0),
            Instant::now(),
        );
        assert_eq!(workspace.charts[0].last_data_ms, None);
        assert_eq!(workspace.charts[0].data_timeframe, None);
    }

    /// Hyperliquid closes the connection that subscribes to a name it does not list, and one
    /// connection carries every chart.
    #[test]
    fn a_market_the_source_does_not_list_is_not_streamed() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        for (id, symbol) in [(1, "BTC"), (2, "NOPE")] {
            workspace
                .charts
                .push(Chart::blank(id, symbol, DataSource::Hyperliquid));
        }
        let listing = InstrumentId::new(DataSource::Hyperliquid, "BTC").listing();
        let names = |workspace: &ChartWorkspace| -> Vec<String> {
            workspace
                .wanted_feeds(listing)
                .into_iter()
                .flat_map(|(_, symbols)| symbols)
                .map(|symbol| symbol.as_str().to_owned())
                .collect()
        };
        assert_eq!(names(&workspace), ["BTC", "NOPE"], "not yet answered");
        workspace.charts[1].error = Some(ProviderError::new(
            DataSource::Hyperliquid,
            ErrorKind::UnknownSymbol,
        ));
        assert_eq!(names(&workspace), ["BTC"]);
    }

    #[test]
    fn a_hyperliquid_bar_reaches_only_the_name_spelled_as_listed() {
        let mut workspace = empty_workspace(1);
        for (id, symbol) in [(1, "BTC"), (2, "btc")] {
            let mut chart = Chart::blank(id, symbol, DataSource::Hyperliquid);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Hyperliquid, "BTC").listing(),
            base,
            "BTC",
            candle(2, 5.0),
            Instant::now(),
        );
        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 1]);
    }

    #[test]
    fn a_kraken_chart_takes_the_live_bar_whatever_way_its_symbol_is_spelled() {
        let mut workspace = empty_workspace(1);
        for (id, symbol) in [(1, "xbt/usd"), (2, "BTC-USD"), (3, "BTC")] {
            let mut chart = Chart::blank(id, symbol, DataSource::Kraken);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let mut other = Chart::blank(4, "ETH/USD", DataSource::Kraken);
        other.candles = vec![candle(1, 1.0)];
        workspace.charts.push(other);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Kraken, "x").listing(),
            base,
            "BTC/USD",
            candle(2, 5.0),
            Instant::now(),
        );

        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 2, 2, 1]);
    }

    #[test]
    fn an_okx_chart_takes_the_live_bar_whatever_way_its_symbol_is_spelled() {
        let mut workspace = empty_workspace(1);
        for (id, symbol) in [(1, "btc/usdt"), (2, "BTC-USDT"), (3, "BTC")] {
            let mut chart = Chart::blank(id, symbol, DataSource::Okx);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let mut other = Chart::blank(4, "ETH-USDT", DataSource::Okx);
        other.candles = vec![candle(1, 1.0)];
        workspace.charts.push(other);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Okx, "x").listing(),
            base,
            "BTC-USDT",
            candle(2, 5.0),
            Instant::now(),
        );

        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 2, 2, 1]);
    }

    #[test]
    fn a_bybit_chart_takes_the_live_bar_whatever_way_its_symbol_is_spelled() {
        let mut workspace = empty_workspace(1);
        for (id, symbol) in [(1, "btc/usdt"), (2, "BTCUSDT"), (3, "BTC")] {
            let mut chart = Chart::blank(id, symbol, DataSource::Bybit);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let mut other = Chart::blank(4, "ETHUSDT", DataSource::Bybit);
        other.candles = vec![candle(1, 1.0)];
        workspace.charts.push(other);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Bybit, "x").listing(),
            base,
            "BTCUSDT",
            candle(2, 5.0),
            Instant::now(),
        );

        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 2, 2, 1]);
    }

    #[test]
    fn a_gate_chart_takes_the_live_bar_whatever_way_its_symbol_is_spelled() {
        let mut workspace = empty_workspace(1);
        for (id, symbol) in [(1, "btc/usdt"), (2, "BTC_USDT"), (3, "BTC")] {
            let mut chart = Chart::blank(id, symbol, DataSource::Gate);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let mut other = Chart::blank(4, "ETH_USDT", DataSource::Gate);
        other.candles = vec![candle(1, 1.0)];
        workspace.charts.push(other);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Gate, "x").listing(),
            base,
            "BTC_USDT",
            candle(2, 5.0),
            Instant::now(),
        );

        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 2, 2, 1]);
    }

    #[test]
    fn a_mexc_chart_takes_the_live_bar_whatever_way_its_symbol_is_spelled() {
        let mut workspace = empty_workspace(1);
        for (id, symbol) in [(1, "btc/usdt"), (2, "BTCUSDT"), (3, "BTC")] {
            let mut chart = Chart::blank(id, symbol, DataSource::Mexc);
            chart.candles = vec![candle(1, 1.0)];
            workspace.charts.push(chart);
        }
        let mut other = Chart::blank(4, "ETHUSDT", DataSource::Mexc);
        other.candles = vec![candle(1, 1.0)];
        workspace.charts.push(other);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Mexc, "x").listing(),
            base,
            "BTCUSDT",
            candle(2, 5.0),
            Instant::now(),
        );

        let lens: Vec<usize> = workspace.charts.iter().map(|c| c.candles.len()).collect();
        assert_eq!(lens, [2, 2, 2, 1]);
    }

    #[test]
    fn a_price_socket_extends_the_forming_candle_and_leaves_it_to_the_next_refresh() {
        let mut workspace = empty_workspace(1);
        let mut chart = Chart::blank(1, "BTCUSD", DataSource::Biquote);
        let mut held = candle(0, 5.0);
        held.open = 4.0;
        held.volume = 30.0;
        chart.candles = vec![held];
        workspace.charts.push(chart);

        let mut seen = candle(0, 9.0);
        seen.volume = 0.0;
        let base = workspace.shared_timeframe;
        workspace.extend_live(DataSource::Biquote.into(), base, "BTCUSD", &seen);

        let chart = &workspace.charts[0];
        assert_eq!(chart.candles.len(), 1);
        let last = &chart.candles[0];
        assert_eq!((last.open, last.close, last.volume), (4.0, 9.0, 30.0));
        assert!(chart.live.is_none(), "a refresh may replace it");
    }

    #[test]
    fn a_late_tick_of_an_older_bar_does_not_unsort_the_chart() {
        let mut workspace = empty_workspace(1);
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.candles = vec![candle(1, 1.0), candle(2, 2.0)];
        workspace.charts.push(chart);

        let base = workspace.shared_timeframe;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            base,
            "BTCUSDT",
            candle(1, 9.0),
            Instant::now(),
        );

        assert_eq!(
            workspace.charts[0].candles,
            [candle(1, 1.0), candle(2, 2.0)]
        );
        assert!(workspace.charts[0].live.is_none());
    }

    #[test]
    fn every_chart_of_the_symbol_folds_the_base_klines_into_its_own_bucket() {
        let minute = 60_000;
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::parse("4m").unwrap();
        for id in 1..=2 {
            let mut chart = Chart::blank(id, "BTCUSDT", DataSource::Binance);
            chart.candles = vec![candle(-4 * minute, 4.0)];
            workspace.charts.push(chart);
        }
        let live = |open: i64, volume: f64| Kline {
            volume,
            ..candle(open, 5.0)
        };

        for kline in [live(0, 1.0), live(0, 2.0), live(minute, 3.0)] {
            workspace.apply_live_kline(
                InstrumentId::new(DataSource::Binance, "x").listing(),
                Timeframe::MINUTE_1,
                "BTCUSDT",
                kline,
                Instant::now(),
            );
        }

        for chart in &workspace.charts {
            assert_eq!(chart.candles.len(), 2);
            assert_eq!(
                chart.candles[1].volume, 5.0,
                "each bar once, each chart its own"
            );
            assert_eq!(
                chart.live.map(|mark| mark.guard_for(Instant::now())),
                Some(None)
            );
        }
    }

    #[test]
    fn a_refresh_that_replaces_the_forming_bucket_makes_the_next_live_kline_start_from_it() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::parse("4m").unwrap();
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        chart.candles = vec![candle(-4 * 60_000, 4.0)];
        workspace.charts.push(chart);
        let mut kline = candle(0, 5.0);
        kline.volume = 4.0;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            kline.clone(),
            Instant::now(),
        );

        assert_eq!(workspace.charts[0].candles[1].volume, 4.0);

        // A refresh with no live guard replaces the candle: the socket's account is dropped.
        let chart = &mut workspace.charts[0];
        chart.live = None;
        let (sender, receiver) = std::sync::mpsc::channel();
        let fetched = Kline {
            volume: 10.0,
            close_time: 5 * 60_000 - 1,
            ..candle(0, 5.0)
        };
        sender
            .send(Ok(crate::workspace::chart::Fetched {
                candles: vec![fetched],
                bars: Vec::new(),
                series: Vec::new(),
                opening: None,
                borrowed: false,
                provided_ms: crate::clock::now_ms(),
            }))
            .unwrap();
        chart.inbox = Some(receiver);
        chart.receive_fetch(workspace.shared_timeframe);

        // The bar already counted in the refresh's volume adds only what it trades from here.
        kline.volume = 4.5;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            kline.clone(),
            Instant::now(),
        );
        assert_eq!(workspace.charts[0].candles[1].volume, 10.0);
        kline.volume = 5.0;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            kline,
            Instant::now(),
        );
        assert_eq!(workspace.charts[0].candles[1].volume, 10.5);
    }

    #[test]
    fn an_answer_with_the_buckets_base_bars_gives_the_forming_candle_what_the_socket_missed() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::parse("4m").unwrap();
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        // The socket reached the bucket first: it saw only the bar at minute 3, 8 traded.
        chart.candles = vec![candle(-4 * 60_000, 4.0)];
        chart.last_fetch = Instant::now();
        workspace.charts.push(chart);
        let mut kline = candle(3 * 60_000, 5.0);
        kline.volume = 8.0;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            kline,
            Instant::now(),
        );

        // REST answers later with the bucket's first four minutes, the last one cut at 3.
        let bars: Vec<Kline> = (0..4)
            .map(|minute| {
                let mut bar = candle(minute * 60_000, 4.0);
                bar.volume = if minute == 3 { 3.0 } else { 2.0 };
                bar
            })
            .collect();
        let chart = &mut workspace.charts[0];
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(crate::workspace::chart::Fetched {
                candles: vec![Kline {
                    volume: 9.0,
                    close_time: 5 * 60_000 - 1,
                    ..candle(0, 4.0)
                }],
                bars,
                series: Vec::new(),
                opening: None,
                borrowed: false,
                provided_ms: crate::clock::now_ms(),
            }))
            .unwrap();
        chart.inbox = Some(receiver);
        chart.live = Some(LiveMark::new(0, Instant::now()));
        chart.receive_fetch(workspace.shared_timeframe);

        assert_eq!(workspace.charts[0].candles.len(), 2);
        assert_eq!(
            workspace.charts[0].candles[1].volume, 14.0,
            "three minutes of 2 and the socket's 8"
        );
    }

    /// A trade of `symbol` as the stock socket delivers it.
    fn trade(symbol: &str, price: f64, at_ms: i64) -> StreamTick {
        StreamTick {
            source: DataSource::Alpaca,
            product_id: symbol.to_owned(),
            quote: SourceQuote {
                price,
                timestamp_ms: Some(at_ms),
                ..SourceQuote::default()
            },
        }
    }

    /// The trade reaches the readers of the shared socket (the hub's thread does this on the real
    /// connection), then the workspace applies what it was handed. Every test names a symbol of its
    /// own: the hub is the app's one, and its readers hear every trade of their market.
    fn trades_arrive(workspace: &mut ChartWorkspace, trade: StreamTick) {
        workspace.update_trade_feeds(&egui::Context::default());
        trades::inject(trade.source, trade);
        workspace.apply_trades();
    }

    /// A moment inside a regular session (Monday 14 December 2026, 11:00:30 in New York), so what
    /// a test of a stock chart finds does not depend on the hour it runs at: a trade outside the
    /// session is never drawn.
    fn session_now() -> i64 {
        degenview_market_core::calendar::parse_iso8601("2026-12-14T16:00:30Z").unwrap()
    }

    /// A stock chart holding one candle of the bar the clock is in.
    fn stock_chart(workspace: &mut ChartWorkspace, symbol: &str, timeframe: Timeframe) -> i64 {
        workspace.shared_timeframe = timeframe;
        let now = session_now();
        let open = degenview_market_core::market::bucket::bucket_start_ms(timeframe, now);
        let mut held = candle(open, 100.0);
        held.open = 99.0;
        held.high = 101.0;
        held.low = 98.0;
        held.volume = 1_234.0;
        let id = workspace.charts.len() as u64 + 1;
        let mut chart = Chart::blank(id, symbol, DataSource::Alpaca);
        chart.candles = vec![held];
        workspace.charts.push(chart);
        now
    }

    #[test]
    fn a_trade_extends_the_forming_minute_of_a_stock_no_watchlist_shows() {
        // No quote book, no coordinator and no selected row: the chart reads the shared socket's
        // trades itself.
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDA", Timeframe::MINUTE_1);

        trades_arrive(&mut workspace, trade("TRDA", 105.0, now));

        let chart = &workspace.charts[0];
        assert_eq!(chart.candles.len(), 1, "the trade is in the bar held");
        let last = &chart.candles[0];
        assert_eq!(
            (last.open, last.high, last.low, last.close, last.volume),
            (99.0, 105.0, 98.0, 105.0, 1_234.0),
            "the trade moves the range and the close; REST keeps the open and the volume"
        );
        assert!(chart.last_data_ms.is_some_and(|at| at >= now));
    }

    #[test]
    fn a_trade_does_not_extend_a_candle_of_another_feed() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDF", Timeframe::MINUTE_1);
        workspace.charts[0].candles_feed = Some(u64::MAX);

        trades_arrive(&mut workspace, trade("TRDF", 105.0, now));

        assert_eq!(workspace.charts[0].candles[0].close, 100.0);
    }

    #[test]
    fn every_trade_since_the_last_frame_counts_not_only_the_newest() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDB", Timeframe::MINUTE_1);
        workspace.update_trade_feeds(&egui::Context::default());
        for (price, at) in [(110.0, now), (90.0, now + 100), (100.5, now + 200)] {
            trades::inject(DataSource::Alpaca, trade("TRDB", price, at));
        }
        workspace.apply_trades();

        let last = &workspace.charts[0].candles[0];
        assert_eq!(
            (last.high, last.low, last.close),
            (110.0, 90.0, 100.5),
            "a high and a low between two frames are not lost"
        );
    }

    #[test]
    fn a_daily_stock_chart_is_left_to_its_delayed_poll() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDC", Timeframe::DAY_1);
        let held = workspace.charts[0].candles.clone();

        trades_arrive(&mut workspace, trade("TRDC", 105.0, now));

        assert_eq!(
            workspace.charts[0].candles, held,
            "Alpaca's daily bars are SIP, delayed on Basic, beside an IEX trade"
        );
        assert!(
            workspace.trade_feeds.is_empty(),
            "a chart that takes no trades holds no place on the socket"
        );
    }

    #[test]
    fn a_trade_the_fetch_already_asked_for_is_not_drawn() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDD", Timeframe::MINUTE_1);
        let held = workspace.charts[0].candles.clone();
        workspace.charts[0].fetch_began_ms = now;

        trades_arrive(&mut workspace, trade("TRDD", 105.0, now - 1_000));

        assert_eq!(workspace.charts[0].candles, held);
    }

    #[test]
    fn a_trade_older_than_the_newest_one_drawn_is_not_drawn() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDE", Timeframe::MINUTE_1);
        trades_arrive(&mut workspace, trade("TRDE", 105.0, now));
        assert_eq!(workspace.charts[0].candles[0].close, 105.0);

        // A trade that was stamped earlier but arrived later must not roll the close back.
        trades_arrive(&mut workspace, trade("TRDE", 103.0, now - 5));
        assert_eq!(workspace.charts[0].candles[0].close, 105.0);
    }

    #[test]
    fn two_trades_of_one_millisecond_both_count() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "TRDM", Timeframe::MINUTE_1);
        workspace.update_trade_feeds(&egui::Context::default());
        trades::inject(DataSource::Alpaca, trade("TRDM", 104.0, now));
        trades::inject(DataSource::Alpaca, trade("TRDM", 112.0, now));
        workspace.apply_trades();

        let last = &workspace.charts[0].candles[0];
        assert_eq!(
            (last.high, last.close),
            (112.0, 112.0),
            "the second trade of the millisecond set a new high"
        );
    }

    #[test]
    fn a_chart_of_a_source_with_no_stock_socket_is_untouched() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        let now = session_now();
        let open = degenview_market_core::market::bucket::bucket_start_ms(Timeframe::MINUTE_1, now);
        let mut chart = Chart::blank(1, "TRDF", DataSource::Yahoo);
        chart.candles = vec![candle(open, 100.0)];
        workspace.charts.push(chart);
        let held = workspace.charts[0].candles.clone();

        workspace.update_trade_feeds(&egui::Context::default());
        trades::inject(DataSource::Alpaca, trade("TRDF", 105.0, now));
        workspace.apply_trades();

        assert_eq!(
            workspace.charts[0].candles, held,
            "Yahoo has no ticker socket"
        );
        assert!(workspace.trade_feeds.is_empty());
    }

    #[test]
    fn an_option_chart_is_not_extended_by_a_trade_of_a_stock() {
        let mut workspace = empty_workspace(1);
        let symbol = "TRDG261218C00200000";
        let now = stock_chart(&mut workspace, symbol, Timeframe::MINUTE_1);
        let held = workspace.charts[0].candles.clone();

        trades_arrive(&mut workspace, trade(symbol, 3.25, now));

        assert_eq!(
            workspace.charts[0].candles, held,
            "no options are streamed, and a delayed option quote is no stock trade"
        );
        assert!(workspace.trade_feeds.is_empty());
    }

    #[test]
    fn a_trade_after_the_close_does_not_move_the_last_candle_of_an_hour_chart() {
        use degenview_market_core::calendar::parse_iso8601;
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::HOUR_1;
        // The 15:30 to 16:00 candle of Monday 14 December 2026; the trade is 16:20 in New York.
        let open = parse_iso8601("2026-12-14T20:30:00Z").unwrap();
        let after_close = parse_iso8601("2026-12-14T21:20:00Z").unwrap();
        let mut chart = Chart::blank(1, "TRDH", DataSource::Alpaca);
        chart.candles = vec![candle(open, 100.0)];
        workspace.charts.push(chart);
        let held = workspace.charts[0].candles.clone();

        trades_arrive(&mut workspace, trade("TRDH", 120.0, after_close));

        assert_eq!(
            workspace.charts[0].candles, held,
            "the session grid counts the hour after the close into the last bucket"
        );
    }

    #[test]
    fn a_crypto_chart_is_left_to_its_poll() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        let now = session_now();
        let open = degenview_market_core::market::bucket::bucket_start_ms(Timeframe::MINUTE_1, now);
        let mut chart = Chart::blank(1, "BTC-USD", DataSource::Coinbase);
        chart.candles = vec![candle(open, 100.0)];
        workspace.charts.push(chart);
        let held = workspace.charts[0].candles.clone();

        workspace.update_trade_feeds(&egui::Context::default());
        workspace.apply_trades();

        assert_eq!(
            workspace.charts[0].candles, held,
            "only a stock chart takes a stock trade"
        );
        assert!(workspace.trade_feeds.is_empty());
    }

    #[test]
    fn the_focused_chart_is_wanted_before_the_others_and_a_closed_chart_stops_being_wanted() {
        let mut workspace = empty_workspace(1);
        stock_chart(&mut workspace, "TRDI", Timeframe::MINUTE_1);
        stock_chart(&mut workspace, "TRDJ", Timeframe::MINUTE_1);
        workspace.focused = Some(2);
        workspace.update_trade_feeds(&egui::Context::default());

        let mut wants = workspace.trade_feeds[&DataSource::Alpaca].wants();
        wants.sort_by_key(|(_, symbol)| symbol.as_str().to_owned());
        let wants: Vec<_> = wants
            .iter()
            .map(|(want, symbol)| (*want, symbol.as_str()))
            .collect();
        assert_eq!(wants, [(Want::Chart, "TRDI"), (Want::FocusedChart, "TRDJ")]);

        workspace.charts.clear();
        workspace.update_trade_feeds(&egui::Context::default());
        assert!(
            workspace.trade_feeds.is_empty(),
            "the last chart gone, the workspace leaves the socket"
        );
    }

    #[test]
    fn a_trade_feed_opened_in_a_second_window_wakes_only_the_main_one() {
        use crate::host::testing::{asked, frame, rest, second, two_windows};

        let ctx = two_windows();
        let workspace = std::cell::RefCell::new(empty_workspace(1));
        stock_chart(&mut workspace.borrow_mut(), "TRDM", Timeframe::MINUTE_1);
        frame(&ctx, second(), true, |ctx| {
            workspace.borrow_mut().update_trade_feeds(ctx);
        });
        rest(&ctx, true);

        // The tab may be in another window by now: the timer of that one redraws it.
        workspace.borrow().trade_feeds[&DataSource::Alpaca].wake_for_test();

        assert_eq!(asked(&ctx), [true, false]);
    }

    #[test]
    fn a_broken_connection_makes_the_chart_fetch_again_before_it_trusts_its_candles() {
        let mut workspace = empty_workspace(1);
        stock_chart(&mut workspace, "TRDK", Timeframe::MINUTE_1);
        stock_chart(&mut workspace, "TRDL", Timeframe::MINUTE_1);
        workspace.update_trade_feeds(&egui::Context::default());
        workspace.trade_feeds[&DataSource::Alpaca].break_for_test(&["TRDK"]);

        workspace.apply_trades();

        assert!(workspace.charts[0].series_gap_since_ms.is_some());
        assert!(
            workspace.charts[1].series_gap_since_ms.is_none(),
            "a market the connection did not break is no gap"
        );
    }
}
