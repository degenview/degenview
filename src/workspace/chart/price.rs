//! The price each market's chart shows as the present one. A watchlist row of a charted market
//! shows it too: its own quote is another request, sampled at another moment, and on a fast
//! market the two read dollars apart.

use super::super::*;
use crate::model::watchlist::quote::{Freshness, evaluate_freshness, is_shut, maximum_age_secs};
use std::collections::HashMap;

/// A chart's newest close and when the provider gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) struct ChartPrice {
    pub price: f64,
    pub provided_ms: i64,
}

impl Chart {
    /// The newest close of the chart's own market, however old. `None` while the candles drawn
    /// are another's.
    pub(in crate::workspace) fn market_close(&self) -> Option<f64> {
        let newest = self.candles.last().filter(|_| !self.borrowed_candles)?;
        Some(newest.close)
    }

    /// When the candles count as last confirmed: the provider's answer, allowing for the poll
    /// that replaces it, so a series held as long as its price may be old does not lapse between
    /// the two (and the row flicker between the chart's price and its own quote's).
    fn confirmed_ms(&self, now_ms: i64) -> Option<i64> {
        let poll_ms = self.refresh_cadence().as_millis() as i64;
        Some((self.provided_ms? + poll_ms).min(now_ms))
    }

    /// Whether the provider gave the candles too long ago to price anything, however recently
    /// they were handed over again from what is held.
    pub(in crate::workspace) fn candles_aged_out(&self, now_ms: i64) -> bool {
        self.confirmed_ms(now_ms).is_some_and(|confirmed_ms| {
            evaluate_freshness((&self.symbol, self.source), confirmed_ms, now_ms)
                == Freshness::Stale
        })
    }

    /// The market's price now as this chart has it: `None` while its bars may be late, its newest
    /// bar is over, the provider stopped giving them or the market is shut.
    fn present_price(&self, now_ms: i64) -> Option<ChartPrice> {
        if !self.is_market()
            || !self.source.bars_are_real_time(
                &self.symbol,
                self.data_timeframe?,
                self.shown_session,
            )
        {
            return None;
        }
        let price = self.market_close()?;
        let newest = self.candles.last()?;
        let provided_ms = self.provided_ms?;
        let market = (self.symbol.as_str(), self.source);
        // A market published late has bars that are over by the clock while they still fill.
        let reached_ms = self
            .source
            .market_time_ms(&self.symbol, self.shown_session, now_ms);
        let over = reached_ms - newest.close_time > maximum_age_secs(self.source) * 1_000;
        // An answer of before the open may end in a longer bar that is still running, with the
        // last session's close.
        let present = !over
            && !is_shut(market, provided_ms)
            && evaluate_freshness(market, self.confirmed_ms(now_ms)?, now_ms) == Freshness::Live;
        present.then_some(ChartPrice { price, provided_ms })
    }
}

