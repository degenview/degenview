//! What the live chart adds to a frame on top of what a snapshot shows: everything the user can
//! point at.

use super::events::{self, Placed as PlacedEvent};
use super::frame::{FrameData, FrameLayout, Overlays, PaneSlot};
use super::overlays::OverlayFrame;
use super::*;
use crate::ui::chart::legend as legend_ui;
use crate::ui::chart::scale_menu;
use crate::ui::paper::chart_trading::{MarkerMenu, PaperOverlayAction};
use crate::ui::{kit, theme};

pub(super) struct LiveOverlays<'a> {
    pub ui: &'a mut egui::Ui,
    pub response: &'a Response,
    pub card: &'a ChartCard,
    pub replay: &'a mut ReplayChartFrame,
    pub chart_id: u64,
    pub chart_hovered: bool,
    pub pane_actions: Vec<(u64, PaneAction)>,
    pub alert_menu: Option<lines::LineMenu>,
    pub alert_moves: Vec<lines::AlertMove>,
    pub alert_toggled: Vec<crate::model::alert::AlertId>,
    pub alert_deleted: Vec<crate::model::alert::AlertId>,
    pub paper: (Vec<PaperOverlayAction>, Option<MarkerMenu>),
    pub live: Vec<crate::ui::broker::chart_trading::BrokerOverlayAction>,
    pub navigation: Option<buttons::NavAction>,
    pub scale_mode: Option<PriceScaleMode>,
    pub overlay_action: Option<indicator_action::Action>,
    pub on_overlay_card: bool,
    pub events: events::PointerOutcome,
    /// Whether a press on an event marker is the marker's this frame.
    pub markers_enabled: bool,
    /// What the indicator legend asked for.
    pub legend: legend_ui::Outcome,
}

/// The widest a script tooltip gets before it wraps (inferred: TradingView does not document it).
const PINE_TOOLTIP_WIDTH: f32 = 320.0;

