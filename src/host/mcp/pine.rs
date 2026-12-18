use super::alert::MAX_ALERTS;
use super::alert::alerts_unavailable;
use crate::host::mcp::{McpTabs, confirmation};
use crate::host::pine::backtest::report_detail;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::mcp::bridge::{McpError, McpReply};
use crate::mcp::confirm::Summary;
use crate::mcp::pine::{InputArgs, PineCommand, ScriptToApply, diagnostic_info};
use crate::mcp::state::McpShared;
use crate::mcp::types::{
    AppliedPineDetail, AppliedPineInfo, AppliedPineList, EditStatus, InstanceStatus,
    PineAlertFailureInfo, PineAlertFailureStage, PineAlertInfo, PineAlertsResult, PineEditResult,
    PineInstanceChangeResult, PineReportContext, PineReportResult, PineStyleOverridesInfo,
    PineStyleRowInfo, PineStylesResult, ReportSource, RunStatus, ScriptAlertState, ScriptStatus,
};
use crate::model::alert::pine::{ChartKey, PineAlertSubscription, ScriptFailure};
use crate::model::chart::session_choice;
use crate::model::pine::command::{NewScript, ScriptChange, ScriptCommand};
use crate::model::pine::strategy_properties::StrategyProperties;
use crate::store::SharedStore;
use crate::workspace::{ChartWorkspace, PineInstanceView};
use std::sync::Mutex;

/// Runs a Pine command on the app thread: on the chart it names, or on a script and the Pine
/// Studio editor that has it open. `store` holds the script alert subscriptions a change must not
/// disturb and `alert_runs` knows which of them cannot run; `shared` reaches the script library.
pub fn run(
    command: PineCommand,
    tabs: &impl McpTabs,
    store: &SharedStore,
    alert_runs: &Mutex<PineSubscriptionHost>,
    shared: &McpShared,
) -> Result<McpReply, McpError> {
    use PineCommand as P;
    match command {
        P::ListInstances {
            workspace_id,
            chart_id,
        } => tabs.with_workspace(workspace_id, |workspace| {
            list_chart_pine(workspace, chart_id).map(McpReply::ChartPine)
        }),
        P::GetInstance {
            workspace_id,
            chart_id,
            instance_id,
        } => tabs.with_workspace(workspace_id, |workspace| {
            chart_pine_detail(workspace, chart_id, instance_id).map(McpReply::ChartPineDetail)
        }),
        P::GetStyles {
            workspace_id,
            chart_id,
            instance_id,
        } => tabs.with_workspace(workspace_id, |workspace| {
            pine_styles(workspace, chart_id, instance_id).map(McpReply::PineStyles)
        }),
        P::GetReport {
            workspace_id,
            chart_id,
            instance_id,
            offset,
            limit,
            include_equity,
        } => tabs.with_workspace(workspace_id, |workspace| {
            pine_report(
                workspace,
                chart_id,
                instance_id,
                offset,
                limit,
                include_equity,
            )
            .map(|report| McpReply::PineReport(Box::new(report)))
        }),
        P::ListAlerts => {
            let subscriptions = subscriptions(store)?;
            let mut result = pine_alerts(
                &subscriptions,
                &*alert_runs.lock().map_err(|_| alerts_unavailable())?,
            );
            let db = store.lock().map_err(|_| alerts_unavailable())?;
            attach_recent_events(&mut result, &db);
            Ok(McpReply::PineAlerts(result))
        }
        P::AddInstance {
            workspace_id,
            chart_id,
            script,
            visible,
        } => tabs.with_workspace(workspace_id, |workspace| {
            add_pine_instance(workspace, chart_id, &script, visible)
                .map(|result| McpReply::PineInstanceChanged(Box::new(result)))
        }),
        P::UpdateInstance {
            workspace_id,
            chart_id,
            instance_id,
            inputs,
            visible,
            properties,
        } => {
            let alerts = subscriptions(store)?;
            tabs.with_workspace(workspace_id, |workspace| {
                update_pine_instance(
                    workspace,
                    chart_id,
                    instance_id,
                    InstanceUpdate {
                        inputs: inputs.as_ref(),
                        visible,
                        properties,
                    },
                    &alerts,
                )
                .map(|result| McpReply::PineInstanceChanged(Box::new(result)))
            })
        }
        P::RemoveInstance {
            workspace_id,
            chart_id,
            instance_id,
        } => {
            let alerts = subscriptions(store)?;
            tabs.with_workspace(workspace_id, |workspace| {
                remove_pine_instance(workspace, chart_id, instance_id, &alerts)
                    .map(|result| McpReply::PineInstanceChanged(Box::new(result)))
            })
        }
        P::EditScript {
            script_id,
            expected_revision,
            source,
        } => edit_script(
            tabs,
            shared,
            &script_id,
            &expected_revision,
            source.as_deref(),
        )
        .map(|result| McpReply::PineEdit(Box::new(result))),
        P::CreateScript { name, kind, source } => {
            let mut library = shared.script_store().ok_or_else(|| {
                McpError::AppUnavailable("The script library is unavailable".into())
            })?;
            crate::mcp::pine::create_script(&mut library, &name, kind, source.as_deref())
                .map(|result| McpReply::PineEdit(Box::new(result)))
        }
    }
}

