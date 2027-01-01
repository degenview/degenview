//! The live chart's frame, around the shared painter in [`super::frame`]: [`ChartCard::body`], and
//! what `body_inner` sets up before the layout and settles after the paint. The pure pieces are
//! plain functions so they can be tested without a UI.

use super::events;
use super::frame::FrameLayout;
use super::*;
use crate::i18n::tr;
use crate::model::MagnetMode;
use crate::model::chart::session_choice;
use crate::model::chart::sync::BarPeriod;
use crate::ui::chart::time_tag;
use crate::ui::kit::{click, loading};
use crate::ui::paper::chart_trading::{MarkerMenu, PaperOverlayAction};
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::cmc::LatestReading;
use degenview_pine::time::bucket::seconds_of;
use std::time::Duration;

/// What one call to [`ChartCard::body`] draws and reports on.
pub(super) struct BodyArgs<'a> {
    pub symbol: &'a str,
    pub candles: &'a [Kline],
    pub error: Option<&'a ProviderError>,
    pub scale_mode: PriceScaleMode,
    pub source: DataSource,
    pub indicators: &'a IndicatorConfig,
    pub crosshair: Option<&'a CrosshairInfo>,
    pub chart_id: u64,
    /// How long the first candles have been awaited, `None` when they are not.
    pub waited: Option<Duration>,
}

/// What the live overlays collected while painting, for the card to apply once the paint is over.
pub(super) struct OverlayResults {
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
    /// The chart time zone picked from the bottom-row clock picker.
    pub timezone: Option<crate::model::timezone::ChartTimezone>,
    pub events: events::PointerOutcome,
}

/// What a script's `syminfo.*` and `chart.is_*` read for this market and chart type.
pub(super) fn symbol_info(
    symbol: &str,
    source: DataSource,
    chart_type: ChartType,
    session: SessionMode,
) -> SymbolInfo {
    let ticker_id = format!("{}:{}", source.watchlist_slug(), symbol);
    SymbolInfo {
        ticker_id: session_choice::encode(&ticker_id, session),
        chart: chart_type.kind(),
        ..SymbolInfo::of_market(source, symbol, session)
    }
}

/// Bars that follow price carry no length of their own: scripts read the candles', which are the
/// chart's timeframe, else (a chart with none set) those of the newest candle. `None` for a chart
/// drawn from the candles themselves, which scripts already see with their own length.
pub(super) fn source_bar_seconds(
    candles: &[Kline],
    timeframe: Option<Timeframe>,
    constructed: bool,
) -> Option<f64> {
    if !constructed {
        return None;
    }
    if let Some(timeframe) = timeframe {
        return Some(seconds_of(timeframe));
    }
    let last = candles.last()?;
    let seconds = (last.close_time - last.open_time + 1) as f64 / 1000.0;
    (seconds > 0.0).then(|| seconds.round())
}

/// Whether the card's body is a CoinMarketCap "Latest" gauge: it writes the reading itself, and
/// draws no series.
pub(super) fn draws_gauge(symbol: &str, source: DataSource) -> bool {
    source == DataSource::CoinMarketCap && degenview_market_core::market::cmc::is_latest(symbol)
}

impl ChartCard {
    /// The gauge of a "Latest" card, in what the header leaves of the plot. Returns its
    /// accessibility description.
    pub(super) fn paint_gauge(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        plot: Rect,
        symbol: &str,
        reading: &LatestReading,
    ) -> String {
        crate::ui::chart::cmc_gauge::paint(ui, painter, self.below_header(plot), symbol, reading)
    }