impl Overlays for LiveOverlays<'_> {
    fn after_drawings(
        &mut self,
        layer: &mut DrawingLayer,
        projection: &Projection,
        drawing: &mut DrawingFrame,
        layout: &FrameLayout,
    ) {
        let held = self
            .card
            .pointer_is_held(layout.main_visible, self.replay.selecting);
        let taken = self.replay.selecting || held;
        if layout.main_visible && !taken && !self.card.picking_point(drawing.tool, taken) {
            layer.overlay(self.ui, projection, drawing);
        }
    }

    fn after_tables(
        &mut self,
        main_painter: &egui::Painter,
        data: &FrameData,
        layout: &FrameLayout,
        view: &View,
    ) {
        if self.replay.selecting {
            let synthetic_bars = data.synthetic();
            let pick_time = |index: usize| {
                synthetic_bars
                    .and_then(|all| all.get(index))
                    .map_or(data.bars[index].open_time, |bar| bar.open_time)
            };
            self.card.handle_start_pick(
                self.ui,
                self.response,
                main_painter,
                layout.plot,
                &pick_time,
                view,
                self.replay,
            );
        }
        if self.replay.active {
            overlay::paint_active(main_painter, self.card.below_header(layout.plot));
        }
        self.card.paint_zoom(self.ui, main_painter, layout.plot);
    }

    fn pointer(&self) -> Option<Pos2> {
        self.response.hover_pos()
    }

    fn pine_tooltip(&mut self, target: &HoverTarget) {
        // The canvas is one response; the tooltip is asked of a copy that covers the label or
        // cell, so egui places it there and keeps its own delay and "only when still" rules.
        let mut over = self.response.clone();
        over.rect = target.rect;
        over.interact_rect = target.rect;
        over.on_hover_ui(|ui| {
            ui.set_max_width(PINE_TOOLTIP_WIDTH);
            ui.label(kit::text(
                target.text.clone(),
                12.0,
                kit::REGULAR,
                theme::text_primary(),
            ));
        });
    }

    fn legend(&mut self, painter: &egui::Painter, plan: &legend_ui::Plan, look: legend_ui::Look) {
        // A click that means something else, or a drag begun on the plot, passes the rows by.
        let interactive = !self.replay.selecting
            && !self.card.snapshot_select
            && self.card.setup.pick.is_none()
            && !self.response.dragged();
        let live = legend_ui::Live {
            selected: self.card.selected_indicator(),
            open: self.card.configuring,
            interactive,
        };
        self.legend = legend_ui::show(self.ui, painter, self.chart_id, plan, look, live);
    }

    fn pane(&mut self, _painter: &egui::Painter, layout: &FrameLayout, slot: &PaneSlot) {
        // A script waiting for its inputs has nothing to act on yet.
        if self.card.pending_script(slot.id).is_some() {
            return;
        }
        let hovered = self.ui.rect_contains_pointer(slot.rect);
        // The panes of waiting scripts come last and there is nothing in them to trade places with.
        let waiting = self
            .card
            .setup
            .pending
            .iter()
            .filter(|p| !p.overlay)
            .count();
        if let Some(action) = buttons::pane(
            self.ui,
            egui::Id::new(("pane-buttons", self.chart_id, slot.id)),
            slot.rect,
            layout.plot.right(),
            slot.legend,
            slot.tables,
            &layout.style,
            buttons::PaneState {
                can_move_up: slot.index > 0,
                can_move_down: slot.index + 1 + waiting < slot.count,
                collapsed: slot.collapsed,
                maximized: slot.maximized,
            },
            hovered,
        ) {
            self.pane_actions.push((slot.id, action));
        }
    }

    fn finish(
        &mut self,
        data: &FrameData,
        layout: &FrameLayout,
        view: &View,
        overlays: &OverlayFrame,
        markers: &[PlacedEvent],
        tables: &[Rect],
    ) {
        let (plot, scale) = (layout.plot, &view.scale);
        // The options the account sold of this market, behind the rest: a band and its levels to
        // read, never targets to point at.
        let bands = self.card.sold_bands(data, view, plot);
        if !bands.is_empty() {
            sold_options::paint(self.ui.painter(), plot, &bands);
        }
        // The account's marks, under the alerts: a line and small arrows to read, never targets to
        // point at.
        if let Some(price) = self.card.cost_basis_line() {
            cost_basis::paint(
                &self.ui.painter().with_clip_rect(plot),
                plot,
                scale,
                price,
                self.card.appearance.price_format(),
            );
        }
        let arrows = self.card.trade_arrows(data, view, plot);
        if !arrows.is_empty() {
            ibkr_trades::paint(
                self.ui.painter(),
                plot,
                &arrows,
                self.card.appearance.price_format(),
            );
        }
        let alerts = lines::show(
            self.ui,
            plot,
            scale,
            &self.card.alert_lines,
            self.card.price_format(),
            self.card.alert_market,
            &self.card.alert_open,
        );
        if alerts.menu.is_some() {
            self.alert_menu = alerts.menu;
        }
        self.alert_moves.extend(alerts.moves);
        self.alert_toggled.extend(alerts.toggled);
        self.alert_deleted.extend(alerts.deleted);
        self.paper = self
            .card
            .paper
            .show_markers(self.ui, self.card.below_header(plot), scale);
        self.live = self
            .card
            .live
            .show_markers(self.ui, self.card.below_header(plot), scale);
        if !self.replay.selecting
            && let Some(action) = buttons::navigation(
                self.ui,
                egui::Id::new(("nav-buttons", self.chart_id)),
                // Above the event markers, so neither covers the other.
                plot.with_max_y(plot.bottom() - events::strip_height(markers)),
                tables,
                &layout.style,
                self.chart_hovered,
            )
        {
            self.navigation = Some(action);
        }
        // After the other plot widgets: a marker is the smallest target, so it wins the pointer.
        if !markers.is_empty() {
            let releases = self.card.releases(data);
            self.events = events::pointer(
                self.ui,
                self.chart_id,
                plot,
                markers,
                &self.card.known_events(data.symbol, &releases),
                self.card.today(data),
                self.card.event_pin,
                self.markers_enabled,
            );
        }
        let card = self.card.overlay_card(
            self.ui,
            self.chart_id,
            self.card.below_header(plot),
            view,
            overlays,
        );
        self.overlay_action = card.action;
        self.on_overlay_card = card.on_card;
        // The scale menu sits where the axes meet, which a chart with no plot to draw has not got.
        if layout.main_visible
            && self.card.scale_menu
            && let Some(cell) = scale_menu::corner(plot, layout.rect)
        {
            let state = scale_menu::ScaleButton {
                mode: scale.mode,
                logarithmic_drawn: scale.logarithmic,
            };
            if let Some(mode) =
                scale_menu::show(self.ui, scale_menu::id(self.chart_id), cell, &state)
            {
                self.scale_mode = Some(mode);
            }
        }
    }
}
