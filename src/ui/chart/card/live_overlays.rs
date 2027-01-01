//! What the live chart adds to a frame on top of what a snapshot shows: everything the user can
//! point at.

use super::events::{self, Placed as PlacedEvent};
use super::frame::{FrameLayout, Overlays, PaneSlot, Written};
use super::overlays::OverlayFrame;
use super::*;
use crate::ui::calendar::release_popover;
use crate::ui::chart::legend as legend_ui;
use crate::ui::chart::scale_menu;
use crate::ui::chart::session_menu;
use crate::ui::paper::chart_trading::{MarkerMenu, PaperOverlayAction};
use crate::ui::replay::overlay::PickTag;
use crate::ui::{kit, theme};

pub(super) struct LiveOverlays<'a> {
    /// A drawing or a measurement is being placed.
    pub placing: bool,
    pub ui: &'a mut egui::Ui,
    pub response: &'a Response,
    pub card: &'a ChartCard,
    pub replay: &'a mut ReplayChartFrame,
    /// The tag of a pick under the pointer, painted last.
    pub pick_tag: Option<PickTag>,
    pub chart_id: u64,
    pub chart_hovered: bool,
    /// Whether a press on an event marker is the marker's this frame.
    pub markers_enabled: bool,
    pub outcome: Outcome,
}

/// What the live chart was asked for while it was painted, for the card to carry out once the
/// paint is over.
#[derive(Default)]
pub(super) struct Outcome {
    pub pane_actions: Vec<(u64, PaneAction)>,
    pub alerts: lines::Shown,
    pub paper: (Vec<PaperOverlayAction>, Option<MarkerMenu>),
    pub live: Vec<crate::ui::broker::chart_trading::BrokerOverlayAction>,
    pub navigation: Option<buttons::NavAction>,
    pub scale_pick: Option<ScalePick>,
    pub session: Option<SessionMode>,
    pub overlay_action: Option<indicator_action::Action>,
    /// What a click on an indicator asked for: to select it, or to take it off.
    pub indicator_clicked: Option<indicator_action::Action>,
    /// The source lifted to the front under the pointer.
    pub raised: Option<Source>,
    pub on_overlay_card: bool,
    /// Where the navigation and pane buttons drawn this frame stand.
    pub controls: Vec<Rect>,
    pub events: events::PointerOutcome,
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
        if layout.main_visible
            && !taken
            && !self.card.picking_point(drawing.tool, taken)
            && layer.overlay_pane(drawing).is_none()
        {
            layer.overlay(self.ui, projection, drawing);
        }
    }

    fn pane_overlay(
        &mut self,
        layer: &mut DrawingLayer,
        projection: &Projection,
        drawing: &mut DrawingFrame,
    ) {
        let held = self.card.pointer_is_held(true, self.replay.selecting);
        let taken = self.replay.selecting || held;
        if !taken
            && !self.card.picking_point(drawing.tool, taken)
            && layer.overlay_pane(drawing) == projection.pane
        {
            layer.overlay(self.ui, projection, drawing);
        }
    }

    fn after_tables(&mut self, main_painter: &egui::Painter, scene: &Scene) {
        let plot = scene.layout.plot;
        if self.replay.selecting {
            self.pick_tag = self.card.handle_start_pick(
                self.ui,
                self.response,
                scene,
                main_painter,
                self.replay,
            );
        }
        if self.replay.active {
            overlay::paint_active(main_painter, self.card.below_header(plot));
        }
        self.card.paint_zoom(self.ui, main_painter, plot);
    }

    fn pointer(&self) -> Option<Pos2> {
        self.response.hover_pos()
    }

    fn selected_indicator(&self) -> Option<IndicatorKey> {
        self.card.selected_indicator()
    }

    fn raised(&mut self, stack: &Stack, painter: &egui::Painter, plot: Rect) -> Option<Source> {
        self.outcome.raised = match self.card.pointed.raising {
            Raising::Off => None,
            Raising::Held => self.card.pointed.raised,
            Raising::At(at) if plot.contains(at) => {
                stack.under(painter, at, self.card.pointed.raised)
            }
            Raising::At(_) => None,
        };
        self.outcome.raised
    }

    fn indicator_click(&self) -> Option<(Pos2, Click)> {
        self.card.pointed.click
    }

    fn clicked_indicator(&mut self, key: IndicatorKey, click: Click) {
        self.outcome.indicator_clicked = Some(match (click, key) {
            (Click::Select, key) => indicator_action::Action::Select(key),
            (Click::Remove, IndicatorKey::BuiltIn(kind)) => indicator_action::Action::Remove(kind),
            (Click::Remove, IndicatorKey::Script(id)) => indicator_action::Action::RemoveScript(id),
        });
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
        // A click that means something else, a drag begun on the plot, or a drawing that waits for
        // its next point passes the rows by.
        let interactive = !self.replay.selecting
            && !self.placing
            && !self.card.snapshot_select
            && self.card.setup.pick.is_none()
            && !self.response.dragged();
        let live = legend_ui::Live {
            selected: self.card.selected_indicator(),
            open: self.card.legend.configuring,
            interactive,
        };
        self.outcome.legend = legend_ui::show(self.ui, painter, self.chart_id, plan, look, live);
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
            egui::Id::unique(("pane-buttons", self.chart_id, slot.id)),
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
            &mut self.outcome.controls,
        ) {
            self.outcome.pane_actions.push((slot.id, action));
        }
    }

    fn finish(
        &mut self,
        scene: &Scene,
        overlays: &OverlayFrame,
        markers: &[PlacedEvent],
        written: Written,
    ) {
        let (layout, plot) = (scene.layout, scene.layout.plot);
        self.price_lines(plot, &scene.view.scale);
        self.navigation(layout, &written);
        // After the other plot widgets: a marker is the smallest target, so it wins the pointer.
        if !markers.is_empty() {
            self.event_markers(scene, markers);
        }
        let card = self.card.overlay_card(
            self.ui,
            self.chart_id,
            self.card.below_header(plot),
            scene.view,
            overlays,
            !self.placing,
        );
        self.outcome.overlay_action = card.action;
        self.outcome.on_overlay_card = card.on_card;
        self.card.last.readouts_bottom.set(written.readouts_bottom);
        // Under the status line, the legend and the compared markets, which share its corner.
        if let Some(tag) = self.pick_tag.take() {
            let readouts = written.readouts_bottom;
            let top = readouts.max(card.bottom.unwrap_or(readouts));
            let free = plot.with_min_y(top.min(plot.bottom()));
            tag.paint(&self.ui.painter().with_clip_rect(plot), free);
        }
        self.corner_menus(scene);
    }
}