/// What a Pine command the user is asked about would do (see [`confirmation`]).
pub fn describe(
    command: &PineCommand,
    tabs: &impl McpTabs,
    store: &SharedStore,
    shared: &McpShared,
) -> Result<Summary, McpError> {
    match command {
        PineCommand::RemoveInstance {
            workspace_id,
            chart_id,
            instance_id,
        } => {
            let alerts = subscriptions(store)?;
            tabs.with_workspace(*workspace_id, |workspace| {
                confirmation::remove_pine_instance(workspace, *chart_id, *instance_id, &alerts)
            })
        }
        PineCommand::EditScript { script_id, .. } => {
            let unavailable =
                || McpError::AppUnavailable("The script library is unavailable".into());
            let mut library = shared.script_store().ok_or_else(unavailable)?;
            let script = library
                .script(script_id)
                .map_err(|_| unavailable())?
                .ok_or_else(|| McpError::NotFound(format!("No script {script_id}")))?;
            Ok(confirmation::save_script(&script.name))
        }
        _ => confirmation::plainly(command),
    }
}

/// The stored script alert subscriptions, for checks that must not disturb a live alert.
fn subscriptions(store: &SharedStore) -> Result<Vec<PineAlertSubscription>, McpError> {
    let store = store.lock().map_err(|_| alerts_unavailable())?;
    Ok(store.pine_subscriptions())
}

/// Writes a script edit through `ScriptStore`, checked against the text the Pine Studio shows
/// (its open editor if there is one), and updates that editor. `source: Some` is a draft edit;
/// `None` saves the current draft. Runs on the app thread, so no frame can type into the editor
/// between the check and the write.
fn edit_script(
    tabs: &impl McpTabs,
    shared: &McpShared,
    id: &str,
    expected_revision: &str,
    source: Option<&str>,
) -> Result<PineEditResult, McpError> {
    let mut store = shared
        .script_store()
        .ok_or_else(|| McpError::AppUnavailable("The script library is unavailable".into()))?;
    // What the person sees, if an editor has the script open.
    let live = tabs.find_in_pine_studios(|studio| studio.open_text(id));
    let mut result = match source {
        Some(source) => crate::mcp::pine::update_draft(
            &mut store,
            id,
            expected_revision,
            source,
            live.as_deref(),
        )?,
        None => {
            let open = tabs.find_in_pine_studios(|studio| studio.open_disk_state(id));
            let saved = crate::mcp::pine::save_script(
                &mut store,
                id,
                expected_revision,
                live.as_deref(),
                open.as_ref(),
            );
            if matches!(saved, Err(McpError::Conflict(_))) && open.is_some() {
                // Same as the editor's own refused Save: raise the file/typing question now.
                tabs.find_in_pine_studios(|studio| {
                    studio.look_at_disk_now(id);
                    None::<()>
                });
            }
            saved?
        }
    };
    if result.status != EditStatus::Unchanged {
        let (text, saved) = match source {
            Some(text) => (text.to_owned(), false),
            None => (
                store
                    .script(id)
                    .ok()
                    .flatten()
                    .map(|script| script.source)
                    .unwrap_or_default(),
                true,
            ),
        };
        result.applied_to_open_editor = tabs
            .find_in_pine_studios(|studio| {
                studio.adopt_external_text(id, &text, saved).then_some(())
            })
            .is_some();
    } else {
        result.applied_to_open_editor = live.is_some();
    }
    Ok(result)
}

