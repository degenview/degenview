use crate::clock::now_ms;
use crate::host::mcp::{McpTabs, confirmation};
use crate::mcp::bridge::{McpError, McpReply};
use crate::mcp::chart::control::{ChartChangeResult, TimeframeResult};
use crate::mcp::chart::drawings::{DrawingEdit, NewDrawing};
use crate::mcp::chart::{ChartCommand, data};
use crate::mcp::confirm::Summary;
use crate::mcp::indicator::{IndicatorValuesResult, ReadingMeta, ReadingRequest, indicator_values};
use crate::mcp::tools::{IndicatorTarget, McpIndicator};
use crate::mcp::types::{
    AddChartResult, AddChartStatus, AddIndicatorResult, CandlesResult, ChartInfo, ChartStatus,
    ChartsResult, DrawingsChangeResult, DrawingsResult, DrawingsStatus, IndicatorStatus,
    IndicatorsInfo, PineInstanceInfo, WorkspaceInfo,
};
use crate::model::pine::bundled;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::{ChartType, Drawing, DrawingCommand, IndicatorConfig};
use crate::workspace::{
    ChartSummary, ChartTypeError, ChartWorkspace, IndicatorError, IndicatorOutcome, RemoveOutcome,
};
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use eframe::egui;

/// Runs a chart command on the app thread, on the workspace it names.
pub fn run(
    command: ChartCommand,
    tabs: &impl McpTabs,
    ctx: &egui::Context,
) -> Result<McpReply, McpError> {
    use ChartCommand as C;
    match command {
        C::ListWorkspaces => {
            let mut workspaces = Vec::new();
            tabs.each_workspace(|workspace, focused| {
                workspaces.push(workspace_info(workspace, focused));
            });
            Ok(McpReply::Workspaces(workspaces))
        }
        C::ListCharts { workspace_id } => tabs.with_workspace(workspace_id, |workspace| {
            Ok(McpReply::Charts(charts_result(workspace)))
        }),
        C::AddChart {
            workspace_id,
            instrument,
        } => tabs.with_workspace(workspace_id, |workspace| {
            Ok(McpReply::ChartAdded(add_chart(workspace, &instrument, ctx)))
        }),
        C::ApplyIndicator {
            workspace_id,
            chart_id,
            indicator,
            ema_period,
        } => tabs.with_workspace(workspace_id, |workspace| {
            apply_indicator(workspace, chart_id, indicator, ema_period)
                .map(McpReply::IndicatorApplied)
        }),
        C::RemoveIndicator {
            workspace_id,
            chart_id,
            indicator,
        } => tabs.with_workspace(workspace_id, |workspace| {
            remove_indicator(workspace, chart_id, indicator).map(McpReply::IndicatorApplied)
        }),
        C::GetIndicatorValues {
            workspace_id,
            chart_id,
            request,
        } => tabs.with_workspace(workspace_id, |workspace| {
            indicator_readings(workspace, chart_id, &request)
                .map(|result| McpReply::IndicatorValues(Box::new(result)))
        }),
        C::GetSessionStats {
            workspace_id,
            chart_id,
            query,
        } => tabs.with_workspace(workspace_id, |workspace| {
            session_statistics(workspace, chart_id, &query)
                .map(|result| McpReply::SessionStats(Box::new(result)))
        }),
        C::GetCandles {
            workspace_id,
            chart_id,
            limit,
            before,
        } => tabs.with_workspace(workspace_id, |workspace| {
            chart_candles(workspace, chart_id, limit, before)
                .map(|result| McpReply::Candles(Box::new(result)))
        }),
        C::ListDrawings {
            workspace_id,
            chart_id,
        } => tabs.with_workspace(workspace_id, |workspace| {
            chart_drawings(workspace, chart_id).map(|result| McpReply::Drawings(Box::new(result)))
        }),
        C::AddDrawings {
            workspace_id,
            chart_id,
            drawings,
        } => tabs.with_workspace(workspace_id, |workspace| {
            add_drawings(workspace, chart_id, &drawings)
                .map(|result| McpReply::DrawingsChanged(Box::new(result)))
        }),
        C::EditDrawing {
            workspace_id,
            chart_id,
            edit,
        } => tabs.with_workspace(workspace_id, |workspace| {
            edit_drawing(workspace, chart_id, &edit)
                .map(|result| McpReply::DrawingsChanged(Box::new(result)))
        }),
        C::RemoveDrawings {
            workspace_id,
            chart_id,
            drawing_ids,
        } => tabs.with_workspace(workspace_id, |workspace| {
            remove_drawings(workspace, chart_id, &drawing_ids)
                .map(|result| McpReply::DrawingsChanged(Box::new(result)))
        }),
        C::SetTimeframe {
            workspace_id,
            timeframe,
        } => tabs.with_workspace(workspace_id, |workspace| {
            Ok(McpReply::Timeframe(set_timeframe(
                workspace, timeframe, ctx,
            )))
        }),
        C::SetSymbol {
            workspace_id,
            chart_id,
            item,
        } => {
            let workspace_id = match workspace_id {
                Some(id) => id,
                None => active_workspace(tabs)?,
            };
            tabs.with_workspace(workspace_id, |workspace| {
                set_symbol(workspace, chart_id, &item, ctx)
                    .map(|result| McpReply::ChartChanged(Box::new(result)))
            })
        }
        C::SetChartType {
            workspace_id,
            chart_id,
            chart_type,
        } => tabs.with_workspace(workspace_id, |workspace| {
            set_chart_type(workspace, chart_id, chart_type)
                .map(|result| McpReply::ChartChanged(Box::new(result)))
        }),
        C::RemoveChart {
            workspace_id,
            chart_id,
        } => tabs.with_workspace(workspace_id, |workspace| {
            remove_chart(workspace, chart_id).map(|result| McpReply::ChartChanged(Box::new(result)))
        }),
    }
}

