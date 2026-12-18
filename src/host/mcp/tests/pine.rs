use super::alert::NOW;
use super::*;
use crate::host::pine::backtest::{MAX_EQUITY_POINTS, MAX_TRADES_PAGE};
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::mcp::types::PineAlertFailureStage;
use crate::model::pine::command::NewScript;
use degenview_market_core::Kline;

use crate::model::alert::pine::{PineAlertSnapshot, PineAlertState, PineAlertSubscription};
use crate::model::pine::instance::{PineInstance, StoredInput};
use crate::workspace::PineRunView;
use degenview_pine::outputs::style_overrides::{StyleKind, StyleRow};
use degenview_pine::strategy::{OpenTrade, StrategyReport, StrategySettings, Trade};
use degenview_pine::syntax::token::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, SourceRange,
};

pub(super) fn empty_workspace(id: u64) -> ChartWorkspace {
    use crate::service::watchlist_quotes::WatchlistQuoteCoordinator;
    use crate::store::watchlist::WatchlistStore;
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let book = WatchlistQuoteBook::default();
    ChartWorkspace::empty(
        id,
        degenview_market_core::Timeframe::DAY_1,
        Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
        book.clone(),
        WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
        store,
    )
}

const STRATEGY_SOURCE: &str = "//@version=6\nstrategy(\"S\")\n";

fn trade(id: usize, profit: f64) -> Trade {
    Trade {
        id,
        entry_id: format!("e{id}"),
        exit_id: format!("x{id}"),
        is_long: id.is_multiple_of(2),
        quantity: 1.0,
        entry_bar: id * 2,
        entry_time: NOW + id as i64 * 1000,
        entry_price: 100.0,
        exit_bar: id * 2 + 1,
        exit_time: NOW + id as i64 * 1000 + 500,
        exit_price: 100.0 + profit,
        commission: 0.0,
        profit,
        ..Trade::default()
    }
}

fn report(trades: Vec<Trade>, equity: Vec<f64>) -> StrategyReport {
    StrategyReport {
        settings: StrategySettings::default(),
        trades,
        open_trades: vec![OpenTrade {
            entry_id: "open".into(),
            is_long: true,
            quantity: 2.0,
            entry_bar: 9,
            entry_time: NOW,
            entry_price: 101.0,
            entry_commission: 0.0,
            ..OpenTrade::default()
        }],
        equity,
        open_profit: 3.5,
        sharpe_ratio: None,
        buy_and_hold_return: None,
        risk: Default::default(),
        chart: crate::model::ChartKind::Standard,
    }
}

fn view(run: Option<PineRunView>) -> PineInstanceView {
    let style_rows = run.is_some().then(|| {
        vec![StyleRow {
            kind: StyleKind::Plot,
            output_id: 0,
            title: "SMA".into(),
            default_color: Some(0x2962_FFFF),
            default_width: Some(2),
        }]
    });
    let mut instance = PineInstance::new(4, Some("script-1".into()), "Strat", STRATEGY_SOURCE);
    instance.inputs.insert("len".into(), StoredInput::Int(30));
    instance
        .style_overrides
        .insert("plot.0.color".into(), "FF0000FF".into());
    instance
        .style_overrides
        .insert("plot.0.visible".into(), "false".into());
    instance
        .style_overrides
        .insert("plot.0.width".into(), "3".into());
    PineInstanceView {
        chart_id: 2,
        instrument: InstrumentId::new(DataSource::Binance, "BTCUSDT"),
        timeframe: degenview_market_core::Timeframe::DAY_1,
        instance,
        run,
        style_rows,
    }
}

fn run(strategy: Option<StrategyReport>, error: Option<Diagnostic>) -> PineRunView {
    PineRunView {
        error,
        bar_count: 500,
        is_strategy: strategy.is_some(),
        strategy,
    }
}

/// An update of only an instance's inputs and visibility.
fn change(inputs: Option<&InputArgs>, visible: Option<bool>) -> InstanceUpdate<'_> {
    InstanceUpdate {
        inputs,
        visible,
        properties: None,
    }
}

