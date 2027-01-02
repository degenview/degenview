//! The chart grid: drawing the columns of chart cards and applying what the pass collected.
//! [`arrange`] changes which card is where, [`drag`] drives a card being dragged.

mod arrange;
mod drag;
mod preset;
#[cfg(test)]
mod tests;

use super::chart::displayed_candles;
use super::{ChartWorkspace, events, news};
use crate::host::paper::PaperHost;
use crate::model::cursor::CursorMode;
use crate::model::watchlist::WatchlistError;
use crate::model::{Drawing, DrawingCommand, DrawingStyle, Tool};
use crate::ui::ViewMove;
use crate::ui::chart::settings::ChartSettingsState;
use crate::ui::workspace::grid::{card, drop, splitter};
use crate::ui::{self, ChartCardAction, CrosshairInfo, DrawingFrame, PickKind, ReplayChartFrame};
use degenview_chart_core::grid;
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::{HashMap, HashSet};

/// A deferred mutation the grid collects while drawing, applied after the pass.
enum ChartCommand {
    Focus(u64),
    Settings(u64),
    Remove(u64),
    Indicator(u64, crate::ui::chart::indicator_action::Action),
    /// A button of a chart's error card.
    Recover(u64, ui::ErrorAction),
    Move {
        chart_id: u64,
        to_column: u64,
        before: Option<u64>,
    },
    NewColumn(u64),
}

/// What a star or membership toggle has to report: finding the market already in (or already out
/// of) the list is no failure; anything else says why it was refused.
fn star_result(result: Result<bool, WatchlistError>) -> Result<(), WatchlistError> {
    match result {
        Err(WatchlistError::Duplicate(_) | WatchlistError::NotFound) => Ok(()),
        other => other.map(|_| ()),
    }
}

/// The markets of the Favorites list, by `InstrumentId::key`, so the star reads "on" for a
/// market however its row was spelled and agrees with what adding to the list refuses.
fn favorite_keys(lists: &[crate::model::watchlist::Watchlist]) -> HashSet<String> {
    lists
        .iter()
        .find(|list| list.is_favorites)
        .into_iter()
        .flat_map(|list| list.instruments())
        .map(|item| item.instrument.key())
        .collect()
}

impl ChartWorkspace {
    pub(super) fn render_grid(
        &mut self,
        ui: &mut egui::Ui,
        paper_host: &mut PaperHost,
        window: egui::Rect,
    ) {
        if self.charts.is_empty() {
            egui::Frame::new()
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| self.show_empty_state(ui));
            return;
        }
        // The next visit to the empty page starts from fresh data.
        self.empty_page.reset();

        // Before the cards are drawn, or a chart takes the Escape that ends the drag.
        splitter::settle(ui.ctx(), &mut self.grid_resize);
        // What is drawn: the grid, with the sizes of an edge being dragged.
        let mut plan = self.columns.clone();
        if let Some(held) = &self.grid_resize {
            held.preview().apply(&mut plan);
        }
        let index_map: HashMap<u64, usize> = self
            .charts
            .iter()
            .enumerate()
            .map(|(index, chart)| (chart.id, index))
            .collect();
        let focused = self.focused;
        let multi = self.charts.len() > 1;
        let crosshair = self.crosshair;
        let mut crosshair_update: Option<CrosshairInfo> = None;
        let mut hover_update: Option<(u64, crate::model::Anchor)> = None;
        self.tools.give_pointer_to_tool();
        self.give_pointer_to_tool_over_selection();
        let selecting_portion = self.is_selecting_portion();
        let (active_tool, zoom_armed) = (self.tools.active_tool(), self.tools.is_zoom_armed());
        let cursor = self.tools.cursor();
        let values_tooltip = self.tools.values_tooltip();
        let selected_drawing = self.tools.selection().cloned();
        let (magnet, keep_drawing, hide_all_drawings) = (
            self.tools.magnet(),
            self.tools.keeps_drawing(),
            self.tools.hides_all(),
        );
        let replaying = self.replay.cut_ms().is_some();
        // One reading of the clock for every chart of the frame, so the countdowns agree.
        let now_ms = crate::clock::now_ms();
        let replay_selecting = self.replay.is_selecting_start();
        // Read once: every chart's news marker leaves out the same publishers.
        let news_filters = self
            .store
            .lock()
            .map(|store| store.news_filters())
            .unwrap_or_default();
        // The logs pane's drag over bars: only its own chart takes it, and a replay's start wins
        // if both were somehow asked for.
        if replay_selecting {
            self.context.logs.picking = false;
        }
        let logs_chart = self.context.logs.chart;
        let logs_picking = self.context.logs.picking;
        let logs_range = self
            .context
            .logs
            .view
            .filter
            .range
            .map(|range| (range.from_ms, range.to_ms));
        let mut logs_picked: Option<(i64, i64)> = None;
        let shared_timeframe = self.shared_timeframe;
        let closable = self.charts.len() > 1;
        let replay_active = self.replay.is_active();
        let mut replay_picked: Option<(u64, i64)> = None;
        // Linked navigation needs another chart to follow.
        let sync = self.sync;
        let linked = self.market_charts() > 1 && sync.is_linked();
        let mut navigated = false;
        // Tab Linking moves and listens to the focused chart only. (A change of what is shared is
        // dealt with when the next event arrives, not here: a tab that was hidden when the
        // switches changed must still hear what was said while it was.)
        let link_view = self.link_view_settings();
        let link_focus = link_view
            .is_linked()
            .then(|| self.resolved_focused_id())
            .flatten();
        // The chart that follows the group had no bars to follow with this frame.
        let mut link_waiting = false;

