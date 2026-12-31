use super::*;
use crate::model::chart;
use crate::model::chart::context::{QuickOrder, Target};
use crate::model::paper::{PaperOrderSide, PaperOrderType};
use crate::model::pine::command::NewScript;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::{Anchor, IndicatorKey, Tool};
use degenview_market_core::Kline;
use eframe::egui::{OutputCommand, pos2, vec2};

struct Rig {
    workspace: ChartWorkspace,
    host: PaperHost,
    ctx: Context,
}

fn kline(index: i64, close: f64) -> Kline {
    Kline {
        open_time: index * 86_400_000,
        close_time: (index + 1) * 86_400_000 - 1,
        open: close,
        high: close + 5.0,
        low: close - 5.0,
        close,
        volume: 10.0,
    }
}

impl Rig {
    fn new() -> Self {
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let book = WatchlistQuoteBook::default();
        let workspace = ChartWorkspace::empty(
            1,
            Timeframe::DAY_1,
            Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
            book.clone(),
            WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
            store.clone(),
        );
        Self {
            workspace,
            host: PaperHost::load(store),
            ctx: Context::default(),
        }
    }

    /// A chart of `symbol` whose last close is `last`.
    fn chart(&mut self, symbol: &str, last: f64) -> u64 {
        let id = self
            .workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &self.ctx)
            .chart_id;
        let chart = self.chart_mut(id);
        chart.candles = (0..10).map(|index| kline(index, last)).collect();
        id
    }

    /// A second chart of a market a chart already shows.
    fn another_chart(&mut self, symbol: &str, last: f64) -> u64 {
        self.workspace
            .add_chart_with_symbol(symbol, DataSource::Binance, &self.ctx);
        let id = self.workspace.charts.last().expect("added").id;
        self.chart_mut(id).candles = (0..10).map(|index| kline(index, last)).collect();
        id
    }

    fn chart_mut(&mut self, id: u64) -> &mut Chart {
        self.workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == id)
            .expect("chart")
    }

    fn request(price: Option<f64>, time_ms: Option<i64>) -> ContextRequest {
        ContextRequest {
            at: pos2(300.0, 200.0),
            time_ms,
            price,
            target: Target::Background,
            button: None,
        }
    }

    /// Opens the menu on `chart` and returns its snapshot.
    fn open(&mut self, chart: u64, price: f64) -> ChartContext {
        self.workspace
            .open_context_menu(chart, Self::request(Some(price), Some(5 * 86_400_000)));
        self.workspace
            .context
            .menu
            .as_ref()
            .expect("menu opened")
            .context
            .clone()
    }

    fn run(&mut self, context: ChartContext, command: Command) -> Vec<WorkspaceAction> {
        self.workspace
            .run_context_command(&self.ctx, &mut self.host, context, command)
    }

    fn copied(&self) -> Vec<String> {
        self.ctx.output(|output| {
            output
                .commands
                .iter()
                .filter_map(|command| match command {
                    OutputCommand::CopyText(text) => Some(text.clone()),
                    _ => None,
                })
                .collect()
        })
    }

    fn drawing_ids(&self, chart: u64) -> Vec<u64> {
        self.workspace
            .charts
            .iter()
            .find(|candidate| candidate.id == chart)
            .expect("chart")
            .drawings
            .iter()
            .map(Drawing::id)
            .collect()
    }

    fn message(&self) -> Option<(String, bool)> {
        self.workspace
            .context
            .notice
            .as_ref()
            .map(|notice| (notice.text.clone(), notice.error))
    }

    fn with_account(mut self) -> Self {
        self.host.ensure_default_account().expect("account");
        self
    }
}

fn rectangle(id: u64, time_ms: i64) -> Drawing {
    Drawing::build(
        Tool::Rectangle,
        id,
        &[
            Anchor {
                time_ms,
                price: 100.0,
            },
            Anchor {
                time_ms: time_ms + 10,
                price: 110.0,
            },
        ],
        Tool::Rectangle.default_style(),
    )
    .expect("rectangle")
}

#[test]
fn the_snapshot_keeps_the_chart_the_price_and_the_time_of_the_click() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let context = rig.open(first, 118_150.99);
    assert_eq!(context.chart_id, first);
    assert_eq!(context.symbol, "BTCUSDT");
    assert_eq!(context.price, Some(118_150.99));
    assert_eq!(context.time_ms, Some(5 * 86_400_000));
    assert_ne!(context.chart_id, second);
    // The right-clicked chart takes focus.
    assert_eq!(rig.workspace.focused, Some(first));
    assert!(rig.workspace.context_menu_open());
}

#[test]
fn a_new_right_click_replaces_the_open_menu() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    rig.open(first, 1.0);
    let serial = rig.workspace.context.menu.as_ref().unwrap().serial;
    let context = rig.open(second, 2.0);
    assert_eq!(context.chart_id, second);
    assert!(rig.workspace.context.menu.as_ref().unwrap().serial > serial);
}

#[test]
fn a_click_on_a_missing_chart_opens_nothing() {
    let mut rig = Rig::new();
    rig.workspace
        .open_context_menu(99, Rig::request(Some(1.0), None));
    assert!(!rig.workspace.context_menu_open());
}

#[test]
fn copy_price_copies_a_bare_number_from_the_click_not_the_pointer() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 118_150.99);
    rig.run(context, Command::CopyPrice);
    assert_eq!(rig.copied(), ["118150.99"]);
}

#[test]
fn a_closed_chart_is_refused_with_a_message_and_nothing_changes() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let context = rig.open(first, 100.0);
    rig.workspace.charts.retain(|chart| chart.id != first);
    rig.run(context, Command::RemoveDrawings);
    assert_eq!(rig.workspace.tools.removal_asked(), None);
    let (text, error) = rig.message().expect("a message");
    assert!(error);
    assert!(text.contains("closed"), "{text}");
    assert!(rig.workspace.charts.iter().any(|chart| chart.id == second));
}

#[test]
fn a_chart_that_switched_market_is_refused() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 100.0);
    rig.chart_mut(chart).symbol = "ETHUSDT".to_owned();
    rig.run(context, Command::CopyPrice);
    assert!(rig.copied().is_empty());
    assert!(rig.message().is_some_and(|(_, error)| error));
}

#[test]
fn add_alert_prefills_the_editor_and_creates_nothing() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 118_150.99);
    let actions = rig.run(context, Command::AddAlert);
    assert!(actions.is_empty(), "opening the editor saves nothing");
    let mut saved = Vec::new();
    let mut output = rig.ctx.run_ui(egui::RawInput::default(), |ui| {
        saved = rig.workspace.show_alert_editor(ui.ctx());
    });
    output.textures_delta.clear();
    assert!(
        saved
            .iter()
            .all(|action| !matches!(action, WorkspaceAction::SavePriceAlert { .. }))
    );
    let editor = rig.workspace.alerts.editor().expect("editor open");
    assert_eq!(editor.draft.target, "118150.99");
    assert_eq!(
        editor.draft.direction,
        crate::model::alert::draft::Direction::Above
    );
    assert_eq!(editor.draft.asset().symbol, "BTC");
}

#[test]
fn an_alert_below_the_market_crosses_downward() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 80.0);
    rig.run(context, Command::AddAlert);
    let mut output = rig.ctx.run_ui(egui::RawInput::default(), |ui| {
        rig.workspace.show_alert_editor(ui.ctx());
    });
    output.textures_delta.clear();
    let editor = rig.workspace.alerts.editor().expect("editor open");
    assert_eq!(
        editor.draft.direction,
        crate::model::alert::draft::Direction::Below
    );
    assert_eq!(editor.draft.target, "80.00");
}

#[test]
fn add_alert_is_refused_for_a_market_without_alerts() {
    let mut rig = Rig::new();
    let id = rig
        .workspace
        .add_chart_for(
            &InstrumentId::new(DataSource::CoinMarketCap, "fear-greed"),
            &rig.ctx,
        )
        .chart_id;
    rig.chart_mut(id).candles = vec![kline(0, 50.0)];
    let context = rig.open(id, 50.0);
    rig.run(context, Command::AddAlert);
    assert!(rig.workspace.alerts.take_request().is_none());
    assert!(rig.message().is_some_and(|(_, error)| error));
}

#[test]
fn a_quick_order_starts_the_order_in_the_sheet_and_places_no_order() {
    let mut rig = Rig::new().with_account();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 120.0);
    rig.run(
        context,
        Command::QuickOrder(QuickOrder {
            side: PaperOrderSide::Sell,
            kind: PaperOrderType::Limit,
        }),
    );
    assert!(
        rig.workspace.trade.is_panel_open(),
        "the panel opens for it"
    );
    assert!(rig.workspace.trade.is_sheet_open(), "and so does the sheet");
    let draft = &rig.workspace.trade.sheet().draft;
    assert_eq!(draft.side, degenview_brokers::Side::Sell);
    assert_eq!(draft.class, crate::trading::model::OrderClass::Limit);
    assert_eq!(draft.price_text, "120");
    assert!(
        rig.host.snapshot().orders.is_empty(),
        "nothing is submitted"
    );
}

#[test]
fn add_order_suggests_the_type_the_price_implies() {
    let mut rig = Rig::new().with_account();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 90.0);
    rig.run(context, Command::AddOrder);
    let draft = &rig.workspace.trade.sheet().draft;
    assert_eq!(draft.side, degenview_brokers::Side::Buy);
    assert_eq!(draft.class, crate::trading::model::OrderClass::Limit);
    assert_eq!(draft.price_text, "90");
    assert!(rig.host.snapshot().orders.is_empty());
}

#[test]
fn order_entries_work_before_any_paper_account_exists() {
    // Paper is switched on by the user, so no account exists yet; the menu must not wait for one,
    // or its order entries would be dead until the sheet had been opened once.
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    assert!(rig.host.snapshot().accounts.is_empty());
    let context = rig.open(chart, 120.0);
    let items = menu_items(&rig, &context);
    for label in [
        "Sell BTCUSDT @ 120.00 limit",
        "Buy BTCUSDT @ 120.00 stop",
        "Add order on BTCUSDT at 120.00…",
    ] {
        let enabled = items
            .iter()
            .find(|(candidate, _)| candidate.starts_with(&label[..label.len() - 3]))
            .map(|(_, enabled)| *enabled);
        assert_eq!(enabled, Some(true), "{label}: {items:?}");
    }
    assert!(!rig.workspace.trade.is_panel_open());

    rig.run(
        context,
        Command::QuickOrder(QuickOrder {
            side: PaperOrderSide::Sell,
            kind: PaperOrderType::Limit,
        }),
    );
    assert!(
        rig.workspace.trade.is_panel_open(),
        "the panel opens for it"
    );
    assert!(
        rig.host.snapshot().selected_account_id.is_none(),
        "no account is made behind the user's back"
    );
    let draft = &rig.workspace.trade.sheet().draft;
    assert_eq!(draft.side, degenview_brokers::Side::Sell);
    assert_eq!(draft.class, crate::trading::model::OrderClass::Limit);
    assert!(
        rig.host.snapshot().orders.is_empty(),
        "nothing is submitted"
    );
}

