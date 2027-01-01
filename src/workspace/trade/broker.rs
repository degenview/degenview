//! Live trading in a workspace: which broker a tab trades at, what each chart may do there, and what
//! the charts' live lines and pills ask for.
//!
//! The rules (which chart is a broker's market, when orders are refused and why) are pure
//! (`model::broker::chart`); this file reads the broker's snapshot and fills each chart card with what
//! it should draw, then acts on what the card reports. Nothing here places or changes an order: it
//! opens the ticket, the edit sheet or the cancel question, each of which shows what will be sent.

use crate::i18n::tr;
use std::sync::Arc;

use degenview_brokers::{Decimal, MarketRef, Side};
use eframe::egui;

use crate::model::broker::chart::Unavailable;
use crate::model::broker::prefs::BrokerPrefs;
use crate::model::broker::ticket::{self as rules};
use crate::model::broker::venue::TradingVenue;
use crate::model::chart::context::{LiveFacts, LiveOrderRequest, PaperAccess};
use crate::model::chart::kind::ChartType;
use crate::trading::backend::TradingBackend;
use crate::trading::model::{MarketAccess, OrderClass};
use crate::ui::broker::chart_trading::{BrokerOverlayAction, OrderLine, position_lines};
use crate::ui::broker::panel::{self, PanelContext};
use crate::ui::theme;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use degenview_brokers::model::ticket::TicketKind;

impl ChartWorkspace {
    /// The venue of the broker this tab trades at, and how the user trades there.
    fn active_broker(&self) -> Option<(Arc<dyn TradingBackend>, BrokerPrefs)> {
        let hub = self.trade.hub.as_ref()?;
        let prefs = hub.prefs(self.trade.venue)?;
        Some((hub.backend(self.trade.venue)?, prefs))
    }

    /// What the orders panel is told about the tab's broker besides the venue itself.
    pub(in crate::workspace) fn broker_panel_context(&self) -> Option<PanelContext> {
        let (_, prefs) = self.active_broker()?;
        Some(PanelContext {
            confirm_single_cancel: prefs.confirm_single_cancel,
        })
    }

    /// A replay's prices are history: no live order may be started, changed or sent from one.
    pub(in crate::workspace) fn replay_blocks_trading(&self) -> bool {
        self.replay.is_engaged()
    }

    fn broker_market(chart: &Chart) -> Option<MarketRef> {
        chart.is_market().then(|| MarketRef {
            source: chart.source.watchlist_slug().to_lowercase(),
            symbol: chart.symbol.clone(),
        })
    }

    /// Whether a click on this chart's prices would be a market price: not on a chart type whose
    /// bars are constructed.
    fn prices_are_constructed(chart: &Chart) -> bool {
        let chart_type = chart.chart.effective_chart_type(chart.source);
        chart_type.is_synthetic() || chart_type == ChartType::HeikinAshi
    }

