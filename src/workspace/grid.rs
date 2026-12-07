//! The chart grid: drawing the columns of chart cards, dragging cards between them, and applying what the pass collected.

use super::chart::displayed_candles;
use super::{ChartWorkspace, events};
use crate::host::paper::PaperHost;
use crate::model::cursor::CursorMode;
use crate::model::watchlist::WatchlistError;
use crate::model::{ChartColumn, ChartLayout, Drawing, DrawingCommand, DrawingStyle, Tool};
use crate::ui::ViewMove;
use crate::ui::chart::settings::ChartSettingsState;
use crate::ui::{self, ChartCardAction, CrosshairInfo, DrawingFrame, PickKind, ReplayChartFrame};
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// The band, in points, that grabs a column or row edge to resize it. The cards still abut, so
/// the author's hairline seams remain the only visible division at rest.
pub const COLUMN_SPLITTER_WIDTH: f32 = 6.0;
pub const ROW_SPLITTER_HEIGHT: f32 = 6.0;
/// The smallest a column or row may be dragged to, whatever the panel size.
pub const MIN_COLUMN_WIDTH: f32 = 180.0;
pub const MIN_ROW_HEIGHT: f32 = 80.0;

/// Makes `weights` sum to one, or replaces broken values with an equal split.
fn normalize_weights(weights: &mut [f32]) {
    let sum: f32 = weights.iter().sum();
    if sum > 0.0 && sum.is_finite() && (sum - 1.0).abs() > 0.001 {
        for weight in weights.iter_mut() {
            *weight /= sum;
        }
    } else if !(sum > 0.0 && sum.is_finite()) {
        let equal = 1.0 / weights.len().max(1) as f32;
        weights.fill(equal);
    }
}

/// A deferred mutation the grid collects while drawing, applied after the pass.
enum ChartCommand {
    Focus(u64),
    Settings(u64),
    Remove(u64),
    Indicator(u64, crate::ui::chart::indicator_action::Action),
    Move {
        chart_id: u64,
        to_column: u64,
        before: Option<u64>,
    },
    NewColumn(u64),
}