        let mut drawing_commands: Vec<(u64, Vec<DrawingCommand>)> = Vec::new();
        let mut drawing_select: Option<(u64, Vec<u64>)> = None;
        let plus_held = self.open_plus_level();
        let mut drawing_put_down = false;
        // The Ruler's measurement is the tab's, not one chart's: with Keep drawing off, the next
        // press on any plot puts the tool down.
        let ruler_on_tab = self
            .charts
            .iter()
            .any(|chart| chart.drawings.iter().any(Drawing::is_ruler));
        let mut pressed_chart: Option<u64> = None;
        let picture_work = self.content.work_snapshot(self.focused);
        let mut picture_used = false;
        let mut picture_replace: Option<(u64, u64)> = None;
        let mut picture_copy: Option<String> = None;
        let mut link_request: Option<(u64, u64, ui::LinkRequest)> = None;
        let mut drawing_properties_request: Option<(u64, u64)> = None;
        let mut drawing_style_copied: Option<(Tool, DrawingStyle)> = None;
        let style_clipboard = self.tools.style_clipboard();
        let dialog_open =
            self.tools.has_dialog() || self.content.sheet_open() || self.sheet_over_charts();
        let mut drawing_reveal = false;
        let mut drawing_copy = false;
        let mut drawing_removal = None;
        let mut drawing_share = None;
        let mut drawing_alert: Option<(u64, f64)> = None;
        self.reconcile_setups();
        self.reconcile_selection();
        // The point prompt floats above whatever it is drawn with: it steps aside for a sheet.
        let sheet_up = self.sheet_over_charts();
        // The chart a script's point is being picked on answers with a crosshair.
        let asking_chart = self.script_setups.asking_chart();
        let drawing_defaults = self.drawing_templates().defaults().clone();
        let drawing_templates = self.drawing_templates().book().clone();
        let mut drawing_to_template: Option<Drawing> = None;
        let drawing_preview: Option<(u64, Drawing)> = self.tools.previewed_draft();
        let mut drawing_escape = false;
        // A click on an empty part of a plot lets go of the selected indicator.
        let mut deselect_indicator = false;
        let mut paper_actions = Vec::new();
        let mut quick_trade = None;
        let mut live_actions = Vec::new();
        let mut protection_actions = Vec::new();
        let mut pending_actions = Vec::new();
        let mut pending_edits = Vec::new();
        let mut level_info = None;
        let mut live_trade = None;
        let mut metatrader_trade = None;
        let mut metatrader_report = None;
        let mut context_request: Option<(u64, ui::ContextRequest)> = None;
        let (favorites, watchlist_memberships): (HashSet<String>, Vec<_>) = {
            let store = lock(&self.watchlist);
            let favorites = favorite_keys(store.lists());
            let memberships = store
                .lists()
                .iter()
                .map(|list| {
                    (
                        list.id,
                        list.name.clone(),
                        list.instruments()
                            .map(|item| item.instrument.key())
                            .collect::<HashSet<String>>(),
                    )
                })
                .collect();
            (favorites, memberships)
        };
        let mut favorite_toggles = Vec::new();
        let mut watchlist_changes = Vec::new();
        let card_env = self.card_env.clone();

        let mut commands: Vec<ChartCommand> = Vec::new();
        let grid_rect = ui.available_rect_before_wrap();
        let can_add_column = grid::can_add_column(grid_rect.width(), &plan);
        let ctx = ui.ctx().clone();
        // Nothing about a drag shows until a chart is being dragged.
        let dragged: Option<u64> = egui::DragAndDrop::payload::<u64>(&ctx).map(|payload| *payload);
        if dragged.is_none() {
            self.grid_drag.reset();
        }
        let previewed = if can_add_column {
            self.grid_drag.previewed()
        } else {
            None
        };
        let mut zones = drop::Zones::default();
        let mut widths = grid::column_shares(&plan);
        if previewed.is_some() {
            widths.push(grid::average_share(&widths));
            widths = grid::widen_narrow(grid_rect.width(), &widths);
        }
        let column_total = widths.len();
        let widths = grid::spans(grid_rect.width(), &widths);