    /// Fills each chart card's live inputs: the header pills, the broker's bid and ask, and a line for
    /// each working order. Runs every frame; costs nothing when the tab is on paper.
    pub(in crate::workspace) fn configure_broker_cards(&mut self) {
        let Some((backend, prefs)) = self.active_broker() else {
            for chart in &mut self.charts {
                let live = &mut chart.chart.live;
                if live.show_lines || live.order_entry.is_some() {
                    live.show_lines = false;
                    live.order_entry = None;
                    live.lines.clear();
                    live.positions.clear();
                    live.bid = None;
                    live.ask = None;
                }
            }
            return;
        };
        let show_lines = prefs.show_on_charts;
        let broker_name = backend.info().name;
        let replay = self.replay_blocks_trading();
        let review_closed = replay && self.trade.sheet.close_review();
        if (replay && self.trade.broker_panel.close_order_entry()) || review_closed {
            self.say(
                tr!("A replay started, so the live order was closed unsent."),
                true,
            );
        }
        for chart in &mut self.charts {
            let market = Self::broker_market(chart);
            let reason = backend.chart_unavailable(market.as_ref(), replay);
            let lines = market
                .as_ref()
                .and_then(|market| backend.chart_lines(market));
            let live = &mut chart.chart.live;
            live.broker_name.clone_from(&broker_name);
            // Pills appear on the broker's own markets, greyed with the reason when orders are not
            // possible right now; a chart of anything else is left alone.
            live.order_entry = match reason {
                None => Some(Ok(())),
                Some(
                    Unavailable::NotAMarket
                    | Unavailable::OtherSource
                    | Unavailable::UnknownMarket
                    | Unavailable::ReadOnly,
                ) => None,
                Some(reason) => Some(Err(reason)),
            };
            let (Some(market), Some(lines)) = (market.as_ref(), lines) else {
                live.show_lines = false;
                live.lines.clear();
                live.positions.clear();
                live.bid = None;
                live.ask = None;
                continue;
            };
            live.price_increment = lines.price_increment;
            let format = |price: Decimal| {
                lines.price_increment.map_or_else(
                    || rules::display(price),
                    |increment| rules::price_at(price, increment),
                )
            };
            if live.order_entry.is_some() {
                let quote = backend.quote(market);
                live.bid = quote.as_ref().and_then(|q| q.bid).map(format);
                live.ask = quote.as_ref().and_then(|q| q.ask).map(format);
            } else {
                live.bid = None;
                live.ask = None;
            }
            live.show_lines = show_lines;
            live.positions = lines
                .positions
                .into_iter()
                .flat_map(position_lines)
                .collect();
            live.lines = lines
                .orders
                .into_iter()
                .filter_map(|order| {
                    Some(OrderLine {
                        price: order.price.to_string().parse().ok()?,
                        id: order.id,
                        side: order.side,
                        tag: order.tag.to_owned(),
                        price_text: order.price_text,
                        remaining_text: order.remaining_text,
                        tint: match order.side {
                            Side::Buy => theme::up(),
                            Side::Sell => theme::down(),
                        },
                        note: order.note,
                        can_edit: order.can_edit,
                        can_cancel: order.can_cancel,
                    })
                })
                .collect();
        }
    }

    /// Whether the menu offers paper orders on this chart: never on a live venue's tab, which
    /// includes one that is only read and so offers no live orders either.
    pub(in crate::workspace) fn menu_paper_access(&self, chart: &Chart) -> PaperAccess {
        if matches!(self.trade.venue, TradingVenue::Broker(_)) {
            PaperAccess::Unsupported
        } else {
            Self::paper_access(chart)
        }
    }

    /// What the context menu needs to offer live orders on this chart, when a broker is active.
    pub(in crate::workspace) fn live_facts(&self, chart: &Chart) -> Option<LiveFacts> {
        let (backend, _) = self.active_broker()?;
        // Nothing is ordered through a venue that is only read, so the menu offers nothing.
        if backend.read_only() {
            return None;
        }
        let market = Self::broker_market(chart);
        let unavailable = backend.chart_unavailable(market.as_ref(), self.replay_blocks_trading());
        let rules = market
            .as_ref()
            .and_then(|market| match backend.market(market) {
                MarketAccess::Ready(rules) => Some(*rules),
                MarketAccess::Unavailable(_) => None,
            });
        let allows = |class| rules.as_ref().is_none_or(|rules| rules.caps.allows(class));
        Some(LiveFacts {
            broker_name: backend.info().name,
            unavailable,
            price_increment: rules.as_ref().map(|rules| rules.price_increment),
            market: allows(OrderClass::Market),
            limit: allows(OrderClass::Limit),
            stop_limit: allows(OrderClass::StopLimit),
            constructed: Self::prices_are_constructed(chart),
        })
    }

    /// Starts an order in the sheet for this chart's market, filled in as the menu or a pill asks.
    /// Refused, with the reason, whenever an order could not be placed from this chart.
    pub(in crate::workspace) fn open_live_ticket(
        &mut self,
        chart_index: usize,
        request: LiveOrderRequest,
    ) {
        let Some((backend, prefs)) = self.active_broker() else {
            self.say(tr!("Choose a broker in the trading panel first."), true);
            return;
        };
        let market = Self::broker_market(&self.charts[chart_index]);
        if let Some(reason) =
            backend.chart_unavailable(market.as_ref(), self.replay_blocks_trading())
        {
            self.say(reason.text(), true);
            return;
        }
        let class = match request.kind {
            TicketKind::Market => OrderClass::Market,
            TicketKind::Limit => OrderClass::Limit,
            TicketKind::StopLimit => OrderClass::StopLimit,
        };
        self.start_order(request.side, Some(class), request.price);
        if request.kind == TicketKind::Market && request.side == Side::Buy {
            self.trade.sheet.draft.spend_in_quote = prefs.spend_in_quote_by_default;
        }
    }

