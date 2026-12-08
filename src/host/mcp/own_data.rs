//! The user's own data (`CUSTOM:` symbols) behind `data_sources.read`.
//!
//! A tool permission alone never reaches it. A call that names the `custom` source is refused in
//! `mcp::tools` before it starts; what is left are the calls that reach such values without naming
//! them, and those are answered here, on the app thread: a chart that shows own data is closed to
//! the call, and a value in an answer that lists many things is left out. Names, codes and the
//! prices the user typed stay visible.

use super::McpTabs;
use super::chart::source_slug;
use super::snapshot::SnapshotJobs;
use crate::mcp::bridge::{McpCommand, McpError, McpReply};
use crate::mcp::snapshot::SnapshotCommand;
use crate::mcp::types::AlertInfo;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;
use std::sync::Mutex;

/// Refuses a command whose answer could carry the values of a chart that shows own data. Only
/// asked for a client without `data_sources.read`.
pub fn check(
    command: &McpCommand,
    tabs: &impl McpTabs,
    jobs: &Mutex<SnapshotJobs>,
) -> Result<(), McpError> {
    let own = match command {
        // What matters is what the picture holds, not what its chart shows now.
        McpCommand::Snapshot(SnapshotCommand::Poll { job_id }) => {
            lock(jobs).holds_own_data(*job_id)
        }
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
            "This chart shows your own data, which needs the data_sources.read permission".into(),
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
        _ => {}
    }
    reply
}

/// A percent alert counts from a value read out of the data, and its target follows from it. A
/// price level the user typed is theirs to see.
fn hide_values(alert: &mut AlertInfo) {
    if alert.source == source_slug(DataSource::Custom) && alert.percent.is_some() {
        alert.reference_price = None;
        alert.target_price = None;
    }
}