        // Cards abut, in a column and across them; inside a card the usual spacing returns.
        let spacing = ui.spacing().item_spacing;
        for (column_index, (from, to)) in widths.into_iter().enumerate() {
            let column_rect = egui::Rect::from_x_y_ranges(
                grid_rect.left() + from..=grid_rect.left() + to,
                grid_rect.y_range(),
            );
            let Some(column) = plan.get(column_index) else {
                // The previewed new column: a dashed placeholder where it would be.
                drop::new_column_placeholder(ui, column_rect);
                zones.new_column = Some(column_rect);
                continue;
            };
            let heights = grid::spans(column_rect.height(), &column.row_shares());
            let mut zone = drop::ColumnZone {
                id: column.id,
                rect: column_rect,
                cards: Vec::new(),
            };
            for (row, (&chart_id, (top, bottom))) in
                column.chart_ids().iter().zip(heights).enumerate()
            {
                let Some(&index) = index_map.get(&chart_id) else {
                    continue;
                };
                let rect = egui::Rect::from_x_y_ranges(
                    column_rect.x_range(),
                    column_rect.top() + top..=column_rect.top() + bottom,
                );
                zone.cards.push((chart_id, (rect.top(), rect.bottom())));
                let is_focused = multi && focused == Some(chart_id);
                let slot = card::Slot {
                    columns: column_total,
                    column: column_index,
                    rows: column.chart_ids().len(),
                    row,
                };
                let outline = if replaying {
                    Some(ui::theme::REPLAY)
                } else {
                    is_focused.then_some(ui::theme::accent())
                };

                let selected_here = self.selected_on(chart_id);
                let marked_here = self.marked_script(chart_id);
                let card = egui::UiBuilder::new()
                    .id_salt(("grid-card", chart_id))
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min));
                let scope = ui.scope_builder(card, |ui| {
                    ui.shrink_clip_rect(rect);
                    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    if previewed == Some(chart_id) {
                        ui.multiply_opacity(0.35);
                    }
                    let chart = &mut self.charts[index];
                    if let Some(mut shown) = chart.card {
                        let instrument = shown.instrument_id();
                        let memberships: Vec<crate::ui::WatchlistMembership> =
                            watchlist_memberships
                                .iter()
                                .map(|(id, name, instruments)| crate::ui::WatchlistMembership {
                                    id: *id,
                                    name: name.clone(),
                                    contains_market: instruments.contains(&instrument.key()),
                                })
                                .collect();
                        return card::show(ui, slot, outline, |ui| {
                            ui.spacing_mut().item_spacing = spacing;
                            card::padded(ui, |ui| {
                                let mut action = ChartCardAction::default();
                                let data = card_env.as_ref().map(|env| {
                                    let runtime =
                                        chart.card_runtime.get_or_insert_with(|| env.runtime());
                                    env.view(runtime, &shown, ui.ctx())
                                });
                                let scope = data.as_ref().map_or_else(
                                    || shown.scope_name(&[]),
                                    |data| data.scope_name.clone(),
                                );
                                ui::portfolio::cards::header(
                                    ui,
                                    &shown,
                                    &scope,
                                    chart_id,
                                    favorites.contains(&instrument.key()),
                                    &memberships,
                                    &mut action,
                                );
                                if ui::portfolio::cards::body(
                                    ui,
                                    &mut shown,
                                    data.as_ref(),
                                    chart_id,
                                ) {
                                    action.focus_requested = true;
                                }
                                chart.card = Some(shown);
                                action
                            })
                        });
                    }
                    let timeframe = chart.timeframe_in(shared_timeframe);
                    let daily = (!timeframe.is_intraday()).then(|| chart.grid());
                    let replay_ms = self.replay.cut_for(chart, shared_timeframe);
                    chart.chart.set_series_cutoff(replay_ms);
                    chart.chart.set_replay_end(self.replay.end_ms());
                    let gap = chart.replay_gap(timeframe, replay_ms);
                    chart.chart.set_replay_gap(gap);
                    chart.chart.set_timeframe(timeframe);
                    let mut setup = self.script_setups.view(chart_id);
                    setup.press_spent = self.over_charts.press_spent;
                    if sheet_up && let Some(pick) = &mut setup.pick {
                        pick.prompt = None;
                    }
                    chart.chart.set_setup_view(setup);
                    chart.chart.set_selected_indicator(selected_here);
                    chart
                        .chart
                        .set_configuring(self.script_popover.as_ref().and_then(|popover| {
                            (popover.chart_id() == chart_id).then(|| popover.instance_id())
                        }));
                    chart.chart.set_marked_script(marked_here);
                    let countdown = chart.bar_countdown(timeframe, replay_ms.is_some(), now_ms);
                    chart.chart.set_countdown(countdown);
                    // The next frame is wanted when the text changes, not
                    // sooner: a tab that is not drawn asks for nothing.
                    if let Some(countdown) = countdown {
                        ui.ctx().request_repaint_after(countdown.next_repaint());
                    }
                    let waited = chart.awaited_for();
                    let candles = displayed_candles(&chart.candles, replay_ms);
                    if linked {
                        chart.chart.follow_sync(
                            &mut self.sync_hub,
                            chart_id,
                            sync,
                            (&chart.symbol, chart.source),
                            candles,
                        );
                    }
                    if link_focus == Some(chart_id) && candles.is_empty() {
                        link_waiting = true;
                    }
                    if link_focus == Some(chart_id) && !candles.is_empty() {
                        // A follower's move is made before the frame's baseline,
                        // so it is never announced back.
                        chart.chart.follow_sync(
                            &mut self.link_state.hub,
                            chart_id,
                            link_view,
                            (&chart.symbol, chart.source),
                            candles,
                        );
                    }
                    let instrument = InstrumentId::new(chart.source, &chart.symbol);
                    events::feed(
                        self.fundamentals.as_ref(),
                        ui.ctx(),
                        &mut chart.chart,
                        &instrument,
                        self.focused == Some(chart_id),
                    );
                    events::feed_releases(
                        self.calendar.as_ref(),
                        ui.ctx(),
                        &mut chart.chart,
                        &instrument,
                    );
                    news::feed_latest(
                        self.news.as_ref(),
                        ui.ctx(),
                        &mut chart.chart,
                        &instrument,
                        &news_filters,
                    );
                    let memberships: Vec<crate::ui::WatchlistMembership> = watchlist_memberships
                        .iter()
                        .map(|(id, name, instruments)| crate::ui::WatchlistMembership {
                            id: *id,
                            name: name.clone(),
                            contains_market: instruments.contains(&instrument.key()),
                        })
                        .collect();
                    card::show(ui, slot, outline, |ui| {
                        ui.spacing_mut().item_spacing = spacing;
                        let mut action = ChartCardAction::default();
                        // The chart reaches the card's edges and the header is drawn over
                        // it afterwards, so its widgets sit above the plot's own pointer
                        // area and its empty space still pans the chart.
                        let padding = f32::from(card::PADDING);
                        let header_rect = egui::Rect::from_min_size(
                            ui.available_rect_before_wrap().min + egui::Vec2::splat(padding),
                            egui::vec2(
                                ui.available_width() - 2.0 * padding,
                                chart.chart.header_height(),
                            ),
                        );
                        chart.chart.set_top_inset(padding + header_rect.height());
                        chart.chart.set_closable(closable);
                        let selected = selected_drawing
                            .as_ref()
                            .filter(|(chart, _)| *chart == chart_id)
                            .map(|(_, drawings)| drawings.clone())
                            .unwrap_or_default();
                        let (pending, place_now, replace_with) = picture_work.for_chart(chart_id);
                        let mut frame =
                            DrawingFrame::new(
                                &chart.drawings,
                                active_tool,
                                None,
                                chart.drawings.next_id(),
                            )
                            .with_own_ids(chart.drawings.own_next_id())
                            .with_pending_content(pending)
                            .with_picture_work(place_now, replace_with)
                            .with_selection(selected)
                            .with_view(timeframe, hide_all_drawings)
                            .with_behavior(magnet, keep_drawing)
                            .with_ruler_on_tab(ruler_on_tab)
                            .with_style_clipboard(style_clipboard)
                            .with_keys_blocked(dialog_open)
                            .with_price_step(chart.candles.last().and_then(|last| {
                                chart.source.price_step(&chart.symbol, last.close)
                            }))
                            .with_daily(daily)
                            .with_cursor(cursor)
                            .with_defaults(&drawing_defaults)
                            .with_templates(&drawing_templates)
                            .with_preview(
                                drawing_preview
                                    .as_ref()
                                    .filter(|(preview_chart, _)| *preview_chart == chart_id)
                                    .map(|(_, draft)| draft),
                            );
                        chart.chart.set_zoom_armed(zoom_armed);
                        chart.chart.set_plus_held(
                            plus_held
                                .clone()
                                .filter(|(chart, _)| *chart == chart_id)
                                .map(|(_, spot)| spot),
                        );
                        let cursor = if asking_chart == Some(chart_id) {
                            CursorMode::Cross
                        } else {
                            cursor
                        };
                        chart.chart.set_cursor_mode(cursor);
                        chart.chart.set_values_tooltip(values_tooltip);
                        chart.chart.set_snapshot_select(selecting_portion);
                        let for_logs = logs_chart == Some(chart_id);
                        chart.chart.set_logs_range(logs_range.filter(|_| for_logs));
                        chart.chart.set_pick_kind(if for_logs && logs_picking {
                            PickKind::LogsRange
                        } else {
                            PickKind::Replay
                        });
                        let mut replay_frame = ReplayChartFrame {
                            // Select portion has the pointer: nothing is
                            // picked meanwhile, and the pick waits.
                            selecting: (replay_selecting || (for_logs && logs_picking))
                                && !selecting_portion,
                            active: replay_active,
                            picked_ms: None,
                            picked_range: None,
                        };
                        chart.chart.set_scale_inverted(chart.scale_inverted);
                        let mut pointer = chart.chart.body(
                            ui,
                            &chart.symbol,
                            candles,
                            waited,
                            chart.error.as_ref(),
                            chart.scale_mode,
                            chart.source,
                            &chart.indicators,
                            crosshair.as_ref(),
                            chart_id,
                            &mut frame,
                            &mut replay_frame,
                        );
                        let mut header_ui =
                            ui.new_child(egui::UiBuilder::new().max_rect(header_rect));
                        chart.chart.header(
                            &mut header_ui,
                            &chart.symbol,
                            chart.source,
                            candles,
                            replay_ms.is_some(),
                            favorites.contains(&instrument.key()),
                            &memberships,
                            &mut action,
                            chart_id,
                        );
                        if let Some(range) = replay_frame.picked_range {
                            logs_picked = Some(range);
                        }
                        if let Some(picked_ms) = replay_frame.picked_ms {
                            replay_picked = Some((chart_id, picked_ms));
                        }
                        if link_focus == Some(chart_id)
                            && let Some(change) = chart.chart.link_change()
                        {
                            self.link_state
                                .outbox
                                .push(crate::model::tab::link::LinkSignal::View(change));
                        }
                        if linked && chart.chart.publish_sync(&mut self.sync_hub, chart_id, sync) {
                            navigated = true;
                        }
                        let next_drawing_id = frame.next_id;
                        let own_next_id = frame.own_next_id;
                        if let Some(request) = frame.share_requested.take() {
                            drawing_share = Some((chart_id, request));
                        }
                        if let Some(select) = frame.select {
                            drawing_select = Some((chart_id, select));
                        }
                        drawing_escape |= frame.escape_consumed;
                        drawing_put_down |= frame.put_down;
                        picture_used |= frame.content_used;
                        if let Some(drawing_id) = frame.replace_request {
                            picture_replace = Some((chart_id, drawing_id));
                        }
                        if frame.copy_image.is_some() {
                            picture_copy = frame.copy_image.take();
                        }
                        if let Some((drawing_id, request)) = frame.link_request {
                            link_request = Some((chart_id, drawing_id, request));
                        }
                        drawing_reveal |= frame.reveal_all;
                        drawing_copy |= frame.copy_requested;
                        if let Some(ids) = frame.remove_requested.take() {
                            drawing_removal = Some((chart_id, ids));
                        }
                        if let Some(price) = frame.alert_price {
                            drawing_alert = Some((chart_id, price));
                        }
                        if frame.save_template.is_some() {
                            drawing_to_template = frame.save_template.take();
                        }
                        if frame.style_copied.is_some() {
                            drawing_style_copied = frame.style_copied;
                        }
                        if let Some(drawing_id) = frame.open_properties {
                            drawing_properties_request = Some((chart_id, drawing_id));
                        }
                        let frame_commands = std::mem::take(&mut frame.commands);
                        if !frame_commands.is_empty() {
                            drawing_commands.push((chart_id, frame_commands));
                        }
                        // The frame borrowed the drawings until here.
                        chart.drawings.reserve_ids(next_drawing_id);
                        chart.drawings.reserve_ids(own_next_id);
                        if pointer.clicked {
                            action.focus_requested = true;
                            // A click that only shut a menu or popover
                            // lets go of nothing more.
                            // Nor does the click that selects one.
                            let selects = matches!(
                                pointer.overlay_action,
                                Some(crate::ui::chart::indicator_action::Action::Select(_))
                            );
                            deselect_indicator |= !selects
                                && asking_chart != Some(chart_id)
                                && !self.over_charts.press_spent;
                        }
                        crosshair_update = crosshair_update
                            .or_else(|| pointer.held_crosshair(crosshair, chart_id));
                        if let Some(overlay_action) = pointer.overlay_action.take() {
                            commands.push(ChartCommand::Indicator(chart_id, overlay_action));
                        }
                        if let Some(recovery) = pointer.error_action.take() {
                            commands.push(ChartCommand::Recover(chart_id, recovery));
                        }
                        if let Some(anchor) = pointer.hover_anchor {
                            hover_update = Some((chart_id, anchor));
                        }
                        if let Some(request) = pointer.context.clone() {
                            context_request = Some((chart_id, request));
                        }
                        if let Some(crosshair) = pointer.crosshair(chart_id) {
                            crosshair_update = Some(crosshair);
                        }
                        action
                    })
                });
                let drawn = scope.inner;