    /// What stands in for the chart when there is nothing to plot: the error, what is being waited
    /// for, nothing (the market has no candles), or the CMC gauge. `true` when it did, and the
    /// frame ends there.
    pub(super) fn paint_placeholder(
        &self,
        ui: &mut egui::Ui,
        response: &Response,
        painter: &egui::Painter,
        args: &BodyArgs,
        pointer: &mut ChartPointer,
    ) -> bool {
        let rect = response.rect;
        if let Some(error) = args.error
            && args.candles.is_empty()
        {
            // Waiting for the terminal is not a failure: it shows the busy indicator, not an error.
            if matches!(error.kind, degenview_market::error::ErrorKind::Downloading) {
                loading::message_in(
                    ui,
                    self.below_header(rect),
                    &provider_message::message(error),
                    self.canvas_inks()[1],
                );
                return true;
            }
            let retrying = args.waited.is_some();
            let notice = error_state::notice(error);
            pointer.error_action =
                self.paint_error_state(ui, rect, &notice, retrying, args.chart_id);
            pointer.on_control |= ui.rect_contains_pointer(rect);
            return true;
        }
        if args.candles.is_empty() {
            if let Some(gap) = self.replay_gap {
                let note = match gap {
                    ReplayGap::Loading => {
                        tr!("Loading older candles for the replay\u{2026}").to_owned()
                    }
                    ReplayGap::Unavailable => tr!(
                        "No {timeframe} candles this far back",
                        timeframe = self.timeframe.map(Timeframe::label).unwrap_or_default()
                    ),
                };
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    note,
                    FontId::proportional(13.0),
                    self.canvas_inks()[1],
                );
            } else if let Some(waited) = args.waited {
                let left = loading::SHOWN_AFTER.saturating_sub(waited);
                if left.is_zero() {
                    let words = if args.source.reads_terminal(args.symbol)
                        && crate::service::metatrader::bridge().slow()
                    {
                        tr!("MetaTrader 5 is busy downloading history")
                    } else {
                        tr!("Loading market data…")
                    };
                    let ink = self.canvas_inks()[1];
                    loading::message_in(ui, self.below_header(rect), words, ink);
                } else {
                    ui.ctx().request_repaint_after(left);
                }
            }
            return true;
        }
        if draws_gauge(args.symbol, args.source) {
            if let Some(reading) = crate::service::cmc_latest_reading(args.symbol) {
                let description = self.paint_gauge(ui, painter, rect, args.symbol, &reading);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Pane, true, &description)
                });
            }
            return true;
        }
        false
    }

    /// How far the overlay scripts in `outputs` reach for `viewport` over `bars` bars: overlay
    /// scripts may draw past the last bar (a stack to the right of the chart) and above or below
    /// the candles; the line chart draws none of that. The prices are those of the bars on
    /// screen, wherever the chart is scrolled to.
    pub(super) fn extent_of(
        &self,
        viewport: &ChartViewport,
        outputs: &[frame::Placed],
        line: bool,
        (bars, chart_type): (&[Kline], ChartType),
        reserved: Option<usize>,
    ) -> OverlayExtent {
        if line {
            return OverlayExtent::default();
        }
        let scripts = || outputs.iter().map(|(output, _, _)| &**output);
        let horizontal = &viewport.horizontal;
        let margin = usize::from(self.appearance.canvas.margins.sanitized().right);
        let future_bars = script_future_bars(scripts());
        let window = chart::canvas::visible_window_of(
            bars.len(),
            horizontal.visible,
            horizontal.right_offset,
            reserved.unwrap_or(if viewport.margin_folded {
                0
            } else {
                margin.max(future_bars)
            }),
            self.weigh(bars, chart_type).as_deref(),
        );
        overlay_extent(
            scripts(),
            VisibleBars::from_window(window, bars.len()),
            future_bars,
        )
    }

    pub(super) fn refresh_script_extent(
        &mut self,
        outputs: &[frame::Placed],
        line: bool,
        bars: (&[Kline], ChartType),
    ) {
        self.script_extent = self.extent_of(&self.viewport, outputs, line, bars, None);
    }

    /// The panes the layout drew are the card's panes; a maximized one that is gone is dropped.
    pub(super) fn keep_panes_in_step(&mut self, layout: &FrameLayout) {
        self.pane_ids = layout.pane_specs.iter().map(|pane| pane.id).collect();
        if self
            .maximized_pane
            .is_some_and(|id| !self.pane_ids.contains(&id))
        {
            self.maximized_pane = None;
        }
    }

    /// The drawing layer's pointer, then the chart's own navigation, on the layout this frame
    /// painted. Returns the regions the pointer is answered against.
    pub(super) fn handle_frame_input(
        &mut self,
        ui: &mut egui::Ui,
        response: &Response,
        data: &frame::FrameData,
        layout: &FrameLayout,
        drawing: &mut DrawingFrame,
        replay: &mut ReplayChartFrame,
    ) -> (navigation::Regions, Option<View>) {
        let (bars, plot) = (data.bars, layout.plot);
        replay.picked_ms = None;
        replay.picked_range = None;
        let before = self.viewport;
        let mut view = self.live_view(data, layout);
        let regions = navigation::Regions {
            plot,
            main: layout.rect,
            chart: layout.full_rect,
        };
        // A long touch is egui's right-click. Only a press the values tooltip has taken (the
        // layer runs before `handle_hold`, so on the release frame it still has) swallows it: a
        // press on a drawing, off the plot, with the option off or under a cursor that uses the
        // press itself keeps its menu.
        drawing.long_press_values = self.values_hold_claims_drag();
        // The Zoom In tool and Select portion own the pointer while they are on: nothing is drawn
        // or picked.
        // A press on an event marker is the marker's: it neither pans nor picks what lies
        // under it. An armed tool comes first, as it does over everything else on the plot.
        let on_marker = self.marker_has_pointer(ui.ctx())
            && self.markers_take_pointer(drawing.tool, layout.main_visible, replay.selecting);
        let on_plus = self.plus_has_pointer(ui.ctx());
        let held = on_marker
            || on_plus
            || self.legend_takes_pointer(ui.ctx())
            || self.pointer_is_held(layout.main_visible, replay.selecting);
        let zooming = self.zoom_is_live(layout.main_visible, replay.selecting);
        // A script's point being picked takes the clicks: nothing is drawn or selected.
        let picking = self.picking_point(drawing.tool, replay.selecting || held || zooming);
        // A press on a marked script's point is taken before anything else on the plot.
        if let Some(view) = &view {
            let format = self.price_format();
            let clocks = self.clocks(data.chart_type, (data.symbol, data.source));
            let projection = view.projection(plot, bars, data.candles, format, clocks, ui.ctx());
            let allowed = !picking
                && !replay.selecting
                && !held
                && !zooming
                && drawing.tool == crate::model::Tool::Cursor
                && self.cursor.caps().edits_drawings;
            drawing.escape_consumed |= self.handle_markers(
                ui,
                response,
                layout,
                view,
                &projection,
                drawing.magnet,
                allowed,
            );
        }
        let moving = self.marker_claims_drag();
        drawing.escape_consumed |= self.layer.cancel_measure_on_escape(ui, response);
        // A mode that takes the pointer's presses (not a hover over a legend row or a marker)
        // leaves a half-placed measurement no way to be finished.
        if replay.selecting || picking || zooming || self.snapshot_select {
            self.layer.end_unfinished_measure();
        }
        if let Some(view) = &view {
            if replay.selecting || held || picking || moving {
                self.layer.clear_hover();
            } else {
                self.update_drawings(ui, response, data, layout, view, drawing);
            }
        }
        let taken = replay.selecting || held || picking || moving;
        self.watch_indicators(ui, response, drawing, taken);
        drawing.escape_consumed |=
            self.handle_zoom(ui, response, view.as_ref(), &regions, bars.len(), zooming);
        // A range being picked (replay start, Pine Logs) has the drag to itself: no stroke over the
        // bars it selects, and one begun before the pick started is let go.
        let marks_allowed =
            layout.main_visible && !held && !replay.selecting && !picking && !moving;
        if !marks_allowed {
            let now = ui.input(|input| input.time);
            self.demo.end(now);
        }
        if marks_allowed && let Some(view) = &view {
            self.handle_demonstration(
                ui,
                response,
                &view.projection(
                    plot,
                    bars,
                    data.candles,
                    self.price_format(),
                    self.clocks(data.chart_type, (data.symbol, data.source)),
                    ui.ctx(),
                ),
                plot,
            );
        }
        // Not while a drawing tool is armed: its press places anchors and drags out shapes, which
        // the drawing layer (run above, before this) has already begun by the time a hold shows.
        if layout.main_visible && !held && !picking && drawing.tool == crate::model::Tool::Cursor {
            // A press while a measurement is being made sets its second point.
            let blocked = replay.selecting
                || moving
                || self.layer.claims_drag()
                || self.layer.is_measuring()
                || self.demonstration_claims_drag();
            self.handle_hold(ui, response, plot, blocked);
        } else {
            self.hold = Default::default();
        }
        // Drawing's claims on the press decide whether a drag is ours; a drag that is takes the
        // view over from a zoom in motion before anything reads its geometry.
        let drawing_claims = moving
            || on_marker
            || on_plus
            || self.layer.claims_drag()
            || self.demonstration_claims_drag()
            || self.values_hold_claims_drag()
            || self.zoom_claims_drag()
            || self.snapshot_select
            || (replay.selecting && self.pick_kind == overlay::PickKind::LogsRange);
        if response.drag_started_by(egui::PointerButton::Primary) && !drawing_claims {
            let widths = self.weigh(bars, data.chart_type);
            let axis = BarAxis::new(bars.len(), self.framing().reserved, widths.as_deref());
            if self.interrupt_wheel_zoom(axis) {
                view = self.live_view(data, layout);
            }
        }
        let navigation = navigation::Navigation {
            regions,
            panes: scripts::pane_axes(layout),
            shown: view
                .as_ref()
                .map(|view| PriceRange::new(view.scale.minimum, view.scale.maximum)),
            total: bars.len(),
            slot_width: view
                .as_ref()
                .map_or_else(|| self.slot_width(self.framing(), plot), |v| v.slot_width),
            widths: self.weigh(bars, data.chart_type),
            reserved: self.framing().reserved,
            scale_height: view
                .as_ref()
                .map_or_else(|| plot.height(), |view| view.scale.height),
            logarithmic: view.as_ref().is_some_and(|view| view.scale.logarithmic),
            inverted: view.as_ref().is_some_and(|view| view.scale.inverted),
            // Dragging over bars for the logs pane is not a pan.
            drawing_claims,
            picking,
            response,
        };
        drawing.escape_consumed |= self.handle_input(ui, &navigation);
        self.set_marker_cursor(ui.ctx());
        self.handle_axis_double_click(response, &navigation);
        let view = if self.viewport == before {
            view
        } else {
            self.live_view(data, layout)
        };
        (regions, view)
    }

    /// What the pointer is to the indicators this frame: the source it lifts to the front, and
    /// the indicator it clicks. Run once the drawings have had it, which lie over them all.
    fn watch_indicators(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        drawing: &DrawingFrame,
        taken: bool,
    ) {
        let caps = self.cursor.caps();
        let free = (caps.edits_drawings || caps.erases) && !taken;
        // An armed tool places its points over whatever is there, and lifts nothing.
        let cursor = free && drawing.tool == crate::model::Tool::Cursor;
        let (down, modified) =
            ui.input(|input| (input.pointer.primary_down(), input.modifiers.any()));
        self.raising = match response.hover_pos() {
            Some(_) if cursor && down => Raising::Held,
            Some(at) if cursor && !self.layer.is_over_drawing() => Raising::At(at),
            _ => Raising::Off,
        };
        let middle = (free && response.middle_clicked() && !drawing.middle_claimed)
            .then(|| click::position(ui, response, egui::PointerButton::Middle))
            .flatten()
            .map(|at| (at, Click::Remove));
        let primary = (cursor
            && caps.edits_drawings
            && !modified
            && !self.setup.press_spent
            && !self.layer.is_over_drawing()
            && response.clicked())
        .then(|| click::position(ui, response, egui::PointerButton::Primary))
        .flatten()
        .map(|at| (at, Click::Select));
        self.indicator_click = middle.or(primary);
    }

    /// What the overlays asked for while painting.
    pub(super) fn apply_overlay_results(&mut self, results: OverlayResults, bars: BarAxis) {
        let OverlayResults {
            pane_actions,
            alert_menu,
            alert_moves,
            alert_toggled,
            alert_deleted,
            paper,
            live,
            navigation,
            scale_pick,
            session,
            timezone,
            events,
        } = results;
        self.event_pin = events.pinned;
        self.event_hits = events.hits;
        self.financials_requested = events.financials.or(self.financials_requested);
        self.events_settings_requested |= events.settings;
        self.calendar_requested = events.calendar.or(self.calendar_requested);
        self.news_requested = events.news.or(self.news_requested.take());
        if let Some(shown) = events.shown {
            self.appearance_mut().canvas.events = shown;
        }
        for (id, action) in pane_actions {
            self.apply_pane_action(id, action);
        }
        if alert_menu.is_some() {
            self.alert_menu = alert_menu;
        }
        self.alert_moves.extend(alert_moves);
        for id in alert_toggled {
            if !self.alert_open.remove(&id) {
                self.alert_open.insert(id);
            }
        }
        self.alert_deletes.extend(alert_deleted);
        self.live.actions.extend(live);
        self.paper.actions.extend(paper.0);
        self.paper.menu = paper.1.or(self.paper.menu.take());
        if let Some(action) = navigation {
            self.apply_navigation(action, bars);
        }
        if scale_pick.is_some() {
            self.scale_request = scale_pick;
        }
        if session.is_some() {
            self.session_request = session;
        }
        if let Some(tz) = timezone {
            self.timezone_request = Some(tz);
        }
    }
}

