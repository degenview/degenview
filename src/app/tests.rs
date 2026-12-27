use super::session::PersistedSession;
use super::window::{focused_viewports, set_window_title, settings_viewport_id};
use super::*;
use crate::host::tab::window::{CloseTarget, TabWindowHost};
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

#[test]
fn close_tab_reaches_settings_while_settings_has_the_keyboard() {
    let tabs = TabWindowHost::restore([1], Placement::default());
    let window = TabWindowHost::viewport_id(tabs.focused_window().unwrap());
    let target_with = |focused: egui::ViewportId| {
        let mut input = egui::RawInput::default();
        for viewport in [window, settings_viewport_id()] {
            let info = egui::ViewportInfo {
                focused: Some(viewport == focused),
                ..Default::default()
            };
            input.viewports.insert(viewport, info);
        }
        let mut target = None;
        let mut output = egui::Context::default().run_ui(input, |ui| {
            target = tabs.close_target(focused_viewports(ui.ctx()));
        });
        output.textures_delta.clear();
        target
    };
    assert_eq!(
        target_with(settings_viewport_id()),
        Some(CloseTarget::Window(settings_viewport_id()))
    );
    assert_eq!(target_with(window), Some(CloseTarget::Tab(1)));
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