    /// Acts on what the charts' live lines reported: ask to cancel, or open the edit sheet. Neither
    /// changes anything until the user has confirmed it there.
    pub(in crate::workspace) fn apply_broker_overlay_actions(
        &mut self,
        actions: Vec<BrokerOverlayAction>,
    ) {
        let Some((backend, prefs)) = self.active_broker() else {
            return;
        };
        for action in actions {
            match action {
                BrokerOverlayAction::Cancel(order) => {
                    self.trade.broker_panel.cancel_one(
                        backend.broker_commands(),
                        prefs.confirm_single_cancel,
                        order,
                    );
                }
                BrokerOverlayAction::ProposeEdit { id: order, price } => {
                    self.begin_broker_edit(&*backend, &order, Some(price));
                }
                BrokerOverlayAction::Open(order) => self.begin_broker_edit(&*backend, &order, None),
            }
        }
    }

    fn begin_broker_edit(
        &mut self,
        backend: &dyn TradingBackend,
        order: &str,
        price: Option<Decimal>,
    ) {
        if self.replay_blocks_trading() {
            self.say(Unavailable::InReplay.text(), true);
            return;
        }
        if !self
            .trade
            .broker_panel
            .begin_edit(backend.broker_commands(), order, price)
        {
            self.say(tr!("That order is no longer working."), true);
        }
    }