/// Where the pointer is on the chart, for the workspace's crosshair and the other charts'. The
/// price plot and the script panes under it share the time axis, so either gives a column; each
/// gives a level on its own scale. The time shared is the period of the bar under the pointer.
/// `period_at` names the time of a slot (see [`ChartCard::shared_period`]): the other charts find the pointer's column by it.
pub(super) fn report_hover(
    pointer: &mut ChartPointer,
    response: &Response,
    layout: &FrameLayout,
    view: &View,
    projection: &Projection,
    period_at: &dyn Fn(f64) -> Option<BarPeriod>,
    magnet: MagnetMode,
) {
    let Some(position) = response.hover_pos() else {
        return;
    };
    let plot = layout.plot;
    let on_plot = plot.contains(position);
    let on_pane = layout
        .pane_rects
        .iter()
        .zip(&layout.pane_specs)
        .zip(&layout.pane_outputs)
        .find(|((pane, _), _)| plot.x_range().contains(position.x) && pane.contains(position));
    if !on_plot && on_pane.is_none() {
        return;
    }
    pointer.hover_x_fraction = Some(((position.x - plot.left()) / plot.width()) as f64);
    let slots = view.geometry(plot, layout.bars.len()).slots();
    // The slot the column stands on, which at an edge of the plot is not always the pointer's.
    let column = slots.middle_under(position.x, (plot.left(), plot.right()));
    pointer.hover_time = period_at(slots.at(column));
    if on_plot {
        let (anchor, snapped) = projection.bar_anchor(position, magnet);
        let price = if snapped {
            anchor.price
        } else {
            view.scale.price(position.y)
        };
        pointer.hover_level = Some(HoverLevel::Price(price));
        pointer.hover_anchor = Some(anchor);
    } else if let Some(((pane, spec), (id, pine))) = on_pane {
        let shown = &layout.bars[view.start..view.end];
        pointer.hover_level = readable_pane_scale(
            pine,
            view.visible,
            shown,
            plot,
            *pane,
            view.slot_width,
            spec.zoom,
        )
        .map(|scale| HoverLevel::Pane {
            id: *id,
            value: scale.price(position.y),
        });
    }
}