#[test]
fn add_order_opens_the_panel_and_the_sheet_and_makes_no_account() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 90.0);
    rig.run(context, Command::AddOrder);
    assert!(rig.workspace.trade.is_panel_open());
    assert!(rig.workspace.trade.is_sheet_open());
    assert!(rig.host.snapshot().selected_account_id.is_none());
    assert!(rig.host.snapshot().orders.is_empty());
}

#[test]
fn replay_blocks_alerts_and_orders() {
    let mut rig = Rig::new().with_account();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.replay.start(
        3 * 86_400_000,
        "BTCUSDT",
        (0..10).map(|i| i * 86_400_000).collect(),
        None,
    );
    assert!(rig.workspace.replay.is_active());
    let context = rig.open(chart, 120.0);
    rig.run(context.clone(), Command::AddAlert);
    rig.run(context, Command::AddOrder);
    assert!(rig.workspace.alerts.take_request().is_none());
    assert!(
        !rig.workspace.trade.is_sheet_open(),
        "no order starts in a replay"
    );
}

#[test]
fn the_time_lock_toggles_on_the_clicked_chart_only() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let context = rig.open(first, 100.0);
    rig.run(context.clone(), Command::ToggleTimeLock);
    assert_eq!(rig.chart_mut(first).chart.time_lock(), Some(5 * 86_400_000));
    assert_eq!(rig.chart_mut(second).chart.time_lock(), None);
    rig.run(context, Command::ToggleTimeLock);
    assert_eq!(rig.chart_mut(first).chart.time_lock(), None);
}

#[test]
fn the_countdown_toggles_on_the_clicked_chart_only() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let on = |rig: &mut Rig, id| rig.chart_mut(id).chart.appearance().canvas.bar_countdown;
    assert!(on(&mut rig, first) && on(&mut rig, second));
    let context = rig.open(first, 100.0);
    rig.run(context.clone(), Command::ToggleBarCountdown);
    assert!(!on(&mut rig, first));
    assert!(on(&mut rig, second), "another chart keeps its own setting");
    rig.run(context, Command::ToggleBarCountdown);
    assert!(on(&mut rig, first));
}

#[test]
fn the_last_prices_label_and_line_toggle_apart_on_the_clicked_chart_only() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let shown = |rig: &mut Rig, id| {
        let canvas = rig.chart_mut(id).chart.appearance().canvas;
        (canvas.last_price_label, canvas.last_price_line)
    };
    let context = rig.open(first, 100.0);
    rig.run(context.clone(), Command::ToggleLastPriceLabel);
    assert_eq!(shown(&mut rig, first), (false, true));
    rig.run(context.clone(), Command::ToggleLastPriceLine);
    assert_eq!(shown(&mut rig, first), (false, false));
    assert_eq!(shown(&mut rig, second), (true, true));
    rig.run(context.clone(), Command::ToggleLastPriceLabel);
    assert_eq!(shown(&mut rig, first), (true, false));

    let high_low = |rig: &mut Rig, id| {
        let canvas = rig.chart_mut(id).chart.appearance().canvas;
        (canvas.high_low_label, canvas.high_low_line)
    };
    rig.run(context.clone(), Command::ToggleHighLowLabel);
    assert_eq!(high_low(&mut rig, first), (true, false));
    rig.run(context, Command::ToggleHighLowLine);
    assert_eq!(high_low(&mut rig, first), (true, true));
    assert_eq!(high_low(&mut rig, second), (false, false));
}

#[test]
fn scale_price_chart_only_toggles_on_the_clicked_chart_only() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let only = |rig: &mut Rig, id| rig.chart_mut(id).chart.appearance().canvas.scale_chart_only;
    assert!(!only(&mut rig, first) && !only(&mut rig, second));
    let context = rig.open(first, 100.0);
    rig.run(context.clone(), Command::ToggleScaleChartOnly);
    assert!(only(&mut rig, first));
    assert!(
        !only(&mut rig, second),
        "another chart keeps its own setting"
    );
    rig.run(context, Command::ToggleScaleChartOnly);
    assert!(!only(&mut rig, first));
}

#[test]
fn settings_open_for_the_clicked_chart_not_the_focused_one() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let context = rig.open(first, 100.0);
    rig.workspace.focused = Some(second);
    rig.run(context, Command::OpenSettings);
    assert_eq!(rig.workspace.settings_chart, Some(first));
    assert_eq!(
        rig.workspace.settings_state.tab,
        chart_settings::Tab::Appearance
    );
}

#[test]
fn table_and_tree_follow_their_chart_and_close_with_it() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let context = rig.open(second, 1.0);
    rig.run(context.clone(), Command::ToggleTable);
    rig.run(context.clone(), Command::ToggleObjectTree);
    assert_eq!(rig.workspace.context.table_chart, Some(second));
    assert_eq!(rig.workspace.context.tree_chart, Some(second));
    rig.workspace.sync_context_panels();
    assert!(rig.workspace.charts.iter().any(|chart| chart.id == first));
    // Choosing it again closes it.
    rig.run(context, Command::ToggleTable);
    assert_eq!(rig.workspace.context.table_chart, None);
    // Removing the chart closes the tree.
    rig.workspace.charts.retain(|chart| chart.id != second);
    rig.workspace.sync_context_panels();
    assert_eq!(rig.workspace.context.tree_chart, None);
}

#[test]
fn session_statistics_follow_their_chart_and_close_with_it() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    let context = rig.open(second, 1.0);
    rig.run(context.clone(), Command::ToggleSessionStats);
    assert_eq!(rig.workspace.context.stats_chart, Some(second));
    rig.workspace.sync_context_panels();
    assert!(rig.workspace.charts.iter().any(|chart| chart.id == first));
    assert_eq!(rig.workspace.context.stats_chart, Some(second));
    // Choosing it again closes it.
    rig.run(context.clone(), Command::ToggleSessionStats);
    assert_eq!(rig.workspace.context.stats_chart, None);
    // Removing the chart closes it.
    rig.run(context, Command::ToggleSessionStats);
    rig.workspace.charts.retain(|chart| chart.id != second);
    rig.workspace.sync_context_panels();
    assert_eq!(rig.workspace.context.stats_chart, None);
}

#[test]
fn removing_drawings_asks_first_then_is_one_undo_step() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() =
        (1..=4).map(|id| rectangle(id, id as i64 * 100)).collect();
    let context = rig.open(chart, 100.0);
    rig.run(context, Command::RemoveDrawings);
    assert_eq!(rig.workspace.tools.removal_asked(), Some(chart));
    assert_eq!(rig.drawing_ids(chart), [1, 2, 3, 4], "nothing yet");
}

#[test]
fn paste_from_the_menu_adds_new_drawings_as_one_undoable_step() {
    let mut rig = Rig::new();
    let source = rig.chart("BTCUSDT", 100.0);
    let target = rig.chart("ETHUSDT", 50.0);
    *rig.chart_mut(source).drawings.shown_mut() = vec![rectangle(1, 1_000), rectangle(2, 2_000)];
    rig.workspace.tools.select(source, vec![1, 2]);
    rig.workspace.copy_selection(&rig.ctx);
    assert_eq!(rig.copied().len(), 1);
    assert!(rig.copied()[0].starts_with("degenview-clipboard/v1\n"));

    let context = rig.open(target, 200.0);
    let indicator = IndicatorKey::Script(1);
    rig.workspace.select_indicator(target, indicator);
    rig.run(context, Command::Paste);
    assert_eq!(
        rig.workspace.selected_on(target),
        None,
        "what was pasted is the selection"
    );
    let pasted = rig.drawing_ids(target);
    assert_eq!(pasted.len(), 2);
    assert_eq!(rig.drawing_ids(source), [1, 2], "the source is untouched");
    // Not at the click: neither chart has been drawn, so the anchors are the copied ones.
    let chart = rig.chart_mut(target);
    assert_eq!(chart.drawings[0].anchors(), rectangle(1, 1_000).anchors());
    assert_eq!(chart.drawings[1].anchors(), rectangle(2, 2_000).anchors());
    assert_eq!(
        rig.workspace.tools.selection().cloned(),
        Some((target, pasted))
    );
    assert_eq!(
        rig.workspace.history.steps(),
        1,
        "one step for the whole paste"
    );
    rig.workspace.undo(&rig.ctx);
    assert!(rig.drawing_ids(target).is_empty());
}

#[test]
fn paste_with_nothing_copied_says_so() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 100.0);
    rig.run(context, Command::Paste);
    assert!(rig.drawing_ids(chart).is_empty());
    assert!(rig.message().is_some_and(|(_, error)| error));
}

#[test]
fn pasting_foreign_clipboard_text_is_ignored_and_damaged_text_reported() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.paste_text(&rig.ctx, "just some words");
    assert!(rig.message().is_none());
    assert!(rig.drawing_ids(chart).is_empty());
    rig.workspace
        .paste_text(&rig.ctx, "degenview-clipboard/v1\n{broken");
    assert!(rig.message().is_some_and(|(_, error)| error));
    assert!(rig.drawing_ids(chart).is_empty());
}

/// A day's worth of milliseconds: the rig's candles are daily.
const DAY: i64 = 86_400_000;

/// Draws `rig`'s chart as a plot 400 by 300 points over 100 bars, so a point is one price unit
/// when `prices` spans 300.
fn draw_plot(rig: &mut Rig, chart: u64, prices: (f64, f64)) {
    let plot = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
    rig.chart_mut(chart).chart.pretend_drawn(plot, 100, prices);
}

