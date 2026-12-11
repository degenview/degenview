//! The user's own data (`CUSTOM:` symbols) behind `data_sources.read`.
//!
//! A tool permission alone never reaches it. A call that names the `custom` source is refused in
//! `mcp::tools` before it starts; what is left are the calls that reach such values without naming
//! them, and those are answered here, on the app thread: a chart that shows own data is closed to
//! the call, as are its replay and any change to when a price alert on own data fires, and a value
//! in an answer that lists many things is left out. Names, codes and the prices the user typed stay
//! visible.

use super::McpTabs;
use super::chart::source_slug;
use super::snapshot::SnapshotJobs;
use crate::mcp::alert::AlertCommand;
use crate::mcp::bridge::{McpCommand, McpError, McpReply};
use crate::mcp::replay::ReplayRequest;
use crate::mcp::snapshot::SnapshotCommand;
use crate::mcp::types::{AlertInfo, PineAlertFailureStage, PineAlertInfo};
use crate::model::alert::AlertId;
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use std::sync::Mutex;

/// Refuses a command whose answer could carry the values of a chart that shows own data. Only
/// asked for a client without `data_sources.read`.
pub fn check(
    command: &McpCommand,
    tabs: &impl McpTabs,
    jobs: &Mutex<SnapshotJobs>,
    own_alert: impl Fn(AlertId) -> bool,
) -> Result<(), McpError> {
    let own = match command {
        // What matters is what the picture holds, not what its chart shows now.
        McpCommand::Snapshot(SnapshotCommand::Poll { job_id }) => {
            lock(jobs).holds_own_data(*job_id)
        }
        // Moving a level or switching an alert on and watching it fire would read the value.
        McpCommand::Alert(AlertCommand::Update(request)) => own_alert(request.alert_id),
        McpCommand::Alert(AlertCommand::SetPaused {
            alert_id,
            paused: false,
        }) => own_alert(*alert_id),
        // The clock steps from bar to bar of every chart in the workspace.
        McpCommand::Replay(
            ReplayRequest::Get { workspace_id } | ReplayRequest::Control { workspace_id, .. },
        ) => tabs
            .with_workspace(
                *workspace_id,
                |workspace| Ok(workspace.shows_any_own_data()),
            )
            .unwrap_or(false),
        // A workspace or chart that is not there is the command's own error to report.
        _ => command
            .shown_chart()
            .is_some_and(|(workspace_id, chart_id)| {
                tabs.with_workspace(workspace_id, |workspace| {
                    Ok(workspace.shows_own_data(chart_id))
                })
                .unwrap_or(false)
            }),
    };
    if own {
        return Err(McpError::PermissionDenied(
            "This reads your own data, which needs the data_sources.read permission".into(),
        ));
    }
    Ok(())
}

/// Leaves own data out of an answer. Only for a client without `data_sources.read`.
pub fn redact(mut reply: McpReply) -> McpReply {
    match &mut reply {
        McpReply::Alerts(result) => result.alerts.iter_mut().for_each(hide_values),
        McpReply::AlertCreated(result) => hide_values(&mut result.alert),
        McpReply::AlertUpdated(result) => hide_values(&mut result.alert),
        McpReply::PineAlerts(result) => {
            let any_own = !crate::service::custom::library().definitions().is_empty();
            for alert in &mut result.subscriptions {
                hide_failure(alert, any_own);
            }
        }
        _ => {}
    }
    reply
}

/// A script stopped while running may quote what it read in its message, and a script on any
/// market can ask for the user's series.
fn hide_failure(alert: &mut PineAlertInfo, any_own: bool) {
    let custom = format!("{}:", source_slug(DataSource::Custom));
    // Also inside a formula.
    let may_quote = any_own || alert.instrument.to_ascii_lowercase().contains(&custom);
    if let Some(failure) = &mut alert.cannot_run
        && failure.stage == PineAlertFailureStage::Runtime
        && may_quote
    {
        failure.diagnostic.message =
            "Hidden: it may quote your own data, which needs data_sources.read".to_owned();
    }
}

/// A percent alert counts from a value read out of the data, and its target follows from it. A
/// price level the user typed is theirs to see.
fn hide_values(alert: &mut AlertInfo) {
    let own = [DataSource::Custom, DataSource::Formula]
        .into_iter()
        .find(|source| alert.source == source_slug(*source))
        .is_some_and(|source| source.reads_own_data(&alert.symbol));
    if own && alert.percent.is_some() {
        alert.reference_price = None;
        alert.target_price = None;
    }
}