impl ChartCard {
    /// Runs the drawing layer on one plot: the pane a gesture began on, else the one the pointer
    /// is over (the price plot, or a script pane that has a scale).
    fn update_drawings(
        &mut self,
        ui: &egui::Ui,
        response: &Response,
        data: &frame::FrameData,
        layout: &FrameLayout,
        view: &View,
        drawing: &mut DrawingFrame,
    ) {
        let panes = scripts::pane_inputs(
            &layout.pane_rects,
            &layout.pane_specs,
            &layout.pane_outputs,
            layout.bars,
            view,
            layout.plot,
        );
        let under = ui.input(|input| input.pointer.latest_pos()).and_then(|at| {
            panes
                .iter()
                .find(|pane| pane.rect.contains(at) && layout.plot.x_range().contains(at.x))
                .map(|pane| pane.id)
        });
        let target = self.layer.engaged_pane().unwrap_or(under);
        let clocks = self.clocks(data.chart_type, (data.symbol, data.source));
        match target {
            None if layout.main_visible => {
                let projection = view.projection(
                    layout.plot,
                    data.bars,
                    data.candles,
                    self.price_format(),
                    clocks,
                    ui.ctx(),
                );
                self.layer.update(ui, response, &projection, drawing);
            }
            Some(id) => {
                let Some(pane) = panes.iter().find(|pane| pane.id == id) else {
                    // The pane went (folded, removed) under a gesture: it ends.
                    self.layer.abandon();
                    return;
                };
                let projection = view.projection_on(
                    Some(id),
                    pane.area,
                    &pane.scale,
                    pane.format,
                    data.bars,
                    data.candles,
                    clocks,
                    ui.ctx(),
                );
                let step = drawing.price_step.replace(pane.step());
                self.layer.update(ui, response, &projection, drawing);
                drawing.price_step = step;
                // The chart's own menu for a plot click reads the price plot's prices. A click no
                // drawing took is the pane's, the indicator's menu.
                drawing.pane_drawing_menu =
                    drawing.is_menu_click(response) && drawing.background_click.is_none();
                drawing.background_click = None;
            }
            None => self.layer.clear_hover(),
        }
    }