impl LiveOverlays<'_> {
    /// The alerts' lines, and the trading ones: paper's and the broker's.
    fn price_lines(&mut self, plot: Rect, scale: &PriceScale) {
        let card = self.card;
        let below = card.below_header(plot);
        let format = card.price_format();
        // While a drawing waits for its next point, the lines and their tags only show: a click
        // on one is the drawing's, not a cancel or a delete.
        if self.placing {
            let painter = self.ui.painter().with_clip_rect(plot);
            let text = self.ui.visuals().text_color();
            lines::paint(
                &painter,
                plot,
                scale,
                &card.alerts.lines,
                format,
                &card.alerts.open,
            );
            let painter = self.ui.painter().with_clip_rect(below);
            card.paper.paint_markers(&painter, below, scale, text);
            card.live.paint_markers(&painter, below, scale, text);
            return;
        }
        self.outcome.alerts = lines::show(
            self.ui,
            plot,
            scale,
            &card.alerts.lines,
            format,
            card.alerts.market,
            &card.alerts.open,
        );
        self.outcome.paper = card.paper.show_markers(self.ui, below, scale);
        self.outcome.live = card.live.show_markers(self.ui, below, scale);
    }

    /// The buttons at the foot of the lowest pane, as the DegenView mark is. Event markers never
    /// lift them.
    fn navigation(&mut self, layout: &FrameLayout, written: &Written) {
        if self.replay.selecting {
            return;
        }
        let foot = layout.foot(0.0);
        // What the frame wrote in the plot's corners: the scripts' tables and the DegenView mark,
        // which the navigation group keeps clear of.
        let taken: Vec<Rect> = written
            .tables
            .iter()
            .copied()
            .chain(written.brand_mark)
            .collect();
        let go_to = self.card.go_to.offered;
        let pressed = buttons::navigation(
            self.ui,
            egui::Id::unique(("nav-buttons", self.chart_id)),
            foot,
            &taken,
            &layout.style,
            self.chart_hovered,
            go_to,
            &mut self.outcome.controls,
        );
        let latest = buttons::latest(
            self.ui,
            egui::Id::unique(("latest-button", self.chart_id)),
            foot,
            written.tables,
            &layout.style,
            self.card.latest_is_away(),
            go_to,
            &mut self.outcome.controls,
        );
        self.outcome.navigation = latest.or(pressed);
    }

    /// The event markers' hover, menus and popovers.
    fn event_markers(&mut self, scene: &Scene, markers: &[PlacedEvent]) {
        let (card, data) = (self.card, scene.data);
        let releases = card.releases(data);
        self.outcome.events = events::pointer(
            self.ui,
            self.chart_id,
            scene.layout.plot,
            &self.outcome.controls,
            markers,
            &card.known_events(data.symbol, &releases),
            &release_popover::Known {
                releases: card.known_releases(),
                now_ms: card.now(data),
                grid: scene.layout.grid,
            },
            card.latest_news(),
            card.today(data),
            card.events.pin,
            card.appearance.canvas.events,
            degenview_calendar::concern::offered(data.source, data.symbol),
            self.markers_enabled,
        );
    }

    /// The session and scale menus, which sit where the axes meet: a chart with no plot to draw has
    /// not got that.
    fn corner_menus(&mut self, scene: &Scene) {
        let (layout, scale) = (scene.layout, &scene.view.scale);
        if !layout.main_visible || !self.card.corner.shown {
            return;
        }
        let Some(mut cell) = scale_menu::corner(layout.plot, layout.rect) else {
            return;
        };
        let (symbol, source) = scene.market();
        if let Some(button) = self.card.session_button(symbol, source) {
            let width = session_menu::width(self.ui.painter(), &button);
            let left = cell.left() + 2.0;
            self.outcome.session = session_menu::show(
                self.ui,
                session_menu::id(self.chart_id),
                egui::pos2(left + width / 2.0, cell.center().y),
                &button,
            );
            cell.set_left(left + width);
        }
        let state = scale_menu::ScaleButton {
            mode: scale.mode,
            inverted: scale.inverted,
            logarithmic_drawn: scale.logarithmic,
        };
        self.outcome.scale_pick =
            scale_menu::show(self.ui, scale_menu::id(self.chart_id), cell, &state);
    }
}
