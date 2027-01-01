//! The chart grid: laying the cards out, drawing them, and doing what they asked for.
//!
//! [`ChartWorkspace::render_grid`] runs in three steps. It reads what every card of the frame is
//! told ([`Pass`]), draws the cards ([`market`], [`portfolio`]) while each puts what it asks for in
//! [`requests::CardRequests`], and then applies those in one fixed order. A concern keeps its
//! inputs, its requests and how they are applied in one file: [`drawings`], [`trading`],
//! [`watchlists`], [`picks`], [`navigation`], [`pointer`]. [`arrange`] changes which card is where,
//! [`drag`] drives a card being dragged, [`over_charts`] knows what lies over the charts.

mod arrange;
#[cfg(test)]
mod card_tests;
mod drag;
mod drawings;
mod market;
mod navigation;
mod over_charts;
mod picks;
mod pointer;
mod portfolio;
mod preset;
mod requests;
#[cfg(test)]
mod tests;
mod trading;
mod watchlists;

use super::ChartWorkspace;
use crate::host::paper::PaperHost;
use crate::model::news::NewsFilters;
use crate::ui;
use crate::ui::workspace::grid::{card, drop, splitter};
use degenview_chart_core::grid::{self, ChartColumn};
use drag::CardDrag;
use eframe::egui;
pub(in crate::workspace) use over_charts::OverCharts;
use requests::CardRequests;
use std::sync::Arc;

/// What is read once, before the first card is drawn, so that all cards of a frame agree.
struct Pass {
    /// One reading of the clock, so the countdowns agree.
    now_ms: i64,
    /// Every chart's news marker leaves out the same publishers.
    news_filters: Arc<NewsFilters>,
    lists: watchlists::Lists,
    picks: picks::Picks,
    navigation: navigation::Navigation,
    drawing: drawings::DrawingInputs,
    /// The chart a script's point is being picked on.
    asking_chart: Option<u64>,
    /// A sheet is over the charts. The point prompt floats above whatever it is drawn with: it
    /// steps aside for one.
    sheet_up: bool,
}

/// Where a card goes this frame.
struct Place {
    /// The chart's place in the workspace's list.
    index: usize,
    rect: egui::Rect,
    slot: card::Slot,
    /// The card is in hand, and shown where it would land as well.
    faded: bool,
}

impl ChartWorkspace {
    /// Draws the grid in what is left of `ui`, then does what its cards asked for. `window` is
    /// everything below the tab strip.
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

        let ctx = ui.ctx().clone();
        let area = ui.available_rect_before_wrap();
        let plan = self.plan_grid(&ctx);
        let pass = self.begin_pass();
        let drag = self.read_grid_drag(&ctx, area.width(), &plan);

        let mut requests = CardRequests::default();
        let zones = self.draw_columns(ui, area, &plan, &drag, &pass, &mut requests);
        ui.advance_cursor_after_rect(area);
        self.drive_edges(ui, area, drag.chart.is_none() && !pass.picks.hold_pointer());
        self.end_navigation(&ctx, &requests.navigated);
        let dropped = self.drive_grid_drag(&ctx, &drag, area, zones);
        let portion_took_escape = self.drive_portion_selection(&ctx, area);
        self.show_favorites_bar(&ctx, area, window);