    /// Draws the ticket, the edit sheet and the cancel question when the panel (which normally does)
    /// is closed, and passes on what it has to say. The answer to a cancel comes after its question
    /// is gone, and maybe after the tab went to another venue.
    pub(in crate::workspace) fn show_broker_dialogs(&mut self, ctx: &egui::Context) {
        panel::poll_flights(ctx, &mut self.trade.broker_panel);
        if self.trade.panel_visible {
            return;
        }
        if self.trade.broker_panel.has_dialog()
            && let Some((backend, _)) = self.active_broker()
        {
            panel::dialogs_only(ctx, &mut self.trade.broker_panel, &*backend);
        }
        // The panel shows its own message; with it closed the tab's notice does.
        if let Some((text, error)) = self.trade.broker_panel.take_notice() {
            self.say(text, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::service::work_queue::wait_until;
    use std::sync::{Mutex, OnceLock};

    use degenview_brokers::coinbase::fake::{CoinbaseExchange, credentials, generate_key_pem};
    use degenview_brokers::{
        BrokerId, MemorySecretStore, OrderDraft, OrderKind, OrderStatus, ProductId, Status,
        TimeInForce,
    };
    use eframe::egui;

    use super::*;
    use crate::host::broker::{BrokerHost, store_journal, test_support};
    use crate::host::paper::PaperHost;
    use crate::host::trading::TradingHub;
    use crate::model::broker::venue::TradingVenue;
    use crate::ui::render_tests::Clicker;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::lock::lock;
    use degenview_market_core::{DataSource, InstrumentId};

    const ID: BrokerId = BrokerId::new("coinbase");

    /// The host every test here shares, the mock exchange it talks to, and the hub over it.
    type Shared = (Arc<BrokerHost>, CoinbaseExchange, Arc<TradingHub>);

    /// One mock exchange and one host for every test here (the host is process-wide by design),
    /// so the tests take turns.
    fn shared() -> (&'static Shared, std::sync::MutexGuard<'static, ()>) {
        static HOST: OnceLock<Shared> = OnceLock::new();
        static TURN: Mutex<()> = Mutex::new(());
        let turn = lock(&TURN);
        let pair = HOST.get_or_init(|| {
            let exchange = CoinbaseExchange::start();
            let store = Arc::new(Mutex::new(crate::store::Store::open_in_memory().unwrap()));
            let env = test_support::env(&exchange);
            let host = BrokerHost::new(
                Arc::new(MemorySecretStore::new()),
                Arc::new(store_journal(store.clone())),
                Some(store.clone()),
                env,
                test_support::runtime,
            );
            host.adopt(ID, credentials(&generate_key_pem()))
                .wait()
                .unwrap();
            let paper = Arc::new(Mutex::new(PaperHost::load(store.clone())));
            let hub = TradingHub::new(host.clone(), paper, Some(store));
            (host, exchange, hub)
        });
        wait("live", || {
            pair.0
                .snapshot(ID)
                .is_some_and(|s| s.status == Status::Live)
        });
        (pair, turn)
    }

    #[track_caller]
    fn wait(what: &str, ready: impl FnMut() -> bool) {
        wait_until(&format!("timed out waiting for {what}"), ready);
    }

    fn limit(side: Side, price: &str) -> OrderDraft {
        OrderDraft {
            product: ProductId::new("BTC-USD"),
            side,
            kind: OrderKind::Limit {
                base_size: "0.001".parse().unwrap(),
                price: price.parse().unwrap(),
                tif: TimeInForce::GoodTilCancelled,
                post_only: false,
            },
        }
    }

    /// A workspace with a broker's chart and another source's, trading at the broker.
    fn workspace(hub: &Arc<TradingHub>) -> ChartWorkspace {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Coinbase, "BTC-USD"), &ctx);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        workspace.trade.venue = TradingVenue::Broker(ID);
        workspace.set_trading_hub(hub);
        workspace
    }

    #[test]
    fn a_tab_on_paper_draws_no_live_trading_and_a_live_tab_draws_only_its_brokers_markets() {
        let ((host, _, hub), _turn) = shared();
        let mut workspace = workspace(hub);
        workspace.trade.venue = TradingVenue::Paper;
        workspace.configure_broker_cards();
        assert!(
            workspace
                .charts
                .iter()
                .all(|c| !c.chart.live.show_lines && c.chart.live.order_entry.is_none())
        );

        workspace.trade.venue = TradingVenue::Broker(ID);
        let runtime = host.runtime(ID).unwrap();
        let placed = runtime
            .submit(
                limit(Side::Buy, "87654.32"),
                crate::host::broker::account_of(&runtime),
            )
            .wait()
            .unwrap();
        wait("the order in the snapshot", || {
            host.snapshot(ID)
                .unwrap()
                .orders
                .iter()
                .any(|v| v.order.id == placed.order_id)
        });
        workspace.configure_broker_cards();
        let coinbase = &workspace.charts[0].chart.live;
        assert_eq!(
            coinbase.order_entry,
            Some(Ok(())),
            "orders can be placed from the broker's own chart"
        );
        assert!(coinbase.show_lines);
        let line = coinbase
            .lines
            .iter()
            .find(|l| l.id == placed.order_id.as_str())
            .expect("the order is a line");
        assert_eq!(line.price_text, "87,654.32");
        assert_eq!(line.remaining_text, "0.001");
        assert_eq!(line.side, Side::Buy);
        assert!(line.can_edit && line.can_cancel);
        // A chart of another source is left alone: no pills, no lines.
        let other = &workspace.charts[1].chart.live;
        assert_eq!(other.order_entry, None);
        assert!(other.lines.is_empty());
    }

    #[test]
    fn a_replay_greys_the_pills_refuses_a_ticket_and_closes_one_that_is_open() {
        let ((_, _, hub), _turn) = shared();
        let mut workspace = workspace(hub);
        workspace.configure_broker_cards();
        assert_eq!(workspace.charts[0].chart.live.order_entry, Some(Ok(())));
        let request = || LiveOrderRequest {
            side: Side::Buy,
            kind: TicketKind::Market,
            price: None,
        };
        workspace.open_live_ticket(0, request());
        assert!(
            workspace.trade.sheet_visible,
            "outside replay the order starts in the sheet"
        );
        assert_eq!(workspace.trade.sheet.draft.side, Side::Buy);
        assert_eq!(workspace.trade.sheet.draft.class, OrderClass::Market);

        workspace.replay.start(1, "BTC-USD", vec![1, 2, 3], None);
        assert!(workspace.replay.is_active());
        workspace.configure_broker_cards();
        assert_eq!(
            workspace.charts[0].chart.live.order_entry,
            Some(Err(Unavailable::InReplay)),
            "the pills stay, greyed, with the reason"
        );
        workspace.trade.sheet_visible = false;
        workspace.open_live_ticket(0, request());
        assert!(
            !workspace.trade.sheet_visible,
            "and no order can be started during one"
        );
        // Editing from a line is refused too.
        let order = OrderId::new("anything");
        workspace.apply_broker_overlay_actions(vec![BrokerOverlayAction::Open(
            order.as_str().to_owned(),
        )]);
        assert!(!workspace.trade.broker_panel.has_dialog());
    }

    use degenview_brokers::OrderId;

    #[test]
    fn a_line_cancelled_or_dragged_asks_first_and_the_line_stays_until_the_broker_answers() {
        let ((host, exchange, hub), _turn) = shared();
        let mut workspace = workspace(hub);
        let runtime = host.runtime(ID).unwrap();
        let placed = runtime
            .submit(
                limit(Side::Sell, "99999.00"),
                crate::host::broker::account_of(&runtime),
            )
            .wait()
            .unwrap();
        wait("the order", || {
            host.snapshot(ID)
                .unwrap()
                .orders
                .iter()
                .any(|v| v.order.id == placed.order_id)
        });
        let cancels = || {
            exchange.rest.with_state(|s| {
                s.requests_seen
                    .iter()
                    .filter(|r| r.contains("batch_cancel"))
                    .count()
            })
        };
        let edits = || {
            exchange.rest.with_state(|s| {
                s.requests_seen
                    .iter()
                    .filter(|r| r.ends_with("/orders/edit"))
                    .count()
            })
        };
        let (before_cancels, before_edits) = (cancels(), edits());

        // Dragging a line proposes: the edit sheet opens and nothing is sent.
        workspace.apply_broker_overlay_actions(vec![BrokerOverlayAction::ProposeEdit {
            id: placed.order_id.as_str().to_owned(),
            price: "99000.00".parse().unwrap(),
        }]);
        assert!(
            workspace.trade.broker_panel.has_dialog(),
            "the proposed change is shown for approval"
        );
        assert_eq!(
            edits(),
            before_edits,
            "nothing is changed by dropping a line"
        );
        workspace.trade.broker_panel.close_order_entry();

        // ✕ cancels (single cancels do not ask by default): the request goes out, the line stays.
        workspace.apply_broker_overlay_actions(vec![BrokerOverlayAction::Cancel(
            placed.order_id.as_str().to_owned(),
        )]);
        wait("the cancel request", || cancels() == before_cancels + 1);
        wait("the broker's answer", || {
            host.snapshot(ID).unwrap().orders.iter().any(|v| {
                v.order.id == placed.order_id
                    && v.order.status == degenview_brokers::OrderStatus::CancelQueued
            })
        });
        workspace.configure_broker_cards();
        let line = workspace.charts[0]
            .chart
            .live
            .lines
            .iter()
            .find(|l| l.id == placed.order_id.as_str())
            .expect("the line stays until the broker confirms");
        assert_eq!(line.note, Some("cancel requested"));
        assert!(
            !line.can_cancel && !line.can_edit,
            "nothing more can be asked of it"
        );
    }

    /// The cross beside an order in the order sheet follows the user's choice, as the panel's and the
    /// chart's do. The question is drawn with the panel closed, names the order, and only its answer
    /// cancels.
    #[test]
    fn the_cross_in_the_order_sheet_asks_when_the_user_wants_to_be_asked() {
        let ((host, exchange, hub), _turn) = shared();
        let mut workspace = workspace(hub);
        workspace.trade.sheet_visible = true;
        let on_coinbase = workspace.charts[0].id;
        workspace.focus_chart(on_coinbase);
        let runtime = host.runtime(ID).unwrap();
        let has_status = |id: &OrderId, status| {
            let snapshot = host.snapshot(ID).unwrap();
            let mut orders = snapshot.orders.iter().map(|view| &view.order);
            orders.any(|order| order.id == *id && order.status == status)
        };
        let place = |price| {
            let account = crate::host::broker::account_of(&runtime);
            let placed = runtime.submit(limit(Side::Buy, price), account).wait();
            let id = placed.unwrap().order_id;
            wait("the order", || has_status(&id, OrderStatus::Open));
            id
        };
        let cancels = || {
            exchange.rest.with_state(|s| {
                let is_cancel = |r: &&String| r.contains("batch_cancel");
                s.requests_seen.iter().filter(is_cancel).count()
            })
        };
        let venue = TradingVenue::Broker(ID);
        let chosen = hub.prefs(venue).unwrap();
        let ask = |asks| {
            let mut prefs = chosen.clone();
            prefs.confirm_single_cancel = asks;
            hub.set_prefs(venue, prefs);
        };
        let mut screen = Clicker::new(egui::vec2(480.0, 1_600.0));
        let mut draw = |workspace: &mut ChartWorkspace, click: Option<egui::Pos2>| {
            let mut body = |ui: &mut egui::Ui| {
                workspace.show_trade_sheet(ui);
                workspace.show_broker_dialogs(ui.ctx());
            };
            if let Some(at) = click {
                screen.click_at(at, &mut body);
            }
            // A question is on the screen for long enough to be read.
            for _ in 0..8 {
                screen.frame(Vec::new(), &mut body);
            }
            let cross_of = |row: &str| {
                let y = screen.rects_of(row).first()?.center().y;
                let crosses = screen.buttons("Cancel this order");
                let cross = crosses
                    .iter()
                    .find(|(at, on)| *on && at.y_range().contains(y));
                cross.map(|(at, _)| at.center())
            };
            let crosses = ["0.001 @ 81,234", "0.001 @ 81,235"].map(cross_of);
            let answers = ["Keep", "Cancel 1 order"].map(|name| {
                let button = screen.buttons(name).first().copied();
                button.map(|(at, _)| at.center())
            });
            (crosses, answers, screen.words())
        };

        let refuse = |reason: Option<&str>| {
            let reason = reason.map(str::to_owned);
            exchange.rest.with_state(|s| s.cancel_failure = reason);
        };

        ask(true);
        let before = cancels();
        let order = place("81234.00");
        for (answer, refusal, sent, told) in [
            (0, None, 0, None),
            (
                1,
                Some("NOT_ALLOWED_TO_CANCEL"),
                1,
                Some("cannot be cancelled"),
            ),
            (1, None, 2, Some("Cancel requested")),
        ] {
            refuse(refusal);
            let sent_before = cancels();
            let mut crosses = [None; 2];
            wait("the cross", || {
                crosses = draw(&mut workspace, None).0;
                crosses[0].is_some()
            });
            let (_, answers, words) = draw(&mut workspace, crosses[0]);
            assert!(!workspace.trade.panel_visible);
            assert!(
                words.iter().any(|word| word == "Buy 0.001 BTC-USD"),
                "the question names the order: {words:?}"
            );
            assert_eq!(cancels(), sent_before, "nothing is sent before the answer");
            workspace.context.notice = None;
            draw(&mut workspace, Some(answers[answer].expect("a button")));
            assert!(!workspace.trade.broker_panel.cancel_ask_open());
            wait("the cancel request", || cancels() == before + sent);
            // What came of it is told with the panel closed and the question gone.
            if let Some(told) = told {
                wait("the broker's answer", || {
                    draw(&mut workspace, None);
                    let notice = workspace.context.notice.as_ref();
                    notice.is_some_and(|n| n.text.contains(told) && n.error == refusal.is_some())
                });
            }
            if sent < 2 {
                assert!(has_status(&order, OrderStatus::Open), "the order is kept");
            }
        }
        wait("the order to change", || {
            !has_status(&order, OrderStatus::Open)
        });

        ask(false);
        let order = place("81235.00");
        let (crosses, _, words) = draw(&mut workspace, None);
        let cross = crosses[1].unwrap_or_else(|| panic!("no cross among {words:?}"));
        draw(&mut workspace, Some(cross));
        assert!(!workspace.trade.broker_panel.cancel_ask_open());
        wait("the cancel without a question", || cancels() == before + 3);
        wait("the order to change", || {
            !has_status(&order, OrderStatus::Open)
        });
        hub.set_prefs(venue, chosen.clone());
    }

    #[test]
    fn a_venue_that_only_reads_offers_neither_live_nor_paper_orders_in_the_menu() {
        let ((_, _, hub), _turn) = shared();
        let mut workspace = workspace(hub);
        workspace.trade.venue = TradingVenue::Broker(degenview_brokers::bingx::perp::ID);
        assert!(workspace.live_facts(&workspace.charts[0]).is_none());
        assert_eq!(
            workspace.menu_paper_access(&workspace.charts[0]),
            PaperAccess::Unsupported
        );
    }

    #[test]
    fn the_menu_sees_live_facts_only_on_a_live_tab() {
        let ((_, _, hub), _turn) = shared();
        let mut workspace = workspace(hub);
        workspace.trade.venue = TradingVenue::Paper;
        assert!(workspace.live_facts(&workspace.charts[0]).is_none());
        workspace.trade.venue = TradingVenue::Broker(ID);
        let facts = workspace.live_facts(&workspace.charts[0]).unwrap();
        assert_eq!(facts.broker_name, "Coinbase");
        assert_eq!(facts.unavailable, None);
        assert_eq!(facts.price_increment, Some("0.01".parse().unwrap()));
        let other = workspace.live_facts(&workspace.charts[1]).unwrap();
        assert_eq!(
            other.unavailable,
            Some(Unavailable::OtherSource),
            "never traded on a similar market"
        );
    }
}