/// Copies the one drawing of `source` and pastes it on the chart the pointer is over.
fn copy_and_paste(rig: &mut Rig, source: u64, over: u64) {
    rig.workspace.tools.select(source, vec![1]);
    rig.workspace.copy_selection(&rig.ctx);
    let text = rig.copied().remove(0);
    // Wherever on the chart the pointer is, a paste does not go there.
    rig.workspace.note_hover(
        over,
        Some(Anchor {
            time_ms: 7_000,
            price: 55.0,
        }),
    );
    rig.workspace.paste_text(&rig.ctx, &text);
}

fn anchors_of(rig: &mut Rig, chart: u64) -> Vec<Anchor> {
    let pasted = rig.chart_mut(chart).drawings.last().expect("a drawing");
    pasted.anchors().to_vec()
}

#[test]
fn pasting_on_another_chart_of_the_same_market_keeps_time_and_price() {
    let mut rig = Rig::new();
    let source = rig.chart("BTCUSDT", 100.0);
    let target = rig.another_chart("BTCUSDT", 100.0);
    draw_plot(&mut rig, source, (0.0, 300.0));
    draw_plot(&mut rig, target, (0.0, 600.0));
    *rig.chart_mut(source).drawings.shown_mut() = vec![rectangle(1, 3 * DAY)];

    copy_and_paste(&mut rig, source, target);

    assert_eq!(rig.drawing_ids(source), [1]);
    let original = rectangle(1, 3 * DAY).anchors().to_vec();
    assert_eq!(anchors_of(&mut rig, target), original);
}

#[test]
fn pasting_on_the_chart_it_came_from_keeps_the_times_and_lands_a_little_higher() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    draw_plot(&mut rig, chart, (0.0, 300.0));
    *rig.chart_mut(chart).drawings.shown_mut() = vec![rectangle(1, 3 * DAY)];

    copy_and_paste(&mut rig, chart, chart);

    let pasted = anchors_of(&mut rig, chart);
    let original = rectangle(1, 3 * DAY).anchors().to_vec();
    for (new, old) in pasted.iter().zip(&original) {
        assert!((new.time_ms - old.time_ms).abs() <= 100, "{new:?} {old:?}");
        assert!((new.price - old.price - 40.0).abs() < 0.01, "{new:?}");
    }
}

#[test]
fn pasting_on_another_market_keeps_the_place_on_screen() {
    let mut rig = Rig::new();
    let source = rig.chart("BTCUSDT", 100.0);
    let target = rig.chart("ETHUSDT", 50.0);
    draw_plot(&mut rig, source, (0.0, 300.0));
    // Twice the prices on the same height: 100 and 110 sat a third up the first plot.
    draw_plot(&mut rig, target, (1_000.0, 1_600.0));
    *rig.chart_mut(source).drawings.shown_mut() = vec![rectangle(1, 3 * DAY)];

    copy_and_paste(&mut rig, source, target);

    let pasted = anchors_of(&mut rig, target);
    // A third of 600 above 1000, and 40 points (80 on this scale) higher.
    assert!((pasted[0].price - 1_280.0).abs() < 0.01, "{pasted:?}");
    assert!((pasted[1].price - 1_300.0).abs() < 0.01, "{pasted:?}");
    assert!((pasted[0].time_ms - 3 * DAY).abs() <= 100, "{pasted:?}");
}

#[test]
fn removing_indicators_asks_first_and_undo_brings_them_back() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    {
        let chart = rig.chart_mut(chart);
        BuiltIn::Ema.set_applied(&mut chart.indicators, true);
        BuiltIn::Bollinger.set_applied(&mut chart.indicators, true);
        let id = chart
            .chart
            .add_pine_instance(None, "My script", "//@version=6");
        assert_eq!(id, 1);
    }
    let context = rig.open(chart, 100.0);
    rig.run(context, Command::RemoveIndicators);
    assert_eq!(rig.workspace.context.confirm_remove_indicators, Some(chart));
    assert_eq!(
        rig.chart_mut(chart).chart.pine_instances().len(),
        1,
        "nothing yet"
    );

    // What the confirmation does on Remove All.
    rig.workspace.remove_all_indicators(chart);
    assert!(rig.chart_mut(chart).chart.pine_instances().is_empty());
    rig.workspace.undo(&rig.ctx);
    let restored = rig.chart_mut(chart);
    assert!(BuiltIn::Ema.applied(&restored.indicators));
    assert!(BuiltIn::Bollinger.applied(&restored.indicators));
    assert_eq!(restored.chart.pine_instances().len(), 1);
    assert_eq!(restored.chart.pine_instances()[0].name, "My script");
    rig.workspace.redo(&rig.ctx);
    assert!(rig.chart_mut(chart).chart.pine_instances().is_empty());
}

#[test]
fn remove_indicators_counts_and_takes_the_compared_markets_in_one_undo_step() {
    use degenview_market_core::{DataSource, InstrumentId};
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    BuiltIn::Ema.set_applied(&mut rig.chart_mut(chart).indicators, true);
    let added = rig.workspace.add_overlay(
        chart,
        InstrumentId::new(DataSource::Binance, "ETHUSDT"),
        None,
    );
    assert!(matches!(
        added,
        Some(crate::model::overlay::AddOutcome::Added(_))
    ));
    // The menu counts both: the indicator and the compared market.
    let context = rig.open(chart, 100.0);
    let open = rig.workspace.context.menu.as_ref().expect("a menu is open");
    let facts = rig
        .workspace
        .context_facts(&rig.ctx, &open.context, &[])
        .expect("facts");
    assert_eq!(facts.indicators, 2);
    let _ = context;

    let steps = rig.workspace.history.steps();
    rig.workspace.remove_all_indicators(chart);
    assert_eq!(
        rig.workspace.history.steps(),
        steps + 1,
        "one step for both"
    );
    assert!(!BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));
    assert!(rig.chart_mut(chart).overlays.is_empty());
    rig.workspace.undo(&rig.ctx);
    assert!(BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));
    assert_eq!(rig.chart_mut(chart).overlays.len(), 1, "the market is back");
    rig.workspace.redo(&rig.ctx);
    assert!(rig.chart_mut(chart).overlays.is_empty());
}

#[test]
fn remove_indicators_on_a_gauge_leaves_the_waiting_ones_out_of_its_step() {
    use degenview_market_core::{DataSource, InstrumentId};
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    BuiltIn::Ema.set_applied(&mut rig.chart_mut(chart).indicators, true);
    rig.workspace.add_overlay(
        chart,
        InstrumentId::new(DataSource::Binance, "ETHUSDT"),
        None,
    );
    let market = |source, symbol| WatchlistInstrument::from_market(source, symbol, symbol);
    let gauge = market(DataSource::CoinMarketCap, "fear-greed");
    let bitcoin = market(DataSource::Binance, "BTCUSDT");

    // Changed as Tab Linking changes them, which is no undo step.
    rig.workspace.switch_chart_for_fuzz(chart, &gauge, &rig.ctx);
    rig.workspace.remove_all_indicators(chart);
    rig.workspace
        .switch_chart_for_fuzz(chart, &bitcoin, &rig.ctx);
    assert!(BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));

    rig.workspace.undo(&rig.ctx);
    assert_eq!(rig.chart_mut(chart).overlays.len(), 1, "the market is back");
    assert!(BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));
}

#[test]
fn indicator_history_and_drawing_history_share_one_stack_in_order() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace
        .apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(1, 0))]);
    rig.workspace
        .edit_built_ins(chart, |config| BuiltIn::Ema.set_applied(config, true));
    rig.workspace.undo(&rig.ctx);
    assert!(!BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));
    assert_eq!(rig.drawing_ids(chart), [1], "the drawing is still there");
    rig.workspace.undo(&rig.ctx);
    assert!(rig.drawing_ids(chart).is_empty());
}

#[test]
fn a_script_picked_from_the_plus_menu_is_applied_by_id_and_undo_takes_it_off() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let script = NewScript::new(Some("saved-script".to_owned()), "Saved", "//@version=6");
    let added = rig.workspace.insert_script(chart, script);
    assert!(added.is_some());
    let instances = rig.chart_mut(chart).chart.pine_instances().to_vec();
    assert_eq!(instances[0].script_id.as_deref(), Some("saved-script"));
    rig.workspace.undo(&rig.ctx);
    assert!(rig.chart_mut(chart).chart.pine_instances().is_empty());
}

#[test]
fn removing_a_script_leaves_its_alert_subscriptions_and_source_alone() {
    // Only the chart's instance goes: the library and the subscription store are not touched by
    // removal (the host marks a subscription whose instance is gone as changed, silently).
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.chart_mut(chart).chart.add_pine_instance(
        Some("saved-script".to_owned()),
        "Saved",
        "//@version=6",
    );
    let mut pane = rig.open(chart, 100.0);
    pane.target = Target::Pane { instance: 1 };
    rig.run(pane, Command::PaneRemove(1));
    assert!(rig.chart_mut(chart).chart.pine_instances().is_empty());
    rig.workspace.undo(&rig.ctx);
    let restored = rig.chart_mut(chart).chart.pine_instances().to_vec();
    assert_eq!(restored[0].script_id.as_deref(), Some("saved-script"));
}

#[test]
fn facts_count_what_the_menu_will_remove() {
    let mut rig = Rig::new().with_account();
    let chart = rig.chart("BTCUSDT", 100.0);
    {
        let chart = rig.chart_mut(chart);
        *chart.drawings.shown_mut() = vec![
            rectangle(1, 0),
            rectangle(2, 100),
            Drawing::Ruler {
                id: 3,
                a: Anchor {
                    time_ms: 0,
                    price: 1.0,
                },
                b: Anchor {
                    time_ms: 1,
                    price: 2.0,
                },
                pane: None,
            },
        ];
        BuiltIn::Ema.set_applied(&mut chart.indicators, true);
        chart.chart.add_pine_instance(None, "S", "//@version=6");
    }
    let context = rig.open(chart, 100.0);
    let facts = rig
        .workspace
        .context_facts(&rig.ctx, &context, &[])
        .expect("facts");
    assert_eq!(facts.drawings, 2, "the ruler is not a drawing");
    assert_eq!(facts.indicators, 2, "one built-in and one script");
    assert_eq!(facts.last_price, Some(100.0));
    assert_eq!(facts.paper, chart::context::PaperAccess::Available);
    assert!(!facts.replay);
}