                if drawn.focus_requested {
                    commands.push(ChartCommand::Focus(chart_id));
                }
                if drawn.remove_requested {
                    commands.push(ChartCommand::Remove(chart_id));
                }
                if drawn.settings_requested {
                    commands.push(ChartCommand::Settings(chart_id));
                }
                if drawn.toggle_favorite {
                    favorite_toggles.push(chart_id);
                }
                if let Some(change) = drawn.watchlist_change {
                    watchlist_changes.push((chart_id, change));
                }
                if let Some(side) = drawn.quick_trade {
                    let cut = self.replay.cut_for(&self.charts[index], shared_timeframe);
                    let reference_price = displayed_candles(&self.charts[index].candles, cut)
                        .last()
                        .map(|candle| candle.close);
                    quick_trade = Some((chart_id, side, reference_price));
                }
                paper_actions.append(&mut self.charts[index].chart.paper.actions);
                for action in self.charts[index].chart.live.actions.drain(..) {
                    match action {
                        crate::ui::broker::chart_trading::BrokerOverlayAction::Protection(
                            proposal,
                        ) => {
                            protection_actions.push((chart_id, proposal));
                        }
                        crate::ui::broker::chart_trading::BrokerOverlayAction::MetaTraderPending { scope, action } => {
                            pending_actions.push((chart_id, scope, action));
                        }
                        crate::ui::broker::chart_trading::BrokerOverlayAction::MetaTraderPendingEdit { scope, order } => {
                            pending_edits.push((chart_id, scope, order));
                        }
                        crate::ui::broker::chart_trading::BrokerOverlayAction::MetaTraderMarket { side, lots } => {
                            metatrader_trade = Some((chart_id, side, lots));
                        }
                        crate::ui::broker::chart_trading::BrokerOverlayAction::MetaTraderAccountReport => {
                            metatrader_report = Some(chart_id);
                        }
                        crate::ui::broker::chart_trading::BrokerOverlayAction::MetaTraderLevelInfo { title, message, rows } => {
                            level_info = Some((title, message, rows));
                        }
                        action => live_actions.push(action),
                    }
                }
                if let Some(side) = drawn.live_trade {
                    live_trade = Some((chart_id, side));
                }
                // Anywhere on the card: its plot, axes, panes and header.
                if ui.input(|input| input.pointer.any_pressed()) && ui.rect_contains_pointer(rect) {
                    pressed_chart = Some(chart_id);
                }
            }
            zones.columns.push(zone);
        }
        ui.advance_cursor_after_rect(grid_rect);
        // After the cards, so an edge wins over the plot under it.
        let resizable =
            dragged.is_none() && !selecting_portion && !replay_selecting && !logs_picking;
        if let Some(resize) = splitter::show(
            ui,
            grid_rect,
            &self.columns,
            &mut self.grid_resize,
            resizable,
        ) {
            resize.apply(&mut self.columns);
        }

        self.sync_hub.end_frame();
        self.link_state.end_frame(link_waiting);
        if navigated {
            // Charts drawn before the one being navigated hear of it one frame later: ask for it
            // at once.
            ctx.request_repaint();
        }

        self.drive_grid_drag(
            &ctx,
            dragged,
            grid_rect,
            zones,
            can_add_column,
            previewed,
            &mut commands,
        );
        drawing_escape |= self.drive_portion_selection(&ctx, grid_rect);
        self.show_favorites_bar(&ctx, grid_rect, window);

        if !favorite_toggles.is_empty() || !watchlist_changes.is_empty() {
            let mut store = lock(&self.watchlist);
            let list_id = store.favorites();
            for chart_id in favorite_toggles {
                if let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) {
                    let instrument = Self::chart_instrument(chart);
                    let result = if favorites.contains(&instrument.key()) {
                        store.remove_from_list(list_id, &instrument)
                    } else {
                        store.add_to_list(list_id, self.favorite_item(chart))
                    };
                    self.watchlist_pane.report(star_result(result));
                }
            }
            for (chart_id, (list_id, included)) in watchlist_changes {
                if let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) {
                    let instrument = Self::chart_instrument(chart);
                    let result = if included {
                        store.add_to_list(list_id, self.favorite_item(chart))
                    } else {
                        store.remove_from_list(list_id, &instrument)
                    };
                    self.watchlist_pane.report(star_result(result));
                }
            }
        }

        for command in commands {
            match command {
                ChartCommand::Focus(chart_id) => self.focus_chart(chart_id),
                ChartCommand::Remove(chart_id) => self.removing_chart = Some(chart_id),
                ChartCommand::Settings(chart_id) => {
                    self.settings_state = ChartSettingsState::default();
                    self.settings_chart = Some(chart_id);
                }
                ChartCommand::Indicator(chart_id, action) => {
                    self.apply_indicator_action(chart_id, &action);
                }
                ChartCommand::Recover(chart_id, action) => {
                    self.recover_chart(chart_id, action, &ctx);
                }
                ChartCommand::Move {
                    chart_id,
                    to_column,
                    before,
                } => self.move_chart(chart_id, to_column, before),
                ChartCommand::NewColumn(chart_id) => {
                    self.move_to_new_trailing_column(chart_id, grid_rect.width());
                }
            }
        }

        let previous_crosshair = self.crosshair;
        self.crosshair = crosshair_update;
        if self.crosshair != previous_crosshair {
            ctx.request_repaint();
        }
        if let Some((chart_id, anchor)) = hover_update {
            self.note_hover(chart_id, Some(anchor));
        }
        if let Some((chart_id, request)) = context_request {
            self.open_context_menu(chart_id, request);
        }

        if let Some((from_ms, to_ms)) = logs_picked {
            self.context.logs.view.set_range(from_ms, to_ms);
            self.context.logs.picking = false;
        }

        if let Some((chart_id, picked_ms)) = replay_picked {
            let (symbol, timeline) = self
                .charts
                .iter()
                .find(|chart| chart.id == chart_id)
                .map(|chart| {
                    (
                        chart.symbol.clone(),
                        chart.candles.iter().map(|kline| kline.open_time).collect(),
                    )
                })
                .unwrap_or_default();
            self.start_replay_on(Some(chart_id), picked_ms, &symbol, timeline);
        }

        if let Some(drawing) = drawing_to_template {
            self.ask_to_save_template(&drawing);
        }
        for (chart_id, drawing) in drawing_commands {
            self.apply_drawing_commands(chart_id, drawing);
        }
        if deselect_indicator {
            self.selected_indicator = None;
        }
        let setup_charts: Vec<u64> = self.charts.iter().map(|chart| chart.id).collect();
        for chart_id in setup_charts {
            self.apply_setup_events(chart_id);
            self.apply_point_moves(chart_id);
        }
        self.apply_broker_overlay_actions(live_actions);
        if let Some((title, message, rows)) = level_info {
            self.open_metatrader_level_info(title, message, rows);
        }
        for (chart, proposal) in protection_actions {
            self.propose_mt5_protection(&ctx, chart, proposal);
        }
        for (chart, scope, action) in pending_actions {
            self.propose_mt5_pending(&ctx, chart, scope, action);
        }
        for (chart, scope, order) in pending_edits {
            self.edit_mt5_pending(chart, scope, order);
        }
        if let Some(index) = metatrader_report.and_then(|chart| self.chart_index(chart)) {
            self.open_metatrader_report(index);
        }
        if let Some((chart_id, side, lots)) = metatrader_trade
            && let Some(index) = self.chart_index(chart_id)
        {
            self.check_metatrader_market_order(&ctx, index, side, lots);
        }
        if let Some((chart_id, side)) = live_trade
            && let Some(index) = self.chart_index(chart_id)
        {
            self.open_live_ticket(
                index,
                crate::model::chart::context::LiveOrderRequest {
                    side,
                    kind: degenview_brokers::model::ticket::TicketKind::Market,
                    price: None,
                },
            );
        }
        let paper_failures = Self::apply_paper_overlay_actions(paper_host, paper_actions);
        self.trade.report_paper_messages(&paper_failures);
        if let Some((_, side, _)) = quick_trade {
            self.start_order(
                match side {
                    crate::model::paper::PaperOrderSide::Buy => degenview_brokers::Side::Buy,
                    crate::model::paper::PaperOrderSide::Sell => degenview_brokers::Side::Sell,
                },
                Some(crate::trading::model::OrderClass::Market),
                None,
            );
        }
        if let Some((chart_id, select)) = drawing_select {
            self.select_drawings(chart_id, select);
        }
        if drawing_put_down {
            self.put_down_tool();
        }
        // One measurement at a time: the next press on another chart takes it off. The Ruler's goes
        // with it while Keep drawing is on; off, it stays until the press that puts the tool down
        // (`ends_measurement` in the drawing layer).
        if let Some(pressed) = pressed_chart {
            let keep_drawing = self.tools.keeps_drawing();
            for chart in self.charts.iter_mut().filter(|chart| chart.id != pressed) {
                if keep_drawing {
                    chart.drop_rulers();
                } else {
                    chart.chart.end_measure();
                }
            }
        }
        // A zoom puts the tool down, is an undo step, and the chart it was made on becomes the
        // focused one, which is the one Zoom out goes back on. Every chart is asked, so none keeps
        // a stale flag.
        let zoomed: Vec<(u64, _)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| chart.chart.take_zoomed().map(|before| (chart.id, before)))
            .collect();
        for &(chart_id, before) in &zoomed {
            self.remember_view(chart_id, before, ViewMove::Back);
        }
        if let Some(&(chart_id, _)) = zoomed.last() {
            self.tools.put_down();
            self.focus_chart(chart_id);
        }
        self.picture_work_done();
        if picture_used {
            self.picture_used();
            self.preview_placed_card(&ctx);
        }
        if let Some((chart_id, drawing_id)) = picture_replace {
            self.replace_picture_request(&ctx, chart_id, drawing_id);
        }
        if let Some(asset) = picture_copy {
            self.copy_picture(&ctx, &asset);
        }
        if let Some((chart_id, drawing_id, request)) = link_request {
            self.link_requested(&ctx, chart_id, drawing_id, request);
        }
        if drawing_reveal {
            self.tools.reveal_all();
        }
        if drawing_copy {
            self.copy_selection(&ctx);
        }
        if let Some((chart_id, (ids, reach))) = drawing_share {
            self.share_drawings(chart_id, &ids, reach);
        }
        if let Some((chart_id, ids)) = drawing_removal {
            self.remove_drawings(chart_id, ids);
        }
        if let Some((chart_id, price)) = drawing_alert {
            self.start_alert_at(chart_id, Some(price));
        }
        if let Some((tool, style)) = drawing_style_copied {
            self.tools.copy_style(tool, style);
        }
        if let Some((chart_id, drawing_id)) = drawing_properties_request {
            self.open_drawing_properties(chart_id, drawing_id);
        }
        let esc_pressed = ui::kit::focus::escape_uncovered(ui.ctx());
        if esc_pressed
            && !drawing_escape
            && !self.replay.is_choosing_date()
            && !self.context_menu_open()
            && !self.sheet_over_charts()
            // A question about drawings takes the key itself.
            && !self.tools.has_dialog()
        {
            self.escape_over_charts(ui.ctx());
        }
    }

    /// Whether a menu or popover is up, which the next press outside it only shuts.
    fn menu_over_charts(&self, ctx: &egui::Context) -> bool {
        ui::kit::focus::any_menu_open(ctx)
            || ui::kit::popover::is_open(ctx)
            || self.context_menu_open()
    }

    /// Whether something lies over the charts that a plain key press is for, Esc or typing: any
    /// sheet or dialog, menu or popover, a text field, or the drawing properties window.
    pub(in crate::workspace) fn covered_for_keys(&self, ctx: &egui::Context) -> bool {
        self.menu_over_charts(ctx)
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
            || self.tools.properties_open()
            || ui::kit::focus::was_typing(ctx, self.typing_id())
    }

    /// Ends a frame: records what lies over the charts now that everything is drawn.
    pub(in crate::workspace) fn note_over_charts(&mut self, ctx: &egui::Context) {
        self.over_charts.menu = self.menu_over_charts(ctx);
        self.over_charts.anything = self.covered_for_keys(ctx);
    }

    /// Starts a frame: a press made while a menu was up is spent on shutting it.
    pub(in crate::workspace) fn note_press(&mut self, ctx: &egui::Context) {
        let (pressed, down, released) = ctx.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_down(),
                input.pointer.primary_released(),
            )
        });
        if pressed {
            self.over_charts.press_spent = self.over_charts.menu;
        } else if !down && !released {
            self.over_charts.press_spent = false;
        }
    }

    /// Where the workspace notes whether a field is being typed into.
    pub(in crate::workspace) fn typing_id(&self) -> egui::Id {
        egui::Id::unique(("typing-over-charts", self.id))
    }

    /// One press of Esc that no drawing or menu took lets go of one thing, the one taken up last:
    /// a pick of bars, a tool in hand, a script's setup, then the cursor mode or the selection.
    pub(in crate::workspace) fn escape_over_charts(&mut self, ctx: &egui::Context) {
        if self.replay.is_selecting_start() {
            self.replay.cancel_selection();
        } else if self.context.logs.picking {
            self.context.logs.picking = false;
        } else if !self.tools.put_down() {
            // A setup is given up for good, so an Esc meant for something on top of the chart
            // must not reach it.
            // egui shuts a menu as it draws it, so what was up a frame ago counts too.
            let covered = self.over_charts.anything || self.covered_for_keys(ctx);
            if (covered || !self.cancel_setup())
                && (covered || self.selected_indicator.take().is_none())
            {
                self.tools.escape();
            }
        }
    }
}