        let escape_taken = requests.drawings.escape_taken || portion_took_escape;
        self.apply_requests(&ctx, requests, dropped, &pass.lists, paper_host);
        if !escape_taken {
            self.answer_escape(&ctx);
        }
    }

    /// What is drawn: the grid, with the sizes of an edge being dragged.
    fn plan_grid(&mut self, ctx: &egui::Context) -> Vec<ChartColumn> {
        // Before the cards are drawn, or a chart takes the Escape that ends the drag.
        splitter::settle(ctx, &mut self.grid_resize);
        let mut plan = self.columns.clone();
        if let Some(held) = &self.grid_resize {
            held.preview().apply(&mut plan);
        }
        plan
    }

    /// Settles who has the pointer and what is still selected, and reads what the cards are told.
    fn begin_pass(&mut self) -> Pass {
        self.tools.give_pointer_to_tool();
        self.give_pointer_to_tool_over_selection();
        let picks = self.read_picks();
        let drawing = self.read_drawing_inputs();
        self.reconcile_setups();
        self.reconcile_selection();
        Pass {
            now_ms: crate::clock::now_ms(),
            news_filters: self
                .store
                .lock()
                .map(|store| store.news_filters())
                .unwrap_or_default(),
            lists: self.read_lists(),
            picks,
            navigation: self.read_navigation(),
            drawing,
            asking_chart: self.script_setups.asking_chart(),
            sheet_up: self.sheet_over_charts(),
        }
    }

    /// Draws every column and the placeholder of a previewed one, and says where they are.
    fn draw_columns(
        &mut self,
        ui: &mut egui::Ui,
        area: egui::Rect,
        plan: &[ChartColumn],
        drag: &CardDrag,
        pass: &Pass,
        requests: &mut CardRequests,
    ) -> drop::Zones {
        let mut zones = drop::Zones::default();
        let spans = column_spans(plan, area.width(), drag.previewed.is_some());
        let columns = spans.len();
        for (number, (from, to)) in spans.into_iter().enumerate() {
            let rect =
                egui::Rect::from_x_y_ranges(area.left() + from..=area.left() + to, area.y_range());
            let Some(column) = plan.get(number) else {
                // The previewed new column: a dashed placeholder where it would be.
                drop::new_column_placeholder(ui, rect);
                zones.new_column = Some(rect);
                continue;
            };
            let mut zone = drop::ColumnZone {
                id: column.id,
                rect,
                cards: Vec::new(),
            };
            let rows = column.chart_ids().len();
            let heights = grid::spans(rect.height(), &column.row_shares());
            for (row, (&chart_id, (top, bottom))) in
                column.chart_ids().iter().zip(heights).enumerate()
            {
                let Some(index) = self.chart_index(chart_id) else {
                    continue;
                };
                let place = Place {
                    index,
                    rect: egui::Rect::from_x_y_ranges(
                        rect.x_range(),
                        rect.top() + top..=rect.top() + bottom,
                    ),
                    slot: card::Slot {
                        columns,
                        column: number,
                        rows,
                        row,
                    },
                    faded: drag.previewed == Some(chart_id),
                };
                zone.cards
                    .push((chart_id, (place.rect.top(), place.rect.bottom())));
                self.draw_card(ui, &place, pass, requests);
            }
            zones.columns.push(zone);
        }
        zones
    }

    /// Draws one card and takes what it asks for.
    fn draw_card(
        &mut self,
        ui: &mut egui::Ui,
        place: &Place,
        pass: &Pass,
        requests: &mut CardRequests,
    ) {
        let chart_id = self.charts[place.index].id;
        let outline = self.card_outline(chart_id);
        // Cards abut, in a column and across them; inside a card the usual spacing returns.
        let spacing = ui.spacing().item_spacing;
        let builder = egui::UiBuilder::new()
            .id_salt(("grid-card", chart_id))
            .max_rect(place.rect)
            .layout(egui::Layout::top_down(egui::Align::Min));
        let action = ui
            .scope_builder(builder, |ui| {
                ui.shrink_clip_rect(place.rect);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                if place.faded {
                    ui.multiply_opacity(0.35);
                }
                card::show(ui, place.slot, outline, |ui| {
                    ui.spacing_mut().item_spacing = spacing;
                    match self.charts[place.index].card {
                        Some(shown) => {
                            self.draw_portfolio_card(ui, place.index, shown, &pass.lists)
                        }
                        None => self.draw_market_chart(ui, place.index, pass, requests),
                    }
                })
            })
            .inner;

        requests.collect(chart_id, &action);
        requests
            .trades
            .collect(&mut self.charts[place.index], &action);
        // Anywhere on the card: its plot, axes, panes and header.
        if ui.input(|input| input.pointer.any_pressed()) && ui.rect_contains_pointer(place.rect) {
            requests.pressed = Some(chart_id);
        }
    }

    /// The colour that marks a card out: every one in a replay, else the focused of several.
    fn card_outline(&self, chart_id: u64) -> Option<egui::Color32> {
        if self.replay.cut_ms().is_some() {
            return Some(ui::theme::REPLAY);
        }
        let marked = self.charts.len() > 1 && self.focused == Some(chart_id);
        marked.then(ui::theme::accent)
    }

    /// The edges between the cards. After the cards, so an edge wins over the plot under it.
    fn drive_edges(&mut self, ui: &mut egui::Ui, area: egui::Rect, enabled: bool) {
        let held = &mut self.grid_resize;
        if let Some(resize) = splitter::show(ui, area, &self.columns, held, enabled) {
            resize.apply(&mut self.columns);
        }
    }
}

/// Where each column of `plan` runs across `width`, and last the new one that is `previewed`.
fn column_spans(plan: &[ChartColumn], width: f32, previewed: bool) -> Vec<(f32, f32)> {
    let mut shares = grid::column_shares(plan);
    if previewed {
        shares.push(grid::average_share(&shares));
        shares = grid::widen_narrow(width, &shares);
    }
    grid::spans(width, &shares)
}