#[test]
fn facts_follow_the_clicked_chart_in_a_multi_chart_workspace() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 50.0);
    *rig.chart_mut(first).drawings.shown_mut() = vec![rectangle(1, 0)];
    let context = rig.open(second, 50.0);
    let facts = rig
        .workspace
        .context_facts(&rig.ctx, &context, &[])
        .unwrap();
    assert_eq!(facts.drawings, 0);
    assert_eq!(facts.last_price, Some(50.0));
    let context = rig.open(first, 100.0);
    let facts = rig
        .workspace
        .context_facts(&rig.ctx, &context, &[])
        .unwrap();
    assert_eq!(facts.drawings, 1);
}

#[test]
fn alert_lines_are_this_charts_alerts_only() {
    use crate::model::alert::{AlertAsset, AlertCondition};
    let mut rig = Rig::new();
    let btc = rig.chart("BTCUSDT", 100.0);
    let eth = rig.chart("ETHUSDT", 50.0);
    let alert = |id: u64, symbol: &str| {
        let mut alert = PriceAlert::new(
            AlertAsset::new(
                InstrumentId::new(DataSource::Binance, symbol),
                symbol.to_owned(),
                symbol.to_owned(),
            ),
            AlertCondition::CrossesAbove { target: 120.0 },
            0,
        );
        alert.id = id;
        alert
    };
    rig.workspace
        .set_price_alerts(&[alert(1, "BTCUSDT"), alert(2, "ETHUSDT")]);
    rig.workspace.sync_context_panels();
    assert_eq!(rig.chart_mut(btc).chart.alert_line_ids(), [1]);
    assert_eq!(rig.chart_mut(eth).chart.alert_line_ids(), [2]);
}

#[test]
fn an_alert_deleted_while_its_menu_was_open_is_refused() {
    use crate::model::alert::{AlertAsset, AlertCondition};
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut alert = PriceAlert::new(
        AlertAsset::new(
            InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTCUSDT".to_owned(),
            "BTCUSDT".to_owned(),
        ),
        AlertCondition::CrossesAbove { target: 120.0 },
        0,
    );
    alert.id = 5;
    rig.workspace.set_price_alerts(&[alert]);
    rig.workspace.open_context_menu(
        chart,
        ContextRequest {
            at: pos2(0.0, 0.0),
            time_ms: None,
            price: None,
            target: Target::Alert { id: 5 },
            button: None,
        },
    );
    let context = rig.workspace.context.menu.as_ref().unwrap().context.clone();
    rig.workspace.set_price_alerts(&[]);
    let actions = rig.run(context, Command::DeleteAlert(5));
    assert!(actions.is_empty(), "no delete was sent for a gone alert");
    assert!(rig.message().is_some_and(|(_, error)| error));
}

#[test]
fn pausing_and_deleting_an_alert_go_out_as_app_actions() {
    use crate::model::alert::{AlertAsset, AlertCondition, AlertState};
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut alert = PriceAlert::new(
        AlertAsset::new(
            InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            "BTCUSDT".to_owned(),
            "BTCUSDT".to_owned(),
        ),
        AlertCondition::CrossesAbove { target: 120.0 },
        0,
    );
    alert.id = 5;
    rig.workspace.set_price_alerts(&[alert]);
    rig.workspace.open_context_menu(
        chart,
        ContextRequest {
            at: pos2(0.0, 0.0),
            time_ms: None,
            price: None,
            target: Target::Alert { id: 5 },
            button: None,
        },
    );
    let context = rig.workspace.context.menu.as_ref().unwrap().context.clone();
    assert_eq!(
        rig.run(context.clone(), Command::ToggleAlert(5)),
        [WorkspaceAction::SetAlertState {
            id: 5,
            state: AlertState::Paused
        }]
    );
    assert_eq!(
        rig.run(context, Command::DeleteAlert(5)),
        [WorkspaceAction::DeleteAlert(5)]
    );
}

fn alert_at(id: u64, symbol: &str, condition: crate::model::alert::AlertCondition) -> PriceAlert {
    use crate::model::alert::AlertAsset;
    let mut alert = PriceAlert::new(
        AlertAsset::new(
            InstrumentId::new(DataSource::Binance, symbol),
            symbol.to_owned(),
            symbol.to_owned(),
        ),
        condition,
        0,
    );
    alert.id = id;
    alert
}

/// Drops alert `id`'s tag on `price` and returns what the workspace queues.
fn drop_alert(rig: &mut Rig, chart: u64, id: u64, price: f64) -> Vec<WorkspaceAction> {
    rig.chart_mut(chart).chart.queue_alert_move(id, price);
    rig.workspace.apply_alert_moves()
}

fn moved(action: &WorkspaceAction) -> (&PriceAlert, Option<f64>) {
    match action {
        WorkspaceAction::MoveAlert { alert, baseline } => (alert, *baseline),
        other => panic!("not a move: {other:?}"),
    }
}

#[test]
fn dropping_an_alert_tag_saves_it_at_the_new_level_on_the_side_it_now_watches() {
    use crate::model::alert::{AlertCondition, AlertState};
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut paused = alert_at(2, "BTCUSDT", AlertCondition::CrossesAbove { target: 130.0 });
    paused.state = AlertState::Paused;
    paused.note = "keep".to_owned();
    rig.workspace.set_price_alerts(&[
        alert_at(1, "BTCUSDT", AlertCondition::CrossesAbove { target: 120.0 }),
        paused,
    ]);

    // Dragged below the market, an alert that waited for a rise now waits for a fall, and is
    // armed from where the market is.
    let actions = drop_alert(&mut rig, chart, 1, 90.0);
    let [action] = actions.as_slice() else {
        panic!("{actions:?}")
    };
    let (alert, baseline) = moved(action);
    assert_eq!(
        alert.condition,
        AlertCondition::CrossesBelow { target: 90.0 }
    );
    assert_eq!(baseline, Some(100.0));

    // A paused alert stays paused, and nothing else about it changes.
    let actions = drop_alert(&mut rig, chart, 2, 140.0);
    let (alert, _) = moved(&actions[0]);
    assert_eq!(
        alert.condition,
        AlertCondition::CrossesAbove { target: 140.0 }
    );
    assert_eq!(alert.state, AlertState::Paused);
    assert_eq!(alert.note, "keep");
}

#[test]
fn dropping_a_crossing_alert_moves_its_level_and_keeps_it_crossing() {
    use crate::model::alert::AlertCondition;
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.set_price_alerts(&[alert_at(
        1,
        "BTCUSDT",
        AlertCondition::Crosses { target: 120.0 },
    )]);
    let actions = drop_alert(&mut rig, chart, 1, 90.0);
    let (alert, baseline) = moved(&actions[0]);
    assert_eq!(alert.condition, AlertCondition::Crosses { target: 90.0 });
    assert_eq!(baseline, Some(100.0));
}

#[test]
fn a_drop_on_the_same_level_or_on_a_percentage_alert_saves_nothing() {
    use crate::model::alert::AlertCondition;
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.set_price_alerts(&[
        alert_at(1, "BTCUSDT", AlertCondition::CrossesAbove { target: 120.0 }),
        alert_at(2, "BTCUSDT", AlertCondition::rises_by(10.0, 100.0)),
        alert_at(3, "ETHUSDT", AlertCondition::CrossesAbove { target: 5.0 }),
    ]);
    assert!(drop_alert(&mut rig, chart, 1, 120.0).is_empty());
    assert!(drop_alert(&mut rig, chart, 2, 130.0).is_empty());
    // Another market's alert is not this chart's to move.
    assert!(drop_alert(&mut rig, chart, 3, 6.0).is_empty());
    assert!(drop_alert(&mut rig, chart, 99, 6.0).is_empty());
}

#[test]
fn an_alert_in_another_currency_is_saved_in_that_currency() {
    use crate::model::alert::{AlertCondition, AlertCurrency};
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut euro = alert_at(1, "BTCUSDT", AlertCondition::CrossesAbove { target: 108.0 });
    euro.unit = crate::model::alert::PriceUnit::Converted(AlertCurrency::Eur);
    rig.workspace.set_price_alerts(&[euro]);

    // Without a rate there is no level to save, and the user is told.
    assert!(drop_alert(&mut rig, chart, 1, 120.0).is_empty());
    assert_eq!(rig.message().map(|(_, error)| error), Some(true));

    rig.workspace
        .set_alert_fx_rates(&std::collections::HashMap::from([(
            AlertCurrency::Eur,
            0.9,
        )]));
    let actions = drop_alert(&mut rig, chart, 1, 130.0);
    let (alert, baseline) = moved(&actions[0]);
    // 130 USD at 0.9 is 117 EUR without the float noise 130 * 0.9 carries.
    assert_eq!(
        alert.condition,
        AlertCondition::CrossesAbove { target: 117.0 }
    );
    assert_eq!(
        alert.unit,
        crate::model::alert::PriceUnit::Converted(AlertCurrency::Eur)
    );
    assert_eq!(baseline, Some(90.0));
}

#[test]
fn an_alert_cannot_be_moved_during_replay() {
    use crate::model::alert::AlertCondition;
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.set_price_alerts(&[alert_at(
        1,
        "BTCUSDT",
        AlertCondition::CrossesAbove { target: 120.0 },
    )]);
    rig.workspace.replay.start(
        3 * 86_400_000,
        "BTCUSDT",
        (0..10).map(|i| i * 86_400_000).collect(),
        None,
    );
    assert!(drop_alert(&mut rig, chart, 1, 90.0).is_empty());
    assert_eq!(rig.message().map(|(_, error)| error), Some(true));
}

#[test]
fn the_tags_of_a_replayed_chart_are_not_draggable() {
    use crate::model::alert::AlertCondition;
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.set_price_alerts(&[alert_at(
        1,
        "BTCUSDT",
        AlertCondition::CrossesAbove { target: 120.0 },
    )]);
    rig.workspace.sync_context_panels();
    assert!(rig.chart_mut(chart).chart.alert_lines_editable());
    rig.workspace.replay.start(
        3 * 86_400_000,
        "BTCUSDT",
        (0..10).map(|i| i * 86_400_000).collect(),
        None,
    );
    rig.workspace.sync_context_panels();
    assert!(!rig.chart_mut(chart).chart.alert_lines_editable());
}