/// What a chart command the user is asked about would do (see [`confirmation`]).
pub fn describe(command: &ChartCommand, tabs: &impl McpTabs) -> Result<Summary, McpError> {
    match command {
        ChartCommand::RemoveChart {
            workspace_id,
            chart_id,
        } => tabs.with_workspace(*workspace_id, |workspace| {
            confirmation::remove_chart(workspace, *chart_id)
        }),
        ChartCommand::RemoveDrawings {
            workspace_id,
            chart_id,
            drawing_ids,
        } => tabs.with_workspace(*workspace_id, |workspace| {
            confirmation::remove_drawings(workspace, *chart_id, drawing_ids)
        }),
        _ => confirmation::plainly(command),
    }
}

pub fn source_slug(source: DataSource) -> &'static str {
    match source {
        DataSource::Binance => "binance",
        DataSource::Coinbase => "coinbase",
        DataSource::Okx => "okx",
        DataSource::Kraken => "kraken",
        DataSource::Bybit => "bybit",
        DataSource::Bitget => "bitget",
        DataSource::KuCoin => "kucoin",
        DataSource::BingX => "bingx",
        DataSource::Gate => "gateio",
        DataSource::Mexc => "mexc",
        DataSource::Bitvavo => "bitvavo",
        DataSource::Bitstamp => "bitstamp",
        DataSource::Bitpanda => "bitpanda",
        DataSource::TwelveData => "twelvedata",
        DataSource::DxFeed => "dxfeed",
        DataSource::Robinhood => "robinhood",
        DataSource::Hyperliquid => "hyperliquid",
        DataSource::CoinGecko => "coingecko",
        DataSource::DexScreener => "dexscreener",
        DataSource::Alpaca => "alpaca",
        DataSource::Yahoo => "yahoo",
        DataSource::Ibkr => "ibkr",
        DataSource::Oanda => "oanda",
        DataSource::Tiingo => "tiingo",
        DataSource::Biquote => "biquote",
        DataSource::MetaTrader => "metatrader",
        DataSource::Deriv => "deriv",
        DataSource::Vci => "vci",
        DataSource::Moex => "moex",
        DataSource::CryptoCap => "cryptocap",
        DataSource::Polymarket => "polymarket",
        DataSource::Kalshi => "kalshi",
        DataSource::CoinMarketCap => "coinmarketcap",
        DataSource::Formula => "formula",
        DataSource::Custom => "custom",
    }
}

pub fn workspace_info(workspace: &ChartWorkspace, active: bool) -> WorkspaceInfo {
    WorkspaceInfo {
        workspace_id: workspace.id().to_string(),
        title: workspace.title(),
        chart_count: workspace.chart_count(),
        active,
        timeframe: workspace.timeframe().label(),
    }
}

