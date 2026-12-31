//! What the live chart adds to a frame on top of what a snapshot shows: everything the user can
//! point at.

use super::events::{self, Placed as PlacedEvent};
use super::frame::{FrameData, FrameLayout, Overlays, PaneSlot, Written};
use super::overlays::OverlayFrame;
use super::*;
use crate::clock::now_ms;
use crate::i18n::datetime;
use crate::i18n::tr;
use crate::model::timezone::{self, ChartTimezone, effective_offset_secs};
use crate::ui::calendar::release_popover;
use crate::ui::chart::legend as legend_ui;
use crate::ui::chart::scale_menu;
use crate::ui::chart::session_menu;
use crate::ui::icons::{self, Icon};
use crate::ui::paper::chart_trading::{MarkerMenu, PaperOverlayAction};
use crate::ui::replay::overlay::PickTag;
use crate::ui::{kit, theme};
use degenview_market_core::calendar::civil_from_days;
use eframe::egui::{self, CursorIcon, Pos2, Sense, Vec2};
use std::time::Duration;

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
    pub pane_actions: Vec<(u64, PaneAction)>,
    pub alert_menu: Option<lines::LineMenu>,
    pub alert_moves: Vec<lines::AlertMove>,
    pub alert_toggled: Vec<crate::model::alert::AlertId>,
    pub alert_deleted: Vec<crate::model::alert::AlertId>,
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
    /// Whether a press on an event marker is the marker's this frame.
    pub markers_enabled: bool,
    /// What the indicator legend asked for.
    pub legend: legend_ui::Outcome,
    /// The chart time zone picked from the bottom-row clock picker this frame.
    pub timezone: Option<ChartTimezone>,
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
            self.pick_tag = self.card.handle_start_pick(
                self.ui,
                self.response,
                main_painter,
                layout.plot,
                &pick_time,
                view,
                data.source.market_grid(data.symbol),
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

    fn selected_indicator(&self) -> Option<IndicatorKey> {
        self.card.selected_indicator()
    }

    fn raised(&mut self, stack: &Stack, painter: &egui::Painter, plot: Rect) -> Option<Source> {
        self.raised = match self.card.raising {
            Raising::Off => None,
            Raising::Held => self.card.raised,
            Raising::At(at) if plot.contains(at) => stack.under(painter, at, self.card.raised),
            Raising::At(_) => None,
        };
        self.raised
    }

    fn indicator_click(&self) -> Option<(Pos2, Click)> {
        self.card.indicator_click
    }

    fn clicked_indicator(&mut self, key: IndicatorKey, click: Click) {
        self.indicator_clicked = Some(match (click, key) {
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
            &mut self.controls,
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
        written: Written,
    ) {
        let (plot, scale) = (layout.plot, &view.scale);
        // While a drawing waits for its next point, the lines and their tags only show: a click
        // on one is the drawing's, not a cancel or a delete.
        if self.placing {
            let painter = self.ui.painter().with_clip_rect(plot);
            let text = self.ui.visuals().text_color();
            lines::paint(
                &painter,
                plot,
                scale,
                &self.card.alert_lines,
                self.card.price_format(),
                &self.card.alert_open,
            );
            let below = self.card.below_header(plot);
            let painter = self.ui.painter().with_clip_rect(below);
            self.card.paper.paint_markers(&painter, below, scale, text);
            self.card.live.paint_markers(&painter, below, scale, text);
        } else {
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
        }
        // The foot of the lowest pane, as the DegenView mark's. Event markers never lift it.
        let foot = layout.foot(0.0);
        // What the frame wrote in the plot's corners: the scripts' tables and the DegenView mark,
        // which the navigation group keeps clear of.
        let taken: Vec<Rect> = written
            .tables
            .iter()
            .copied()
            .chain(written.brand_mark)
            .collect();
        if !self.replay.selecting
            && let Some(action) = buttons::navigation(
                self.ui,
                egui::Id::unique(("nav-buttons", self.chart_id)),
                foot,
                &taken,
                &layout.style,
                self.chart_hovered,
                self.card.offers_go_to,
                &mut self.controls,
            )
        {
            self.navigation = Some(action);
        }
        if !self.replay.selecting
            && let Some(action) = buttons::latest(
                self.ui,
                egui::Id::unique(("latest-button", self.chart_id)),
                foot,
                written.tables,
                &layout.style,
                self.card.latest_is_away(),
                self.card.offers_go_to,
                &mut self.controls,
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
                &self.controls,
                markers,
                &self.card.known_events(data.symbol, &releases),
                &release_popover::Known {
                    releases: self.card.known_releases(),
                    now_ms: self.card.now(data),
                    grid: self.card.grid(data.symbol, data.source),
                },
                self.card.latest_news(),
                self.card.today(data),
                self.card.event_pin,
                self.card.appearance.canvas.events,
                degenview_calendar::concern::offered(data.source, data.symbol),
                self.markers_enabled,
            );
        }
        let card = self.card.overlay_card(
            self.ui,
            self.chart_id,
            self.card.below_header(plot),
            view,
            overlays,
            !self.placing,
        );
        self.overlay_action = card.action;
        self.on_overlay_card = card.on_card;
        self.card.readouts_bottom.set(written.readouts_bottom);
        // Under the status line, the legend and the compared markets, which share its corner.
        if let Some(tag) = self.pick_tag.take() {
            let readouts = written.readouts_bottom;
            let top = readouts.max(card.bottom.unwrap_or(readouts));
            let free = plot.with_min_y(top.min(plot.bottom()));
            tag.paint(&self.ui.painter().with_clip_rect(plot), free);
        }
        // The scale menu sits where the axes meet, which a chart with no plot to draw has not got.
        if layout.main_visible
            && self.card.scale_menu
            && let Some(mut cell) = scale_menu::corner(plot, layout.rect)
        {
            if let Some(button) = self.card.session_button(data.symbol, data.source) {
                let width = session_menu::width(self.ui.painter(), &button);
                let left = cell.left() + 2.0;
                if let Some(session) = session_menu::show(
                    self.ui,
                    session_menu::id(self.chart_id),
                    egui::pos2(left + width / 2.0, cell.center().y),
                    &button,
                ) {
                    self.session = Some(session);
                }
                cell.set_left(left + width);
            }
            let state = scale_menu::ScaleButton {
                mode: scale.mode,
                inverted: scale.inverted,
                logarithmic_drawn: scale.logarithmic,
            };
            if let Some(pick) =
                scale_menu::show(self.ui, scale_menu::id(self.chart_id), cell, &state)
            {
                self.scale_pick = Some(pick);
            }
        }
        // Bottom row beneath the time axis: "Go to" button on the left, a real-time clock on
        // the right. Mirrors TradingView's foot bar. The clock ticks once per second while the
        // row is visible and opens the chart time-zone picker when clicked.
        if layout.bottom_row.height() > 0.0 {
            let row = layout.bottom_row;
            let padding = 8.0;
            // Left: enlarged "Go to" button, matching the magnet/tool button size.
            let button_size = Vec2::splat(34.0);
            let button_rect = Rect::from_min_size(
                Pos2::new(row.left() + padding, row.center().y - button_size.y / 2.0),
                button_size,
            );
            let go_to = self
                .ui
                .interact(
                    button_rect,
                    egui::Id::unique(("bottom-row-go-to", self.chart_id)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr!("Go to date"));
            if go_to.hovered() {
                self.ui.painter().rect_filled(
                    button_rect,
                    6.0,
                    theme::with_alpha(theme::ink(40), 1.0),
                );
            }
            icons::paint(
                self.ui.painter(),
                egui::Rect::from_center_size(button_rect.center(), Vec2::splat(18.0)),
                Icon::Calendar,
                theme::text_primary(),
            );
            if go_to.clicked() {
                self.navigation = Some(buttons::NavAction::GoTo);
            }
            // Right: clock in the chart's time zone, showing weekday, date, seconds and zone.
            // Clicking opens the same time-zone picker as Settings ▸ Appearance ▸ Time zone.
            let now = now_ms();
            let offset = effective_offset_secs(now);
            let current_tz = timezone::active_timezone();
            let local_ms = now + offset * 1000;
            let seconds = local_ms.div_euclid(1_000);
            let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
            let rest = seconds.rem_euclid(86_400);
            let hour = rest / 3_600;
            let minute = rest % 3_600 / 60;
            let second = rest % 60;
            // 1970-01-01 was a Thursday; Monday = 0 … Sunday = 6.
            let weekday = (seconds.div_euclid(86_400) + 3) % 7;
            let weekday_name = datetime::weekday_name(weekday as usize);
            let date_text = datetime::date(year, month, day);
            let time_text = format!("{hour:02}:{minute:02}:{second:02}");
            // Only the bracketed UTC offset, without the city name: "(UTC+8)", "(UTC-5:30)".
            let offset_hours = offset / 3_600;
            let offset_minutes = (offset % 3_600).abs() / 60;
            let zone_label = if offset_minutes == 0 {
                if offset_hours >= 0 {
                    format!("(UTC+{offset_hours})")
                } else {
                    format!("(UTC{offset_hours})")
                }
            } else if offset_hours >= 0 {
                format!("(UTC+{offset_hours}:{offset_minutes:02})")
            } else {
                format!("(UTC{offset_hours}:{offset_minutes:02})")
            };
            let clock_text = tr!(
                "{weekday} {date} {time} {zone}",
                weekday = weekday_name,
                date = date_text,
                time = time_text,
                zone = zone_label
            );
            let clock_font = egui::FontId::proportional(layout.style.price_size);
            let clock_galley = self.ui.painter().layout_no_wrap(
                clock_text.clone(),
                clock_font.clone(),
                theme::text_primary(),
            );
            let clock_width = clock_galley.size().x;
            let clock_height = clock_galley.size().y;
            let clock_text_rect = Rect::from_min_max(
                Pos2::new(
                    row.right() - padding - clock_width,
                    row.center().y - clock_height / 2.0,
                ),
                Pos2::new(row.right() - padding, row.center().y + clock_height / 2.0),
            );
            // Background fill extends beyond the text so the hover state is clearly visible.
            let clock_bg_padding = 6.0;
            let clock_bg_rect = Rect::from_min_max(
                Pos2::new(
                    clock_text_rect.left() - clock_bg_padding,
                    clock_text_rect.top() - clock_bg_padding,
                ),
                Pos2::new(
                    clock_text_rect.right() + clock_bg_padding,
                    clock_text_rect.bottom() + clock_bg_padding,
                ),
            );
            let clock_response = self
                .ui
                .interact(
                    clock_bg_rect,
                    egui::Id::unique(("bottom-row-clock", self.chart_id)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tr!("Click to change time zone"));
            if clock_response.hovered() {
                self.ui.painter().rect_filled(
                    clock_bg_rect,
                    6.0,
                    theme::with_alpha(theme::ink(40), 1.0),
                );
            }
            self.ui.painter().text(
                clock_text_rect.left_top(),
                egui::Align2::LEFT_TOP,
                clock_text,
                clock_font,
                theme::text_primary(),
            );
            // Time-zone picker popup: the same list as Settings ▸ Appearance ▸ Time zone.
            // As wide as the longest time-zone label needs, never a guessed width; aligned to
            // the clock's right edge so it never overhangs the card.
            let labels: Vec<String> = ChartTimezone::ALL
                .iter()
                .map(|tz| tz.label().to_owned())
                .collect();
            let selected = ChartTimezone::ALL
                .iter()
                .position(|tz| *tz == current_tz)
                .unwrap_or(0);
            let mut chosen_tz = None;
            kit::fitted_menu(
                self.ui,
                &clock_response,
                egui::RectAlign::BOTTOM_END,
                &labels,
                |ui| {
                    for (index, label) in labels.iter().enumerate() {
                        if kit::menu_item_marked(ui, Icon::Check, label, index == selected) {
                            chosen_tz = Some(ChartTimezone::ALL[index]);
                            ui.close();
                        }
                    }
                },
            );
            if let Some(tz) = chosen_tz {
                self.timezone = Some(tz);
            }
            // Tick once per second so the clock stays live while the row is visible.
            self.ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }
}