#[test]
fn a_menu_names_a_market_as_its_chart_does() {
    let mut rig = Rig::new();
    let formula = InstrumentId::new(DataSource::Formula, "BINANCE:ETHUSDT/BINANCE:BTCUSDT");
    let chart = rig.workspace.add_chart_for(&formula, &rig.ctx).chart_id;
    rig.chart_mut(chart).candles = (0..10).map(|index| kline(index, 0.03)).collect();
    let context = rig.open(chart, 0.03);
    assert_eq!(context.symbol, formula.symbol);
    assert_eq!(context.title, "ETHUSDT/BTCUSDT");
}

#[test]
fn the_menu_built_for_a_snapshot_matches_its_chart() {
    let mut rig = Rig::new().with_account();
    let chart = rig.chart("BTCUSDT", 100.0);
    let context = rig.open(chart, 120.0);
    let facts = rig
        .workspace
        .context_facts(&rig.ctx, &context, &[])
        .unwrap();
    let entries = chart::context::menu(&context, &facts);
    let labels: Vec<String> = entries
        .iter()
        .filter_map(|entry| match entry {
            chart::context::Entry::Item(item) => Some(item.label.clone()),
            chart::context::Entry::Separator | chart::context::Entry::Heading(_) => None,
        })
        .collect();
    assert_eq!(labels[0], "Reset chart view");
    assert_eq!(labels[2], "Copy price 120.00");
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Add alert on BTCUSDT"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Sell") && label.ends_with("limit"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Buy") && label.ends_with("stop"))
    );
}

#[test]
fn the_template_list_is_read_once_when_a_background_menu_opens() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.open(chart, 100.0);
    let templates = &rig.workspace.context.menu.as_ref().unwrap().templates;
    assert!(
        templates.len() >= 5,
        "the presets are always offered: {}",
        templates.len()
    );
    // An axis menu has no template submenu to fill.
    rig.workspace.open_context_menu(
        chart,
        ContextRequest {
            at: pos2(0.0, 0.0),
            time_ms: None,
            price: Some(1.0),
            target: Target::PriceAxis,
            button: None,
        },
    );
    assert!(
        rig.workspace
            .context
            .menu
            .as_ref()
            .unwrap()
            .templates
            .is_empty()
    );
}

fn tree_rig() -> (Rig, u64) {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![rectangle(1, 100), rectangle(2, 200)];
    (rig, chart)
}

#[test]
fn the_tree_hides_and_shows_a_drawing_and_undo_reverts_it() {
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::SetShown(vec![1], false));
    assert!(rig.chart_mut(chart).drawings[0].hidden());
    assert!(!rig.chart_mut(chart).drawings[1].hidden());
    assert_eq!(rig.workspace.history.steps(), 1);
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::SetShown(vec![1], true));
    assert!(!rig.chart_mut(chart).drawings[0].hidden());
    rig.workspace.undo(&rig.ctx);
    assert!(rig.chart_mut(chart).drawings[0].hidden());
}

#[test]
fn the_tree_locks_and_unlocks_a_drawing() {
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::SetLocked(vec![2], true));
    assert!(rig.chart_mut(chart).drawings[1].locked());
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::SetLocked(vec![2], false));
    assert!(!rig.chart_mut(chart).drawings[1].locked());
}

#[test]
fn the_tree_deletes_a_drawing_undoably_and_never_a_locked_one() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace.tools.select(chart, vec![1, 2]);
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(TreeKey::Drawing(1)));
    assert_eq!(rig.drawing_ids(chart), [2]);
    assert_eq!(
        rig.workspace.tools.selection().cloned(),
        Some((chart, vec![2])),
        "the deleted drawing leaves the selection"
    );
    rig.workspace.undo(&rig.ctx);
    assert_eq!(rig.drawing_ids(chart), [1, 2]);

    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::SetLocked(vec![2], true));
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(TreeKey::Drawing(2)));
    assert_eq!(rig.drawing_ids(chart), [1, 2], "a locked drawing stays");
}

/// A chart with ETHUSDT compared on it: the overlay's id.
fn compared(rig: &mut Rig, chart: u64) -> crate::model::overlay::OverlayId {
    compared_market(rig, chart, "ETHUSDT")
}

fn compared_market(rig: &mut Rig, chart: u64, symbol: &str) -> crate::model::overlay::OverlayId {
    use degenview_market_core::{DataSource, InstrumentId};
    match rig
        .workspace
        .add_overlay(chart, InstrumentId::new(DataSource::Binance, symbol), None)
    {
        Some(crate::model::overlay::AddOutcome::Added(id)) => id,
        other => panic!("the overlay was not added: {other:?}"),
    }
}

#[test]
fn the_tree_hides_and_removes_a_compared_market_and_undo_restores_it() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    let id = compared(&mut rig, chart);
    let visible = |rig: &mut Rig| {
        rig.chart_mut(chart)
            .overlays
            .get(id)
            .map(|overlay| overlay.visible)
    };
    let before = rig.workspace.history.steps();
    rig.workspace.apply_tree_action(
        &rig.ctx,
        chart,
        TreeAction::ToggleShown(TreeKey::Overlay(id)),
    );
    assert_eq!(visible(&mut rig), Some(false));
    assert_eq!(rig.workspace.history.steps(), before + 1, "one undo step");
    rig.workspace.undo(&rig.ctx);
    assert_eq!(visible(&mut rig), Some(true));

    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(TreeKey::Overlay(id)));
    assert_eq!(visible(&mut rig), None, "removed");
    rig.workspace.undo(&rig.ctx);
    assert_eq!(visible(&mut rig), Some(true), "and back");
}

#[test]
fn the_tree_opens_a_compared_markets_own_settings_and_leaves_the_drawing_selection() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    let id = compared(&mut rig, chart);
    rig.workspace.tools.select(chart, vec![2]);
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Select(TreeKey::Overlay(id)));
    assert_eq!(
        rig.workspace.tools.selection().cloned(),
        Some((chart, vec![2]))
    );
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Settings(TreeKey::Overlay(id)));
    assert!(
        rig.workspace
            .overlay_popover
            .as_ref()
            .is_some_and(|popover| popover.is_for(chart, id))
    );
    assert_eq!(rig.workspace.settings_chart, None);
}

/// As from the legend row's gear: not the chart settings' list of scripts.
#[test]
fn the_tree_opens_a_scripts_own_settings() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace.add_script(
        chart,
        NewScript::new(None, "Len", "//@version=6\nindicator(\"Len\")\nplot(close)"),
    );
    let script = rig.chart_mut(chart).chart.pine_instances()[0].id;
    let key = TreeKey::Indicator(IndicatorKey::Script(script));
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Settings(key));
    assert!(
        rig.workspace
            .script_popover
            .as_ref()
            .is_some_and(|popover| popover.is_for(chart, script))
    );
    assert_eq!(rig.workspace.settings_chart, None);
}

#[test]
fn the_tree_selects_a_drawing_as_the_charts_one_selection() {
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Pick(vec![2]));
    assert_eq!(
        rig.workspace.tools.selection().cloned(),
        Some((chart, vec![2]))
    );
}

#[test]
fn the_tree_reorders_drawings_in_the_stack() {
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Reorder(1, 1));
    assert_eq!(rig.drawing_ids(chart), [2, 1]);
    rig.workspace.undo(&rig.ctx);
    assert_eq!(rig.drawing_ids(chart), [1, 2]);
}

#[test]
fn a_drawing_dragged_in_the_tree_moves_in_the_stack_in_one_undo_step() {
    use crate::model::drawings::groups::{Item, Place};
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    // A drawing from a newer version sits between the rows: it is listed, and an `Unreadable`
    // counts as id 0 here, but it holds its place in the stored list like any other.
    *rig.chart_mut(chart).drawings.shown_mut() = vec![
        rectangle(1, 100),
        Drawing::Unreadable(serde_json::json!({"Spiral": {"id": 9}})),
        rectangle(2, 200),
        rectangle(3, 300),
    ];
    let drag = |rig: &mut Rig, id, place| {
        rig.workspace.apply_tree_action(
            &rig.ctx,
            chart,
            TreeAction::Move {
                items: vec![Item::Drawing(id)],
                place,
            },
        );
    };
    // The tree runs topmost first, so below a row is behind it.
    drag(&mut rig, 3, Place::Below(Item::Drawing(1)));
    assert_eq!(rig.drawing_ids(chart), [3, 1, 0, 2]);
    drag(&mut rig, 3, Place::Above(Item::Drawing(2)));
    assert_eq!(rig.drawing_ids(chart), [1, 0, 2, 3]);
    assert_eq!(rig.workspace.history.steps(), 2, "one undo step each");
    rig.workspace.undo(&rig.ctx);
    assert_eq!(rig.drawing_ids(chart), [3, 1, 0, 2]);
    // Where it already is, or beside a drawing that is not there, is nothing.
    let steps = rig.workspace.history.steps();
    drag(&mut rig, 1, Place::Above(Item::Drawing(3)));
    drag(&mut rig, 1, Place::Above(Item::Drawing(77)));
    assert_eq!(rig.drawing_ids(chart), [3, 1, 0, 2]);
    assert_eq!(rig.workspace.history.steps(), steps);
}