fn chart_info(chart: ChartSummary) -> ChartInfo {
    let indicators = chart.indicators;
    let status = if chart.error.is_some() {
        ChartStatus::Error
    } else if chart.loading {
        ChartStatus::Loading
    } else {
        ChartStatus::Ready
    };
    ChartInfo {
        chart_id: chart.id.to_string(),
        instrument: chart.instrument.key(),
        source: source_slug(chart.instrument.source).to_owned(),
        symbol: chart.instrument.symbol.clone(),
        display_symbol: chart.display_symbol,
        timeframe: chart.timeframe.label(),
        chart_type: if chart.is_line_chart {
            "line"
        } else {
            chart.chart_type.slug()
        }
        .to_owned(),
        indicators: indicators_info(indicators, &chart.bundled_shown),
        pine_instances: chart
            .pine_instances
            .into_iter()
            .map(|(id, name)| PineInstanceInfo {
                instance_id: id.to_string(),
                script_name: name,
            })
            .collect(),
        status,
        error: chart.error,
        focused: chart.focused,
    }
}

/// What the chart draws now: applied and not hidden with its eye.
fn indicators_info(config: IndicatorConfig, bundled_shown: &[&str]) -> IndicatorsInfo {
    let drawn = config.drawn();
    IndicatorsInfo {
        volume: drawn.show_volume,
        rsi: bundled_shown.contains(&"rsi"),
        ema: drawn.show_ema,
        ema_period: config.ema_period,
        bollinger: drawn.show_bollinger,
        trend_flips: drawn.show_trend_flips,
    }
}

/// The chart's indicators as they are now, once a change is done.
fn indicators_now(workspace: &ChartWorkspace, chart_id: u64) -> Result<IndicatorsInfo, McpError> {
    workspace
        .chart_summaries()
        .into_iter()
        .find(|chart| chart.id == chart_id)
        .map(|chart| indicators_info(chart.indicators, &chart.bundled_shown))
        .ok_or_else(|| no_chart(workspace, chart_id))
}

/// Applies an indicator through the workspace's own method and describes the result. A built-in
/// goes on the price plot; RSI is the bundled Pine indicator, in a pane of its own.
pub fn apply_indicator(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    indicator: McpIndicator,
    ema_period: Option<usize>,
) -> Result<AddIndicatorResult, McpError> {
    let workspace_id = workspace.id();
    let applied = match indicator.target() {
        IndicatorTarget::BuiltIn(kind) => workspace
            .apply_indicator(chart_id, kind, ema_period)
            .map(|(outcome, _)| outcome),
        IndicatorTarget::Bundled(id) => {
            if ema_period.is_some() {
                Err(IndicatorError::NoParameters)
            } else {
                bundled::find(id)
                    .ok_or(IndicatorError::NoSuchChart)
                    .and_then(|found| workspace.apply_bundled_indicator(chart_id, found))
            }
        }
    };
    match applied {
        Ok(outcome) => Ok(AddIndicatorResult {
            workspace_id: workspace_id.to_string(),
            chart_id: chart_id.to_string(),
            indicator: indicator.id().to_owned(),
            status: match outcome {
                IndicatorOutcome::Added => IndicatorStatus::Added,
                IndicatorOutcome::Updated => IndicatorStatus::Updated,
                IndicatorOutcome::AlreadyApplied => IndicatorStatus::AlreadyApplied,
            },
            indicators: indicators_now(workspace, chart_id)?,
        }),
        Err(IndicatorError::NoSuchChart) => Err(McpError::NotFound(format!(
            "No chart {chart_id} in workspace {workspace_id}"
        ))),
        Err(IndicatorError::ChartTakesNone) => Err(McpError::Unsupported(format!(
            "{} is not available on this chart: it takes no indicators",
            indicator.title()
        ))),
        Err(IndicatorError::NeedsBars) => Err(McpError::Unsupported(format!(
            "{} is not available on this chart: it needs highs, lows or volume, which this market does not have",
            indicator.title()
        ))),
        Err(IndicatorError::NoScripts) => Err(McpError::Unsupported(format!(
            "{} is not available on this chart: it is a Pine indicator, and those do not run on this market. Its values can still be read with degenview_get_indicator_values",
            indicator.title()
        ))),
        Err(IndicatorError::NoParameters) => Err(McpError::InvalidArgument(format!(
            "{} has no parameters",
            indicator.title()
        ))),
        Err(IndicatorError::InvalidEmaPeriod) => Err(McpError::InvalidArgument(format!(
            "EMA period must be one of {:?}",
            crate::model::EMA_PERIODS
        ))),
    }
}