impl ChartWorkspace {
    /// The present price of every charted market, by instrument key. Of several charts of one
    /// market, the one answered last.
    pub(in crate::workspace) fn chart_prices(&self, now_ms: i64) -> HashMap<String, ChartPrice> {
        let mut prices: HashMap<String, ChartPrice> = HashMap::new();
        for chart in &self.charts {
            let Some(price) = chart.present_price(now_ms) else {
                continue;
            };
            let held = prices
                .entry(InstrumentId::new(chart.source, chart.symbol.as_str()).key())
                .or_insert(price);
            if price.provided_ms > held.provided_ms {
                *held = price;
            }
        }
        prices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_support::{candle, empty_workspace};

    // Monday 2026-12-07 14:41 UTC, 09:41 in New York.
    const NOW: i64 = 1_796_654_460_000;

    fn chart(id: u64, price: f64, provided_ms: i64) -> Chart {
        let mut chart = Chart::blank(id, "TSLA", DataSource::Yahoo);
        let mut newest = candle(NOW - 60_000, price);
        newest.close_time = NOW + 4 * 60_000 - 1;
        chart.candles = vec![newest];
        chart.last_data_ms = Some(provided_ms);
        chart.provided_ms = Some(provided_ms);
        chart.data_timeframe = Some(Timeframe::MINUTE_5);
        chart
    }

    #[test]
    fn a_market_is_priced_by_the_chart_answered_last() {
        let mut workspace = empty_workspace(1);
        workspace.charts = vec![chart(1, 361.0, NOW - 4_000), chart(2, 359.6, NOW - 1_000)];
        let key = InstrumentId::new(DataSource::Yahoo, "TSLA").key();
        assert_eq!(workspace.chart_prices(NOW)[&key].price, 359.6);
    }

    #[test]
    fn a_row_reads_its_charts_price_and_the_book_keeps_the_quote() {
        use crate::model::watchlist::quote::{ChangeBasis, WatchlistQuote};
        let mut workspace = empty_workspace(1);
        workspace.charts = vec![chart(1, 359.6, NOW - 1_000)];
        let tsla = InstrumentId::new(DataSource::Yahoo, "TSLA");
        let other = InstrumentId::new(DataSource::Yahoo, "AAPL");
        let quote = |last| WatchlistQuote {
            last: Some(last),
            change: Some(last - 410.65),
            change_basis: Some(ChangeBasis::PreviousClose),
            timestamp_ms: Some(NOW - 5_000),
            freshness: Freshness::Live,
            ..WatchlistQuote::default()
        };
        workspace.quote_book.apply(
            [(tsla.key(), quote(361.42)), (other.key(), quote(200.0))]
                .into_iter()
                .collect(),
        );
        let charted = workspace.chart_prices(NOW);
        let row =
            ChartWorkspace::row_quote(&workspace.quote_book, &tsla, &charted).expect("a quote");
        assert_eq!(row.last, Some(359.6));
        assert!((row.change.expect("a change") + 51.05).abs() < 1e-9);
        // Alerts and the MCP read the book, which a chart does not change; a market without a
        // chart reads its own quote.
        assert_eq!(workspace.quote_book.get(&tsla), Some(quote(361.42)));
        assert_eq!(
            ChartWorkspace::row_quote(&workspace.quote_book, &other, &charted),
            Some(quote(200.0))
        );
        let unquoted = InstrumentId::new(DataSource::Yahoo, "MSFT");
        assert_eq!(
            ChartWorkspace::row_quote(&workspace.quote_book, &unquoted, &charted),
            None
        );
    }

    /// The sidebar as drawn: a charted market's row reads its chart, another's its own quote.
    #[test]
    fn a_drawn_row_agrees_with_the_chart_beside_it() {
        use crate::model::watchlist::WatchlistInstrument;
        use crate::model::watchlist::quote::{ChangeBasis, WatchlistQuote};
        use crate::ui::render_tests::Screen;
        use degenview_market_core::lock::lock;

        let now = crate::clock::now_ms();
        let mut workspace = empty_workspace(1);
        let mut btc = Chart::blank(1, "BTCUSDT", DataSource::Binance);
        let mut newest = candle(now - 30_000, 61_234.5);
        newest.close_time = now + 30_000;
        btc.candles = vec![newest];
        btc.last_data_ms = Some(now);
        btc.provided_ms = Some(now);
        btc.data_timeframe = Some(Timeframe::MINUTE_1);
        workspace.charts = vec![btc];
        let quote = |last| WatchlistQuote {
            last: Some(last),
            change: Some(-500.0),
            change_basis: Some(ChangeBasis::Rolling24h),
            timestamp_ms: Some(now),
            freshness: Freshness::Live,
            ..WatchlistQuote::default()
        };
        let markets = [("BTCUSDT", 61_999.5), ("ETHUSDT", 1_898.25)];
        for (symbol, last) in markets {
            let id = InstrumentId::new(DataSource::Binance, symbol);
            workspace.quote_book.apply([(id.key(), quote(last))].into());
            let item = WatchlistInstrument::new(id, symbol, symbol);
            let list = lock(&workspace.watchlist).lists()[0].id;
            lock(&workspace.watchlist)
                .add_to_list(list, item)
                .expect("added");
        }
        workspace.watchlist_pane.set_visible(true);

        let mut screen = Screen::new(egui::vec2(360.0, 420.0));
        let ctx = screen.ctx.clone();
        let mut output = None;
        for _ in 0..3 {
            output = Some(screen.run(Vec::new(), |ui| {
                workspace.show_watchlist_panel(ui, &ctx);
            }));
        }
        let output = output.expect("a frame");
        let words = Screen::words(&output);
        let shown = |price: &str| words.iter().any(|word| word.contains(price));
        assert!(shown("61,234"), "the chart's price: {words:?}");
        // Counted from the quote's reference, 62,499.5.
        assert!(shown("-1,265"), "the change is the price's: {words:?}");
        assert!(!shown("61,999"), "not the quote's: {words:?}");
        assert!(
            shown("1,898"),
            "a market without a chart keeps its quote: {words:?}"
        );
        screen.save("watchlist-follows-chart", output);
    }

    #[test]
    fn a_chart_that_is_not_of_the_present_prices_nothing() {
        let live = chart(1, 359.6, NOW - 1_000);
        assert!(live.present_price(NOW).is_some());

        let quiet = chart(1, 359.6, NOW - 60_000);
        assert_eq!(quiet.present_price(NOW), None, "stopped arriving");

        let mut over = chart(1, 359.6, NOW - 1_000);
        over.candles[0].close_time = NOW - 3_600_000;
        assert_eq!(over.present_price(NOW), None, "the last session's bar");

        // 16:30 in New York.
        let evening = NOW + 7 * 3_600_000 - 11 * 60_000;
        let mut shut = chart(1, 359.6, evening - 1_000);
        shut.candles[0].close_time = evening;
        assert_eq!(shut.present_price(evening), None, "the market is shut");

        let mut other = chart(1, 359.6, NOW - 1_000);
        other.borrowed_candles = true;
        assert_eq!(other.present_price(NOW), None, "another choice's candles");
        assert_eq!(other.market_close(), None);

        let mut late = chart(1, 359.6, NOW - 1_000);
        late.source = DataSource::Alpaca;
        late.data_timeframe = Some(Timeframe::DAY_1);
        assert_eq!(late.present_price(NOW), None, "bars published late");
    }

    #[test]
    fn a_held_answer_is_as_old_as_when_the_provider_gave_it() {
        let mut held = chart(1, 359.6, NOW - 1_000);
        held.provided_ms = Some(NOW - 60_000);
        assert_eq!(held.present_price(NOW), None);
        assert!(held.candles_aged_out(NOW));
    }

    #[test]
    fn a_series_held_for_its_whole_window_does_not_lapse_before_the_next_poll() {
        // CoinGecko's answers are held for the two minutes its prices may be old.
        let mut coin = chart(1, 64_000.0, NOW - 125_000);
        coin.source = DataSource::CoinGecko;
        coin.symbol = "bitcoin".into();
        assert!(!coin.candles_aged_out(NOW));
        assert!(coin.present_price(NOW).is_some());
        coin.provided_ms = Some(NOW - 200_000);
        assert!(coin.candles_aged_out(NOW));
        assert_eq!(coin.present_price(NOW), None);
    }

    #[test]
    fn an_answer_of_before_the_open_prices_nothing_after_it() {
        // 09:30 in New York is eleven minutes before `NOW`.
        let open = NOW - 11 * 60_000;
        let mut week = chart(1, 359.6, open - 10_000);
        week.data_timeframe = Some(Timeframe::WEEK_1);
        week.candles[0].close_time = NOW + 3 * 86_400_000;
        assert_eq!(week.present_price(open + 10_000), None);
        // The same answer after the open is the present.
        week.provided_ms = Some(NOW - 1_000);
        assert!(week.present_price(NOW).is_some());
    }

    #[test]
    fn a_prediction_line_is_present_only_while_its_ask_is() {
        let mut line = chart(1, 0.79, NOW - 1_000);
        line.source = DataSource::Polymarket;
        line.data_timeframe = Some(Timeframe::HOUR_1);
        // Stamped with when the ask was read.
        line.candles[0].close_time = NOW - 1_000;
        assert!(line.present_price(NOW).is_some());
        // The ask failed: the line ends in the sample of twenty minutes ago.
        line.candles[0].close_time = NOW - 20 * 60_000;
        assert_eq!(line.present_price(NOW), None);
    }

    #[test]
    fn a_late_markets_filling_bar_is_its_present_one() {
        // Yahoo's gold is 10 minutes late: its minute bar closed 9 minutes ago by the clock.
        let mut gold = chart(1, 2_650.0, NOW - 1_000);
        gold.symbol = "GC=F".into();
        gold.data_timeframe = Some(Timeframe::MINUTE_1);
        gold.candles[0].close_time = NOW - 9 * 60_000;
        assert!(gold.present_price(NOW).is_some());
        gold.data_timeframe = Some(Timeframe::DAY_1);
        assert_eq!(gold.present_price(NOW), None, "may be the expiring month's");
    }
}