    /// Plot body. Reports the pointer (click + hover) back to the workspace.
    #[allow(clippy::too_many_arguments)]
    /// The chart; when a refresh failed but there is data to show, the last result stays up with
    /// a small warning along the bottom. `waited`: how long the first answer for this market and
    /// timeframe has been on its way (`None` for a refresh, which is no wait), which a chart with no
    /// candles says once it has been long.
    pub fn body(
        &mut self,
        ui: &mut egui::Ui,
        symbol: &str,
        candles: &[Kline],
        waited: Option<Duration>,
        error: Option<&ProviderError>,
        scale_mode: PriceScaleMode,
        source: DataSource,
        indicators: &IndicatorConfig,
        crosshair: Option<&CrosshairInfo>,
        chart_id: u64,
        drawing: &mut DrawingFrame,
        replay: &mut ReplayChartFrame,
    ) -> ChartPointer {
        self.sync_baseline = None;
        let args = BodyArgs {
            symbol,
            candles,
            error,
            scale_mode,
            source,
            indicators,
            crosshair,
            chart_id,
            waited,
        };
        self.quoted_decimals = source.quoted_decimals(symbol);
        self.quoted_in_units = source.quoted_in_units(symbol);
        self.money_point_value = source.money_point_value(symbol);
        let pointer = self.body_inner(ui, &args, drawing, replay);
        // A Duplicate asked for from outside is for this draw. One that could not make it (no
        // candles yet, a placeholder, a held pointer) must not make it later out of nowhere.
        self.layer.forget_clone_request();
        self.end_sync_frame((symbol, source), candles);
        if let (Some(error), false, Some(rect)) = (error, candles.is_empty(), pointer.rect) {
            refresh_warning(ui, rect, error, source);
        }
        pointer
    }

