//! Paper trading on charts: quotes handed to the paper host, portfolio cards and chart orders.

use crate::host::paper::PaperHost;
use crate::host::paper::quotes::book_quote;
use crate::model::paper::{PaperCurrency, PaperInstrument, PaperQuote};
use crate::model::watchlist::quote::{Freshness, evaluate_freshness};
use crate::service::watchlist_quotes::QuoteOwner;
use crate::ui::paper::chart_trading::PaperOverlayAction;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::{Chart, REFRESH_INTERVAL};
use degenview_market_core::{DataSource, InstrumentId};
use std::time::{Duration, Instant};

const PAPER_QUOTE_FLUSH_INTERVAL: Duration = Duration::from_millis(500);

impl ChartWorkspace {
    /// Hands the latest price of each market chart on screen to the paper host, whether or not the
    /// Paper Trading panel is open. With the panel closed only instruments the host holds an order
    /// or a position on are sent; of the others it notes the price, for an order that may come from
    /// elsewhere (MCP). What no chart on screen prices, the app's quote feed does
    /// ([`crate::host::paper::quotes`]).
    pub(in crate::workspace) fn sync_paper_quotes(&mut self, host: &mut PaperHost) {
        let now = Instant::now();
        let wall_clock = crate::clock::now_ms();
        let shared_timeframe = self.shared_timeframe;
        let mut snapshot_demand = Vec::new();
        for chart in &mut self.charts {
            if !chart.is_market() || !chart.source.has_tradable_price_of(&chart.symbol) {
                continue;
            }
            let timeframe = chart.timeframe_in(shared_timeframe);
            let instrument = Self::paper_instrument(chart);
            // The order sheet sends a market by its id alone.
            host.name_instrument(&instrument);
            let is_followed = self.trade.panel_visible || host.tracks(&instrument.key);
            // Bars that may be minutes old cannot price an order, and nor can a price made outside
            // the regular session, which orders are not filled in: those charts are priced from
            // the market's real-time snapshot instead.
            let quote = if chart.shown_session.is_regular()
                && chart
                    .source
                    .bars_are_real_time(&chart.symbol, timeframe, chart.shown_session)
            {
                let close = chart
                    .market_close()
                    .filter(|_| !chart.candles_aged_out(wall_clock) && !chart.of_another_feed());
                close.and_then(|close| {
                    paper_quote(
                        instrument.key,
                        (&chart.symbol, chart.source),
                        close,
                        chart.last_data_ms,
                        wall_clock,
                    )
                })
            } else if !is_followed {
                // Nothing asks the feed for it here: an order asks when it comes.
                continue;
            } else {
                let market = InstrumentId::new(chart.source, chart.symbol.as_str());
                let quote = book_quote(instrument.key, &market, &self.quote_book, wall_clock);
                snapshot_demand.push(market);
                quote
            };
            let Some(quote) = quote else {
                continue;
            };
            host.note_charted(&quote, wall_clock);
            if !is_followed {
                continue;
            }
            let Some(last) = quote.last else {
                continue;
            };
            let should_send = chart.last_paper_quote.is_none_or(|(price, sent_at)| {
                let elapsed = sent_at.elapsed();
                (price != last && elapsed >= PAPER_QUOTE_FLUSH_INTERVAL)
                    || elapsed >= REFRESH_INTERVAL
            });
            if !should_send {
                continue;
            }
            let _ = host.process_quote(quote);
            chart.last_paper_quote = Some((last, now));
        }
        // Renewed every frame, so it lapses with the workspace (a background tab stops asking).
        self.quote_coordinator.set_sidebar_demand(
            paper_quote_owner(self.id),
            snapshot_demand,
            true,
        );
    }

    pub(in crate::workspace) fn configure_paper_cards(&mut self, host: &PaperHost) {
        let account_id = host.snapshot().selected_account_id;
        let account = account_id.and_then(|id| {
            host.snapshot()
                .accounts
                .iter()
                .find(|account| account.id == id)
        });
        let enabled = self.trade.panel_visible
            && !self.trade.venue.is_live()
            && self.trade.paper_panel.show_trading_on_charts()
            && account.is_some();
        let currency = account.map_or(PaperCurrency::Usd, |account| account.base_currency);
        for chart in &mut self.charts {
            let key = Self::paper_instrument(chart).key;
            let chart_enabled =
                enabled && chart.is_market() && chart.source.has_tradable_price_of(&chart.symbol);
            chart.chart.paper.trading_enabled = chart_enabled;
            chart.chart.paper.show_markers = chart_enabled;
            chart.chart.paper.currency = currency;
            chart.chart.paper.positions = host
                .snapshot()
                .positions
                .iter()
                .filter(|position| {
                    account.is_some_and(|account| account.settings.show_positions_on_chart)
                        && Some(position.account_id) == account_id
                        && position.instrument.key == key
                })
                .map(|position| (position.clone(), host.unrealized_pnl(position)))
                .collect();
            chart.chart.paper.orders = host
                .snapshot()
                .orders
                .iter()
                .filter(|order| {
                    account.is_some_and(|account| account.settings.show_orders_on_chart)
                        && Some(order.account_id) == account_id
                        && order.instrument.key == key
                        && order.status.is_working()
                })
                .cloned()
                .collect();
        }
    }