#[test]
fn a_strategys_properties_are_set_shown_and_checked() {
    use crate::model::pine::strategy_properties::StrategyProperties;
    use crate::model::pine::strategy_properties::{BarMagnifier, SettingOverrides};
    const STRATEGY: &str = "//@version=6\nstrategy(\"S\")\nplot(close)\n";
    const INDICATOR: &str = "//@version=6\nindicator(\"I\")\nplot(close)\n";
    let ctx = eframe::egui::Context::default();
    let mut workspace = empty_workspace(3);
    let chart_id = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    let apply = |workspace: &mut ChartWorkspace, source: &str| -> u64 {
        let script = ScriptToApply {
            script_id: "s1".into(),
            name: "S".into(),
            source: source.into(),
            inputs: Default::default(),
            unconfirmed: Vec::new(),
        };
        add_pine_instance(workspace, chart_id, &script, true)
            .unwrap()
            .instance_id
            .parse()
            .unwrap()
    };
    let strategy = apply(&mut workspace, STRATEGY);
    let indicator = apply(&mut workspace, INDICATOR);
    let properties = |magnifier: BarMagnifier| InstanceUpdate {
        properties: Some(StrategyProperties {
            overrides: SettingOverrides {
                initial_capital: Some(2_500.0),
                pyramiding: Some(3),
                ..SettingOverrides::default()
            },
            magnifier,
        }),
        ..InstanceUpdate::default()
    };
    let auto = BarMagnifier {
        enabled: true,
        timeframe: None,
    };

    let changed =
        update_pine_instance(&mut workspace, chart_id, strategy, properties(auto), &[]).unwrap();
    assert_eq!(changed.status, InstanceStatus::Updated);
    let shown = chart_pine_detail(&workspace, chart_id, strategy)
        .unwrap()
        .properties
        .expect("shown once set");
    assert_eq!(shown.initial_capital, Some(2_500.0));
    assert_eq!(shown.pyramiding, Some(3));
    assert_eq!(shown.bar_magnifier, "auto");
    assert_eq!(
        update_pine_instance(&mut workspace, chart_id, strategy, properties(auto), &[])
            .unwrap()
            .status,
        InstanceStatus::Unchanged
    );

    // A month never refines a chart's bars.
    let month = BarMagnifier {
        enabled: true,
        timeframe: Some(degenview_market_core::Timeframe::parse("1M").unwrap()),
    };
    assert!(matches!(
        update_pine_instance(&mut workspace, chart_id, strategy, properties(month), &[]),
        Err(McpError::InvalidArgument(_))
    ));
    assert!(matches!(
        update_pine_instance(
            &mut workspace,
            chart_id,
            indicator,
            properties(BarMagnifier::default()),
            &[]
        ),
        Err(McpError::InvalidArgument(message)) if message.contains("not a strategy")
    ));

    let cleared = InstanceUpdate {
        properties: Some(StrategyProperties::default()),
        ..InstanceUpdate::default()
    };
    update_pine_instance(&mut workspace, chart_id, strategy, cleared, &[]).unwrap();
    assert!(
        chart_pine_detail(&workspace, chart_id, strategy)
            .unwrap()
            .properties
            .is_none()
    );
}