#[test]
fn the_tree_groups_renames_moves_and_deletes_a_selection() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::model::drawings::groups::{self, Item, Place};
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    *rig.chart_mut(chart).drawings.shown_mut() =
        vec![rectangle(1, 100), rectangle(2, 200), rectangle(3, 300)];
    let act = |rig: &mut Rig, action| rig.workspace.apply_tree_action(&rig.ctx, chart, action);
    let names = |rig: &mut Rig| {
        rig.chart_mut(chart)
            .drawings
            .iter()
            .map(|drawing| {
                let filing = drawing.filing().unwrap();
                let path: Vec<&str> = filing.groups.iter().map(|g| g.name.as_str()).collect();
                format!("{}:{}", drawing.id(), path.join("/"))
            })
            .collect::<Vec<_>>()
    };

    act(&mut rig, TreeAction::Pick(vec![1, 3]));
    act(
        &mut rig,
        TreeAction::Group(vec![Item::Drawing(3), Item::Drawing(1)]),
    );
    assert_eq!(names(&mut rig), ["2:", "1:Group 1", "3:Group 1"]);
    assert_eq!(
        rig.workspace.tools.selected_on(chart),
        [3, 1],
        "the new group is selected"
    );

    let id = rig.chart_mut(chart).drawings[2].filing().unwrap().groups[0].id;
    act(
        &mut rig,
        TreeAction::Rename(TreeKey::Group(id), "Levels".into()),
    );
    act(
        &mut rig,
        TreeAction::Move {
            items: vec![Item::Drawing(2)],
            place: Place::Into(id),
        },
    );
    assert_eq!(names(&mut rig), ["1:Levels", "3:Levels", "2:Levels"]);
    act(
        &mut rig,
        TreeAction::Rename(TreeKey::Drawing(2), " High ".into()),
    );
    assert_eq!(
        rig.chart_mut(chart).drawings[2].filing().unwrap().name,
        "High"
    );

    // Hiding and locking a group is hiding and locking all of it, in one step each.
    let members = groups::group(&groups::build(&rig.chart_mut(chart).drawings), id)
        .unwrap()
        .members();
    let steps = rig.workspace.history.steps();
    act(&mut rig, TreeAction::SetShown(members.clone(), false));
    assert!(rig.chart_mut(chart).drawings.iter().all(Drawing::hidden));
    assert_eq!(rig.workspace.history.steps(), steps + 1);

    act(&mut rig, TreeAction::SetLocked(vec![1], true));
    // With a locked drawing among them, nothing goes until the question is answered.
    act(&mut rig, TreeAction::DeleteDrawings(members.clone()));
    assert_eq!(rig.drawing_ids(chart), [1, 3, 2]);
    assert!(rig.workspace.tools.has_dialog());
    rig.workspace.answer_locked_removal(false);
    assert_eq!(rig.drawing_ids(chart), [1], "the locked drawing is kept");
    assert!(!rig.workspace.tools.has_dialog());
    rig.workspace.undo(&rig.ctx);
    assert_eq!(rig.drawing_ids(chart), [1, 3, 2]);

    // "Yes, remove them" with "Don't show again" is not asked a second time.
    act(&mut rig, TreeAction::DeleteDrawings(members.clone()));
    rig.workspace
        .tools
        .locked_removal
        .as_mut()
        .unwrap()
        .remember = true;
    rig.workspace.answer_locked_removal(true);
    assert!(rig.drawing_ids(chart).is_empty());
    rig.workspace.undo(&rig.ctx);
    act(&mut rig, TreeAction::DeleteDrawings(members));
    assert!(!rig.workspace.tools.has_dialog());
    assert!(rig.drawing_ids(chart).is_empty());
}

#[test]
fn a_group_just_made_is_listed_open() {
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Pick(vec![1, 2]));
    rig.workspace.apply_tree_action(
        &rig.ctx,
        chart,
        TreeAction::Group(vec![
            crate::model::drawings::groups::Item::Drawing(2),
            crate::model::drawings::groups::Item::Drawing(1),
        ]),
    );
    let id = rig.chart_mut(chart).drawings[0].filing().unwrap().groups[0].id;
    assert!(rig.workspace.context.tree.opened.contains(&id));
}

#[test]
fn the_tree_follows_the_chart_being_worked_on() {
    let mut rig = Rig::new();
    let first = rig.chart("BTCUSDT", 100.0);
    let second = rig.chart("ETHUSDT", 100.0);
    rig.workspace.focus_chart(first);
    rig.workspace.toggle_object_tree();
    assert_eq!(rig.workspace.context.tree_chart, Some(first));
    rig.workspace.focus_chart(second);
    rig.workspace.sync_context_panels();
    assert_eq!(rig.workspace.context.tree_chart, Some(second));
    rig.workspace.toggle_object_tree();
    assert_eq!(rig.workspace.context.tree_chart, None);
}

#[test]
fn a_drop_in_the_tree_reorders_compared_markets_and_undo_restores_the_order() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    let eth = compared_market(&mut rig, chart, "ETHUSDT");
    let sol = compared_market(&mut rig, chart, "SOLUSDT");
    let doge = compared_market(&mut rig, chart, "DOGEUSDT");
    let order = |rig: &mut Rig| {
        rig.chart_mut(chart)
            .overlays
            .iter()
            .map(|overlay| overlay.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&mut rig), [eth, sol, doge]);
    let before = rig.workspace.history.steps();
    rig.workspace.apply_tree_action(
        &rig.ctx,
        chart,
        TreeAction::Drop {
            key: TreeKey::Overlay(doge),
            over: TreeKey::Overlay(eth),
        },
    );
    assert_eq!(order(&mut rig), [doge, eth, sol]);
    assert_eq!(rig.workspace.history.steps(), before + 1);
    rig.workspace.undo(&rig.ctx);
    assert_eq!(order(&mut rig), [eth, sol, doge]);
    // A drop onto a row of another kind changes nothing.
    rig.workspace.apply_tree_action(
        &rig.ctx,
        chart,
        TreeAction::Drop {
            key: TreeKey::Overlay(doge),
            over: TreeKey::Drawing(1),
        },
    );
    assert_eq!(order(&mut rig), [eth, sol, doge]);
}

#[test]
fn a_drop_in_the_tree_reorders_scripts_and_undo_restores_the_order() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    {
        let card = rig.chart_mut(chart);
        BuiltIn::Ema.set_applied(&mut card.indicators, true);
        for name in ["One", "Two", "Three"] {
            card.chart.add_pine_instance(None, name, "//@version=6");
        }
    }
    let order = |rig: &mut Rig| {
        rig.chart_mut(chart)
            .chart
            .pine_instances()
            .iter()
            .map(|script| script.id)
            .collect::<Vec<_>>()
    };
    let script = |id| TreeKey::Indicator(IndicatorKey::Script(id));
    assert_eq!(order(&mut rig), [1, 2, 3]);
    rig.workspace.apply_tree_action(
        &rig.ctx,
        chart,
        TreeAction::Drop {
            key: script(1),
            over: script(3),
        },
    );
    assert_eq!(order(&mut rig), [2, 3, 1]);
    rig.workspace.undo(&rig.ctx);
    assert_eq!(order(&mut rig), [1, 2, 3]);
    // Onto a built-in indicator, onto itself: no move and no undo step.
    let steps = rig.workspace.history.steps();
    for over in [
        TreeKey::Indicator(IndicatorKey::BuiltIn(BuiltIn::Ema)),
        script(1),
    ] {
        rig.workspace.apply_tree_action(
            &rig.ctx,
            chart,
            TreeAction::Drop {
                key: script(1),
                over,
            },
        );
    }
    assert_eq!(order(&mut rig), [1, 2, 3]);
    assert_eq!(rig.workspace.history.steps(), steps);
}

#[test]
fn the_tree_hides_and_removes_indicators_and_scripts() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    {
        let card = rig.chart_mut(chart);
        BuiltIn::Ema.set_applied(&mut card.indicators, true);
        card.chart
            .add_pine_instance(None, "My script", "//@version=6");
    }
    let ema = TreeKey::Indicator(IndicatorKey::BuiltIn(BuiltIn::Ema));
    let script = TreeKey::Indicator(IndicatorKey::Script(1));

    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::ToggleShown(ema));
    assert!(BuiltIn::Ema.hidden(&rig.chart_mut(chart).indicators));
    assert!(
        BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators),
        "hidden is not removed"
    );
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::ToggleShown(script));
    assert!(!rig.chart_mut(chart).chart.pine_instances()[0].visible);

    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(script));
    assert!(rig.chart_mut(chart).chart.pine_instances().is_empty());
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(ema));
    assert!(!BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));
    // Both removals undo, newest first.
    rig.workspace.undo(&rig.ctx);
    assert!(BuiltIn::Ema.applied(&rig.chart_mut(chart).indicators));
    rig.workspace.undo(&rig.ctx);
    assert_eq!(rig.chart_mut(chart).chart.pine_instances().len(), 1);
}

#[test]
fn the_tree_can_delete_a_drawing_from_a_newer_version_and_nothing_else_touches_it() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    let future = Drawing::Unreadable(serde_json::json!({"Spiral": {"id": 40, "blob": [1, 2]}}));
    rig.chart_mut(chart)
        .drawings
        .shown_mut()
        .push(future.clone());
    let stored = |rig: &mut Rig| -> Vec<u64> {
        rig.chart_mut(chart)
            .drawings
            .iter()
            .map(Drawing::stored_id)
            .collect()
    };
    assert_eq!(stored(&mut rig), [1, 2, 40]);
    // Hiding, locking and restyling find nothing to change in it, and it stays exactly as it was.
    for action in [
        TreeAction::SetShown(vec![40], false),
        TreeAction::SetLocked(vec![40], true),
        TreeAction::Settings(TreeKey::Drawing(40)),
        TreeAction::Reorder(40, 1),
    ] {
        rig.workspace.apply_tree_action(&rig.ctx, chart, action);
    }
    assert_eq!(rig.chart_mut(chart).drawings[2], future);
    assert!(!rig.workspace.history.can_undo(), "no change, no undo step");
    // Deleting it works, and undoes.
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(TreeKey::Drawing(40)));
    assert_eq!(stored(&mut rig), [1, 2]);
    rig.workspace.undo(&rig.ctx);
    assert_eq!(stored(&mut rig), [1, 2, 40]);
    assert_eq!(
        rig.chart_mut(chart).drawings[2],
        future,
        "restored untouched"
    );
}

#[test]
fn a_tree_action_for_a_closed_chart_does_nothing() {
    use crate::model::chart::object_tree::Key as TreeKey;
    use crate::ui::chart::object_tree::TreeAction;
    let (mut rig, chart) = tree_rig();
    rig.workspace
        .charts
        .retain(|candidate| candidate.id != chart);
    rig.workspace
        .apply_tree_action(&rig.ctx, chart, TreeAction::Delete(TreeKey::Drawing(1)));
    assert!(!rig.workspace.history.can_undo());
}

/// The labels and enabled state of a menu built for `context`, the way the screen builds it.
fn menu_items(rig: &Rig, context: &ChartContext) -> Vec<(String, bool)> {
    let facts = rig
        .workspace
        .context_facts(&rig.ctx, context, &[])
        .expect("facts");
    chart::context::menu(context, &facts)
        .into_iter()
        .filter_map(|entry| match entry {
            chart::context::Entry::Item(item) => Some((item.label.clone(), item.is_enabled())),
            chart::context::Entry::Separator | chart::context::Entry::Heading(_) => None,
        })
        .collect()
}