/// What lies over the charts, as of the last frame drawn.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::workspace) struct OverCharts {
    menu: bool,
    anything: bool,
    /// The button is down on a press that was made to shut a menu.
    press_spent: bool,
}

#[cfg(test)]
mod favorite_tests {
    use super::*;
    use crate::model::watchlist::{Watchlist, WatchlistInstrument};
    use degenview_market_core::DataSource;

    #[test]
    fn the_star_is_on_for_a_favorite_spelled_differently_from_the_chart() {
        let mut favorites = Watchlist::new("Favorites");
        favorites.is_favorites = true;
        for (source, symbol) in [
            (DataSource::Binance, "btc"),
            (DataSource::Coinbase, "ETH/USD"),
        ] {
            favorites
                .add(
                    WatchlistInstrument::new(InstrumentId::new(source, symbol), symbol, symbol),
                    None,
                )
                .unwrap();
        }
        let keys = favorite_keys(&[Watchlist::new("Other"), favorites]);
        for (source, symbol) in [
            (DataSource::Binance, "BTCUSDT"),
            (DataSource::Coinbase, "ETH-USD"),
        ] {
            assert!(keys.contains(&InstrumentId::new(source, symbol).key()));
        }
        assert!(!keys.contains(&InstrumentId::new(DataSource::Binance, "ETHUSDT").key()));
    }
}