pub(super) fn applied_info(view: &PineInstanceView) -> AppliedPineInfo {
    let instance = &view.instance;
    let (run_status, error, is_strategy) = match &view.run {
        None => (RunStatus::NotRun, None, None),
        Some(run) => (
            if run.error.is_some() {
                RunStatus::Error
            } else {
                RunStatus::Ok
            },
            run.error.as_ref().map(diagnostic_info),
            Some(run.is_strategy),
        ),
    };
    AppliedPineInfo {
        instance_id: instance.id.to_string(),
        script_id: instance.script_id.clone(),
        script_name: instance.name.clone(),
        visible: instance.visible,
        source_hash: crate::store::scripts::hash_source(&instance.source),
        run_status,
        error,
        is_strategy,
    }
}

fn stored_inputs(view: &PineInstanceView) -> std::collections::BTreeMap<String, serde_json::Value> {
    view.instance
        .inputs
        .iter()
        .filter_map(|(id, value)| Some((id.clone(), serde_json::to_value(value).ok()?)))
        .collect()
}

fn pine_views(
    workspace: &ChartWorkspace,
    chart_id: u64,
    instance: Option<u64>,
    with_report: bool,
) -> Result<Vec<PineInstanceView>, McpError> {
    let views = workspace
        .pine_instance_views(chart_id, instance, with_report)
        .ok_or_else(|| {
            McpError::NotFound(format!(
                "No chart {chart_id} in workspace {}",
                workspace.id()
            ))
        })?;
    if let Some(id) = instance
        && views.is_empty()
    {
        return Err(McpError::NotFound(format!(
            "No script instance {id} on chart {chart_id}"
        )));
    }
    Ok(views)
}

pub fn list_chart_pine(
    workspace: &ChartWorkspace,
    chart_id: u64,
) -> Result<AppliedPineList, McpError> {
    let views = pine_views(workspace, chart_id, None, false)?;
    let (instrument, timeframe) = views.first().map_or_else(
        || {
            workspace
                .chart_summaries()
                .into_iter()
                .find(|chart| chart.id == chart_id)
                .map(|chart| (chart.instrument.key(), chart.timeframe.label()))
                .unwrap_or_default()
        },
        |view| (view.instrument.key(), view.timeframe.label()),
    );
    Ok(AppliedPineList {
        workspace_id: workspace.id().to_string(),
        chart_id: chart_id.to_string(),
        instrument,
        timeframe,
        instances: views.iter().map(applied_info).collect(),
    })
}

/// `script_status` is filled in by the caller, who can read the Pine Studio off this thread.
pub fn chart_pine_detail(
    workspace: &ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
) -> Result<AppliedPineDetail, McpError> {
    let view = pine_views(workspace, chart_id, Some(instance_id), false)?.remove(0);
    Ok(detail_of(workspace.id(), &view))
}

fn instance_change(
    workspace: &ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
    status: InstanceStatus,
) -> Result<PineInstanceChangeResult, McpError> {
    Ok(PineInstanceChangeResult {
        status,
        instance_id: instance_id.to_string(),
        confirm_inputs_at_default: Vec::new(),
        chart: list_chart_pine(workspace, chart_id)?,
    })
}

/// Applies a checked script to a chart, after the scripts already there.
pub fn add_pine_instance(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    script: &ScriptToApply,
    visible: bool,
) -> Result<PineInstanceChangeResult, McpError> {
    let new = NewScript {
        script_id: Some(script.script_id.clone()),
        name: script.name.clone(),
        source: script.source.clone(),
        inputs: script.inputs.clone(),
        visible,
    };
    let id = workspace.insert_script(chart_id, new).ok_or_else(|| {
        McpError::NotFound(format!(
            "No chart {chart_id} in workspace {}",
            workspace.id()
        ))
    })?;
    let mut result = instance_change(workspace, chart_id, id, InstanceStatus::Added)?;
    result.confirm_inputs_at_default = script.unconfirmed.clone();
    Ok(result)
}

/// Preserve legacy attachments during migration. A saved snapshot is independent of its chart.
pub(super) fn guard_armed_alerts(
    subscriptions: &[PineAlertSubscription],
    chart: ChartKey,
    instance_id: u64,
    what: &str,
) -> Result<(), McpError> {
    let armed: Vec<String> = subscriptions
        .iter()
        .filter(|alert| {
            alert.snapshot.is_none()
                && alert.is_active()
                && alert.is_on(chart)
                && alert.instance_id == Some(instance_id)
        })
        .map(|alert| alert.id.to_string())
        .collect();
    if armed.is_empty() {
        return Ok(());
    }
    Err(McpError::Conflict(format!(
        "Script alert {} is armed on this instance, and {what} would change or silence it. Change it in DegenView, or pause the alert there first",
        armed.join(", ")
    )))
}