    pub(in crate::workspace) fn paper_instrument(chart: &Chart) -> PaperInstrument {
        PaperInstrument::chart(&chart.symbol, chart.market_name(), chart.source)
    }

    /// Runs what the chart overlay asked for and returns why any of it failed, for the panel to
    /// show: the host keeps only its last error, which a following success would clear.
    pub(in crate::workspace) fn apply_paper_overlay_actions(
        host: &mut PaperHost,
        actions: Vec<PaperOverlayAction>,
    ) -> Vec<String> {
        let mut failures = Vec::new();
        for action in actions {
            let result = match action {
                PaperOverlayAction::ClosePosition {
                    account_id,
                    instrument_key,
                } => host.close_position(account_id, &instrument_key).map(drop),
                PaperOverlayAction::ModifyOrder { order_id, price } => {
                    host.move_order(order_id, price)
                }
                PaperOverlayAction::CancelOrder(id) => host.cancel(id),
            };
            if let Err(error) = result {
                failures.push(error.to_string());
            }
        }
        if !failures.is_empty() {
            host.clear_error();
        }
        failures
    }
}

/// The quote-demand owner of workspace `workspace_id`'s paper pricing.
pub(in crate::workspace) fn paper_quote_owner(workspace_id: u64) -> u64 {
    QuoteOwner::PaperCharts(workspace_id).id()
}