#[cfg(test)]
mod freeze_tests {
    use super::*;
    use crate::ui::{ChartPointer, HoverLevel};

    fn crosshair(owner_id: u64) -> CrosshairInfo {
        CrosshairInfo {
            frozen: false,
            owner_id,
            x_fraction: 0.25,
            time: Some(crate::model::chart::sync::BarPeriod {
                from: 1_700_000_000_000,
                until: 1_700_003_600_000,
                dated: false,
                opens: 1_700_000_000_000,
            }),
            level: Some(HoverLevel::Price(12.5)),
        }
    }

    #[test]
    fn a_frozen_crosshair_stays_where_it_was_and_only_for_its_own_chart() {
        let on_card = ChartPointer {
            on_control: true,
            ..Default::default()
        };
        let freeze = |previous, chart_id| on_card.held_crosshair(previous, chart_id);
        assert!(
            ChartPointer::default()
                .held_crosshair(Some(crosshair(3)), 3)
                .is_none(),
            "a pointer that is not on the card holds nothing"
        );
        let frozen = freeze(Some(crosshair(3)), 3).expect("kept");
        assert!(frozen.frozen);
        assert_eq!(
            (frozen.x_fraction, frozen.time, frozen.level),
            (0.25, crosshair(3).time, Some(HoverLevel::Price(12.5)))
        );
        assert!(
            freeze(Some(crosshair(3)), 4).is_none(),
            "another chart's is dropped"
        );
        assert!(freeze(None, 3).is_none());
        // Freezing again changes nothing: the pointer stays on the card for many frames.
        assert!(freeze(Some(frozen), 3).is_some_and(|again| again.frozen));
    }
}