#[test]
fn paste_is_greyed_until_drawings_are_copied_then_enabled() {
    let mut rig = Rig::new();
    let source = rig.chart("BTCUSDT", 100.0);
    let target = rig.chart("ETHUSDT", 50.0);
    *rig.chart_mut(source).drawings.shown_mut() = vec![rectangle(1, 1_000)];

    let context = rig.open(target, 50.0);
    let paste = |rig: &Rig, context: &ChartContext| {
        menu_items(rig, context)
            .into_iter()
            .find(|(label, _)| label == "Paste")
            .expect("a Paste entry")
            .1
    };
    assert!(!paste(&rig, &context), "nothing has been copied");

    // Copy from the drawing's menu or Cmd+C: either way it is the workspace's copy.
    rig.workspace.tools.select(source, vec![1]);
    rig.workspace.copy_selection(&rig.ctx);
    assert!(paste(&rig, &context), "a copy is waiting");

    // And it works from the menu: choosing Paste adds the drawing to the clicked chart.
    rig.run(context, Command::Paste);
    assert_eq!(rig.drawing_ids(target).len(), 1);
}

#[test]
fn a_copy_stays_available_to_every_chart_and_tab_sharing_the_context() {
    // The copy lives in the egui context the app shares, not in one workspace.
    let mut first = Rig::new();
    let source = first.chart("BTCUSDT", 100.0);
    *first.chart_mut(source).drawings.shown_mut() = vec![rectangle(1, 1_000)];
    first.workspace.tools.select(source, vec![1]);
    first.workspace.copy_selection(&first.ctx);

    let mut second = Rig::new();
    second.ctx = first.ctx.clone();
    let chart = second.chart("ETHUSDT", 50.0);
    let context = second.open(chart, 50.0);
    let enabled = menu_items(&second, &context)
        .into_iter()
        .any(|(label, enabled)| label == "Paste" && enabled);
    assert!(enabled);
}

#[test]
fn the_template_the_chart_wears_is_marked_current_in_the_menu() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let store = rig.workspace.store.clone();
    let preset = rig
        .workspace
        .context
        .templates
        .entries(&store)
        .into_iter()
        .find(|entry| entry.built_in)
        .expect("a preset");

    let marked = |rig: &mut Rig| -> Vec<(u64, bool)> {
        rig.open(chart, 100.0);
        rig.workspace
            .context
            .menu
            .as_ref()
            .unwrap()
            .templates
            .iter()
            .map(|row| (row.id, row.current))
            .collect()
    };

    // Put another look on the chart, then give it the preset: only that one is current.
    let other = rig
        .workspace
        .context
        .templates
        .entries(&store)
        .into_iter()
        .filter(|entry| entry.built_in && entry.id != preset.id)
        .find(|entry| entry.appearance != preset.appearance)
        .expect("a preset with another look");
    let context = rig.open(chart, 100.0);
    rig.run(context, Command::ApplyTemplate(other.id));
    let before = marked(&mut rig);
    assert!(before.contains(&(other.id, true)));
    assert!(before.contains(&(preset.id, false)));

    let context = rig.open(chart, 100.0);
    rig.run(context, Command::ApplyTemplate(preset.id));
    let after = marked(&mut rig);
    assert!(after.contains(&(preset.id, true)));
    assert!(after.contains(&(other.id, false)));
    assert_eq!(
        after.iter().filter(|(_, current)| *current).count(),
        1,
        "{after:?}"
    );
}

// MARK: Post cards

const POST_LINK: &str = "https://x.com/degenview/status/1750000000000000000";
const OTHER_LINK: &str = "https://x.com/other/status/1750000000000000001";
const TRADINGVIEW_LINK: &str = "https://www.tradingview.com/chart/BTCUSD/AbCdEf12-A-sample-idea/";

fn card(tool: Tool, id: u64, link: &str) -> Drawing {
    let card = crate::model::annotation::link_card::LinkCard::new(
        crate::model::annotation::link_card::Link::parse(link).expect("a link"),
    );
    Drawing::build_with(
        tool,
        id,
        &[Anchor {
            time_ms: 1_000,
            price: 100.0,
        }],
        tool.default_style(),
        &crate::model::annotation::image_content::Content::Link(card),
    )
    .expect("a card")
}

fn card_of(rig: &mut Rig, chart: u64, id: u64) -> crate::model::annotation::link_card::LinkCard {
    match rig
        .chart_mut(chart)
        .drawings
        .iter()
        .find(|drawing| drawing.id() == id)
        .and_then(|drawing| drawing.geometry())
    {
        Some(crate::model::Geometry::Card { card, .. }) => card.clone(),
        other => panic!("not a card: {other:?}"),
    }
}

fn fetched_meta(title: &str) -> crate::model::annotation::link_card::LinkMeta {
    crate::model::annotation::link_card::LinkMeta {
        title: title.into(),
        author: "@degenview".into(),
        excerpt: "words".into(),
        fetched_at_ms: 5,
        ..Default::default()
    }
}

#[test]
fn a_pasted_link_waits_to_be_placed_in_the_middle_of_the_focused_chart() {
    use crate::model::annotation::image_content::Content;
    let mut rig = Rig::new();
    rig.chart("BTCUSDT", 100.0);
    rig.workspace.paste_text(&rig.ctx, "just some words");
    assert!(rig.workspace.content.pending.is_none(), "text is not ours");
    rig.workspace.paste_text(&rig.ctx, POST_LINK);
    assert!(matches!(
        &rig.workspace.content.pending,
        Some(Content::Link(card)) if card.link.url() == POST_LINK
    ));
    assert!(rig.workspace.content.place_now);
    assert_eq!(rig.workspace.tools.active_tool(), Tool::Post);
    rig.workspace.content.pending = None;
    rig.workspace.tools.put_down();
    rig.workspace.paste_text(&rig.ctx, TRADINGVIEW_LINK);
    assert!(
        rig.workspace.content.pending.is_none()
            && rig.workspace.tools.active_tool() == Tool::Cursor,
        "only X links become cards"
    );
    assert!(
        !rig.workspace.history.can_undo(),
        "nothing is created until it is placed"
    );
}

#[test]
fn a_card_opens_and_copies_its_link_only_when_asked() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    assert!(rig.copied().is_empty());
    rig.workspace
        .link_requested(&rig.ctx, chart, 1, crate::ui::LinkRequest::Copy);
    assert_eq!(rig.copied(), [POST_LINK]);
    assert_eq!(rig.message(), Some(("Copied the link.".to_owned(), false)));
    rig.workspace
        .link_requested(&rig.ctx, chart, 1, crate::ui::LinkRequest::Open);
    let opened: Vec<String> = rig.ctx.output(|output| {
        output
            .commands
            .iter()
            .filter_map(|command| match command {
                OutputCommand::OpenUrl(open) => Some(open.url.clone()),
                _ => None,
            })
            .collect()
    });
    assert_eq!(opened, [POST_LINK]);
}

#[test]
fn the_replace_sheet_survives_the_frame_that_follows_while_the_tool_is_the_cursor() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    rig.workspace.tools.put_down();
    rig.workspace
        .link_requested(&rig.ctx, chart, 1, crate::ui::LinkRequest::Replace);
    assert!(rig.workspace.content.links.sheet.is_some());
    let mut output = rig.ctx.run_ui(egui::RawInput::default(), |ui| {
        rig.workspace.tick_content(ui.ctx());
    });
    output.textures_delta.clear();
    assert!(
        rig.workspace.content.links.sheet.is_some(),
        "the sheet is still there"
    );
    // A sheet for a new post belongs to the Post tool and goes when it is put down.
    rig.workspace.content.links.start();
    let mut output = rig.ctx.run_ui(egui::RawInput::default(), |ui| {
        rig.workspace.tick_content(ui.ctx());
    });
    output.textures_delta.clear();
    assert!(rig.workspace.content.links.sheet.is_none());
}

#[test]
fn a_replaced_link_clears_the_old_preview_and_keeps_the_card() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut fetched = card(Tool::Post, 1, POST_LINK);
    if let Some(crate::model::Geometry::Card { card, .. }) = fetched.geometry_mut() {
        card.meta = Some(fetched_meta("Old"));
    }
    *rig.chart_mut(chart).drawings.shown_mut() = vec![fetched];
    let other = crate::model::annotation::link_card::Link::parse(
        "https://x.com/other/status/1750000000000000001",
    )
    .unwrap();
    rig.workspace.link_chosen(other.clone(), Some((chart, 1)));
    let after = card_of(&mut rig, chart, 1);
    assert_eq!(after.link, other);
    assert_eq!(after.meta, None);
}

#[test]
fn a_preview_is_not_fetched_until_the_service_is_allowed() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    rig.workspace
        .link_requested(&rig.ctx, chart, 1, crate::ui::LinkRequest::Fetch);
    assert!(
        rig.workspace.content.links.consent.is_some(),
        "it asks first"
    );
    assert!(
        rig.workspace.content.links.inbox.is_none(),
        "and contacts nobody"
    );
    assert!(!rig.workspace.previews_allowed());
    rig.workspace.allow_previews();
    assert!(rig.workspace.previews_allowed());
}

#[test]
fn a_placed_post_card_asks_for_its_preview_without_being_pressed() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    rig.workspace.tools.select(chart, vec![1]);
    rig.workspace.preview_placed_card(&rig.ctx);
    // Not allowed yet: the one-time question comes first, and nothing is contacted.
    assert!(rig.workspace.content.links.consent.is_some());
    assert!(rig.workspace.content.links.inbox.is_none());
}

#[test]
fn a_card_that_already_has_its_preview_or_is_not_a_card_is_left_alone() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut fetched = card(Tool::Post, 1, POST_LINK);
    if let Some(crate::model::Geometry::Card { card, .. }) = fetched.geometry_mut() {
        card.meta = Some(fetched_meta("Already"));
    }
    *rig.chart_mut(chart).drawings.shown_mut() = vec![fetched, rectangle(2, 5_000)];
    for ids in [vec![1], vec![2], vec![1, 2], vec![]] {
        rig.workspace.tools.select(chart, ids);
        rig.workspace.preview_placed_card(&rig.ctx);
        assert!(rig.workspace.content.links.consent.is_none());
        assert!(rig.workspace.content.links.inbox.is_none());
    }
    rig.workspace.tools.clear_selection();
    rig.workspace.preview_placed_card(&rig.ctx);
    assert!(rig.workspace.content.links.consent.is_none());
}