#[test]
fn applying_changing_and_removing_a_script_report_what_happened() {
    const SOURCE: &str =
        "//@version=6\nindicator(\"I\")\nlen = input.int(20, \"L\", minval=1)\nplot(close)\n";
    let ctx = eframe::egui::Context::default();
    let mut workspace = empty_workspace(3);
    let chart_id = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    let script = ScriptToApply {
        script_id: "s1".into(),
        name: "I".into(),
        source: SOURCE.into(),
        inputs: Default::default(),
        unconfirmed: Vec::new(),
    };
    let args = |json: serde_json::Value| -> InputArgs { serde_json::from_value(json).unwrap() };

    assert!(matches!(
        add_pine_instance(&mut workspace, 99, &script, true),
        Err(McpError::NotFound(_))
    ));
    let added = add_pine_instance(&mut workspace, chart_id, &script, true).unwrap();
    assert_eq!(added.status, InstanceStatus::Added);
    assert_eq!(added.chart.instances.len(), 1);
    assert_eq!(added.chart.instances[0].instance_id, added.instance_id);
    assert_eq!(added.chart.instances[0].run_status, RunStatus::NotRun);
    let id: u64 = added.instance_id.parse().unwrap();

    let set = args(serde_json::json!({"len": 5}));
    let changed =
        update_pine_instance(&mut workspace, chart_id, id, change(Some(&set), None), &[]).unwrap();
    assert_eq!(changed.status, InstanceStatus::Updated);
    let again =
        update_pine_instance(&mut workspace, chart_id, id, change(Some(&set), None), &[]).unwrap();
    assert_eq!(again.status, InstanceStatus::Unchanged);
    let hidden =
        update_pine_instance(&mut workspace, chart_id, id, change(None, Some(false)), &[]).unwrap();
    assert!(!hidden.chart.instances[0].visible);
    assert!(matches!(
        update_pine_instance(
            &mut workspace,
            chart_id,
            id,
            change(Some(&args(serde_json::json!({"nope": 1}))), None),
            &[]
        ),
        Err(McpError::InvalidArgument(_))
    ));
    assert!(matches!(
        update_pine_instance(
            &mut workspace,
            chart_id,
            id + 1,
            change(None, Some(true)),
            &[]
        ),
        Err(McpError::NotFound(_))
    ));

    let removed = remove_pine_instance(&mut workspace, chart_id, id, &[]).unwrap();
    assert_eq!(removed.status, InstanceStatus::Removed);
    assert!(removed.chart.instances.is_empty());
    assert!(matches!(
        remove_pine_instance(&mut workspace, chart_id, id, &[]),
        Err(McpError::NotFound(_))
    ));
}

#[test]
fn a_report_carries_the_charts_own_numbers_and_the_context_that_made_them() {
    let trades = vec![
        trade(0, 10.0),
        trade(1, -4.0),
        trade(2, 6.0),
        trade(3, -2.0),
    ];
    let mut strategy = report(trades, vec![1000.0, 1010.0, 1006.0, 1012.0, 1010.0]);
    strategy.settings.initial_capital = 1000.0;
    strategy.risk = degenview_pine::strategy::risk::RiskFigures {
        sortino_ratio: Some(0.4),
        annual_return: Some(0.2),
        annual_volatility: Some(0.3),
        omega_ratio: Some(1.5),
        too_short: false,
    };
    let expected_net = strategy.net_profit();
    let (drawdown, fraction) = strategy.max_drawdown();
    let result = report_of(1, &view(Some(run(Some(strategy), None))), 0, 50, true);

    assert!(result.available && result.reason.is_none());
    let metrics = result.metrics.unwrap();
    assert_eq!(metrics.net_profit, Some(expected_net));
    assert_eq!(metrics.net_profit, Some(10.0));
    assert_eq!(
        (
            metrics.closed_trades,
            metrics.winning_trades,
            metrics.losing_trades
        ),
        (4, 2, 2)
    );
    assert_eq!(metrics.win_rate, Some(0.5));
    assert_eq!(metrics.max_drawdown, Some(drawdown));
    assert_eq!(metrics.max_drawdown_fraction, Some(fraction));
    assert_eq!((metrics.open_profit, metrics.open_trades), (Some(3.5), 1));
    assert_eq!(
        (metrics.sortino_ratio, metrics.omega_ratio),
        (Some(0.4), Some(1.5))
    );
    assert_eq!(
        (metrics.annualized_return, metrics.annualized_volatility),
        (Some(0.2), Some(0.3))
    );
    assert_eq!(metrics.calmar_ratio, Some(0.2 / fraction));
    // Ten made, against a drop of four; wins of 8 on average, losses of 3.
    assert_eq!(metrics.recovery_factor, Some(2.5));
    assert_eq!(metrics.payoff_ratio, Some(8.0 / 3.0));

    let context = result.context.unwrap();
    assert_eq!(context.kind, ReportSource::ChartInstance);
    assert_eq!(context.instrument, "BINANCE:BTCUSDT");
    assert_eq!(context.timeframe, "1D");
    assert_eq!(context.bar_count, 500);
    assert_eq!(context.script_id.as_deref(), Some("script-1"));
    assert_eq!(
        context.source_hash,
        crate::store::scripts::hash_source(STRATEGY_SOURCE)
    );
    assert_eq!(
        context.inputs["len"],
        serde_json::json!({"kind": "int", "value": 30})
    );
    assert_eq!(
        result.equity_curve,
        vec![1000.0, 1010.0, 1006.0, 1012.0, 1010.0]
    );
    assert_eq!(result.settings.unwrap().initial_capital, 1000.0);
    assert_eq!(result.open_trades[0].direction, TradeDirection::Long);
    assert!(result.trades[0].entry_time.ends_with('Z'));
}