/// The crosshair as it stays while the pointer is on `chart_id`'s overlay card, which takes the
/// pointer from the plot: where it was, drawn as readouts only. Only the chart that owned the
/// crosshair keeps it.
fn freeze(previous: Option<CrosshairInfo>, chart_id: u64) -> Option<CrosshairInfo> {
    previous
        .filter(|crosshair| crosshair.owner_id == chart_id)
        .map(|crosshair| CrosshairInfo {
            frozen: true,
            ..crosshair
        })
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
    /// Builds the tab this preset describes: duplicates the focused chart until there are
    /// enough, closes the extra ones, then arranges and sizes the columns and rows.
    pub fn apply_grid_preset(
        &mut self,
        preset: crate::model::GridLayoutPreset,
        ctx: &egui::Context,
    ) {
        if self.charts.is_empty() {
            return;
        }

        let needed = preset.required_charts();
        let initial_focus = self.focused;
        let target_id = self
            .focused
            .filter(|id| self.charts.iter().any(|chart| chart.id == *id))
            .or_else(|| self.charts.first().map(|chart| chart.id));

        if let Some(target_id) = target_id {
            while self.charts.len() < needed {
                if self.duplicate_chart(target_id, ctx).is_none() {
                    break;
                }
            }

            if self.charts.len() > needed {
                let mut kept_ids = Vec::with_capacity(needed);
                kept_ids.push(target_id);
                for chart in &self.charts {
                    if kept_ids.len() >= needed {
                        break;
                    }
                    if chart.id != target_id {
                        kept_ids.push(chart.id);
                    }
                }
                let to_remove: Vec<u64> = self
                    .charts
                    .iter()
                    .map(|chart| chart.id)
                    .filter(|id| !kept_ids.contains(id))
                    .collect();
                for id in to_remove {
                    self.remove_chart(id);
                }
            }

            if let Some(position) = self.charts.iter().position(|chart| chart.id == target_id)
                && position > 0
            {
                let focused_chart = self.charts.remove(position);
                self.charts.insert(0, focused_chart);
            }
        }

        let chart_ids: Vec<u64> = self.charts.iter().map(|chart| chart.id).collect();
        let mut next_column_id = self.next_id;
        self.columns = preset.arrange_columns(&chart_ids, &mut next_column_id);
        self.next_id = next_column_id;

        self.row_weights.clear();
        let column_count = self.columns.len().max(1);
        match preset {
            crate::model::GridLayoutPreset::Single => {
                self.column_weights = vec![1.0];
            }
            crate::model::GridLayoutPreset::ThreeLeftFocus if column_count == 2 => {
                self.column_weights = vec![0.65, 0.35];
            }
            crate::model::GridLayoutPreset::ThreeRightFocus if column_count == 2 => {
                self.column_weights = vec![0.35, 0.65];
            }
            crate::model::GridLayoutPreset::FiveSplit if column_count == 2 => {
                self.column_weights = vec![0.65, 0.35];
            }
            _ => {
                self.column_weights = vec![1.0 / column_count as f32; column_count];
            }
        }

        if matches!(preset, crate::model::GridLayoutPreset::FiveSplit) && self.columns.len() == 2 {
            let left = self.columns[0].id;
            let right = self.columns[1].id;
            self.row_weights.insert(left, vec![0.5, 0.5]);
            self.row_weights
                .insert(right, vec![1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0]);
        } else {
            for column in &self.columns {
                let rows = column.chart_ids.len().max(1);
                self.row_weights
                    .insert(column.id, vec![1.0 / rows as f32; rows]);
            }
        }

        self.focused = initial_focus
            .filter(|id| self.charts.iter().any(|chart| chart.id == *id))
            .or_else(|| self.charts.first().map(|chart| chart.id));
        ctx.request_repaint();
    }

    /// Normalizes the column and row weights after charts or columns changed, filling missing
    /// entries and dropping those of columns that are gone.
    pub fn validate_grid_weights(&mut self) {
        let column_count = self.columns.len();
        if column_count == 0 {
            self.column_weights.clear();
            self.row_weights.clear();
            return;
        }

        if self.column_weights.len() != column_count {
            if column_count == 2 {
                let left = self.columns[0].chart_ids.len();
                let right = self.columns[1].chart_ids.len();
                self.column_weights = match (left, right) {
                    // The 3- and 5-chart presets keep the wide column on the left; a plain
                    // two-column tab stays even, as it was before presets existed.
                    (1, 2) | (2, 3) => vec![0.65, 0.35],
                    _ => vec![0.5, 0.5],
                };
            } else {
                self.column_weights = vec![1.0 / column_count as f32; column_count];
            }
        } else {
            normalize_weights(&mut self.column_weights);
        }

        self.row_weights
            .retain(|id, _| self.columns.iter().any(|column| column.id == *id));
        for column in &self.columns {
            let row_count = column.chart_ids.len().max(1);
            let weights = self
                .row_weights
                .entry(column.id)
                .or_insert_with(|| vec![1.0 / row_count as f32; row_count]);
            if weights.len() != row_count {
                *weights = vec![1.0 / row_count as f32; row_count];
            } else {
                normalize_weights(weights);
            }
        }
    }

    /// Moves the edge between column `index` and the next one by `delta_x` points.
    pub fn resize_column(&mut self, index: usize, delta_x: f32, usable_width: f32) {
        if usable_width <= 1.0 || delta_x == 0.0 || index + 1 >= self.column_weights.len() {
            return;
        }
        let delta = delta_x / usable_width;
        let sum = self.column_weights[index] + self.column_weights[index + 1];
        let min = (MIN_COLUMN_WIDTH / usable_width).max(0.10).min(sum * 0.45);
        let max = sum - min;
        if min < max {
            let left = (self.column_weights[index] + delta).clamp(min, max);
            self.column_weights[index] = left;
            self.column_weights[index + 1] = sum - left;
        }
    }

    /// Moves the edge between row `row_index` and the next one in `column_id` by `delta_y`.
    pub fn resize_row(
        &mut self,
        column_id: u64,
        row_index: usize,
        delta_y: f32,
        usable_height: f32,
    ) {
        if usable_height <= 1.0 || delta_y == 0.0 {
            return;
        }
        let Some(weights) = self.row_weights.get_mut(&column_id) else {
            return;
        };
        if row_index + 1 >= weights.len() {
            return;
        }
        let delta = delta_y / usable_height;
        let sum = weights[row_index] + weights[row_index + 1];
        let min = (MIN_ROW_HEIGHT / usable_height).max(0.10).min(sum * 0.45);
        let max = sum - min;
        if min < max {
            let top = (weights[row_index] + delta).clamp(min, max);
            weights[row_index] = top;
            weights[row_index + 1] = sum - top;
        }
    }

    pub(super) fn place_in_grid(&mut self, chart_id: u64) {
        if self.columns.is_empty() || self.columns.len() < 2 {
            let column_id = self.fresh_id();
            self.columns
                .push(ChartColumn::new(column_id, vec![chart_id]));
        } else if let Some(shortest) = self
            .columns
            .iter()
            .map(|column| column.chart_ids.len())
            .enumerate()
            .min_by_key(|(index, len)| (*len, *index))
            .map(|(index, _)| index)
        {
            self.columns[shortest].chart_ids.push(chart_id);
        }
    }

    fn move_chart(&mut self, chart_id: u64, to_column: u64, before: Option<u64>) {
        if before == Some(chart_id) || !self.columns.iter().any(|c| c.id == to_column) {
            return;
        }
        let original = self.columns.clone();

        for column in &mut self.columns {
            column.chart_ids.retain(|id| *id != chart_id);
        }
        self.columns
            .retain(|column| !column.chart_ids.is_empty() || column.id == to_column);

        let Some(column_index) = self
            .columns
            .iter()
            .position(|column| column.id == to_column)
        else {
            self.columns = original;
            return;
        };
        let insertion = before
            .and_then(|target| {
                self.columns[column_index]
                    .chart_ids
                    .iter()
                    .position(|id| *id == target)
            })
            .unwrap_or(self.columns[column_index].chart_ids.len());
        self.columns[column_index]
            .chart_ids
            .insert(insertion, chart_id);
    }

    fn move_to_new_trailing_column(&mut self, chart_id: u64) {
        if !self.charts.iter().any(|chart| chart.id == chart_id) {
            return;
        }
        for column in &mut self.columns {
            column.chart_ids.retain(|id| *id != chart_id);
        }
        self.columns.retain(|column| !column.chart_ids.is_empty());
        let column_id = self.fresh_id();
        self.columns
            .push(ChartColumn::new(column_id, vec![chart_id]));
    }

    /// While a chart is dragged: finds what is under the pointer, draws its cue (an insert
    /// line, or the new-column strip and its preview) and, on release, queues the move.
    #[allow(clippy::too_many_arguments)]
    fn drive_grid_drag(
        &mut self,
        ctx: &egui::Context,
        dragged: Option<u64>,
        grid_rect: egui::Rect,
        mut zones: ui::workspace::grid_drop::Zones,
        can_add_column: bool,
        previewed: Option<u64>,
        commands: &mut Vec<ChartCommand>,
    ) {
        use ui::workspace::grid_drop::{self, DropTarget};
        let Some(dragged) = dragged else {
            return;
        };
        // The press is spent on the drag: nothing else answers it.
        if ui::kit::focus::take_escape(ctx) {
            egui::DragAndDrop::clear_payload(ctx);
            self.grid_drag.reset();
            return;
        }
        if can_add_column && zones.new_column.is_none() {
            zones.new_column = Some(egui::Rect::from_min_max(
                egui::pos2(
                    grid_rect.right() - grid_drop::NEW_COLUMN_STRIP_WIDTH,
                    grid_rect.top(),
                ),
                grid_rect.right_bottom(),
            ));
        }
        let target = ctx
            .pointer_latest_pos()
            .and_then(|pos| zones.target_at(pos));
        if let Some(wait) = self.grid_drag.hover(dragged, target, Instant::now()) {
            ctx.request_repaint_after(wait);
        }

        // Cues sit above the cards, on the grid's own layer.
        let painter_ui = egui::Ui::new(
            ctx.clone(),
            egui::Id::unique("grid-drop-cues"),
            egui::UiBuilder::new()
                .layer_id(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("grid-drop-cues-layer"),
                ))
                .max_rect(grid_rect),
        );
        if can_add_column
            && previewed.is_none()
            && let Some(strip) = zones.new_column
        {
            grid_drop::new_column_strip(&painter_ui, strip, target == Some(DropTarget::NewColumn));
        }
        match target {
            Some(DropTarget::Before { chart, .. }) if chart != dragged => {
                if let Some((_, _, rect)) = zones.cards.iter().find(|(_, id, _)| *id == chart) {
                    grid_drop::insert_line_above(&painter_ui, *rect);
                }
            }
            Some(DropTarget::Append { column }) => {
                if let Some((_, rect)) = zones.columns.iter().find(|(id, _)| *id == column) {
                    grid_drop::insert_line_below(&painter_ui, *rect);
                }
            }
            _ => {}
        }
        if let Some(chart) = self.charts.iter().find(|chart| chart.id == dragged) {
            grid_drop::drag_label(ctx, &chart.display_title());
        }
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);

        if ctx.input(|input| input.pointer.any_released()) {
            match target {
                Some(DropTarget::Before { column, chart }) if chart != dragged => {
                    commands.push(ChartCommand::Move {
                        chart_id: dragged,
                        to_column: column,
                        before: Some(chart),
                    });
                }
                Some(DropTarget::Append { column }) => commands.push(ChartCommand::Move {
                    chart_id: dragged,
                    to_column: column,
                    before: None,
                }),
                Some(DropTarget::NewColumn) => commands.push(ChartCommand::NewColumn(dragged)),
                _ => {}
            }
            self.grid_drag.reset();
        }
    }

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

        let available = ui.available_size();
        let column_count = self.columns.len().max(1);
        let max_rows = self
            .columns
            .iter()
            .map(|column| column.chart_ids.len())
            .max()
            .unwrap_or(0);
        let card_height = ChartLayout::grid_card_height(available.y, max_rows);

        let plan = self.columns.clone();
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
        let mut drawing_put_down = false;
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
        let drawing_preview: Option<(u64, Drawing)> = self.tools.previewed_draft();
        let mut drawing_escape = false;
        // A click on an empty part of a plot lets go of the selected indicator.
        let mut deselect_indicator = false;
        let mut paper_actions = Vec::new();
        let mut quick_trade = None;
        let mut live_actions = Vec::new();
        let mut live_trade = None;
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
        let can_add_column = ChartLayout::can_add_column(available.x, column_count);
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
        let mut zones = ui::workspace::grid_drop::Zones::default();
        let grid_rect = ui.available_rect_before_wrap();

        let column_lengths: Vec<usize> = plan
            .iter()
            .map(|column| column.chart_ids.len())
            .chain(previewed.map(|_| 0))
            .collect();

        self.validate_grid_weights();
        let total_slots = column_count + usize::from(previewed.is_some());
        let preview_weight = if previewed.is_some() {
            1.0 / total_slots as f32
        } else {
            0.0
        };
        let usable_width = available.x.max(1.0);
        let min_column_width = MIN_COLUMN_WIDTH.min(usable_width / total_slots as f32);
        let column_widths: Vec<f32> = (0..total_slots)
            .map(|index| {
                if index < column_count {
                    let weight = self
                        .column_weights
                        .get(index)
                        .copied()
                        .unwrap_or(1.0 / column_count as f32);
                    (usable_width * weight * (1.0 - preview_weight)).max(min_column_width)
                } else {
                    (usable_width * preview_weight).max(min_column_width)
                }
            })
            .collect();
        let row_heights: Vec<Vec<f32>> = plan
            .iter()
            .map(|column| {
                let rows = column.chart_ids.len().max(1);
                let weights = self
                    .row_weights
                    .get(&column.id)
                    .map(Vec::as_slice)
                    .filter(|weights| weights.len() == rows)
                    .unwrap_or(&[]);
                (0..rows)
                    .map(|row| {
                        let weight = weights.get(row).copied().unwrap_or(1.0 / rows as f32);
                        (available.y * weight).max(MIN_ROW_HEIGHT.min(available.y / rows as f32))
                    })
                    .collect()
            })
            .chain(previewed.map(|_| Vec::new()))
            .collect();
        let mut column_resizes: Vec<(usize, f32)> = Vec::new();
        let mut row_resizes: Vec<(u64, usize, f32)> = Vec::new();
        let mut column_edges: Vec<(usize, f32)> = Vec::new();

        ui.horizontal_top(|ui| {
            // Cards abut, in a column and across them; inside a card the usual spacing returns.
            let spacing = ui.spacing().item_spacing;
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            for column_index in 0..total_slots {
                let column_width = column_widths[column_index];
                let column_response = ui.allocate_ui_with_layout(
                    egui::vec2(column_width, available.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |column_ui| {
                        let Some(column) = plan.get(column_index) else {
                            // The previewed new column: a dashed placeholder where it would be.
                            let rect = column_ui.max_rect();
                            let card = egui::Rect::from_min_size(
                                rect.min,
                                egui::vec2(rect.width(), card_height),
                            );
                            ui::workspace::grid_drop::new_column_placeholder(column_ui, card);
                            zones.new_column = Some(egui::Rect::from_min_size(
                                rect.min,
                                egui::vec2(rect.width(), available.y),
                            ));
                            return;
                        };
                        let column_rect = column_ui.max_rect();
                        zones.columns.push((
                            column.id,
                            egui::Rect::from_min_size(
                                column_rect.min,
                                egui::vec2(column_rect.width(), available.y),
                            ),
                        ));
                        for (row, &chart_id) in column.chart_ids.iter().enumerate() {
                            let Some(&index) = index_map.get(&chart_id) else {
                                continue;
                            };
                            let is_focused = multi && focused == Some(chart_id);
                            let slot = ui::workspace::grid_card::Slot {
                                column_lengths: &column_lengths,
                                column: column_index,
                                row,
                            };
                            let outline = if replaying {
                                Some(ui::theme::REPLAY)
                            } else {
                                is_focused.then_some(ui::theme::ACCENT)
                            };

                            let selected_here = self.selected_on(chart_id);
                            let marked_here = self.marked_script(chart_id);
                            let row_height = row_heights[column_index]
                                .get(row)
                                .copied()
                                .unwrap_or(card_height);
                            let drawn = column_ui.allocate_ui_with_layout(
                                egui::vec2(column_ui.available_width(), row_height),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    if previewed == Some(chart_id) {
                                        ui.multiply_opacity(0.35);
                                    }
                                    let chart = &mut self.charts[index];
                                    if let Some(mut shown) = chart.card {
                                        let instrument = shown.instrument_id();
                                        let memberships: Vec<crate::ui::WatchlistMembership> =
                                            watchlist_memberships
                                                .iter()
                                                .map(|(id, name, instruments)| {
                                                    crate::ui::WatchlistMembership {
                                                        id: *id,
                                                        name: name.clone(),
                                                        contains_market: instruments
                                                            .contains(&instrument.key()),
                                                    }
                                                })
                                                .collect();
                                        return ui::workspace::grid_card::show(
                                            ui,
                                            slot,
                                            outline,
                                            |ui| {
                                                ui.spacing_mut().item_spacing = spacing;
                                                ui::workspace::grid_card::padded(ui, |ui| {
                                                    let mut action = ChartCardAction::default();
                                                    let data = card_env.as_ref().map(|env| {
                                                        let runtime = chart
                                                            .card_runtime
                                                            .get_or_insert_with(|| env.runtime());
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
                                            },
                                        );
                                    }
                                    let timeframe = chart.timeframe_in(shared_timeframe);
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
                                    chart.chart.set_configuring(
                                        self.script_popover.as_ref().and_then(|popover| {
                                            (popover.chart_id() == chart_id)
                                                .then(|| popover.instance_id())
                                        }),
                                    );
                                    chart.chart.set_marked_script(marked_here);
                                    let countdown =
                                        chart.bar_countdown(timeframe, replay_ms.is_some(), now_ms);
                                    chart.chart.set_countdown(countdown);
                                    // The next frame is wanted when the text changes, not
                                    // sooner: a tab that is not drawn asks for nothing.
                                    if let Some(countdown) = countdown {
                                        ui.ctx().request_repaint_after(countdown.next_repaint());
                                    }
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
                                    let memberships: Vec<crate::ui::WatchlistMembership> =
                                        watchlist_memberships
                                            .iter()
                                            .map(|(id, name, instruments)| {
                                                crate::ui::WatchlistMembership {
                                                    id: *id,
                                                    name: name.clone(),
                                                    contains_market: instruments
                                                        .contains(&instrument.key()),
                                                }
                                            })
                                            .collect();
                                    ui::workspace::grid_card::show(ui, slot, outline, |ui| {
                                        ui.spacing_mut().item_spacing = spacing;
                                        let mut action = ChartCardAction::default();
                                        // The chart reaches the card's edges and the header is drawn over
                                        // it afterwards, so its widgets sit above the plot's own pointer
                                        // area and its empty space still pans the chart.
                                        let padding = f32::from(ui::workspace::grid_card::PADDING);
                                        let header_rect = egui::Rect::from_min_size(
                                            ui.available_rect_before_wrap().min
                                                + egui::Vec2::splat(padding),
                                            egui::vec2(
                                                ui.available_width() - 2.0 * padding,
                                                chart.chart.header_height(),
                                            ),
                                        );
                                        chart.chart.set_top_inset(padding + header_rect.height());
                                        let selected = selected_drawing
                                            .as_ref()
                                            .filter(|(chart, _)| *chart == chart_id)
                                            .map(|(_, drawings)| drawings.clone())
                                            .unwrap_or_default();
                                        let (pending, place_now, replace_with) =
                                            picture_work.for_chart(chart_id);
                                        let mut frame = DrawingFrame::new(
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
                                        .with_style_clipboard(style_clipboard)
                                        .with_keys_blocked(dialog_open)
                                        .with_cursor(cursor)
                                        .with_defaults(&drawing_defaults)
                                        .with_preview(
                                            drawing_preview
                                                .as_ref()
                                                .filter(|(preview_chart, _)| {
                                                    *preview_chart == chart_id
                                                })
                                                .map(|(_, draft)| draft),
                                        );
                                        chart.chart.set_zoom_armed(zoom_armed);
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
                                            selecting: (replay_selecting
                                                || (for_logs && logs_picking))
                                                && !selecting_portion,
                                            active: replay_active,
                                            picked_ms: None,
                                            picked_range: None,
                                        };
                                        let mut pointer = chart.chart.body(
                                            ui,
                                            &chart.symbol,
                                            candles,
                                            chart.loading,
                                            chart.error.as_ref(),
                                            chart.scale_mode,
                                            chart.source,
                                            &chart.indicators,
                                            crosshair.as_ref(),
                                            chart_id,
                                            &mut frame,
                                            &mut replay_frame,
                                        );
                                        let mut header_ui = ui.new_child(
                                            egui::UiBuilder::new().max_rect(header_rect),
                                        );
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
                                            multi,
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
                                            self.link_state.outbox.push(
                                                crate::model::tab::link::LinkSignal::View(change),
                                            );
                                        }
                                        if linked
                                            && chart.chart.publish_sync(
                                                &mut self.sync_hub,
                                                chart_id,
                                                sync,
                                            )
                                        {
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
                                        if frame.style_copied.is_some() {
                                            drawing_style_copied = frame.style_copied;
                                        }
                                        if let Some(drawing_id) = frame.open_properties {
                                            drawing_properties_request =
                                                Some((chart_id, drawing_id));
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
                                            deselect_indicator |= asking_chart != Some(chart_id)
                                                && !self.over_charts.press_spent;
                                        }
                                        if pointer.on_overlay_card && crosshair_update.is_none() {
                                            crosshair_update = freeze(crosshair, chart_id);
                                        }
                                        if let Some(overlay_action) = pointer.overlay_action.take()
                                        {
                                            commands.push(ChartCommand::Indicator(
                                                chart_id,
                                                overlay_action,
                                            ));
                                        }
                                        if let Some(anchor) = pointer.hover_anchor {
                                            hover_update = Some((chart_id, anchor));
                                        }
                                        if let Some(request) = pointer.context.clone() {
                                            context_request = Some((chart_id, request));
                                        }
                                        if let Some(x_fraction) = pointer.hover_x_fraction {
                                            crosshair_update = Some(CrosshairInfo {
                                                frozen: false,
                                                owner_id: chart_id,
                                                x_fraction,
                                                time: pointer.hover_time,
                                                level: pointer.hover_level,
                                            });
                                        }
                                        action
                                    })
                                },
                            );

                            if drawn.inner.focus_requested {
                                commands.push(ChartCommand::Focus(chart_id));
                            }
                            if drawn.inner.remove_requested {
                                commands.push(ChartCommand::Remove(chart_id));
                            }
                            if drawn.inner.settings_requested {
                                commands.push(ChartCommand::Settings(chart_id));
                            }
                            if drawn.inner.toggle_favorite {
                                favorite_toggles.push(chart_id);
                            }
                            if let Some(change) = drawn.inner.watchlist_change {
                                watchlist_changes.push((chart_id, change));
                            }
                            if let Some(side) = drawn.inner.quick_trade {
                                let cut =
                                    self.replay.cut_for(&self.charts[index], shared_timeframe);
                                let reference_price =
                                    displayed_candles(&self.charts[index].candles, cut)
                                        .last()
                                        .map(|candle| candle.close);
                                quick_trade = Some((chart_id, side, reference_price));
                            }
                            paper_actions.append(&mut self.charts[index].chart.paper.actions);
                            live_actions.append(&mut self.charts[index].chart.live.actions);
                            if let Some(side) = drawn.inner.live_trade {
                                live_trade = Some((chart_id, side));
                            }
                            // Anywhere on the card: its plot, axes, panes and header.
                            if column_ui.input(|input| input.pointer.any_pressed())
                                && column_ui.rect_contains_pointer(drawn.response.rect)
                            {
                                pressed_chart = Some(chart_id);
                            }
                            zones.cards.push((column.id, chart_id, drawn.response.rect));
                        }

                        // The row edges sit over the seams, after every card, so no card's
                        // pointer area takes the band before it can be dragged.
                        let mut boundary = column_rect.top();
                        for (row, height) in row_heights[column_index]
                            .iter()
                            .take(column.chart_ids.len().saturating_sub(1))
                            .enumerate()
                        {
                            boundary += height;
                            let band = egui::Rect::from_min_max(
                                egui::pos2(
                                    column_rect.left(),
                                    boundary - ROW_SPLITTER_HEIGHT / 2.0,
                                ),
                                egui::pos2(
                                    column_rect.right(),
                                    boundary + ROW_SPLITTER_HEIGHT / 2.0,
                                ),
                            );
                            let response = column_ui.interact(
                                band,
                                egui::Id::unique(("row-splitter", column.id, row)),
                                egui::Sense::drag(),
                            );
                            if response.hovered() || response.dragged() {
                                column_ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
                            }
                            let color = if response.dragged() {
                                ui::theme::ACCENT
                            } else if response.hovered() {
                                ui::theme::ACCENT.gamma_multiply(0.7)
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            if color != egui::Color32::TRANSPARENT {
                                column_ui.painter().line_segment(
                                    [
                                        egui::pos2(band.left() + 4.0, boundary),
                                        egui::pos2(band.right() - 4.0, boundary),
                                    ],
                                    egui::Stroke::new(2.0, color),
                                );
                            }
                            if dragged.is_none() && response.dragged() {
                                row_resizes.push((column.id, row, response.drag_delta().y));
                            }
                        }
                    },
                );

                if column_index + 1 < column_count {
                    column_edges.push((column_index, column_response.response.rect.right()));
                }
            }

            // Column edges after every column, for the same reason as the row edges.
            for (index, boundary) in column_edges {
                let band = egui::Rect::from_min_max(
                    egui::pos2(boundary - COLUMN_SPLITTER_WIDTH / 2.0, grid_rect.top()),
                    egui::pos2(boundary + COLUMN_SPLITTER_WIDTH / 2.0, grid_rect.bottom()),
                );
                let response = ui.interact(
                    band,
                    egui::Id::unique(("column-splitter", index)),
                    egui::Sense::drag(),
                );
                if response.hovered() || response.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                }
                let color = if response.dragged() {
                    ui::theme::ACCENT
                } else if response.hovered() {
                    ui::theme::ACCENT.gamma_multiply(0.7)
                } else {
                    egui::Color32::TRANSPARENT
                };
                if color != egui::Color32::TRANSPARENT {
                    ui.painter().line_segment(
                        [
                            egui::pos2(boundary, band.top() + 4.0),
                            egui::pos2(boundary, band.bottom() - 4.0),
                        ],
                        egui::Stroke::new(2.0, color),
                    );
                }
                if dragged.is_none() && response.dragged() {
                    column_resizes.push((index, response.drag_delta().x));
                }
            }
        });

        for (index, delta) in column_resizes {
            self.resize_column(index, delta, usable_width);
            ctx.request_repaint();
        }
        for (column_id, row, delta) in row_resizes {
            self.resize_row(column_id, row, delta, available.y);
            ctx.request_repaint();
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
                ChartCommand::Move {
                    chart_id,
                    to_column,
                    before,
                } => self.move_chart(chart_id, to_column, before),
                ChartCommand::NewColumn(chart_id) => self.move_to_new_trailing_column(chart_id),
            }
        }

        self.crosshair = crosshair_update;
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
        // One measurement at a time: the next press on another chart takes it off.
        if let Some(pressed) = pressed_chart {
            for chart in &mut self.charts {
                if chart.id != pressed {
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
        let esc_pressed = ui::kit::focus::escape_below_popups(ui.ctx());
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
        egui::Popup::is_any_open(ctx) || ui::kit::popover::is_open(ctx) || self.context_menu_open()
    }

    /// Whether something lies over the charts that a press of Esc is for: any sheet or dialog,
    /// menu or popover, a text field, or the drawing properties window.
    fn covered_for_escape(&self, ctx: &egui::Context) -> bool {
        self.menu_over_charts(ctx)
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
            || self.tools.properties_open()
            || ui::kit::focus::was_typing(ctx, self.typing_id())
    }

    /// Ends a frame: records what lies over the charts now that everything is drawn.
    pub(in crate::workspace) fn note_over_charts(&mut self, ctx: &egui::Context) {
        self.over_charts.menu = self.menu_over_charts(ctx);
        self.over_charts.anything = self.covered_for_escape(ctx);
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
            let covered = self.over_charts.anything || self.covered_for_escape(ctx);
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
    use crate::ui::HoverLevel;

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

#[cfg(test)]
mod grid_tests {
    use crate::model::GridLayoutPreset;
    use crate::workspace::test_support::{chart_with_drawings, empty_workspace};
    use eframe::egui;

    #[test]
    fn three_left_focus_sets_the_tradingview_proportions() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.focused = Some(first);

        workspace.apply_grid_preset(GridLayoutPreset::ThreeLeftFocus, &ctx);

        assert_eq!(workspace.charts.len(), 3);
        assert_eq!(workspace.columns.len(), 2);
        assert_eq!(workspace.columns[0].chart_ids, vec![first]);
        assert_eq!(workspace.columns[1].chart_ids.len(), 2);
        assert_eq!(workspace.column_weights, vec![0.65, 0.35]);
    }

    #[test]
    fn six_grid_is_three_columns_of_two_equal_rows() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.focused = Some(first);

        workspace.apply_grid_preset(GridLayoutPreset::SixGrid, &ctx);

        assert_eq!(workspace.charts.len(), 6);
        assert_eq!(workspace.columns.len(), 3);
        for column in &workspace.columns {
            assert_eq!(column.chart_ids.len(), 2);
            let weights = workspace.row_weights.get(&column.id).expect("row weights");
            assert_eq!(weights.len(), 2);
            assert!((weights[0] - 0.5).abs() < 1e-5);
            assert!((weights[1] - 0.5).abs() < 1e-5);
        }
        for weight in &workspace.column_weights {
            assert!((weight - 1.0 / 3.0).abs() < 1e-5);
        }
    }

    #[test]
    fn single_keeps_the_focused_chart_and_removes_the_rest() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.focused = Some(first);
        workspace.apply_grid_preset(GridLayoutPreset::FourGrid, &ctx);
        let keep = workspace.charts[2].id;
        workspace.focused = Some(keep);

        workspace.apply_grid_preset(GridLayoutPreset::Single, &ctx);

        assert_eq!(workspace.charts.len(), 1);
        assert_eq!(workspace.charts[0].id, keep);
        assert_eq!(workspace.columns.len(), 1);
        assert_eq!(workspace.columns[0].chart_ids, vec![keep]);
        assert_eq!(workspace.column_weights, vec![1.0]);
    }

    #[test]
    fn resizing_columns_keeps_the_pair_sum_and_the_minimum() {
        let mut workspace = empty_workspace(1);
        workspace.column_weights = vec![0.5, 0.5];
        workspace.resize_column(0, 100.0, 1000.0);
        assert!((workspace.column_weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(workspace.column_weights[0] > 0.5);

        workspace.resize_column(0, 10_000.0, 1000.0);
        assert!((workspace.column_weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!((workspace.column_weights[1] - 0.18).abs() < 1e-5);
    }

    #[test]
    fn resizing_rows_keeps_the_pair_sum() {
        let mut workspace = empty_workspace(1);
        workspace.row_weights.insert(7, vec![0.5, 0.5]);
        workspace.resize_row(7, 0, 80.0, 1000.0);
        let weights = workspace.row_weights.get(&7).expect("weights");
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        assert!(weights[0] > 0.5);
    }
}