#[test]
fn the_choice_to_allow_previews_stays_on_this_mac() {
    use crate::sync::record::policy::{SettingPolicy, setting_policy};
    assert_eq!(
        setting_policy(crate::model::annotation::link_card::ContentPrefs::KEY),
        SettingPolicy::Local
    );
}

#[test]
fn a_fetched_preview_is_written_to_its_card_as_one_undo_step() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    let (sender, receiver) = std::sync::mpsc::channel();
    rig.workspace.content.links.inbox = Some(receiver);
    sender
        .send(crate::workspace::drawing::links::Fetched {
            chart_id: chart,
            drawing_id: 1,
            link: crate::model::annotation::link_card::Link::parse(POST_LINK).unwrap(),
            result: Ok(fetched_meta("Developers")),
        })
        .unwrap();
    rig.workspace.take_fetched();
    assert_eq!(
        card_of(&mut rig, chart, 1).meta,
        Some(fetched_meta("Developers"))
    );
    assert_eq!(rig.workspace.history.steps(), 1);
    assert!(rig.workspace.content.links.inbox.is_none());
    rig.workspace.undo(&rig.ctx);
    assert_eq!(card_of(&mut rig, chart, 1).meta, None);
}

#[test]
fn a_picture_already_kept_stays_when_a_fetch_has_none() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut kept = fetched_meta("Developers");
    kept.avatar = Some("a".repeat(64));
    let mut drawing = card(Tool::Post, 1, POST_LINK);
    if let Some(crate::model::Geometry::Card { card, .. }) = drawing.geometry_mut() {
        card.meta = Some(kept.clone());
    }
    *rig.chart_mut(chart).drawings.shown_mut() = vec![drawing];
    let (sender, receiver) = std::sync::mpsc::channel();
    rig.workspace.content.links.inbox = Some(receiver);
    sender
        .send(crate::workspace::drawing::links::Fetched {
            chart_id: chart,
            drawing_id: 1,
            link: crate::model::annotation::link_card::Link::parse(POST_LINK).unwrap(),
            result: Ok(fetched_meta("Developers")),
        })
        .unwrap();
    rig.workspace.take_fetched();
    assert_eq!(card_of(&mut rig, chart, 1).meta, Some(kept));
}

#[test]
fn a_preview_for_a_link_the_card_no_longer_has_is_dropped() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    let (sender, receiver) = std::sync::mpsc::channel();
    rig.workspace.content.links.inbox = Some(receiver);
    sender
        .send(crate::workspace::drawing::links::Fetched {
            chart_id: chart,
            drawing_id: 1,
            link: crate::model::annotation::link_card::Link::parse(
                "https://x.com/other/status/1750000000000000001",
            )
            .unwrap(),
            result: Ok(fetched_meta("Not this one")),
        })
        .unwrap();
    rig.workspace.take_fetched();
    assert_eq!(card_of(&mut rig, chart, 1).meta, None);
    assert!(!rig.workspace.history.can_undo());
}

#[test]
fn a_failed_fetch_says_why_and_leaves_the_card_alone() {
    use crate::service::annotation::link_fetch::FetchError;
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    *rig.chart_mut(chart).drawings.shown_mut() = vec![card(Tool::Post, 1, POST_LINK)];
    let (sender, receiver) = std::sync::mpsc::channel();
    rig.workspace.content.links.inbox = Some(receiver);
    sender
        .send(crate::workspace::drawing::links::Fetched {
            chart_id: chart,
            drawing_id: 1,
            link: crate::model::annotation::link_card::Link::parse(POST_LINK).unwrap(),
            result: Err(FetchError::Unavailable),
        })
        .unwrap();
    rig.workspace.take_fetched();
    assert_eq!(
        rig.message(),
        Some((FetchError::Unavailable.message(), true))
    );
    assert_eq!(card_of(&mut rig, chart, 1).meta, None);
    assert!(!rig.workspace.history.can_undo());
}

#[test]
fn replacing_the_link_of_a_card_drops_the_preview_of_the_old_one() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    let mut drawing = card(Tool::Post, 1, POST_LINK);
    if let Some(crate::model::Geometry::Card { card, .. }) = drawing.geometry_mut() {
        card.meta = Some(fetched_meta("Old"));
        card.size = [400.0, 200.0];
    }
    *rig.chart_mut(chart).drawings.shown_mut() = vec![drawing];
    let other = crate::model::annotation::link_card::Link::parse(
        "https://x.com/other/status/1750000000000000001",
    )
    .unwrap();
    rig.workspace.link_chosen(other.clone(), Some((chart, 1)));
    let replaced = card_of(&mut rig, chart, 1);
    assert_eq!(replaced.link, other);
    assert_eq!(replaced.meta, None);
    assert_eq!(replaced.size, [400.0, 200.0], "its size is kept");
    assert_eq!(rig.workspace.history.steps(), 1);
}

#[test]
fn a_new_link_waits_for_a_click_and_arms_its_tool() {
    use crate::model::annotation::image_content::Content;
    let mut rig = Rig::new();
    rig.chart("BTCUSDT", 100.0);
    let link = crate::model::annotation::link_card::Link::parse(OTHER_LINK).unwrap();
    rig.workspace.link_chosen(link, None);
    assert!(matches!(
        rig.workspace.content.pending,
        Some(Content::Link(_))
    ));
    assert!(!rig.workspace.content.place_now, "a click places it");
    assert_eq!(rig.workspace.tools.active_tool(), Tool::Post);
}

fn plus_request(price: f64) -> ContextRequest {
    let spot = crate::ui::PlusSpot {
        pane: None,
        value: price,
        time_ms: 5 * 86_400_000,
    };
    ContextRequest {
        at: pos2(300.0, 200.0),
        time_ms: Some(spot.time_ms),
        price: Some(price),
        target: Target::PriceAdd { pane: None },
        button: Some(crate::ui::PlusButton {
            rect: egui::Rect::from_min_size(pos2(280.0, 190.0), egui::vec2(18.0, 18.0)),
            spot,
        }),
    }
}

#[test]
fn shift_t_over_a_price_is_the_order_key_not_the_start_of_a_search() {
    let mut rig = Rig::new();
    rig.chart("BTCUSDT", 100.0);
    let mut time = 0.0;
    let mut frame = |rig: &mut Rig, events: Vec<egui::Event>| {
        time += 0.016;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1200.0, 800.0),
            )),
            time: Some(time),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = rig.ctx.run_ui(raw, |ui| {
            rig.workspace.handle_keyboard(ui);
            let mut host = crate::host::paper::PaperHost::load(rig.workspace.store.clone());
            egui::CentralPanel::default().show(ui, |ui| {
                rig.workspace.render_grid(ui, &mut host, ui.max_rect());
            });
        });
        output.textures_delta.clear();
    };
    frame(&mut rig, Vec::new());
    let pointer = egui::Event::PointerMoved(pos2(1100.0, 400.0));
    frame(&mut rig, vec![pointer]);
    for _ in 0..3 {
        frame(&mut rig, Vec::new());
    }
    assert!(
        rig.workspace.charts[0].chart.plus_spot().is_some(),
        "the pointer is on a price"
    );
    let t = egui::Event::Key {
        key: egui::Key::T,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::SHIFT,
    };
    frame(
        &mut rig,
        vec![
            egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
            t,
            egui::Event::Text("T".into()),
        ],
    );
    assert!(!rig.workspace.symbol_picker.is_open());
}

#[test]
fn a_second_click_on_the_plus_button_shuts_its_menu() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.open_context_menu(chart, plus_request(90.0));
    assert!(rig.workspace.context_menu_open());
    rig.workspace.open_context_menu(chart, plus_request(90.0));
    assert!(!rig.workspace.context_menu_open());
}

#[test]
fn the_plus_menu_draws_a_selected_horizontal_line_as_one_undo_step() {
    let mut rig = Rig::new();
    let chart = rig.chart("BTCUSDT", 100.0);
    rig.workspace.open_context_menu(chart, plus_request(90.0));
    let context = rig.workspace.context.menu.as_ref().unwrap().context.clone();
    rig.run(context, Command::DrawHorizontalLine);
    let ids = rig.drawing_ids(chart);
    assert_eq!(ids.len(), 1);
    let drawing = &rig.chart_mut(chart).drawings[0];
    assert_eq!(drawing.tool(), Some(Tool::HorizontalLine));
    assert_eq!(drawing.anchors()[0].price, 90.0);
    assert_eq!(rig.workspace.tools.selection(), Some(&(chart, ids.clone())));
    rig.workspace.undo(&rig.ctx);
    assert!(rig.drawing_ids(chart).is_empty());
}

/// The legend row's menu of a strategy offers its report and an indicator's does not; choosing it
/// opens the panel under the charts on that strategy.
#[test]
fn a_strategys_legend_menu_opens_its_report() {
    use crate::workspace::test_support::ScriptRig;
    let mut rig = ScriptRig::new();
    let strategy = rig.add_script(
        "Cross",
        "//@version=6\nstrategy(\"Cross\", overlay = true)\nif close > open\n    strategy.entry(\"L\", strategy.long)\n",
    );
    let line = rig.add_script(
        "Line",
        "//@version=6\nindicator(\"Line\", overlay = true)\nplot(close)\n",
    );
    let chart = rig.chart;
    let offered = |rig: &mut ScriptRig, instance| {
        let mut request = Rig::request(None, None);
        request.target = Target::Indicator {
            key: IndicatorKey::Script(instance),
        };
        rig.workspace.open_context_menu(chart, request);
        let open = rig.workspace.context.menu.as_ref().expect("menu opened");
        let facts = rig
            .workspace
            .context_facts(&rig.ctx, &open.context, &open.templates)
            .expect("facts");
        let offers = chart::context::menu(&open.context, &facts)
            .iter()
            .any(|entry| {
                matches!(entry, chart::context::Entry::Item(item)
                    if item.command == Some(Command::StrategyReport(instance)))
            });
        (open.context.clone(), offers)
    };
    assert!(!offered(&mut rig, line).1, "an indicator has no report");
    let (context, offers) = offered(&mut rig, strategy);
    assert!(offers);
    let ctx = rig.ctx.clone();
    rig.workspace.run_context_command(
        &ctx,
        &mut rig.paper,
        context,
        Command::StrategyReport(strategy),
    );
    assert_eq!(rig.workspace.context.report.chart, Some(chart));
    assert_eq!(rig.workspace.context.report.instance, Some(strategy));
}
