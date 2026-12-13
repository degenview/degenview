//! The user's own data behind `data_sources.read`: charts that show it, and values in lists.

use super::pine::empty_workspace;
use super::*;
use crate::host::mcp::own_data::{check, redact};
use crate::host::mcp::snapshot::SnapshotJobs;
use crate::mcp::alert::AlertCommand;
use crate::mcp::bridge::{McpCommand, McpError, McpReply};
use crate::mcp::chart::ChartCommand;
use crate::mcp::pine::PineCommand;
use crate::mcp::replay::ReplayRequest;
use crate::mcp::snapshot::SnapshotCommand;
use crate::mcp::types::{
    AlertConditionKind, AlertFrequencyKind, AlertInfo, AlertStatus, AlertsResult,
};
use std::cell::RefCell;

struct One(RefCell<ChartWorkspace>);

impl McpTabs for One {
    fn with_workspace<R>(
        &self,
        _id: u64,
        action: impl FnOnce(&mut ChartWorkspace) -> Result<R, McpError>,
    ) -> Result<R, McpError> {
        action(&mut self.0.borrow_mut())
    }

    fn each_workspace(&self, mut visit: impl FnMut(&ChartWorkspace, bool)) {
        visit(&self.0.borrow(), true);
    }

    fn find_in_pine_studios<R>(
        &self,
        _find: impl FnMut(&mut crate::pine_studio::PineStudio) -> Option<R>,
    ) -> Option<R> {
        None
    }
}

fn candles(chart_id: u64) -> McpCommand {
    McpCommand::Chart(ChartCommand::GetCandles {
        workspace_id: 1,
        chart_id,
        limit: 10,
        before: None,
    })
}

#[test]
fn a_chart_of_own_data_is_closed_to_reads_of_its_values() {
    let mut workspace = empty_workspace(1);
    let ctx = eframe::egui::Context::default();
    let own = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Custom, "SALES"), &ctx)
        .chart_id;
    let market = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
        .chart_id;
    let tabs = One(RefCell::new(workspace));
    let jobs = Mutex::new(SnapshotJobs::default());

    assert!(matches!(
        check(&candles(own), &tabs, &jobs, |_| false),
        Err(McpError::PermissionDenied(_))
    ));
    assert!(matches!(
        check(
            &McpCommand::Pine(PineCommand::ListInstances {
                workspace_id: 1,
                chart_id: own,
            }),
            &tabs,
            &jobs,
            |_| false
        ),
        Err(McpError::PermissionDenied(_))
    ));
    check(&candles(market), &tabs, &jobs, |_| false).expect("a venue's chart is as before");
    // Names are not values.
    check(
        &McpCommand::Chart(ChartCommand::ListCharts { workspace_id: 1 }),
        &tabs,
        &jobs,
        |_| false,
    )
    .expect("listing");
}

#[test]
fn a_picture_of_own_data_stays_closed_when_its_chart_is_gone() {
    // No chart shows own data any more: it was removed after the picture was frozen.
    let tabs = One(RefCell::new(empty_workspace(1)));
    let jobs = Mutex::new(SnapshotJobs::default());
    let (own, market) = {
        let mut jobs = jobs.lock().unwrap();
        (jobs.drawing(true), jobs.drawing(false))
    };
    let poll = |job_id| McpCommand::Snapshot(SnapshotCommand::Poll { job_id });
    assert!(matches!(
        check(&poll(own), &tabs, &jobs, |_| false),
        Err(McpError::PermissionDenied(_))
    ));
    check(&poll(market), &tabs, &jobs, |_| false).expect("a venue's picture is as before");
}

#[test]
fn own_data_is_closed_to_moving_its_alerts_and_to_its_replay() {
    let mut workspace = empty_workspace(1);
    let ctx = eframe::egui::Context::default();
    workspace.add_chart_for(&InstrumentId::new(DataSource::Custom, "SALES"), &ctx);
    let tabs = One(RefCell::new(workspace));
    let jobs = Mutex::new(SnapshotJobs::default());
    let resume = |paused| {
        McpCommand::Alert(AlertCommand::SetPaused {
            alert_id: 7,
            paused,
        })
    };
    let own = |id| id == 7;
    assert!(check(&resume(false), &tabs, &jobs, own).is_err());
    // Pausing reads nothing.
    check(&resume(true), &tabs, &jobs, own).expect("pausing");
    let clock = McpCommand::Replay(ReplayRequest::Get { workspace_id: 1 });
    assert!(check(&clock, &tabs, &jobs, own).is_err());
}

fn alert(source: &str, percent: Option<&str>) -> AlertInfo {
    AlertInfo {
        alert_id: "1".into(),
        instrument: format!("{source}:X"),
        source: source.into(),
        symbol: "X".into(),
        condition: AlertConditionKind::RisesBy,
        target_price: Some("110".into()),
        percent: percent.map(str::to_owned),
        reference_price: percent.map(|_| "100".to_owned()),
        currency: "USD".into(),
        frequency: AlertFrequencyKind::Once,
        status: AlertStatus::Active,
        note: String::new(),
        sends_to_webhooks: false,
        created_at: String::new(),
        updated_at: String::new(),
        last_triggered_at: None,
    }
}

#[test]
fn a_percent_alert_on_own_data_loses_the_values_it_counts_from() {
    let reply = redact(McpReply::Alerts(AlertsResult {
        alerts: vec![
            alert("custom", Some("10")),
            alert("custom", None),
            alert("binance", Some("10")),
        ],
        total: 3,
        truncated: false,
    }));
    let McpReply::Alerts(result) = reply else {
        panic!("not a list");
    };
    assert_eq!(result.alerts[0].reference_price, None);
    assert_eq!(result.alerts[0].target_price, None);
    // A level the user typed, and another venue's alert, stay.
    assert_eq!(result.alerts[1].target_price.as_deref(), Some("110"));
    assert_eq!(result.alerts[2].reference_price.as_deref(), Some("100"));
}
