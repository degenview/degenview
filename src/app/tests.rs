use super::alert::window::{alerts_viewport_id, script_editor_viewport_id};
use super::session::PersistedSession;
use super::window::{close_front, doji_viewport_id, set_window_title, settings_viewport_id};
use super::*;
use crate::host::tab::window::TabWindowHost;
use crate::workspace::PersistedChart;
use crate::workspace::PersistedWorkspace;
use degenview_chart_core::grid::{self, ChartColumn};
use degenview_market_core::DataSource;

fn title_commands(ctx: &egui::Context, title: &str) -> usize {
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        set_window_title(ui.ctx(), title.to_owned());
    });
    output.textures_delta.clear();
    output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or(0, |viewport| {
            viewport
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Title(_)))
                .count()
        })
}

#[test]
fn a_window_is_titled_only_when_its_title_changes() {
    let ctx = egui::Context::default();
    assert_eq!(title_commands(&ctx, "BTCUSDT"), 1);
    // A viewport command asks egui for another frame, so repeating it never lets the app idle.
    assert_eq!(title_commands(&ctx, "BTCUSDT"), 0);
    assert_eq!(title_commands(&ctx, "BTCUSDT"), 0);
    assert_eq!(title_commands(&ctx, "ETHUSDT"), 1);
    assert_eq!(title_commands(&ctx, "ETHUSDT"), 0);
}

/// What ⌘W does while `focused` has the keyboard: the tab it asks the app to close, and the
/// windows it asks to close themselves.
fn close_tab_with(
    tabs: &TabWindowHost,
    open: &[egui::ViewportId],
    focused: egui::ViewportId,
) -> (Option<u64>, Vec<egui::ViewportId>) {
    let mut input = egui::RawInput::default();
    for viewport in open.iter().chain([&egui::ViewportId::ROOT]) {
        let info = egui::ViewportInfo {
            focused: Some(*viewport == focused),
            ..Default::default()
        };
        input.viewports.insert(*viewport, info);
    }
    let ctx = egui::Context::default();
    // Windows of their own, as eframe makes them.
    ctx.set_embed_viewports(false);
    let mut tab = None;
    let mut output = ctx.run_ui(input, |ui| {
        for viewport in open {
            let builder = egui::ViewportBuilder::default();
            ui.ctx()
                .show_viewport_deferred(*viewport, builder, |_, _| {});
        }
        tab = close_front(ui.ctx(), tabs);
    });
    output.textures_delta.clear();
    let closed = output
        .viewport_output
        .iter()
        .filter(|(_, viewport)| viewport.commands.contains(&egui::ViewportCommand::Close))
        .map(|(id, _)| *id)
        .collect();
    (tab, closed)
}

#[test]
fn close_tab_closes_each_window_without_tabs_and_leaves_the_tab_behind_it() {
    let tabs = TabWindowHost::restore([1], Placement::default());
    let window = TabWindowHost::viewport_id(tabs.focused_window().unwrap());
    let without_tabs = [
        settings_viewport_id(),
        doji_viewport_id(),
        alerts_viewport_id(),
        script_editor_viewport_id(),
        financials::viewport_id(),
    ];
    let open: Vec<_> = without_tabs.into_iter().chain([window]).collect();
    for focused in without_tabs {
        assert_eq!(close_tab_with(&tabs, &open, focused), (None, vec![focused]));
    }
    // The tab window itself is never told to close: its tab is the app's to close, and may ask.
    assert_eq!(close_tab_with(&tabs, &open, window), (Some(1), Vec::new()));
}

#[test]
fn persisted_session_round_trips() {
    let session = PersistedSession {
        next_id: 3,
        tabs: vec![PersistedTab::Chart(Box::new(PersistedWorkspace {
            id: 2,
            timeframe: Timeframe::HOUR_1,
            watchlist_visible: true,
            news_visible: true,
            watchlist_shows_detail: true,
            watchlist_heatmap: true,
            watchlist_selected_list: Some(17),
            charts: vec![PersistedChart {
                session: Default::default(),
                timeframe: None,
                id: 1,
                symbol: "ETHUSDT".into(),
                source: DataSource::Binance,
                log_scale: false,
                scale_mode: None,
                scale_inverted: false,
                y_zoom: 1.0,
                indicators: crate::model::IndicatorConfig::default(),
                appearance: crate::model::ChartAppearance::default(),
                drawings: Default::default(),
                pine_instances: Vec::new(),
                candle_count: 0,
                viewport: Default::default(),
                title: None,
                pm_series: Vec::new(),
                image_url: None,
                card: None,
                overlays: Default::default(),
                legend_collapsed: false,
            }],
            columns: vec![ChartColumn::new(10, vec![1])],
            focused: Some(1),
            next_id: 3,
            sync: Default::default(),
            active_view: Some(9),
            custom_title: None,
            link: None,
            unsaved: None,
            shared: Vec::new(),
            start_blank: false,
        }))],
    };
    let encoded = serde_json::to_string(&session).expect("serialize session");
    let decoded: PersistedSession = serde_json::from_str(&encoded).expect("deserialize session");
    assert_eq!(decoded, session);
}

#[test]
fn a_tab_row_with_a_resized_grid_decodes_as_a_chart_tab() {
    // The row is untagged: a column field it cannot read would make the whole tab fail.
    let mut columns = vec![
        ChartColumn::new(10, vec![1, 2]),
        ChartColumn::new(11, vec![3]),
    ];
    grid::set_widths(&mut columns, &[3, 1]);
    grid::set_row_heights(&mut columns, 10, &[1, 4]);
    let row = serde_json::json!({
        "id": 2,
        "timeframe": "Hour",
        "watchlist_visible": false,
        "charts": [],
        "columns": columns,
        "focused": null
    });

    let PersistedTab::Chart(tab) = serde_json::from_value(row).expect("resized tab") else {
        panic!("a chart tab");
    };
    assert_eq!(tab.columns, columns);
}

#[test]
fn old_chart_tab_shape_and_portfolio_tab_both_decode() {
    let old_chart = serde_json::json!({
        "id": 2,
        "timeframe": "Hour",
        "watchlist_visible": true,
        "charts": [],
        "columns": [],
        "focused": null
    });
    let portfolio = serde_json::json!({ "id": 9, "kind": "portfolio" });

    let chart: PersistedTab = serde_json::from_value(old_chart).expect("old chart tab");
    let special: PersistedTab = serde_json::from_value(portfolio).expect("portfolio tab");
    assert!(matches!(chart, PersistedTab::Chart(_)));
    assert_eq!(
        special,
        PersistedTab::Special(PersistedSpecialTab {
            id: 9,
            kind: PersistedSpecialTabKind::Portfolio,
        })
    );
}