pub fn charts_result(workspace: &ChartWorkspace) -> ChartsResult {
    ChartsResult {
        workspace_id: workspace.id().to_string(),
        charts: workspace
            .chart_summaries()
            .into_iter()
            .map(chart_info)
            .collect(),
    }
}

/// Adds the chart through the workspace's own path and describes the outcome.
pub fn add_chart(
    workspace: &mut ChartWorkspace,
    instrument: &InstrumentId,
    ctx: &eframe::egui::Context,
) -> AddChartResult {
    let outcome = workspace.add_chart_for(instrument, ctx);
    let chart = workspace
        .chart_summaries()
        .into_iter()
        .find(|chart| chart.id == outcome.chart_id);
    AddChartResult {
        workspace_id: workspace.id().to_string(),
        chart_id: outcome.chart_id.to_string(),
        instrument: instrument.key(),
        source: source_slug(instrument.source).to_owned(),
        timeframe: chart
            .as_ref()
            .map_or_else(|| workspace.timeframe(), |chart| chart.timeframe)
            .label(),
        symbol: chart.as_ref().map_or_else(
            || instrument.symbol.clone(),
            |chart| chart.instrument.symbol.clone(),
        ),
        display_symbol: chart.map_or_else(
            || instrument.source.display_symbol(&instrument.symbol),
            |chart| chart.display_symbol,
        ),
        status: if outcome.created {
            AddChartStatus::Created
        } else {
            AddChartStatus::AlreadyPresent
        },
    }
}

pub(super) fn no_chart(workspace: &ChartWorkspace, chart_id: u64) -> McpError {
    McpError::NotFound(format!(
        "No chart {chart_id} in workspace {}",
        workspace.id()
    ))
}

/// The newest `limit` real candles of a chart, or those before `before`.
pub fn chart_candles(
    workspace: &ChartWorkspace,
    chart_id: u64,
    limit: usize,
    before: Option<i64>,
) -> Result<CandlesResult, McpError> {
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    let meta = data::CandleMeta {
        workspace_id: workspace.id(),
        chart_id,
        older_supported: crate::service::pages_back(data.instrument.source, data.timeframe),
        instrument: data.instrument,
        timeframe: data.timeframe.label(),
        chart_type: data.chart_type,
        session: data.session,
        replay_ms: data.replay_ms,
        now_ms: now_ms(),
    };
    Ok(data::candles_result(&meta, data.candles, limit, before))
}

pub fn chart_drawings(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
) -> Result<DrawingsResult, McpError> {
    // Another tab may have changed a shared drawing since this one was last shown.
    workspace.follow_shared_drawings();
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    Ok(data::drawings_result(
        workspace.id(),
        chart_id,
        data.drawings,
    ))
}

/// The result of a change: the drawings it touched as they are now.
fn drawings_changed(
    workspace: &ChartWorkspace,
    chart_id: u64,
    status: DrawingsStatus,
    ids: &[u64],
) -> Result<DrawingsChangeResult, McpError> {
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    Ok(DrawingsChangeResult {
        workspace_id: workspace.id().to_string(),
        chart_id: chart_id.to_string(),
        status,
        drawing_ids: ids.iter().map(u64::to_string).collect(),
        drawings: data
            .drawings
            .iter()
            .filter(|drawing| ids.contains(&drawing.id()))
            .filter_map(data::drawing_info)
            .collect(),
        total_drawings: data::counted(data.drawings),
    })
}

/// Adds the drawings as one undo step. All or none: a drawing that cannot be placed refuses the
/// call before anything changes.
pub fn add_drawings(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    specs: &[NewDrawing],
) -> Result<DrawingsChangeResult, McpError> {
    // The chart has to know how far a new drawing is shared before it hands out ids.
    workspace.follow_shared_drawings();
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    let first_id = data.next_drawing_id;
    let below_zero = data.instrument.source.takes_values_below_zero();
    let drawings = data::plan_add(data.drawings, data.candles, below_zero, first_id, specs)?;
    let ids: Vec<u64> = drawings.iter().map(Drawing::id).collect();
    let next_free = first_id + ids.len() as u64;
    let commands = drawings.into_iter().map(DrawingCommand::Add).collect();
    workspace.apply_planned_drawings(chart_id, commands, next_free);
    drawings_changed(workspace, chart_id, DrawingsStatus::Added, &ids)
}