/// Changes an applied script's inputs and/or visibility. Inputs are checked against the schema
/// of the instance's own source, which it keeps from when it was applied. A change to the inputs
/// is refused while a script alert is armed on the instance; visibility never affects alerts.
pub fn update_pine_instance(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
    update: InstanceUpdate,
    subscriptions: &[PineAlertSubscription],
) -> Result<PineInstanceChangeResult, McpError> {
    let InstanceUpdate {
        inputs: args,
        visible,
        properties,
    } = update;
    let view = pine_views(workspace, chart_id, Some(instance_id), false)?.remove(0);
    if let Some(properties) = &properties {
        check_properties(workspace, chart_id, instance_id, properties)?;
    }
    let inputs = args
        .map(|args| {
            crate::mcp::pine::instance_inputs(
                &view.instance.source,
                view.instance.input_values(),
                args,
            )
        })
        .transpose()?;
    if inputs
        .as_ref()
        .is_some_and(|inputs| *inputs != view.instance.input_values())
    {
        guard_armed_alerts(
            subscriptions,
            ChartKey {
                workspace_id: workspace.id(),
                chart_id,
            },
            instance_id,
            "changing its inputs",
        )?;
    }
    // Alerts run a strategy as its script declares it, so its properties are not theirs to guard.
    let change = ScriptChange {
        inputs,
        visible,
        properties,
        ..ScriptChange::default()
    };
    let changed = workspace
        .edit_script(chart_id, &ScriptCommand::Change(instance_id, change))
        .ok_or_else(|| {
            McpError::NotFound(format!(
                "No script instance {instance_id} on chart {chart_id}"
            ))
        })?;
    let status = if changed {
        InstanceStatus::Updated
    } else {
        InstanceStatus::Unchanged
    };
    instance_change(workspace, chart_id, instance_id, status)
}

/// What `degenview_update_pine_instance` changes; `None` leaves that as it is.
#[derive(Default)]
pub struct InstanceUpdate<'a> {
    pub inputs: Option<&'a InputArgs>,
    pub visible: Option<bool>,
    pub properties: Option<StrategyProperties>,
}