#[test]
fn a_stocks_daily_trades_are_reported_at_the_open_of_their_sessions() {
    use degenview_market_core::market::bucket::Grid;
    use degenview_market_core::{Kline, Timeframe};
    use degenview_pine::compiler::{NoLibraries, program::SymbolInfo};
    use degenview_pine::runtime::execution::ExecutionController;
    use degenview_pine::syntax::token::Limits;

    const DAY: i64 = 86_400_000;
    // Tuesday 22 December 2026, stamped at UTC midnight.
    const TUESDAY: i64 = 1_797_897_600_000;
    let bars = [0, 1, 2].map(|day| Kline {
        open_time: TUESDAY + (day - 1) * DAY,
        close_time: TUESDAY + day * DAY - 1,
        open: 100.0,
        high: 100.0,
        low: 100.0,
        close: 100.0,
        volume: 1.0,
    });
    let mut chart = ExecutionController::new(
        "//@version=6\nstrategy(\"S\")\nif bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
         if bar_index == 1\n    strategy.close(\"L\")",
        Default::default(),
        SymbolInfo {
            kind: "stock".to_owned(),
            grid: Grid::UsEquities,
            ..SymbolInfo::default()
        },
        None,
        Limits::default(),
        &NoLibraries,
        None,
        None,
    )
    .expect("compiles")
    .with_timeframe(Timeframe::DAY_1);
    let update = chart.update(&bars, None, TUESDAY + 3 * DAY);
    assert!(update.error.is_none(), "{:?}", update.error);
    let result = report_of(
        1,
        &view(Some(run(update.output.strategy, None))),
        0,
        50,
        false,
    );
    assert_eq!(result.trades[0].entry_time, "2026-12-22T14:30:00.000Z");
    assert_eq!(result.trades[0].exit_time, "2026-12-23T14:30:00.000Z");
}

#[test]
fn trades_are_paged_and_equity_is_thinned_but_keeps_its_ends() {
    let trades: Vec<Trade> = (0..450).map(|id| trade(id, 1.0)).collect();
    let equity: Vec<f64> = (0..1000).map(f64::from).collect();
    let view = view(Some(run(Some(report(trades, equity)), None)));

    let first = report_of(1, &view, 0, 200, false);
    assert_eq!(
        (first.trades.len(), first.trades_total, first.trades_offset),
        (200, 450, 0)
    );
    assert_eq!(first.trades[0].id, 0);
    assert!(first.equity_curve.is_empty(), "equity is opt-in");
    let last = report_of(1, &view, 400, 200, false);
    assert_eq!((last.trades.len(), last.trades[0].id), (50, 400));
    let beyond = report_of(1, &view, 10_000, 10, false);
    assert!(beyond.trades.is_empty() && beyond.trades_total == 450);
    // A limit over the cap, or zero, is clamped, never honoured.
    assert_eq!(
        report_of(1, &view, 0, 10_000, false).trades.len(),
        MAX_TRADES_PAGE
    );
    assert_eq!(report_of(1, &view, 0, 0, false).trades.len(), 1);

    let curve = report_of(1, &view, 0, 1, true);
    assert_eq!(curve.equity_curve.len(), MAX_EQUITY_POINTS);
    assert_eq!(curve.equity_points_total, 1000);
    assert_eq!(curve.equity_curve.first(), Some(&0.0));
    assert_eq!(curve.equity_curve.last(), Some(&999.0));
    assert!(curve.equity_curve.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn no_report_is_a_typed_unavailable_result_never_a_stale_one() {
    let never_run = report_of(1, &view(None), 0, 50, true);
    assert!(!never_run.available);
    assert!(never_run.reason.as_deref().unwrap().contains("not run"));
    assert!(
        never_run.context.is_none() && never_run.metrics.is_none() && never_run.trades.is_empty()
    );

    let indicator = report_of(1, &view(Some(run(None, None))), 0, 50, false);
    assert!(!indicator.available);
    assert!(
        indicator
            .reason
            .as_deref()
            .unwrap()
            .contains("not a strategy")
    );

    let failed = Diagnostic::error(
        "PINE8004",
        DiagnosticCategory::Runtime,
        "boom",
        SourceRange::ZERO,
    );
    let broken = report_of(1, &view(Some(run(None, Some(failed)))), 0, 50, false);
    assert!(!broken.available);
    assert!(broken.reason.as_deref().unwrap().contains("failed"));
}

#[test]
fn non_finite_numbers_never_reach_the_json() {
    let mut strategy = report(vec![trade(0, 5.0)], vec![1.0]);
    strategy.open_profit = f64::NAN;
    let result = report_of(1, &view(Some(run(Some(strategy), None))), 0, 50, false);
    let metrics = result.metrics.unwrap();
    assert_eq!(metrics.open_profit, None);
    assert_eq!(
        metrics.profit_factor, None,
        "no losing trade: no finite factor"
    );
    assert_eq!((metrics.payoff_ratio, metrics.calmar_ratio), (None, None));
    assert!(serde_json::to_string(&metrics).unwrap().contains("null"));
}

#[test]
fn style_rows_show_defaults_and_this_instances_overrides() {
    let styles = styles_of(1, &view(Some(run(None, None))));
    assert!(styles.available && styles.reason.is_none());
    assert_eq!(styles.rows.len(), 1);
    let row = &styles.rows[0];
    assert_eq!(
        (row.id.as_str(), row.kind.as_str(), row.title.as_str()),
        ("plot.0", "plot", "SMA")
    );
    assert_eq!(row.default_color.as_deref(), Some("#2962FFFF"));
    assert_eq!(row.default_width, Some(2));
    assert_eq!(row.overrides.visible, Some(false));
    assert_eq!(row.overrides.color.as_deref(), Some("FF0000FF"));
    assert_eq!(row.overrides.width, Some(3));

    let unrun = styles_of(1, &view(None));
    assert!(!unrun.available && unrun.rows.is_empty());
    assert!(unrun.reason.is_some());
}

#[test]
fn applied_instances_report_run_status_and_the_hash_of_their_own_source() {
    let info = applied_info(&view(None));
    assert_eq!(
        (info.instance_id.as_str(), info.run_status),
        ("4", RunStatus::NotRun)
    );
    assert_eq!(info.is_strategy, None);
    assert_eq!(info.script_id.as_deref(), Some("script-1"));
    assert_eq!(
        info.source_hash,
        crate::store::scripts::hash_source(STRATEGY_SOURCE)
    );

    assert_eq!(
        applied_info(&view(Some(run(None, None)))).run_status,
        RunStatus::Ok
    );
    let failed = Diagnostic::error(
        "PINE8004",
        DiagnosticCategory::Runtime,
        "boom",
        SourceRange::ZERO,
    );
    let broken = applied_info(&view(Some(run(None, Some(failed)))));
    assert_eq!(broken.run_status, RunStatus::Error);
    assert_eq!(broken.error.unwrap().code, "PINE8004");
    assert!(matches!(
        applied_info(&view(Some(run(Some(report(vec![], vec![])), None)))).is_strategy,
        Some(true)
    ));

    let detail = detail_of(1, &view(None));
    assert_eq!(
        detail.inputs["len"],
        serde_json::json!({"kind": "int", "value": 30})
    );
    assert_eq!(detail.style_overrides["plot.0.visible"], "false");
    assert_eq!(detail.bar_count, None);
    let _ = DiagnosticSeverity::Error;
}

#[test]
fn a_workspace_lists_its_applied_scripts_and_says_when_they_have_not_run() {
    let ctx = eframe::egui::Context::default();
    let mut workspace = empty_workspace(11);
    let chart = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    workspace.add_script_on_focused(NewScript::new(Some("s1".into()), "One", STRATEGY_SOURCE));
    workspace.add_script_on_focused(NewScript::new(Some("s1".into()), "One", STRATEGY_SOURCE));

    let list = list_chart_pine(&workspace, chart).unwrap();
    assert_eq!(
        (
            list.workspace_id.as_str(),
            list.instrument.as_str(),
            list.timeframe.as_str()
        ),
        ("11", "BINANCE:BTCUSDT", "1D")
    );
    assert_eq!(
        list.instances.len(),
        2,
        "the same script can be applied twice"
    );
    assert_ne!(list.instances[0].instance_id, list.instances[1].instance_id);
    assert!(
        list.instances
            .iter()
            .all(|i| i.run_status == RunStatus::NotRun)
    );

    let second: u64 = list.instances[1].instance_id.parse().unwrap();
    assert_eq!(
        chart_pine_detail(&workspace, chart, second)
            .unwrap()
            .instance
            .script_name,
        "One"
    );
    let report = pine_report(&workspace, chart, second, 0, 50, false).unwrap();
    assert!(!report.available);
    assert!(!pine_styles(&workspace, chart, second).unwrap().available);

    assert!(matches!(
        list_chart_pine(&workspace, 999),
        Err(McpError::NotFound(_))
    ));
    assert!(matches!(
        chart_pine_detail(&workspace, chart, 999),
        Err(McpError::NotFound(_))
    ));
    assert!(matches!(
        pine_report(&workspace, chart, 999, 0, 1, false),
        Err(McpError::NotFound(_))
    ));
}

#[test]
fn legacy_alerts_guard_chart_edits_but_independent_snapshots_allow_them() {
    const SOURCE: &str =
        "//@version=6\nindicator(\"I\")\nlen = input.int(20, \"L\", minval=1)\nplot(close)\n";
    let ctx = eframe::egui::Context::default();
    let mut workspace = empty_workspace(3);
    let chart_id = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    let script = ScriptToApply {
        script_id: "s1".into(),
        name: "I".into(),
        source: SOURCE.into(),
        inputs: Default::default(),
        unconfirmed: Vec::new(),
    };
    let id: u64 = add_pine_instance(&mut workspace, chart_id, &script, true)
        .unwrap()
        .instance_id
        .parse()
        .unwrap();
    let alert = |state, instance_id, chart_id| PineAlertSubscription {
        id: 55,
        workspace_id: Some(3),
        chart_id,
        instance_id: Some(instance_id),
        script_id: Some("s1".into()),
        script_name: "I".into(),
        source: SOURCE.into(),
        inputs: Default::default(),
        symbol_key: "binance:BTCUSDT".into(),
        timeframe: "1d".into(),
        source_hash: "abc".into(),
        note: String::new(),
        state,
        created_at_ms: NOW,
        webhook_endpoint_ids: Vec::new(),
        snapshot: None,
    };
    let armed = [alert(PineAlertState::Active, id, chart_id)];
    let set: InputArgs = serde_json::from_value(serde_json::json!({"len": 5})).unwrap();

    let refused = update_pine_instance(
        &mut workspace,
        chart_id,
        id,
        change(Some(&set), None),
        &armed,
    );
    assert!(
        matches!(&refused, Err(McpError::Conflict(message)) if message.contains("55")),
        "{refused:?}"
    );
    assert!(matches!(
        remove_pine_instance(&mut workspace, chart_id, id, &armed),
        Err(McpError::Conflict(_))
    ));
    // Nothing changed.
    let listed = list_chart_pine(&workspace, chart_id).unwrap();
    assert_eq!(listed.instances.len(), 1);
    assert_eq!(
        chart_pine_detail(&workspace, chart_id, id)
            .unwrap()
            .inputs
            .len(),
        0
    );

    // Hiding it, or setting an input to what it already is, leaves the alert alone.
    assert!(
        update_pine_instance(
            &mut workspace,
            chart_id,
            id,
            change(None, Some(false)),
            &armed
        )
        .is_ok()
    );
    let same: InputArgs = serde_json::from_value(serde_json::json!({"len": 20})).unwrap();
    assert_eq!(
        update_pine_instance(
            &mut workspace,
            chart_id,
            id,
            change(Some(&same), None),
            &armed
        )
        .unwrap()
        .status,
        InstanceStatus::Unchanged
    );
    // Another instance's alert, a paused or silenced one, or another chart's, does not block.
    for other in [
        alert(PineAlertState::Active, id + 1, chart_id),
        alert(PineAlertState::Paused, id, chart_id),
        alert(PineAlertState::ScriptChanged, id, chart_id),
        alert(PineAlertState::Active, id, chart_id + 1),
        // The chart of the same id on another tab.
        PineAlertSubscription {
            workspace_id: Some(2),
            ..alert(PineAlertState::Active, id, chart_id)
        },
    ] {
        assert!(
            update_pine_instance(
                &mut workspace,
                chart_id,
                id,
                change(Some(&set), None),
                std::slice::from_ref(&other)
            )
            .is_ok(),
            "{other:?}"
        );
    }
    let snapshot = PineAlertSubscription {
        snapshot: Some(PineAlertSnapshot::default()),
        ..alert(PineAlertState::Active, id, chart_id)
    };
    assert!(
        update_pine_instance(
            &mut workspace,
            chart_id,
            id,
            change(Some(&set), None),
            std::slice::from_ref(&snapshot)
        )
        .is_ok()
    );
    assert!(remove_pine_instance(&mut workspace, chart_id, id, &[snapshot]).is_ok());
}

#[test]
fn script_alert_subscriptions_are_listed_without_webhooks_or_invented_history() {
    let subscription = PineAlertSubscription {
        id: 1_791_000_000_000_000_001,
        workspace_id: Some(1),
        chart_id: 2,
        instance_id: Some(4),
        script_id: Some("script-1".into()),
        script_name: "Strat".into(),
        source: STRATEGY_SOURCE.into(),
        inputs: Default::default(),
        symbol_key: "binance:BTCUSDT".into(),
        timeframe: "1d".into(),
        source_hash: "abc".into(),
        note: "watch".into(),
        state: PineAlertState::ScriptChanged,
        created_at_ms: NOW,
        webhook_endpoint_ids: vec![424_242],
        snapshot: None,
    };
    let store = Store::open_in_memory().expect("open");
    let result = pine_alerts(&[subscription], &PineSubscriptionHost::load(&store));
    assert_eq!(result.total, 1);
    let info = &result.subscriptions[0];
    assert_eq!(info.cannot_run, None);
    assert_eq!(info.subscription_id, "1791000000000000001");
    assert_eq!(
        (
            info.state,
            info.instrument.as_str(),
            info.timeframe.as_str()
        ),
        (ScriptAlertState::ScriptChanged, "binance:BTCUSDT", "1d")
    );
    assert!(info.sends_to_webhooks);
    assert!(!result.event_history_available && result.recent_events.is_empty());
    let json = serde_json::to_string(&result).unwrap();
    assert!(
        !json.contains("424242") && !json.contains(STRATEGY_SOURCE.trim()),
        "{json}"
    );
}

/// What the list reads back from the store: the newest 50 events, newest first, as one line each,
/// with nothing of the message or the webhooks, and "available" only when the store answered.
#[test]
fn the_alert_list_carries_the_newest_fifty_trigger_events_and_no_message() {
    use crate::store::pine::PineAlertHistoryEvent;
    use degenview_alert_core::PineAlertSignalKind;
    use degenview_pine::builtins::alert::frequency::AlertFrequency;
    use degenview_pine::runtime::state::AlertEvent;

    let store = Store::open_in_memory().expect("open");
    let alert = PineAlertSubscription {
        id: 1_791_000_000_000_000_007,
        workspace_id: None,
        chart_id: 0,
        instance_id: None,
        script_id: Some("script-1".into()),
        script_name: "Strat".into(),
        source: STRATEGY_SOURCE.into(),
        inputs: Default::default(),
        symbol_key: "binance:BTCUSDT".into(),
        timeframe: "1h".into(),
        source_hash: crate::store::scripts::hash_source(STRATEGY_SOURCE),
        note: String::new(),
        state: PineAlertState::Active,
        created_at_ms: NOW,
        webhook_endpoint_ids: Vec::new(),
        snapshot: Some(PineAlertSnapshot::default()),
    };
    store.insert_pine_alert(&alert).expect("insert");
    // As the runner holds it: the stored row, revision and all.
    let alert = store.pine_alert(alert.id).expect("read").expect("stored");
    let event = |at: i64| {
        PineAlertHistoryEvent::from_signal(
            &alert,
            &AlertEvent {
                id: at as usize,
                site: 9,
                signal_site: 15,
                kind: PineAlertSignalKind::Condition,
                context: None,
                bar: at as usize,
                time: at,
                message: "SECRET-BODY".into(),
                frequency: AlertFrequency::All,
                is_realtime: true,
                close_time: 0,
                is_confirmed: true,
            },
            at,
        )
    };
    let mut empty = pine_alerts(&[], &PineSubscriptionHost::load(&store));
    attach_recent_events(&mut empty, &store);
    assert!(empty.event_history_available && empty.recent_events.is_empty());

    for at in 1..=60 {
        let key = format!("bar-{at}");
        store
            .record_pine_alert_event(&alert, Some(&key), &event(NOW + at * 1_000))
            .expect("record")
            .expect("recorded");
    }
    let mut result = pine_alerts(
        std::slice::from_ref(&alert),
        &PineSubscriptionHost::load(&store),
    );
    attach_recent_events(&mut result, &store);
    assert!(result.event_history_available);
    assert_eq!(result.recent_events.len(), 50);
    let newest = degenview_market_core::calendar::iso8601(NOW + 60_000);
    let oldest_kept = degenview_market_core::calendar::iso8601(NOW + 11_000);
    assert!(
        result.recent_events[0].starts_with(&newest),
        "{:?}",
        result.recent_events[0]
    );
    assert!(result.recent_events[49].starts_with(&oldest_kept));
    assert!(
        result.recent_events[0].ends_with(&format!("{} · binance:BTCUSDT · 1h", alert.id)),
        "{:?}",
        result.recent_events[0]
    );
    let json = serde_json::to_string(&result).unwrap();
    assert!(!json.contains("SECRET-BODY"), "{json}");
}

#[test]
fn an_active_script_alert_that_cannot_run_is_listed_with_why() {
    let alert = |id: u64, source: &str| PineAlertSubscription {
        id,
        workspace_id: Some(1),
        chart_id: 1,
        instance_id: Some(10),
        script_id: None,
        script_name: "S".into(),
        source: source.into(),
        inputs: Default::default(),
        symbol_key: "binance:BTCUSDT".into(),
        timeframe: "1h".into(),
        source_hash: crate::store::scripts::hash_source(source),
        note: String::new(),
        state: PineAlertState::Active,
        created_at_ms: NOW,
        webhook_endpoint_ids: Vec::new(),
        snapshot: Some(PineAlertSnapshot::default()),
    };
    let uncompilable = "//@version=6\nindicator(\"S\")\nplot(nope)";
    let stops = "//@version=6\nindicator(\"S\")\nruntime.error(\"early\")";
    let subscriptions = [alert(1, uncompilable), alert(2, stops)];
    let store = Store::open_in_memory().expect("open");
    store
        .replace_pine_subscriptions(&subscriptions)
        .expect("write");
    let mut alert_runs = PineSubscriptionHost::load(&store);
    let bars = [Kline {
        open_time: 0,
        close_time: 3_600_000,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 1.0,
    }];
    alert_runs.run_with_test_bars(
        "binance:BTCUSDT",
        degenview_market_core::Timeframe::HOUR_1,
        &bars,
        NOW,
    );

    let listed = pine_alerts(&subscriptions, &alert_runs);
    let why: Vec<_> = listed
        .subscriptions
        .iter()
        .map(|info| {
            let failure = info.cannot_run.as_ref().expect("a failure");
            assert_eq!(info.state, ScriptAlertState::Active);
            (
                failure.stage,
                failure.diagnostic.line,
                failure.diagnostic.message.as_str(),
            )
        })
        .collect();
    assert_eq!(why[0].0, PineAlertFailureStage::Compile);
    assert_eq!(why[0].1, 3);
    assert!(why[0].2.contains("nope"), "{}", why[0].2);
    assert_eq!(why[1], (PineAlertFailureStage::Runtime, 3, "early"));
}