/// The quote a chart's last price is worth to the paper engine, or `None` when it must not be
/// traded on. The timestamp is when the price arrived, not when it is read; a price older than
/// its source's window is withheld, and a stock outside US hours is sent as closed so no order
/// fills at yesterday's close.
fn paper_quote(
    instrument_key: String,
    (symbol, source): (&str, DataSource),
    last: f64,
    data_ms: Option<i64>,
    now_ms: i64,
) -> Option<PaperQuote> {
    if !last.is_finite() || last <= 0.0 {
        return None;
    }
    let received_at = data_ms?;
    let is_market_open = match evaluate_freshness((symbol, source), received_at, now_ms) {
        Freshness::Live => true,
        Freshness::MarketClosed => false,
        _ => return None,
    };
    Some(PaperQuote {
        instrument_key,
        bid: None,
        ask: None,
        last: Some(last),
        timestamp: received_at,
        is_market_open,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::watchlist::quote::WatchlistQuote;
    use crate::workspace::chart::displayed_candles;
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market_core::Timeframe;
    use eframe::egui;
    use std::collections::HashMap;

    #[test]
    fn quote_carries_the_arrival_time_not_the_read_time() {
        let quote = paper_quote(
            "binance:BTCUSDT".into(),
            ("BTCUSDT", DataSource::Binance),
            10.0,
            Some(9_000),
            10_000,
        )
        .expect("fresh price");
        assert_eq!(quote.timestamp, 9_000);
        assert!(quote.is_market_open);
    }

    #[test]
    fn a_price_older_than_its_window_is_withheld() {
        // Binance allows 45 s.
        assert!(
            paper_quote(
                "binance:BTCUSDT".into(),
                ("BTCUSDT", DataSource::Binance),
                10.0,
                Some(0),
                46_000
            )
            .is_none()
        );
        assert!(
            paper_quote(
                "binance:BTCUSDT".into(),
                ("BTCUSDT", DataSource::Binance),
                10.0,
                None,
                1_000
            )
            .is_none()
        );
    }

    #[test]
    fn a_stock_outside_us_hours_is_sent_as_closed() {
        // 2026-11-01 is a Sunday.
        let sunday = 1_793_491_200_000_i64;
        let quote = paper_quote(
            "alpaca:AAPL".into(),
            ("AAPL", DataSource::Alpaca),
            200.0,
            Some(sunday),
            sunday + 1_000,
        )
        .expect("quote");
        assert!(!quote.is_market_open);
        // The same instant on a 24/7 venue is open.
        let crypto = paper_quote(
            "binance:BTCUSDT".into(),
            ("BTCUSDT", DataSource::Binance),
            1.0,
            Some(sunday),
            sunday + 1_000,
        )
        .expect("quote");
        assert!(crypto.is_market_open);
    }

    fn snapshot(last: Option<f64>, freshness: Freshness) -> WatchlistQuote {
        WatchlistQuote {
            last,
            freshness,
            ..WatchlistQuote::default()
        }
    }

    /// What the paper host holds for the instrument after the workspace synced its charts.
    fn synced_last(workspace: &mut ChartWorkspace, symbol: &str) -> Option<f64> {
        let mut host = PaperHost::load(workspace.store.clone());
        workspace.trade.panel_visible = true;
        workspace.sync_paper_quotes(&mut host);
        let key = PaperInstrument::chart(symbol, symbol, DataSource::Alpaca).key;
        host.snapshot()
            .quotes
            .get(&key)
            .and_then(|quote| quote.last)
    }

    #[test]
    fn a_prediction_market_ordered_from_the_sheet_goes_by_its_question() {
        use crate::trading::backend::TradingBackend;
        use crate::trading::draft::TradeDraft;
        use crate::trading::model::{MarketAccess, OrderClass};
        use crate::trading::paper::backend::{PaperBackend, order_row};
        use degenview_brokers::{MarketRef, Side};
        use std::sync::{Arc, Mutex};
        let token = "55115078421062885512";
        let mut workspace = empty_workspace(7);
        let ctx = egui::Context::default();
        workspace.add_chart_for(&InstrumentId::new(DataSource::Polymarket, token), &ctx);
        let chart = workspace.charts.last_mut().expect("chart");
        chart.set_prediction("Will it rain?".to_owned(), Vec::new());

        let host = Arc::new(Mutex::new(PaperHost::load(workspace.store.clone())));
        {
            let mut host = host.lock().unwrap();
            host.ensure_default_account().expect("account");
            workspace.sync_paper_quotes(&mut host);
        }
        // The sheet names the market by source and id alone.
        let backend = PaperBackend::new(Arc::clone(&host));
        let market = MarketRef {
            source: "polymarket".to_owned(),
            symbol: token.to_owned(),
        };
        let mut draft = TradeDraft::new(Side::Buy);
        draft.class = OrderClass::Limit;
        draft.price_text = "0.4".to_owned();
        draft.size_text = "10".to_owned();
        let binding = backend.binding();
        let _ = backend.submit(&market, &draft, &binding);

        // The order sheet's words for the market: its question, and shares of it.
        let MarketAccess::Ready(rules) = backend.market(&market) else {
            panic!("a prediction market can be paper traded");
        };
        assert_eq!(rules.name, "Will it rain?");
        assert_eq!(rules.base_asset, "shares");

        let host = host.lock().unwrap();
        let order = &host.snapshot().orders[0];
        assert_eq!(order_row(order).name, "Will it rain?");
        assert_eq!(order_row(order).market, token);
        // And so is the chart in a question an MCP client's change asks.
        let chart = workspace.charts[0].id;
        let question = crate::host::mcp::confirmation::remove_chart(&workspace, chart)
            .expect("a chart to remove");
        assert!(
            question.target.starts_with("Will it rain?"),
            "{}",
            question.target
        );
    }

    fn workspace_with_alpaca_chart(timeframe: Timeframe, close: f64) -> ChartWorkspace {
        let mut workspace = empty_workspace(7);
        workspace.shared_timeframe = timeframe;
        let ctx = egui::Context::default();
        workspace.add_chart_for(&InstrumentId::new(DataSource::Alpaca, "AAPL"), &ctx);
        let chart = workspace.charts.last_mut().expect("chart");
        chart.candles = vec![candle(1_000, close)];
        chart.last_data_ms = Some(crate::clock::now_ms());
        workspace
    }

    fn book_quote(workspace: &ChartWorkspace, quote: WatchlistQuote) {
        let key = InstrumentId::new(DataSource::Alpaca, "AAPL").key();
        workspace
            .quote_book
            .apply(HashMap::from([(key.clone(), quote)]));
        workspace
            .quote_book
            .note_received([(key, crate::clock::now_ms())]);
    }

    #[test]
    fn a_daily_alpaca_chart_never_prices_paper_with_its_late_close() {
        let mut workspace = workspace_with_alpaca_chart(Timeframe::DAY_1, 150.0);
        assert_eq!(synced_last(&mut workspace, "AAPL"), None);
    }

    #[test]
    fn a_daily_alpaca_chart_is_priced_from_the_real_time_snapshot() {
        let mut workspace = workspace_with_alpaca_chart(Timeframe::DAY_1, 150.0);
        book_quote(&workspace, snapshot(Some(151.5), Freshness::Live));
        assert_eq!(synced_last(&mut workspace, "AAPL"), Some(151.5));
    }

    #[test]
    fn a_stale_snapshot_does_not_price_a_daily_alpaca_chart() {
        let mut workspace = workspace_with_alpaca_chart(Timeframe::DAY_1, 150.0);
        book_quote(&workspace, snapshot(Some(151.5), Freshness::Stale));
        assert_eq!(synced_last(&mut workspace, "AAPL"), None);
    }

    #[test]
    fn an_intraday_alpaca_chart_still_prices_paper_with_its_own_close() {
        let mut workspace = workspace_with_alpaca_chart(Timeframe::HOUR_1, 150.0);
        book_quote(&workspace, snapshot(Some(151.5), Freshness::Live));
        // Weekends and nights read as closed but current: the close still prices the order.
        assert_eq!(synced_last(&mut workspace, "AAPL"), Some(150.0));
    }

    #[test]
    fn a_chart_on_screen_prices_an_order_from_elsewhere_with_the_panel_closed() {
        let mut workspace = workspace_with_alpaca_chart(Timeframe::HOUR_1, 150.0);
        let mut host = PaperHost::load(workspace.store.clone());
        assert!(!workspace.trade.panel_visible);
        workspace.sync_paper_quotes(&mut host);
        assert!(host.snapshot().quotes.is_empty(), "nothing is held on it");

        // The feed's price is of a round before the chart's.
        let market = InstrumentId::new(DataSource::Alpaca, "AAPL");
        let quote = snapshot(Some(140.0), Freshness::Live);
        workspace
            .quote_book
            .apply(HashMap::from([(market.key(), quote)]));
        workspace
            .quote_book
            .note_received([(market.key(), crate::clock::now_ms() - 4_000)]);
        let instrument = PaperInstrument::chart("AAPL", "AAPL", DataSource::Alpaca);
        host.price_now(&instrument, &workspace.quote_book, crate::clock::now_ms());
        let priced = &host.snapshot().quotes[&instrument.key];
        assert_eq!(priced.last, Some(150.0));
    }

    #[test]
    fn a_biquote_order_fills_from_the_quote_only_while_the_market_is_open() {
        use crate::model::paper::{
            PaperAccountSettings, PaperOrderRequest, PaperOrderSide, PaperOrderStatus,
            PaperOrderType, PaperTimeInForce,
        };

        for (freshness, filled) in [(Freshness::Live, true), (Freshness::MarketClosed, false)] {
            let mut workspace = empty_workspace(7);
            workspace.shared_timeframe = Timeframe::MINUTE_1;
            let market = InstrumentId::new(DataSource::Biquote, "BTCUSD");
            workspace.add_chart_for(&market, &egui::Context::default());
            let chart = workspace.charts.last_mut().expect("chart");
            // The chart's own close is not the price an order takes.
            chart.candles = vec![candle(1_000, 100.0)];
            chart.last_data_ms = Some(crate::clock::now_ms());
            let instrument = ChartWorkspace::paper_instrument(chart);

            let mut host = PaperHost::load(workspace.store.clone());
            workspace.trade.panel_visible = true;
            let account_id = host
                .create_account(
                    "Main",
                    PaperCurrency::Usd,
                    100_000.0,
                    PaperAccountSettings::default(),
                )
                .expect("account");
            let quote = WatchlistQuote {
                timestamp_ms: Some(crate::clock::now_ms()),
                ..snapshot(Some(120.0), freshness)
            };
            workspace
                .quote_book
                .apply(HashMap::from([(market.key(), quote)]));
            workspace
                .quote_book
                .note_received([(market.key(), crate::clock::now_ms())]);
            workspace.sync_paper_quotes(&mut host);
            host.submit(PaperOrderRequest {
                account_id,
                instrument,
                side: PaperOrderSide::Buy,
                kind: PaperOrderType::Market,
                quantity: 0.5,
                limit_price: None,
                stop_price: None,
                time_in_force: PaperTimeInForce::GoodTilCanceled,
                take_profit: None,
                stop_loss: None,
            })
            .expect("order taken");

            let book = host.snapshot();
            assert_eq!(book.positions.len(), usize::from(filled), "{freshness:?}");
            assert_eq!(
                book.fills.first().map(|fill| fill.price.round()),
                filled.then_some(120.0),
                "{freshness:?}"
            );
            assert_eq!(
                book.orders[0].status == PaperOrderStatus::Filled,
                filled,
                "{freshness:?}"
            );
        }
    }

    #[test]
    fn paper_ticket_reference_follows_the_replay_slice() {
        let candles = vec![
            candle(1_000, 10.0),
            candle(2_000, 20.0),
            candle(3_000, 30.0),
        ];
        assert_eq!(
            displayed_candles(&candles, None).last().unwrap().close,
            30.0
        );
        assert_eq!(
            displayed_candles(&candles, Some(2_500))
                .last()
                .unwrap()
                .close,
            20.0
        );
        assert!(displayed_candles(&candles, Some(500)).is_empty());
    }
}