    fn body_inner(
        &mut self,
        ui: &mut egui::Ui,
        args: &BodyArgs,
        drawing: &mut DrawingFrame,
        replay: &mut ReplayChartFrame,
    ) -> ChartPointer {
        let BodyArgs {
            symbol,
            candles,
            scale_mode,
            source,
            indicators,
            crosshair,
            chart_id,
            ..
        } = *args;
        // An open scale menu owns the keyboard: Escape closes it and nothing else, and no draft
        // takes the Enter or Delete meant for one of its rows.
        if scale_menu::is_open(ui.ctx(), chart_id) {
            drawing.keys_blocked = true;
            scale_menu::close_on_escape(ui.ctx(), chart_id);
        }
        if session_menu::is_open(ui.ctx(), chart_id) {
            drawing.keys_blocked = true;
            session_menu::close_on_escape(ui.ctx(), chart_id);
        }
        let line = source.is_line_chart();
        let mut pointer = ChartPointer::default();
        let available = ui.available_size();
        let size = Vec2::new(available.x.max(1.0), available.y.max(50.0));
        let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
        let response = crate::ui::accessibility::label_as(
            response,
            egui::Role::Pane,
            tr!(
                "{title} {source} chart",
                title = self.display_title(symbol, source),
                source = source.name_beside(symbol)
            ),
        );
        let rect = response.rect;
        pointer.rect = Some(rect);
        self.body_rect = rect;
        self.axis_width = 0.0;
        self.bar_change = None;
        let style = CanvasStyle::resolve(&self.appearance.canvas);
        let full_rect = rect;
        canvas::paint_background(&painter, rect, style.fill);

        if self.paint_placeholder(ui, &response, &painter, args, &mut pointer) {
            // Nothing is plotted, so no level is left for a click or a key to act at, and no
            // bar built from candles that are gone.
            self.plus = None;
            self.constructed = None;
            return pointer;
        }

        // A script that isn't an overlay (RSI, MACD …) gets a pane under the candles, of the height
        // the user dragged it to or its part of 30% of the chart; the candles keep the rest and the
        // time axis. On a line chart every script draws over the line instead.
        // A price-based chart type draws bars it constructed from the candles, and the scripts
        // and indicators on it read those same bars; every other type draws the candles as they
        // are. Either way `bars` is what the chart is, and `candles` stays the market.
        let chart_type = self.plotted_type(source);
        let constructed = self.constructed_series(candles, chart_type, (symbol, source));
        // Editing a price-based type's construction (box size, reversal) rebuilds its bars, which
        // is a different series for a stored view as much as another type is.
        let drawn = constructed.as_ref().map(|built| built.construction);
        if drawn != self.drawn_series {
            self.drawn_series = drawn;
            self.new_series();
        }
        let bars: &[Kline] = constructed
            .as_ref()
            .map_or(candles, |built| built.klines.as_slice());
        self.unfold_margin();
        self.keep_view_on_its_bars(bars);
        self.begin_sync_frame();
        let series = self.pine_series(symbol, source, self.timeframe, candles);
        let placed = self.pine_outputs(ui.ctx(), series, bars);
        let outputs = frame::split_forced_overlays(placed, line);
        self.feed_table(
            bars,
            chart_type,
            line,
            (symbol, source),
            indicators,
            &outputs,
        );
        self.refresh_script_extent(&outputs, line, (bars, chart_type));
        let held_panes = self.held_pane_scales(&outputs);
        let data = frame::FrameData {
            symbol,
            source,
            line,
            chart_type,
            scale_mode,
            scale_inverted: self.scale_inverted,
            candles,
            bars,
            constructed: constructed.as_deref(),
            outputs: &outputs,
            held_panes: &held_panes,
            indicators,
            scripts: None,
            frozen_declared: None,
            countdown: self.countdown,
            extended: self.shown_extended_quote(),
            delay: self.shown_delay(args.symbol, args.source),
        };
        self.advance_wheel_zoom(ui, &response, bars.len());
        let layout = self.frame_layout(
            &data,
            view::Framing {
                eased: self.live_eased(&data),
                ..self.framing()
            },
            full_rect,
            self.top_inset,
            &painter,
            &style,
        );
        self.keep_panes_in_step(&layout);
        self.handle_pane_dividers(ui, chart_id, &layout, replay.selecting);
        let plot = layout.plot;
        self.axis_width = full_rect.max.x - plot.max.x;
        let pane_rects = &layout.pane_rects;
        let chart_hovered = ui.rect_contains_pointer(full_rect);
        let (regions, view) =
            self.handle_frame_input(ui, &response, &data, &layout, drawing, replay);

        if self.wheel_zoom_moving() {
            ui.ctx().request_repaint();
        }
        let Some(view) = view else {
            self.plus = None;
            return pointer;
        };
        self.near_oldest = view.start <= self.viewport.horizontal.visible * NEAR_OLDEST_SCREENS;
        let drawn = view.geometry(plot, bars.len());
        if std::mem::take(&mut self.pin_prices) {
            self.viewport.vertical.manual = Some(PriceRange::new(drawn.minimum, drawn.maximum));
        }
        self.drawn = Some(drawn);
        #[cfg(test)]
        {
            self.probe = Some(Probe {
                plot,
                main: layout.rect,
                start: view.start,
                lead: view.lead,
                slot_width: view.slot_width,
                reference: view.scale.reference,
                minimum: view.scale.minimum,
                maximum: view.scale.maximum,
            });
        }
        let format = self.price_format();
        let clocks = self.clocks(chart_type, (symbol, source));
        let projection = view.projection(plot, bars, candles, format, clocks, ui.ctx());
        // Putting a half-placed shape down is done on the plot it was begun on.
        let panes = scripts::pane_inputs(
            pane_rects,
            &layout.pane_specs,
            &layout.pane_outputs,
            bars,
            &view,
            plot,
        );
        let engaged = self
            .layer
            .engaged_pane()
            .flatten()
            .and_then(|id| panes.iter().find(|pane| pane.id == id))
            .map(|pane| {
                view.projection_on(
                    Some(pane.id),
                    pane.area,
                    &pane.scale,
                    pane.format,
                    bars,
                    candles,
                    clocks,
                    ui.ctx(),
                )
            });
        pointer.context = self.context_request(
            &response,
            &regions,
            pane_rects,
            (&projection, engaged.as_ref().unwrap_or(&projection)),
            &view.scale,
            drawing,
        );
        let markers_enabled =
            self.markers_take_pointer(drawing.tool, layout.main_visible, replay.selecting);
        let mut layer = std::mem::take(&mut self.layer);
        let placing = layer.is_placing();
        let mut overlays = LiveOverlays {
            placing,
            ui,
            response: &response,
            card: self,
            replay,
            pick_tag: None,
            chart_id,
            chart_hovered,
            pane_actions: Vec::new(),
            alert_menu: None,
            alert_moves: Vec::new(),
            alert_toggled: Vec::new(),
            alert_deleted: Vec::new(),
            paper: (Vec::new(), None),
            live: Vec::new(),
            navigation: None,
            scale_pick: None,
            session: None,
            overlay_action: None,
            indicator_clicked: None,
            raised: None,
            on_overlay_card: false,
            controls: Vec::new(),
            events: Default::default(),
            markers_enabled,
            legend: Default::default(),
            timezone: None,
        };
        self.paint_frame(
            &painter,
            &data,
            &layout,
            &view,
            &mut layer,
            drawing,
            &frame::Decor {
                chart_id,
                replay_active: overlays.replay.active,
                time_lock: true,
                crosshair,
            },
            &mut overlays,
        );
        let LiveOverlays {
            pane_actions,
            alert_menu,
            alert_moves,
            alert_toggled,
            alert_deleted,
            paper,
            live,
            navigation,
            scale_pick,
            session,
            timezone,
            overlay_action,
            indicator_clicked,
            raised,
            on_overlay_card,
            controls,
            events,
            legend,
            ..
        } = overlays;
        self.raised = raised;
        let offered = !self.preview
            && self.cursor.caps().axis_tags
            && drawing.tool == crate::model::Tool::Cursor
            && !self.is_zoom_armed()
            && !self.snapshot_select
            && !replay.selecting
            && !placing
            && self.setup.pick.is_none();
        self.paint_plus_button(
            ui, &painter, &data, &layout, &view, crosshair, chart_id, offered, &style,
        );
        pointer.overlay_action = overlay_action.or(indicator_clicked);
        self.plot_controls = controls;
        pointer.on_control = on_overlay_card || self.control_has_pointer(ui.ctx());
        self.apply_legend(ui.ctx(), legend, &mut pointer);
        self.layer = layer;
        let hovered = self.crosshair_bar(crosshair, chart_id, (symbol, source), plot, &view, bars);
        self.bar_change = self.header_change(&painter, &data, &layout, &view, hovered);
        if layout.main_visible && self.cursor.caps().highlights {
            let now = ui.input(|input| input.time);
            self.paint_demonstration(&painter, plot, &projection, now);
        }
        let widths = self.weigh(bars, data.chart_type);
        let axis = self.bar_axis(bars.len(), widths.as_deref());
        self.apply_overlay_results(
            OverlayResults {
                pane_actions,
                alert_menu,
                alert_moves,
                alert_toggled,
                alert_deleted,
                paper,
                live,
                navigation,
                scale_pick,
                session,
                timezone,
                events,
            },
            axis,
        );
        let taken = replay.selecting
            || self.pointer_is_held(layout.main_visible, replay.selecting)
            || self.zoom_is_live(layout.main_visible, replay.selecting);
        let picking = self.picking_point(drawing.tool, taken);
        if picking {
            self.handle_point_pick(
                ui,
                &response,
                &painter,
                &layout,
                &view,
                &projection,
                drawing.magnet,
                chart_id,
            );
        }
        self.paint_markers(&painter, &layout, &view, &projection);
        // The chart under a control sees no pointer. The plot's response alone does not say so:
        // over a button that takes only clicks it still counts as hovered, for its drags.
        if !pointer.on_control {
            let modifiers = ui.input(|input| input.modifiers);
            // A script's point, asked for or dragged, comes before any drawing.
            let hover_magnet = match response.hover_pos() {
                _ if taken => MagnetMode::Off,
                _ if picking || self.dragging_price_point(&layout) => {
                    drawing.magnet.inverted(modifiers.command)
                }
                Some(at) => self.layer.hover_magnet(drawing, at, modifiers, &projection),
                None => MagnetMode::Off,
            };
            body::report_hover(
                &mut pointer,
                &response,
                &layout,
                &view,
                &projection,
                &|at| self.shared_period((symbol, source), bars, at),
                hover_magnet,
            );
        }

        pointer.clicked = response.clicked() && !self.marker_claims_drag();
        pointer
    }