pub fn edit_drawing(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    edit: &DrawingEdit,
) -> Result<DrawingsChangeResult, McpError> {
    workspace.follow_shared_drawings();
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    let below_zero = data.instrument.source.takes_values_below_zero();
    let command = data::plan_edit(data.drawings, data.candles, below_zero, edit)?;
    let status = if command.is_some() {
        DrawingsStatus::Updated
    } else {
        DrawingsStatus::Unchanged
    };
    if let Some(command) = command {
        workspace.apply_planned_drawings(chart_id, vec![command], 0);
    }
    drawings_changed(workspace, chart_id, status, &[edit.drawing_id])
}

pub fn remove_drawings(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    ids: &[u64],
) -> Result<DrawingsChangeResult, McpError> {
    workspace.follow_shared_drawings();
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    let commands = data::plan_remove(data.drawings, ids)?;
    let removed: Vec<u64> = commands
        .iter()
        .filter_map(|command| match command {
            DrawingCommand::Remove(id) => Some(*id),
            _ => None,
        })
        .collect();
    workspace.apply_planned_drawings(chart_id, commands, 0);
    drawings_changed(workspace, chart_id, DrawingsStatus::Removed, &removed)
}

/// Takes an indicator off a chart through the workspace's own method.
pub fn remove_indicator(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    indicator: McpIndicator,
) -> Result<AddIndicatorResult, McpError> {
    let workspace_id = workspace.id();
    let removed = match indicator.target() {
        IndicatorTarget::BuiltIn(kind) => workspace
            .remove_indicator(chart_id, kind)
            .map(|(outcome, _)| outcome),
        IndicatorTarget::Bundled(id) => bundled::find(id)
            .ok_or(IndicatorError::NoSuchChart)
            .and_then(|found| workspace.remove_bundled_indicator(chart_id, found)),
    };
    match removed {
        Ok(outcome) => Ok(AddIndicatorResult {
            workspace_id: workspace_id.to_string(),
            chart_id: chart_id.to_string(),
            indicator: indicator.id().to_owned(),
            status: match outcome {
                RemoveOutcome::Removed => IndicatorStatus::Removed,
                RemoveOutcome::NotApplied => IndicatorStatus::NotApplied,
            },
            indicators: indicators_now(workspace, chart_id)?,
        }),
        Err(_) => Err(no_chart(workspace, chart_id)),
    }
}

/// Indicator readings over a market chart's own candles, cut at the replay position.
pub fn indicator_readings(
    workspace: &ChartWorkspace,
    chart_id: u64,
    request: &ReadingRequest,
) -> Result<IndicatorValuesResult, McpError> {
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    // A constructed chart type (Heikin Ashi, Renko, …) draws bars built from the candles, and its
    // indicators are computed over those: read the same ones.
    let constructed = workspace.constructed_bars(chart_id);
    let meta = ReadingMeta {
        workspace_id: workspace.id(),
        chart_id,
        instrument: data.instrument.key(),
        timeframe: data.timeframe.label(),
        chart_type: data.chart_type.slug().to_owned(),
        constructed: constructed.is_some(),
        replay_ms: data.replay_ms,
        market_time_ms: data.instrument.source.market_time_ms(
            &data.instrument.symbol,
            data.session,
            now_ms(),
        ),
    };
    let bars = constructed.as_deref().unwrap_or(data.candles);
    Ok(indicator_values(&meta, bars, request))
}

/// Session statistics over a market chart's own candles, cut at the replay position. Never the
/// bars of a constructed chart type: a Renko brick or a Heikin Ashi bar is not a trading day.
pub fn session_statistics(
    workspace: &ChartWorkspace,
    chart_id: u64,
    query: &crate::mcp::session_stats::Query,
) -> Result<crate::mcp::session_stats::SessionStatsResult, McpError> {
    let data = workspace
        .chart_data(chart_id)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    let meta = crate::mcp::session_stats::Meta {
        workspace_id: workspace.id(),
        chart_id,
        instrument: data.instrument.key(),
        timeframe: data.timeframe.label(),
        bar_ms: data.timeframe.nominal_ms(),
        session: data.session,
        hours: crate::model::session_stats::MarketHours::for_market(
            data.instrument.source,
            &data.instrument.symbol,
        ),
        grid: data.instrument.source.market_grid(&data.instrument.symbol),
    };
    crate::mcp::session_stats::session_stats(&meta, data.candles, query)
}