/// Refuses properties for an instance that is no strategy, or a bar magnifier the chart's bars
/// cannot have.
fn check_properties(
    workspace: &ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
    properties: &StrategyProperties,
) -> Result<(), McpError> {
    let Some(choices) = workspace.strategy_magnifier_choices(chart_id, instance_id) else {
        return Err(McpError::InvalidArgument(format!(
            "script instance {instance_id} is not a strategy, so it has no properties"
        )));
    };
    let magnifier = properties.magnifier;
    if !magnifier.enabled {
        return Ok(());
    }
    let choices = choices.map_err(|why| {
        McpError::InvalidArgument(format!(
            "this chart can have no bar magnifier: {}",
            why.reason()
        ))
    })?;
    match magnifier.timeframe {
        Some(timeframe) if !choices.contains(&timeframe) => {
            Err(McpError::InvalidArgument(format!(
                "bar_magnifier {} does not refine this chart's bars; choose auto or one of {}",
                timeframe.label(),
                choices
                    .iter()
                    .map(|choice| choice.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
        _ => Ok(()),
    }
}

/// Takes a script off a chart, unless a script alert is armed on it.
pub fn remove_pine_instance(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
    subscriptions: &[PineAlertSubscription],
) -> Result<PineInstanceChangeResult, McpError> {
    pine_views(workspace, chart_id, Some(instance_id), false)?;
    guard_armed_alerts(
        subscriptions,
        ChartKey {
            workspace_id: workspace.id(),
            chart_id,
        },
        instance_id,
        "removing it",
    )?;
    workspace.edit_script(chart_id, &ScriptCommand::Remove(instance_id));
    instance_change(workspace, chart_id, instance_id, InstanceStatus::Removed)
}

pub(super) fn detail_of(workspace_id: u64, view: &PineInstanceView) -> AppliedPineDetail {
    AppliedPineDetail {
        workspace_id: workspace_id.to_string(),
        chart_id: view.chart_id.to_string(),
        instrument: view.instrument.key(),
        timeframe: view.timeframe.label(),
        instance: applied_info(view),
        inputs: stored_inputs(view),
        style_overrides: view
            .instance
            .style_overrides
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        bar_count: view.run.as_ref().map(|run| run.bar_count),
        script_status: ScriptStatus::Unknown,
        properties: crate::mcp::pine::properties_info(&view.instance.properties),
    }
}

fn color_hex(rgba: u32) -> String {
    format!("#{rgba:08X}")
}

pub fn pine_styles(
    workspace: &ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
) -> Result<PineStylesResult, McpError> {
    let view = pine_views(workspace, chart_id, Some(instance_id), false)?.remove(0);
    Ok(styles_of(workspace.id(), &view))
}

pub(super) fn styles_of(workspace_id: u64, view: &PineInstanceView) -> PineStylesResult {
    let base = PineStylesResult {
        workspace_id: workspace_id.to_string(),
        chart_id: view.chart_id.to_string(),
        instance_id: view.instance.id.to_string(),
        available: false,
        reason: None,
        rows: Vec::new(),
    };
    let Some(style_rows) = &view.style_rows else {
        return PineStylesResult {
            reason: Some(
                "The script has not run yet: its style options exist once its chart has drawn it"
                    .into(),
            ),
            ..base
        };
    };
    let overrides = &view.instance.style_overrides;
    let rows = style_rows
        .iter()
        .map(|row| {
            let key = |attribute: &str| format!("{}.{attribute}", row.id());
            PineStyleRowInfo {
                id: row.id(),
                kind: row.kind.raw_value().to_owned(),
                title: row.title.clone(),
                default_color: row.default_color.map(color_hex),
                default_width: row.default_width,
                overrides: PineStyleOverridesInfo {
                    visible: overrides.get(&key("visible")).map(|value| value != "false"),
                    color: overrides.get(&key("color")).cloned(),
                    width: overrides
                        .get(&key("width"))
                        .and_then(|value| value.parse().ok()),
                },
            }
        })
        .collect();
    PineStylesResult {
        available: true,
        rows,
        ..base
    }
}

/// A strategy report exactly as the chart computed it (the same numbers the Report tab shows),
/// one page of trades at a time. `script_status` is filled in by the caller.
pub fn pine_report(
    workspace: &ChartWorkspace,
    chart_id: u64,
    instance_id: u64,
    offset: usize,
    limit: usize,
    include_equity: bool,
) -> Result<PineReportResult, McpError> {
    let view = pine_views(workspace, chart_id, Some(instance_id), true)?.remove(0);
    Ok(report_of(
        workspace.id(),
        &view,
        offset,
        limit,
        include_equity,
    ))
}

pub(super) fn report_of(
    workspace_id: u64,
    view: &PineInstanceView,
    offset: usize,
    limit: usize,
    include_equity: bool,
) -> PineReportResult {
    let (chart_id, instance_id) = (view.chart_id, view.instance.id);
    let unavailable = |reason: &str| PineReportResult {
        workspace_id: workspace_id.to_string(),
        chart_id: chart_id.to_string(),
        instance_id: instance_id.to_string(),
        available: false,
        reason: Some(reason.to_owned()),
        context: None,
        metrics: None,
        settings: None,
        trades: Vec::new(),
        trades_total: 0,
        trades_offset: offset,
        open_trades: Vec::new(),
        equity_curve: Vec::new(),
        equity_points_total: 0,
    };
    let Some(run) = &view.run else {
        return unavailable(
            "No report yet: the chart has not run this script, as applied, on its current bars \
             (scripts run only while their chart is drawn)",
        );
    };
    let Some(report) = &run.strategy else {
        return unavailable(if run.error.is_some() {
            "The script failed to run, so there is no report"
        } else {
            "This script is not a strategy, so it has no report"
        });
    };
    let detail = report_detail(report, offset, limit, include_equity);
    PineReportResult {
        available: true,
        reason: None,
        context: Some(PineReportContext {
            kind: ReportSource::ChartInstance,
            script_id: view.instance.script_id.clone(),
            script_name: view.instance.name.clone(),
            source_hash: crate::store::scripts::hash_source(&view.instance.source),
            script_status: ScriptStatus::Unknown,
            instrument: view.instrument.key(),
            timeframe: view.timeframe.label(),
            bar_count: run.bar_count,
            inputs: stored_inputs(view),
        }),
        metrics: Some(detail.metrics),
        settings: Some(detail.settings),
        trades: detail.trades,
        trades_total: detail.trades_total,
        trades_offset: offset,
        open_trades: detail.open_trades,
        equity_points_total: detail.equity_points_total,
        equity_curve: detail.equity_curve,
        ..unavailable("")
    }
}

/// The newest trigger events of every alert, up to [`RECENT_EVENTS`], as the one-line strings
/// the wire format keeps (time, alert, market, timeframe). A message body, a delivery setting or a
/// webhook destination is never part of them: the client only reads. A store that cannot answer
/// leaves `event_history_available` false rather than returning an empty history.
pub(super) fn attach_recent_events(result: &mut PineAlertsResult, store: &crate::store::Store) {
    let Ok(history) = store.pine_alert_history() else {
        return;
    };
    result.event_history_available = true;
    result.recent_events = history
        .into_iter()
        .take(RECENT_EVENTS)
        .map(|event| {
            format!(
                "{} · {} · {} · {}",
                degenview_market_core::calendar::iso8601(event.timestamp_ms),
                event.alert_id,
                event.symbol_key,
                event.timeframe
            )
        })
        .collect();
}

const RECENT_EVENTS: usize = 50;

/// Read-only projection. The caller attaches recent history from storage.
pub fn pine_alerts(
    subscriptions: &[PineAlertSubscription],
    alert_runs: &PineSubscriptionHost,
) -> PineAlertsResult {
    use crate::model::alert::pine::PineAlertState;
    PineAlertsResult {
        total: subscriptions.len(),
        subscriptions: subscriptions
            .iter()
            .take(MAX_ALERTS)
            .map(|subscription| PineAlertInfo {
                subscription_id: subscription.id.to_string(),
                script_id: subscription.script_id.clone(),
                script_name: subscription.script_name.clone(),
                instrument: session_choice::split(&subscription.symbol_key).0.to_owned(),
                timeframe: subscription.timeframe.clone(),
                session: session_choice::id(session_choice::split(&subscription.symbol_key).1)
                    .to_owned(),
                name: subscription
                    .snapshot
                    .as_ref()
                    .map(|s| s.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| subscription.script_name.clone()),
                revision: subscription.snapshot.as_ref().map(|s| s.revision),
                selector: subscription.snapshot.as_ref().map(|s| match s.selector {
                    crate::model::alert::pine::PineAlertSelector::AnyAlertCall => {
                        "any_alert_call".to_owned()
                    }
                    crate::model::alert::pine::PineAlertSelector::Condition(site) => {
                        format!("condition:{site}")
                    }
                    crate::model::alert::pine::PineAlertSelector::LegacyAll => {
                        "legacy_all".to_owned()
                    }
                }),
                state: match subscription.state {
                    PineAlertState::Active if subscription.snapshot.is_none() => {
                        ScriptAlertState::NeedsReview
                    }
                    PineAlertState::Triggered => ScriptAlertState::Triggered,
                    PineAlertState::Expired => ScriptAlertState::Expired,
                    PineAlertState::Active => ScriptAlertState::Active,
                    PineAlertState::Paused => ScriptAlertState::Paused,
                    PineAlertState::ScriptChanged => ScriptAlertState::ScriptChanged,
                    PineAlertState::ScriptDeleted => ScriptAlertState::ScriptDeleted,
                },
                cannot_run: alert_runs
                    .failure(subscription.id)
                    .filter(|_| subscription.is_active())
                    .map(|failure| failure_info(&failure)),
                note: subscription.note.clone(),
                workspace_id: subscription.workspace_id.map(|id| id.to_string()),
                chart_id: subscription.chart_id.to_string(),
                instance_id: subscription.instance_id.map(|id| id.to_string()),
                source_hash: subscription.source_hash.clone(),
                sends_to_webhooks: !subscription.webhook_endpoint_ids.is_empty(),
                created_at: degenview_market_core::calendar::iso8601(subscription.created_at_ms),
            })
            .collect(),
        event_history_available: false,
        recent_events: Vec::new(),
    }
}

fn failure_info(failure: &ScriptFailure) -> PineAlertFailureInfo {
    PineAlertFailureInfo {
        stage: match failure {
            ScriptFailure::Compile(_) => PineAlertFailureStage::Compile,
            ScriptFailure::Runtime(_) => PineAlertFailureStage::Runtime,
        },
        diagnostic: diagnostic_info(failure.diagnostic()),
    }
}