    /// "Click a candle" mode: marker at the candle under the pointer, click picks it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_start_pick(
        &self,
        ui: &egui::Ui,
        response: &Response,
        painter: &egui::Painter,
        plot: Rect,
        time_of: &dyn Fn(usize) -> i64,
        view: &View,
        grid: Grid,
        replay: &mut ReplayChartFrame,
    ) -> Option<overlay::PickTag> {
        if self.pick_kind == overlay::PickKind::LogsRange {
            return self
                .handle_range_pick(ui, response, painter, plot, time_of, view, grid, replay);
        }
        let position = response.hover_pos().filter(|point| plot.contains(*point))?;
        let slots = view.slots(plot);
        let index = overlay::candle_at(position.x, &slots, view.start, view.end)?;
        let open_time = time_of(index);
        let tag = overlay::paint_selection(
            painter,
            self.below_header(plot),
            slots.centre(index as f64),
            time_tag::text(open_time, self.timeframe, grid, moment_format::active()),
            self.pick_kind,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if response.clicked() {
            replay.picked_ms = Some(open_time);
        }
        Some(tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candle(open_time: i64, close_time: i64) -> Kline {
        Kline {
            open_time,
            close_time,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 1.0,
        }
    }

    #[test]
    fn only_alpaca_is_a_stock() {
        assert_eq!(
            symbol_info(
                "AAPL",
                DataSource::Alpaca,
                ChartType::Candles,
                SessionMode::Regular
            )
            .kind,
            "stock"
        );
        for source in [
            DataSource::Binance,
            DataSource::Coinbase,
            DataSource::Kalshi,
        ] {
            assert_eq!(
                symbol_info("X", source, ChartType::Candles, SessionMode::Regular).kind,
                "crypto",
                "{source:?}"
            );
        }
    }

    #[test]
    fn a_scripts_currency_is_the_charts_markets_own() {
        for (symbol, source, currency) in [
            ("BTC-EUR", DataSource::Bitvavo, "EUR"),
            ("BTCUSDT", DataSource::Binance, "USDT"),
            ("AAPL", DataSource::Alpaca, "USD"),
        ] {
            let info = symbol_info(symbol, source, ChartType::Candles, SessionMode::Regular);
            assert_eq!(info.currency, currency, "{symbol}");
        }
    }

    #[test]
    fn the_ticker_id_is_the_sources_slug_and_the_symbol() {
        let info = symbol_info(
            "BTCUSDT",
            DataSource::Binance,
            ChartType::Candles,
            SessionMode::Regular,
        );
        assert_eq!(info.ticker, "BTCUSDT");
        assert_eq!(info.ticker_id, "BINANCE:BTCUSDT");
        // As TradingView says it: the pair's own quote.
        assert_eq!(info.currency, "USDT");
        assert_eq!(info.base_currency, None);
    }

    #[test]
    fn a_chart_of_the_candles_themselves_has_no_source_bar_length() {
        assert_eq!(
            source_bar_seconds(&[candle(0, 3_599_999)], None, false),
            None
        );
    }

    #[test]
    fn constructed_bars_without_a_timeframe_read_the_length_of_the_last_candle() {
        // An hour: open to close inclusive of the last millisecond.
        assert_eq!(
            source_bar_seconds(&[candle(0, 3_599_999)], None, true),
            Some(3600.0)
        );
        // The last candle decides, and the length is rounded to whole seconds.
        let candles = [candle(0, 59_999), candle(60_000, 60_000 + 899_999)];
        assert_eq!(source_bar_seconds(&candles, None, true), Some(900.0));
        assert_eq!(
            source_bar_seconds(&[candle(0, 1_499)], None, true),
            Some(2.0)
        );
    }

    #[test]
    fn constructed_bars_read_the_charts_timeframe_not_a_candle_cut_short_by_midnight() {
        // A 59 s chart's last candle of the day is 24 s long.
        let candles = [candle(0, 58_999), candle(86_376_000, 86_376_000 + 23_999)];
        let timeframe = Timeframe::new(59, degenview_market_core::TimeUnit::Second).unwrap();
        assert_eq!(
            source_bar_seconds(&candles, Some(timeframe), true),
            Some(59.0)
        );
        assert_eq!(source_bar_seconds(&candles, Some(timeframe), false), None);
    }

    #[test]
    fn no_candles_or_an_empty_span_give_no_source_bar_length() {
        assert_eq!(source_bar_seconds(&[], None, true), None);
        assert_eq!(source_bar_seconds(&[candle(1_000, 500)], None, true), None);
    }

    #[test]
    fn a_stock_chart_hands_scripts_the_session_grid_and_every_other_market_the_utc_one() {
        use degenview_market_core::market::bucket::Grid;
        let grid = |source| symbol_info("X", source, ChartType::Candles, SessionMode::Regular).grid;
        assert_eq!(grid(DataSource::Alpaca), Grid::UsEquities);
        for source in [
            DataSource::Binance,
            DataSource::Coinbase,
            DataSource::Okx,
            DataSource::DexScreener,
        ] {
            assert_eq!(grid(source), Grid::Utc, "{source:?}");
        }
    }
}