/// Moves the workspace to another timeframe through the toolbar's own path.
pub fn set_timeframe(
    workspace: &mut ChartWorkspace,
    timeframe: Timeframe,
    ctx: &eframe::egui::Context,
) -> TimeframeResult {
    let previous = workspace.timeframe();
    let changed = workspace.set_timeframe_for_mcp(timeframe, ctx);
    TimeframeResult {
        workspace_id: workspace.id().to_string(),
        timeframe: workspace.timeframe().label(),
        previous_timeframe: previous.label(),
        status: if changed { "changed" } else { "unchanged" }.to_owned(),
        chart_count: workspace.chart_count(),
    }
}

fn chart_now(workspace: &ChartWorkspace, chart_id: u64) -> Option<ChartInfo> {
    let summary = workspace
        .chart_summaries()
        .into_iter()
        .find(|chart| chart.id == chart_id)?;
    Some(chart_info(summary))
}

/// The chart workspace whose window last had focus.
fn active_workspace(tabs: &impl McpTabs) -> Result<u64, McpError> {
    let mut active = None;
    tabs.each_workspace(|workspace, focused| {
        if focused {
            active = Some(workspace.id());
        }
    });
    active.ok_or_else(|| {
        McpError::NotFound(
            "No chart workspace is in front; pass a workspace_id from degenview_list_workspaces"
                .into(),
        )
    })
}

/// Puts another market on a chart (the focused one when none is named) through the workspace's
/// own path.
pub fn set_symbol(
    workspace: &mut ChartWorkspace,
    chart_id: Option<u64>,
    item: &WatchlistInstrument,
    ctx: &eframe::egui::Context,
) -> Result<ChartChangeResult, McpError> {
    let chart_id = match chart_id {
        Some(id) => id,
        None => workspace.focused_market_chart_id().ok_or_else(|| {
            McpError::NotFound(format!(
                "Workspace {} has no market chart in focus; pass a chart_id from \
                 degenview_list_charts",
                workspace.id()
            ))
        })?,
    };
    let changed = workspace
        .set_symbol_for_mcp(chart_id, item, ctx)
        .ok_or_else(|| no_chart(workspace, chart_id))?;
    Ok(ChartChangeResult {
        workspace_id: workspace.id().to_string(),
        chart_id: chart_id.to_string(),
        status: if changed { "changed" } else { "unchanged" }.to_owned(),
        chart: chart_now(workspace, chart_id),
        charts_in_workspace: workspace.chart_count(),
    })
}

/// Switches a market chart's type through the chart's own method.
pub fn set_chart_type(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
    chart_type: ChartType,
) -> Result<ChartChangeResult, McpError> {
    let changed = match workspace.set_chart_type_for_mcp(chart_id, chart_type) {
        Ok(changed) => changed,
        Err(ChartTypeError::NoSuchChart) => return Err(no_chart(workspace, chart_id)),
        Err(ChartTypeError::Unsupported(reason)) => {
            return Err(McpError::Unsupported(format!(
                "{} is not available on this chart: {reason}",
                crate::model::labels::chart_type(chart_type)
            )));
        }
    };
    Ok(ChartChangeResult {
        workspace_id: workspace.id().to_string(),
        chart_id: chart_id.to_string(),
        status: if changed { "changed" } else { "unchanged" }.to_owned(),
        chart: chart_now(workspace, chart_id),
        charts_in_workspace: workspace.chart_count(),
    })
}

/// Removes a market chart through the workspace's own path.
pub fn remove_chart(
    workspace: &mut ChartWorkspace,
    chart_id: u64,
) -> Result<ChartChangeResult, McpError> {
    if !workspace.remove_market_chart(chart_id) {
        return Err(no_chart(workspace, chart_id));
    }
    Ok(ChartChangeResult {
        workspace_id: workspace.id().to_string(),
        chart_id: chart_id.to_string(),
        status: "removed".to_owned(),
        chart: None,
        charts_in_workspace: workspace.chart_count(),
    })
}
