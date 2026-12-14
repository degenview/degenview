//! Keeping the charts' candles current: fetches, and the live candle feeds, one per streamed
//! source on the workspace, folding its candles into the charts.

use crate::model::watchlist::quote::Freshness;
use crate::service;
use crate::service::live::LiveFeed;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use degenview_market_core::market;
use degenview_market_core::market::live::LiveMark;
use degenview_market_core::{InstrumentId, Kline, Listing, Timeframe, VenueSymbol};
use eframe::egui;
use std::time::Instant;

impl ChartWorkspace {
    /// Brings the charts' data up to date: takes finished fetches, starts the ones due and reads
    /// the live feeds. Needs no window, so it serves a tab that is drawn and one that is only
    /// watched (a script alert on a tab that is not on screen).
    pub fn update_market_data(&mut self, ctx: &egui::Context) {
        let shared = self.shared_timeframe;
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(shared);
            chart.mark_stale(crate::clock::now_ms());
            chart.receive_fetch(timeframe);
            chart.receive_older(timeframe);
            let cut = self.replay.cut_for(chart, shared);
            chart.request_older(timeframe, cut, ctx);
            if chart.refresh_due() {
                chart.fetch(timeframe, ctx);
            }
        }
        self.tick_link_probation(ctx);
        self.tick_overlays(ctx);
        self.update_live_feeds(ctx);
        self.apply_quote_ticks();
        let now = Instant::now();
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(shared);
            chart.publish_series(timeframe, now);
        }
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
                        LiveFeed::connect(stream, listing, symbols, base, ctx.into())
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
        let charts = self
            .charts
            .iter()
            .filter(|chart| chart.is_market() && chart.source == source && !chart.is_unlisted())
            .filter_map(|chart| {
                let instrument = InstrumentId::new(source, chart.symbol.as_str());
                (instrument.listing() == listing).then(|| {
                    (
                        chart.timeframe_in(self.shared_timeframe),
                        instrument.venue_symbol(),
                    )
                })
            });
        let mut wanted: Vec<(Timeframe, Vec<VenueSymbol>)> = Vec::new();
        for (timeframe, symbol) in charts.chain(self.overlay_hub.streamed(listing)) {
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

    /// Extends a chart's forming candle from the watchlist's newest trade of its market, where the
    /// bar is one the venue gives in real time: a stock's IEX bar inside its regular session, never
    /// Alpaca's days, extended hours or options, whose SIP bars are delayed on a Basic account and
    /// stay with the 5 s poll. A source with a candle socket sends a better bar than a price can.
    fn apply_quote_ticks(&mut self) {
        let shared = self.shared_timeframe;
        let now_ms = crate::clock::now_ms();
        for chart in &mut self.charts {
            // Stocks only: an option's bars count as real time whatever the length (its own quotes
            // carry the delay), and a crypto source with a ticker socket is no stock trade.
            if !chart.is_market() || chart.is_unlisted() || !chart.source.is_stock(&chart.symbol) {
                continue;
            }
            let timeframe = chart.timeframe_in(shared);
            if !timeframe.is_intraday()
                || !chart
                    .source
                    .bars_are_real_time(&chart.symbol, timeframe, chart.shown_session)
            {
                continue;
            }
            let instrument = InstrumentId::new(chart.source, chart.symbol.as_str());
            if service::streams_candles(instrument.listing())
                || !service::streams_quotes(chart.source)
            {
                continue;
            }
            let Some(quote) = self.quote_book.get(&instrument) else {
                continue;
            };
            if quote.freshness != Freshness::Live {
                continue;
            }
            let Some(price) = quote.last.filter(|price| price.is_finite() && *price > 0.0) else {
                continue;
            };
            let Some(at_ms) = quote.timestamp_ms else {
                continue;
            };
            // A trade already drawn, or one the fetch now out was begun after: its answer holds
            // the trade, and a figure from before it would roll the candle back.
            if chart.last_quote_tick_ms.is_some_and(|seen| at_ms <= seen)
                || at_ms <= chart.fetch_began_ms
            {
                continue;
            }
            chart.last_quote_tick_ms = Some(at_ms);
            let seen = Kline {
                open_time: at_ms,
                close_time: at_ms,
                open: price,
                high: price,
                low: price,
                close: price,
                volume: 0.0,
            };
            if market::live::extend_live(chart.grid(), timeframe, &mut chart.candles, &seen)
                .is_some()
            {
                chart.note_arrival(timeframe, now_ms);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::watchlist::quote::{Freshness, WatchlistQuote};
    use crate::workspace::chart::Chart;
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market::error::{ErrorKind, ProviderError};
    use degenview_market_core::DataSource;
    use std::collections::HashMap;

    /// A tab that is not on screen is never drawn; its data must arrive all the same.
    #[test]
    fn a_fetch_reaches_a_chart_that_is_never_drawn() {
        let mut workspace = empty_workspace(1);
        // A source without a live stream or older pages, so nothing here reaches the network.
        let mut chart = Chart::blank(1, "pair", DataSource::DexScreener);
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(crate::workspace::chart::Fetched {
                candles: vec![candle(0, 5.0)],
                bars: Vec::new(),
                series: Vec::new(),
            }))
            .expect("send");
        chart.inbox = Some(receiver);
        workspace.charts.push(chart);

        workspace.update_market_data(&egui::Context::default());

        assert_eq!(workspace.charts[0].candles.len(), 1);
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

    #[test]
    fn a_live_bar_alone_gives_a_chart_its_countdown_while_the_history_is_still_coming() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        workspace
            .charts
            .push(Chart::blank(1, "BTCUSDT", DataSource::Binance));
        let now = crate::clock::now_ms();
        assert!(
            workspace.charts[0]
                .bar_countdown(Timeframe::MINUTE_1, false, now)
                .is_none(),
            "nothing has arrived"
        );

        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            minute_bar_now(),
            Instant::now(),
        );
        assert!(
            workspace.charts[0]
                .bar_countdown(Timeframe::MINUTE_1, false, crate::clock::now_ms())
                .is_some(),
            "the socket's bar is a bar of this timeframe, REST or no REST"
        );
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
            workspace
                .charts
                .push(Chart::blank(id, "BTCUSDT", DataSource::Binance));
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
            assert_eq!(chart.candles.len(), 1);
            assert_eq!(
                chart.candles[0].volume, 5.0,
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
        workspace
            .charts
            .push(Chart::blank(1, "BTCUSDT", DataSource::Binance));
        let mut kline = candle(0, 5.0);
        kline.volume = 4.0;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            kline.clone(),
            Instant::now(),
        );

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
        assert_eq!(workspace.charts[0].candles[0].volume, 10.0);
        kline.volume = 5.0;
        workspace.apply_live_kline(
            InstrumentId::new(DataSource::Binance, "x").listing(),
            Timeframe::MINUTE_1,
            "BTCUSDT",
            kline,
            Instant::now(),
        );
        assert_eq!(workspace.charts[0].candles[0].volume, 10.5);
    }

    #[test]
    fn an_answer_with_the_buckets_base_bars_gives_the_forming_candle_what_the_socket_missed() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::parse("4m").unwrap();
        let mut chart = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        // The socket was first: it saw only the bar at minute 3, 8 traded.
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
            }))
            .unwrap();
        chart.inbox = Some(receiver);
        chart.live = Some(LiveMark::new(0, Instant::now()));
        chart.receive_fetch(workspace.shared_timeframe);

        assert_eq!(workspace.charts[0].candles.len(), 1);
        assert_eq!(
            workspace.charts[0].candles[0].volume, 14.0,
            "three minutes of 2 and the socket's 8"
        );
    }

    /// A live `WatchlistQuote` of `instrument`, as the coordinator's sockets publish it.
    fn live_tick(instrument: InstrumentId, price: f64, at_ms: i64) -> (String, WatchlistQuote) {
        (
            instrument.key(),
            WatchlistQuote {
                last: Some(price),
                timestamp_ms: Some(at_ms),
                freshness: Freshness::Live,
                ..WatchlistQuote::default()
            },
        )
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
        let mut chart = Chart::blank(1, symbol, DataSource::Alpaca);
        chart.candles = vec![held];
        workspace.charts.push(chart);
        now
    }

    #[test]
    fn a_stock_trade_extends_the_forming_minute_without_touching_its_open_or_volume() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "AAPL", Timeframe::MINUTE_1);
        let aapl = InstrumentId::new(DataSource::Alpaca, "AAPL");
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(aapl, 105.0, now)]));

        workspace.update_market_data(&egui::Context::default());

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
    fn a_daily_stock_chart_is_left_to_its_delayed_poll() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "AAPL", Timeframe::DAY_1);
        let held = workspace.charts[0].candles.clone();
        let aapl = InstrumentId::new(DataSource::Alpaca, "AAPL");
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(aapl, 105.0, now)]));

        workspace.apply_quote_ticks();

        assert_eq!(
            workspace.charts[0].candles, held,
            "Alpaca's daily bars are SIP, delayed on Basic, beside an IEX trade"
        );
    }

    #[test]
    fn a_trade_the_fetch_already_asked_for_is_not_drawn() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "AAPL", Timeframe::MINUTE_1);
        let held = workspace.charts[0].candles.clone();
        workspace.charts[0].fetch_began_ms = now;
        let aapl = InstrumentId::new(DataSource::Alpaca, "AAPL");
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(aapl, 105.0, now - 1_000)]));

        workspace.apply_quote_ticks();

        assert_eq!(workspace.charts[0].candles, held);
    }

    #[test]
    fn the_same_trade_is_not_drawn_twice() {
        let mut workspace = empty_workspace(1);
        let now = stock_chart(&mut workspace, "AAPL", Timeframe::MINUTE_1);
        let aapl = InstrumentId::new(DataSource::Alpaca, "AAPL");
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(aapl.clone(), 105.0, now)]));
        workspace.apply_quote_ticks();
        assert_eq!(workspace.charts[0].candles[0].close, 105.0);

        // A later read of the same trade (another price cannot be of it) leaves the bar as it is.
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(aapl, 106.0, now)]));
        workspace.apply_quote_ticks();
        assert_eq!(workspace.charts[0].candles[0].close, 105.0);
    }

    #[test]
    fn a_chart_of_a_source_with_no_stock_socket_is_untouched() {
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::MINUTE_1;
        let now = session_now();
        let open = degenview_market_core::market::bucket::bucket_start_ms(Timeframe::MINUTE_1, now);
        let mut chart = Chart::blank(1, "AAPL", DataSource::Yahoo);
        chart.candles = vec![candle(open, 100.0)];
        workspace.charts.push(chart);
        let held = workspace.charts[0].candles.clone();
        workspace.quote_book.apply(HashMap::from([live_tick(
            InstrumentId::new(DataSource::Yahoo, "AAPL"),
            105.0,
            now,
        )]));

        workspace.apply_quote_ticks();

        assert_eq!(
            workspace.charts[0].candles, held,
            "Yahoo has no ticker socket"
        );
    }

    #[test]
    fn an_option_chart_is_not_extended_by_a_quote_of_its_contract() {
        let mut workspace = empty_workspace(1);
        let symbol = "AAPL261218C00200000";
        let now = stock_chart(&mut workspace, symbol, Timeframe::MINUTE_1);
        let held = workspace.charts[0].candles.clone();
        let contract = InstrumentId::new(DataSource::Alpaca, symbol);
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(contract, 3.25, now)]));

        workspace.apply_quote_ticks();

        assert_eq!(
            workspace.charts[0].candles, held,
            "no options are streamed, and a delayed option quote is no stock trade"
        );
    }

    #[test]
    fn a_trade_after_the_close_does_not_move_the_last_candle_of_an_hour_chart() {
        use degenview_market_core::calendar::parse_iso8601;
        let mut workspace = empty_workspace(1);
        workspace.shared_timeframe = Timeframe::HOUR_1;
        // The 15:30 to 16:00 candle of Monday 14 December 2026; the trade is 16:20 in New York.
        let open = parse_iso8601("2026-12-14T20:30:00Z").unwrap();
        let after_close = parse_iso8601("2026-12-14T21:20:00Z").unwrap();
        let mut chart = Chart::blank(1, "AAPL", DataSource::Alpaca);
        chart.candles = vec![candle(open, 100.0)];
        workspace.charts.push(chart);
        let held = workspace.charts[0].candles.clone();
        let aapl = InstrumentId::new(DataSource::Alpaca, "AAPL");
        workspace
            .quote_book
            .apply(HashMap::from([live_tick(aapl, 120.0, after_close)]));

        workspace.apply_quote_ticks();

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
        workspace.quote_book.apply(HashMap::from([live_tick(
            InstrumentId::new(DataSource::Coinbase, "BTC-USD"),
            105.0,
            now,
        )]));

        workspace.apply_quote_ticks();

        assert_eq!(
            workspace.charts[0].candles, held,
            "only a stock chart takes a watchlist trade"
        );
    }
}
