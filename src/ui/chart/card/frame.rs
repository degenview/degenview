//! One frame of the plot, drawn the same way for the live chart and for a snapshot.
//!
//! [`ChartCard::frame_layout`] fixes where everything goes (panes, axis, plot) and
//! [`ChartCard::paint_frame`] paints it, bottom to top. Neither touches input or the card's own
//! state, so a snapshot runs them on a throwaway painter. What only the live chart does (the
//! drawing tools' selection toolbar, pane buttons, interactive alert tags and paper markers, the
//! navigation pill, a replay pick) comes in through [`Overlays`] at the exact points the live
//! chart draws it, so the live layering is unchanged.

use super::events::Placed as PlacedEvent;
use super::indicator_hit::{self, Targets};
use super::overlays::OverlayFrame;
use super::scripts::{DrawnPane, PaneInput, shows_values};
use super::*;
use crate::i18n::tr;
use crate::model::BuiltIn;
use crate::model::chart::canvas::PaneHeights;
use crate::model::labels;
use crate::ui::chart::brand_mark;
use crate::ui::chart::legend as legend_ui;
use crate::ui::pine::chart_render::{hover_targets_in_order, target_at};
use degenview_market_core::market::bucket::Grid;

/// A script's output, how it is ordered against the chart, and the instance it belongs to.
pub(super) type Placed = (Arc<VisualOutput>, VisualOrder, u64);

/// A script with a scale of its own (its pane, or `scale.none`) may send some of its visuals to
/// the main chart (`force_overlay`): they become an output of their own on the price scale, in the
/// script's place.
pub(super) fn split_forced_overlays(placed: Vec<Placed>, line: bool) -> Vec<Placed> {
    placed
        .into_iter()
        .flat_map(|(output, order, id)| {
            if !line && !output.on_price_scale() && output.has_forced_overlay() {
                let (pane, forced) = output.split_forced_overlay();
                vec![(Arc::new(pane), order, id), (Arc::new(forced), order, id)]
            } else {
                vec![(output, order, id)]
            }
        })
        .collect()
}

/// What one frame is drawn from.
pub(super) struct FrameData<'a> {
    pub symbol: &'a str,
    pub source: DataSource,
    pub line: bool,
    pub chart_type: ChartType,
    pub scale_mode: PriceScaleMode,
    /// Whether prices grow downward on the price scale.
    pub scale_inverted: bool,
    /// The market's candles (replay-cut).
    pub candles: &'a [Kline],
    /// What the chart draws: the constructed bars of a price-based type, else the candles.
    pub bars: &'a [Kline],
    pub constructed: Option<&'a ConstructedSeries>,
    pub outputs: &'a [Placed],
    /// What the panes that have no output drew while their scripts had one, by instance id: a
    /// hidden or failed script has none, and its pane's drawings are laid on the scale of this.
    pub held_panes: &'a HashMap<u64, Arc<VisualOutput>>,
    pub indicators: &'a IndicatorConfig,
    /// The scripts the legend names when not the card's own: a picture's, frozen or left out.
    /// A picture has none still being set up.
    pub scripts: Option<&'a [PineInstance]>,
    /// What a frozen picture's scripts declared, by instance id. `None` asks the card.
    pub frozen_declared: Option<&'a HashMap<u64, Arc<ScriptDeclaration>>>,
    /// The time the forming bar has left, resolved once for the frame (a snapshot's is the one
    /// it was taken with). `None` when there is nothing to promise.
    pub countdown: Option<Countdown>,
    /// The extended-hours price (a snapshot's is the one it was taken with).
    pub extended: Option<ExtendedQuote>,
    /// How late the market is published, for the "D" beside its price.
    pub delay: Option<std::time::Duration>,
}

impl FrameData<'_> {
    pub(super) fn synthetic(&self) -> Option<&[SyntheticBar]> {
        self.constructed.map(|built| built.series.bars.as_slice())
    }
}

/// Where a frame's parts go.
pub(super) struct FrameLayout<'a> {
    pub style: CanvasStyle,
    /// The whole card.
    pub full_rect: Rect,
    /// The card above its script panes.
    pub rect: Rect,
    pub plot: Rect,
    /// What the header covers of the plot's top (see `ChartCard::set_top_inset`).
    pub top_inset: f32,
    pub heights: PaneHeights,
    pub pane_specs: Vec<PaneSpec>,
    pub pane_rects: Vec<Rect>,
    pub pane_outputs: Vec<(u64, &'a Arc<VisualOutput>)>,
    pub overlay_outputs: Vec<(&'a Arc<VisualOutput>, VisualOrder, u64)>,
    pub bar_color_outputs: Vec<&'a Arc<VisualOutput>>,
    /// The pane that fills the chart, if it still exists.
    pub maximized: Option<u64>,
    /// Whether the price chart has room to be drawn; if not only its time axis stays.
    pub main_visible: bool,
    /// Where the market cuts its buckets: the date a bar of a day or longer is written as.
    pub grid: Grid,
}

impl FrameLayout<'_> {
    /// Where the chart's foot is: the lowest pane's plot, which the DegenView mark and the
    /// navigation buttons stand in. `above` is what the price chart's foot gives to something else.
    pub(super) fn foot(&self, above: f32) -> Rect {
        match self.mark_pane() {
            Some(index) => {
                Rect::from_x_y_ranges(self.plot.x_range(), self.pane_rects[index].y_range())
            }
            None => self.plot.with_max_y(self.plot.bottom() - above),
        }
    }

    /// The script pane that stands lowest and has room to show its values: the one that carries the
    /// DegenView mark. `None` when the price chart is the lowest pane there is.
    pub(super) fn mark_pane(&self) -> Option<usize> {
        self.pane_rects.iter().rposition(|pane| shows_values(*pane))
    }
}

/// What only some frames show.
pub(super) struct Decor<'a> {
    pub chart_id: u64,
    /// The watermark names the replay.
    pub replay_active: bool,
    pub time_lock: bool,
    pub crosshair: Option<&'a CrosshairInfo>,
}

/// One script pane, as its overlay hook sees it.
pub(super) struct PaneSlot<'a> {
    pub index: usize,
    pub count: usize,
    pub id: u64,
    pub rect: Rect,
    pub collapsed: bool,
    pub maximized: bool,
    /// The corner the pane's legend row takes, which the pane's buttons keep clear of.
    pub legend: Rect,
    /// Where the script's tables stand in the pane.
    pub tables: &'a [Rect],
}

/// Where the frame wrote on the plot, which what is added last keeps clear of.
pub(super) struct Written<'a> {
    /// Where the scripts' tables stand.
    pub tables: &'a [Rect],
    /// Where the DegenView mark stands, in the lowest pane.
    pub brand_mark: Option<Rect>,
    /// How far down the status line and the legend reach.
    pub readouts_bottom: f32,
}

/// What the live chart adds to a frame, in the places it adds it.
pub(super) trait Overlays {
    /// After the drawings: the selection toolbar and the drawing menu.
    fn after_drawings(
        &mut self,
        _layer: &mut DrawingLayer,
        _projection: &Projection,
        _drawing: &mut DrawingFrame,
        _layout: &FrameLayout,
    ) {
    }

    /// After a script pane's drawings: what floats over the drawing the selection, the menu or
    /// the text editor is about, when it is one of this pane's.
    fn pane_overlay(
        &mut self,
        _layer: &mut DrawingLayer,
        _projection: &Projection,
        _drawing: &mut DrawingFrame,
    ) {
    }

    /// After the script tables: a replay pick and the replay badge.
    fn after_tables(&mut self, _main_painter: &egui::Painter, _scene: &Scene) {}

    /// The indicator legend, over the plot and the panes. A picture has it at rest.
    fn legend(&mut self, painter: &egui::Painter, plan: &legend_ui::Plan, look: legend_ui::Look) {
        legend_ui::paint(painter, plan, look);
    }

    /// For each script pane, once its contents and axis edge are painted.
    fn pane(&mut self, _painter: &egui::Painter, _layout: &FrameLayout, _slot: &PaneSlot) {}

    /// Where the pointer is, when script tooltips should be looked for under it; a snapshot has
    /// no pointer, so it measures nothing.
    fn pointer(&self) -> Option<Pos2> {
        None
    }

    /// The selected indicator, painted over the rest.
    fn selected_indicator(&self) -> Option<IndicatorKey> {
        None
    }

    /// Lifts the source under the pointer over the rest: picks it from `stack`, whose order
    /// stands as without it.
    fn raised(&mut self, _stack: &Stack, _painter: &egui::Painter, _plot: Rect) -> Option<Source> {
        None
    }

    /// A click that is for whichever indicator lies under it.
    fn indicator_click(&self) -> Option<(Pos2, Click)> {
        None
    }

    /// That indicator.
    fn clicked_indicator(&mut self, _key: IndicatorKey, _click: Click) {}

    /// The tooltip a script gave the label or table cell under the pointer.
    fn pine_tooltip(&mut self, _target: &HoverTarget) {}

    /// Last, over the whole plot: alert lines, trading markers, the navigation pill.
    fn finish(
        &mut self,
        _scene: &Scene,
        _overlays: &OverlayFrame,
        _events: &[PlacedEvent],
        _written: Written,
    ) {
    }
}

impl ChartCard {
    /// Splits `rect` into the price chart, the script panes under it and the axes.
    pub(super) fn frame_layout<'a>(
        &self,
        data: &FrameData<'a>,
        framing: Framing,
        rect: Rect,
        top_inset: f32,
        painter: &egui::Painter,
        style: &CanvasStyle,
    ) -> FrameLayout<'a> {
        let line = data.line;
        let full_rect = rect;
        // The axis is measured on the view the zoom is going to; the column's width eases.
        let (framing, eased) = (
            Framing {
                eased: None,
                ..framing
            },
            framing.eased,
        );
        // A pane without an output keeps the one it drew last, for the scale its drawings stand on.
        let pane_outputs: Vec<(u64, &Arc<VisualOutput>)> = data
            .outputs
            .iter()
            .filter(|(output, _, _)| !output.overlay && !line)
            .map(|(output, _, id)| (*id, data.held_panes.get(id).unwrap_or(output)))
            .collect();
        let overlay_outputs: Vec<(&Arc<VisualOutput>, VisualOrder, u64)> = data
            .outputs
            .iter()
            .filter(|(output, _, _)| output.overlay || line)
            .map(|(output, order, id)| (output, *order, *id))
            .collect();
        // `barcolor()` colours the main chart's bars from wherever the script runs, in its own
        // pane too; the first script (in the order they were applied) that colours a bar wins.
        let bar_color_outputs: Vec<&Arc<VisualOutput>> = if line {
            Vec::new()
        } else {
            data.outputs.iter().map(|(output, _, _)| output).collect()
        };
        // Asked of the frame's own scripts: a picture's are frozen, and lay their panes out as
        // they did then.
        let scripts = data.scripts.unwrap_or(&self.instances);
        let pane_specs: Vec<PaneSpec> = pane_outputs
            .iter()
            .map(|(id, _)| {
                let pane = scripts
                    .iter()
                    .find(|instance| instance.id == *id)
                    .map(|instance| instance.pane);
                PaneSpec::of(*id, pane.unwrap_or_default())
            })
            .collect();
        let maximized = self
            .panes
            .maximized
            .filter(|id| pane_specs.iter().any(|pane| pane.id == *id));
        let time_axis_height = style.time_axis_height();
        // What stays above a maximized pane: the header, drawn over the card's top, and the time
        // axis under it.
        let heights = chart::canvas::split_panes(
            rect.height(),
            &pane_specs,
            maximized,
            top_inset + time_axis_height,
        );
        let pane_total: f32 = heights.panes.iter().sum();
        let pane_area_top = rect.max.y - pane_total;
        let rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, pane_area_top));
        let mut pane_top = pane_area_top;
        let pane_rects: Vec<Rect> = heights
            .panes
            .iter()
            .map(|height| {
                let pane = Rect::from_min_max(
                    Pos2::new(rect.min.x, pane_top),
                    Pos2::new(rect.max.x, pane_top + height),
                );
                pane_top += height;
                pane
            })
            .collect();
        let plot_bottom = (rect.max.y - time_axis_height).max(rect.min.y);
        // Under a maximized pane the price chart has no height: what is above its time axis is
        // the header's, and takes none of the price chart's input.
        let plot_top = if heights.main_collapsed {
            plot_bottom
        } else {
            rect.min.y
        };
        // The axis is as wide as the widest label it holds. The scale does not depend on the
        // plot's width, so a plot of the final height and any width gives the labels' range.
        let mut layout = FrameLayout {
            style: *style,
            full_rect,
            rect,
            plot: Rect::from_min_max(
                Pos2::new(rect.min.x, plot_top),
                Pos2::new(rect.max.x, plot_bottom),
            ),
            top_inset,
            heights,
            pane_specs,
            pane_rects,
            pane_outputs,
            overlay_outputs,
            bar_color_outputs,
            maximized,
            main_visible: false,
            grid: self.grid(data.symbol, data.source),
        };
        let axis_width = self.measured_axis_width(data, framing, painter, &layout);
        let axis_width = eased.map_or(axis_width, |eased| {
            eased.axis_width(axis_width, rect.width())
        });
        layout.plot.max.x = rect.max.x - axis_width;
        // A pane maximized over the chart, a card too short to plot in, or one narrower than
        // its price axis (the plot is then inside out, and clamping into it panics) leaves the
        // price chart nothing to draw or to take input: only its time axis (under the header,
        // for a maximized pane) stays.
        layout.main_visible = layout.plot.height() >= MIN_PLOT_HEIGHT && layout.plot.width() > 0.0;
        layout
    }

    /// How wide the price axis has to be for what it holds, over the plot `layout` has so far.
    fn measured_axis_width(
        &self,
        data: &FrameData,
        framing: Framing,
        painter: &egui::Painter,
        layout: &FrameLayout,
    ) -> f32 {
        let (bars, style) = (data.bars, &layout.style);
        // By the shape of the label, not its digits, so a price that ticks does not move
        // the plot. A tick label is measured in bold whether or not it is: which ones are
        // changes as the chart pans, and the plot must not.
        let measure_as = |text: &str, bold: bool| {
            let font = price_text::label_font(painter, style.price_font(), bold);
            let text = price_text::widest_digits(painter, text, &font);
            price_text::PriceText::new(painter, &text, font, style.text_color)
                .size()
                .x
        };
        let measure = |text: &str| measure_as(text, false);
        let mut widest = 0.0f32;
        if let Some(view) = self.view_with(
            framing,
            bars,
            (layout.plot, layout.top_inset),
            (data.scale_mode, data.scale_inverted),
            data.chart_type,
        ) {
            let scale = &view.scale;
            let AxisTicks { prices, step, .. } = scale.axis_ticks(style.price_label_gap());
            let format = self.price_format();
            for price in &prices {
                widest = widest.max(measure_as(&scale.tick_label(format, *price, step), true));
            }
            // The tags that stay: the last closes, in the range or off it, written in full
            // wherever they are. What follows the pointer takes the room it needs when it
            // is drawn (`price_text::axis_tag`).
            let tagged = bars.last().into_iter().chain(data.candles.last());
            for price in tagged.map(|bar| bar.close) {
                widest = widest.max(measure(&scale.tag_label(format, price)));
            }
            // And the last values of the lines compared on this scale, which read as a price
            // of their own (Regular, Logarithmic) or as their own change (Percent, Indexed).
            for text in self.overlay_tag_texts(bars, &view, data.chart_type) {
                widest = widest.max(measure(&text));
            }
            for ((pane_rect, spec), (id, pine)) in layout
                .pane_rects
                .iter()
                .zip(&layout.pane_specs)
                .zip(&layout.pane_outputs)
            {
                // A pane without an output writes no axis labels.
                if data.held_panes.contains_key(id) {
                    continue;
                }
                let height = (pane_rect.height() - 16.0).max(0.0);
                for (_, label, _) in pane_labels(
                    pine,
                    view.visible,
                    &bars[view.start..view.end],
                    height,
                    view.slot_width,
                    spec.zoom,
                    style,
                ) {
                    widest = widest.max(measure_as(&label, true));
                }
            }
        }
        // A stock's corner holds the session button beside the scale's.
        let corner = self
            .session_button(data.symbol, data.source)
            .map_or(0.0, |button| {
                session_menu::width(painter, &button) + session_menu::BESIDE
            });
        chart::canvas::axis_width(
            widest,
            style.min_axis_width(PRICE_AXIS_WIDTH).max(corner),
            148.0 * (style.price_size / 10.0).max(1.0),
        )
    }
}

/// What painting a frame changes, and who takes part in it; the rest it only reads.
pub(super) struct FrameState<'a, 'd> {
    pub layer: &'a mut DrawingLayer,
    pub drawing: &'a mut DrawingFrame<'d>,
    pub overlays: &'a mut dyn Overlays,
}

/// A script drawn over the chart.
struct ScriptLayer<'a> {
    layer: PineLayer<'a>,
    /// It lies behind the chart's own bars.
    behind: bool,
    id: u64,
}

impl ScriptLayer<'_> {
    fn source(&self) -> Source {
        Source::Indicator(IndicatorKey::Script(self.id))
    }
}

/// The time labels, and where the vertical grid stands on them in every pane.
struct TimeTicks {
    labels: Vec<TimeLabel>,
    xs: Vec<f32>,
}

/// The built-in indicators of a frame.
struct BuiltIns {
    /// Their settings, with what is hidden left out.
    config: IndicatorConfig,
    /// Over every bar: the legend reads one that may be panned out of view.
    all: Arc<IndicatorSeries>,
    /// Over the bars in view.
    shown: IndicatorSeries,
}

/// The plot's top left corner, where the chart names one bar: the values line and the legend.
struct Corner {
    /// The plot under the header.
    area: Rect,
    values_line: bool,
    /// The bar under the crosshair, or else the last one.
    bar: Option<usize>,
}

impl Corner {
    /// Where the legend starts.
    fn legend_top(&self) -> f32 {
        let line = if self.values_line {
            values_line::LINE_HEIGHT
        } else {
            0.0
        };
        self.area.top() + line
    }
}

/// What the script panes are painted with besides the scene.
struct PaneContext<'a> {
    ticks: &'a TimeTicks,
    pointer: Option<Pos2>,
    click: Option<(Pos2, Click)>,
    legend: &'a legend_ui::Plan,
    look: legend_ui::Look,
}

/// What the script panes leave for the parts painted after them.
#[derive(Default)]
struct PanesDrawn {
    /// Where the DegenView mark stands, if a pane carries it.
    mark: Option<Rect>,
    /// The tooltip of what a script drew under the pointer.
    tooltip: Option<HoverTarget>,
}

impl ChartCard {
    /// Paints the frame, bottom to top: grid, series, indicators, scripts, drawings, axes and
    /// panes. The stages are in the order they are painted in, which is what lies over what.
    pub(super) fn paint_frame(&self, scene: &Scene, decor: &Decor, state: &mut FrameState) {
        let (painter, data, layout, view) = (scene.painter, scene.data, scene.layout, scene.view);
        let (style, plot) = (&layout.style, layout.plot);
        let main_painter = scene.main_painter();
        // A bar the pan cuts at the plot's edge, or a price panned off the plot, stops there: it
        // must not run over the axes.
        let clipped = main_painter.with_clip_rect(plot);

        // The scripts' painters read the scene through these, so they live as long as the frame.
        let own_scales = self.own_scales(scene);
        let y_fors: Vec<_> = own_scales
            .iter()
            .map(|own| {
                let scale = own.as_ref().unwrap_or(&view.scale);
                move |price: f64| scale.y(price)
            })
            .collect();
        let price_y = |price: f64| view.scale.y(price);
        let x_for_index = |index: i64| scene.x_at(index);
        let width_for_index = |index: i64| scene.width_at(index);
        let margins = self.margin_lines(&view.scale);
        let scripts: Vec<ScriptLayer> = layout
            .overlay_outputs
            .iter()
            .zip(&y_fors)
            .map(|((pine, order, id), y_for)| ScriptLayer {
                layer: PineLayer {
                    pine,
                    candles: scene.shown,
                    tail: scene.tail(),
                    in_pane: false,
                    plot,
                    margins,
                    slot_width: view.slot_width,
                    x_for_index: &x_for_index,
                    width_for: &width_for_index,
                    y_for,
                    price_y: &price_y,
                    inverted: view.scale.inverted,
                },
                behind: order.behind(pine.behind_chart),
                id: *id,
            })
            .collect();

        let ticks = self.time_ticks(scene);
        self.paint_ground(scene, decor, &main_painter, &ticks);
        for script in &scripts {
            script.layer.draw_background(&clipped);
        }
        let compared = self.overlay_frame(
            data.bars,
            view.start,
            view.end,
            data.chart_type,
            chart::price_scale::reference_from(scene.shown[0].close),
        );
        let built_ins = self.built_ins(scene);
        let mut stack = self.source_stack(scene, &scripts, &compared, &built_ins);
        if let Some(selected) = state.overlays.selected_indicator() {
            stack.raise(Source::Indicator(selected));
        }
        if layout.main_visible
            && let Some(raised) = state.overlays.raised(&stack, &clipped, plot)
        {
            stack.raise(raised);
        }
        let event_markers = if layout.main_visible {
            self.event_markers(data, view, plot)
        } else {
            Vec::new()
        };
        self.paint_release_breaks(&clipped, &event_markers, plot);
        stack.paint(&clipped);
        // A strategy's trades stay in front, wherever its plots are.
        for script in &scripts {
            script.layer.draw_trades_in_front(&clipped);
        }
        let click = state.overlays.indicator_click();
        if let Some((at, click)) = click.filter(|(at, _)| layout.main_visible && plot.contains(*at))
            && let Some(key) = indicator_at(at, &clipped, &scripts, &stack)
        {
            state.overlays.clicked_indicator(key, click);
        }

        let corner = self.corner(scene, decor);
        let mut projection = scene.projection();
        // The header covers the plot's top and the values line stands under it, both painted
        // over the drawings.
        if corner.values_line {
            projection.header_bottom += values_line::LINE_HEIGHT;
        }
        let mark = self.paint_drawings(
            scene,
            state,
            &projection,
            &event_markers,
            &main_painter,
            &clipped,
        );
        let tables: Vec<Rect> = scripts
            .iter()
            .flat_map(|script| script.layer.draw_tables(&clipped))
            .collect();
        state.overlays.after_tables(&main_painter, scene);
        // Script tooltips: only looked for while the pointer is over the plot.
        let pointer = state.overlays.pointer();
        let tooltip = pointer
            .filter(|pointer| plot.contains(*pointer))
            .and_then(|pointer| tooltip_at(pointer, &main_painter, &scripts, &stack));

        self.paint_price_tags(scene, &main_painter, &clipped, &compared);
        let x_for = |index: usize| scene.x(index);
        self.draw_time_axis(
            painter,
            layout.rect,
            &ticks.labels,
            &x_for,
            plot.right(),
            style,
        );
        // The tags of the lines at a price or a time sit on the axes, which the drawings'
        // clipped painter cannot reach.
        if layout.main_visible {
            let time_text = |time_ms| self.time_text(time_ms, layout.grid);
            state.layer.paint_tags(
                &main_painter,
                layout.rect,
                plot,
                &projection,
                style,
                &time_text,
            );
        }
        let legend = self.legend_plan(
            data,
            layout,
            corner.bar,
            &built_ins.all,
            corner.legend_top(),
        );
        let look = self.legend_look(data, style);
        let panes = self.paint_panes(
            scene,
            state,
            &PaneContext {
                ticks: &ticks,
                pointer,
                click,
                legend: &legend,
                look,
            },
        );
        state.drawing.pane = None;
        state.layer.end_paint(state.drawing);
        if let Some(target) = &tooltip.or(panes.tooltip) {
            state.overlays.pine_tooltip(target);
        }

        if decor.time_lock {
            self.draw_time_lock(scene, &projection);
            self.draw_logs_range(scene, &projection);
            self.draw_bar_marker(scene, &projection);
        }
        let info = crosshair_bars(scene, &scripts, &compared, &built_ins);
        let hovered = decor.crosshair.and_then(|crosshair| {
            let index = self.draw_crosshair(scene, crosshair, decor.chart_id, &info)?;
            Some((crosshair, index))
        });
        let readouts_bottom = self.paint_readouts(
            scene,
            &main_painter,
            state.overlays,
            &info,
            &corner,
            (legend, look),
        );
        if let Some((crosshair, index)) = hovered {
            overlay_card::remember(painter.ctx(), decor.chart_id, index, readouts_bottom);
            if self.shows_values_tooltip()
                && crosshair.owner_id == decor.chart_id
                && !crosshair.frozen
            {
                let previous = match index.checked_sub(1) {
                    Some(before) => Some(scene.shown[before].close),
                    None => info.previous_close,
                };
                self.draw_values_tooltip(
                    painter,
                    plot,
                    &info,
                    (index, &scene.shown[index], previous),
                    self.has_volume(data.source),
                );
            }
        }
        if let Some(crosshair) = decor.crosshair {
            self.paint_dot(painter, scene.areas(), decor.chart_id, crosshair);
        }

        if layout.main_visible {
            state.overlays.finish(
                scene,
                &compared,
                &event_markers,
                Written {
                    tables: &tables,
                    // The plot's, or the lowest pane's.
                    brand_mark: mark.or(panes.mark),
                    readouts_bottom,
                },
            );
        }
    }

    /// An overlay on `scale.none` maps its values on a hidden scale of its own; every other
    /// overlay reads the price scale.
    fn own_scales(&self, scene: &Scene) -> Vec<Option<PriceScale>> {
        let view = scene.view;
        let margins = self.appearance.canvas.margins;
        let of = |pine: &VisualOutput| {
            own_scale(pine, view.visible, margins, &view.scale, view.slot_width)
        };
        scene
            .layout
            .overlay_outputs
            .iter()
            .map(|(pine, _, _)| pine.scale_none.then(|| of(pine)))
            .collect()
    }

    /// Where the price scale's top and bottom margins end.
    fn margin_lines(&self, scale: &PriceScale) -> egui::Rangef {
        let margins = self.appearance.canvas.margins.sanitized();
        let of_scale = |percent: u8| scale.height * f32::from(percent) / 100.0;
        egui::Rangef::new(
            scale.top + of_scale(margins.top),
            scale.top + scale.height - of_scale(margins.bottom),
        )
    }

    fn time_ticks(&self, scene: &Scene) -> TimeTicks {
        let labels = self.time_labels(scene);
        let xs = labels.iter().map(|label| scene.x(label.index)).collect();
        TimeTicks { labels, xs }
    }

    /// What lies under everything: the session tints, the grid, the scales' lines and the
    /// watermark.
    fn paint_ground(
        &self,
        scene: &Scene,
        decor: &Decor,
        main_painter: &egui::Painter,
        ticks: &TimeTicks,
    ) {
        let (painter, data, layout) = (scene.painter, scene.data, scene.layout);
        let (style, plot, rect) = (&layout.style, layout.plot, layout.rect);
        let areas: Vec<Rect> = scene.areas().collect();
        let column = |index: usize| {
            let half = scene.width(index) / 2.0;
            (scene.x(index) - half, scene.x(index) + half)
        };
        self.paint_session_shade(painter, &areas, scene.shown, &column);
        self.draw_grid(
            main_painter,
            plot,
            rect,
            &scene.view.scale,
            style,
            &ticks.xs,
        );
        canvas::paint_scale_lines(
            painter,
            plot,
            rect.right(),
            layout.full_rect.bottom(),
            style.scale_line,
        );
        let watermark = self.appearance.canvas.watermark.mode;
        if !watermark.shows(decor.replay_active) {
            return;
        }
        let title = self.display_title(data.symbol, data.source);
        let mut subtitle = match self.timeframe {
            Some(timeframe) => tr!(
                "{timeframe} · {source}",
                timeframe = timeframe.label(),
                source = labels::chart_feed(data.source, data.symbol, timeframe, self.session)
            ),
            None => data.source.name_beside(data.symbol).to_owned(),
        };
        if decor.replay_active {
            subtitle = tr!("{subtitle} · Replay", subtitle = subtitle);
        }
        canvas::paint_watermark(main_painter, plot, &title, &subtitle, style.watermark);
    }

    fn built_ins(&self, scene: &Scene) -> BuiltIns {
        let config = scene.data.indicators.drawn();
        let all = self
            .indicator_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .series(scene.data.bars, &config);
        let start = scene.view.start;
        BuiltIns {
            shown: all.window(start, start + scene.shown.len()),
            config,
            all,
        }
    }

    /// What of the price chart is painted over what (`source_order` says why), to be painted once
    /// the selected source and the one under the pointer have been raised.
    fn source_stack<'a>(
        &'a self,
        scene: &'a Scene,
        scripts: &'a [ScriptLayer<'a>],
        compared: &'a OverlayFrame,
        built_ins: &'a BuiltIns,
    ) -> Stack<'a> {
        let (line, plot, scale) = (scene.data.line, scene.layout.plot, &scene.view.scale);
        let (config, series) = (&built_ins.config, &built_ins.shown);
        let backdrop = scene.backdrop();
        let colors_at = move |y: f32| {
            self.bar_colors(
                scene.data.chart_type,
                backdrop.at(y),
                scene.layout.style.text_color,
            )
        };
        let built_in = |kind| Source::Indicator(IndicatorKey::BuiltIn(kind));
        let push_script = |stack: &mut Stack<'a>, script: &'a ScriptLayer<'a>| {
            stack.push_partly_hit(
                script.source(),
                Targets::LINES_AND_MESHES,
                move |painter| script.layer.draw_behind(painter),
                move |painter| script.layer.draw_targets(painter),
            );
        };

        let mut stack = Stack::default();
        if !line && config.show_volume {
            stack.push(built_in(BuiltIn::Volume), Targets::LINES, move |painter| {
                self.draw_volume(
                    painter,
                    plot,
                    &|index| scene.x(index),
                    &|index| scene.width(index),
                    VolumeBars::new(
                        scene.shown,
                        scene.previous_close(),
                        colors_at(plot.bottom()),
                        config,
                    ),
                );
            });
        }
        for script in scripts.iter().rev().filter(|script| script.behind) {
            push_script(&mut stack, script);
        }
        if config.show_ema {
            stack.push(built_in(BuiltIn::Ema), Targets::LINES, move |painter| {
                self.draw_ema(painter, &|index| scene.x(index), scale, &series.ema);
            });
        }
        if let Some(bands) = &series.bollinger {
            stack.push(
                built_in(BuiltIn::Bollinger),
                Targets::LINES,
                move |painter| {
                    self.draw_bollinger(painter, &|index| scene.x(index), scale, bands);
                },
            );
        }
        if !series.trend_flips.is_empty() {
            stack.push(
                built_in(BuiltIn::TrendFlips),
                Targets::LINES,
                move |painter| {
                    self.draw_trend_flips(
                        painter,
                        plot,
                        &|index| scene.x(index),
                        scale,
                        scene.shown,
                        &series.trend_flips,
                        colors_at(plot.center().y),
                    );
                },
            );
        }
        self.overlay_layers(&mut stack, compared, scene);
        stack.push(Source::Series, Targets::SERIES, move |painter| {
            self.paint_series(scene, painter, colors_at(plot.center().y));
        });
        for script in scripts.iter().filter(|script| !script.behind) {
            push_script(&mut stack, script);
        }
        stack
    }

    /// The chart's own candles or lines. `colors` are those of a line on the plot's middle.
    fn paint_series(&self, scene: &Scene, painter: &egui::Painter, colors: BarColors) {
        let (data, layout, view) = (scene.data, scene.layout, scene.view);
        let x_for = |index: usize| scene.x(index);
        if data.line && self.series.is_empty() {
            self.draw_line(painter, scene.shown, &x_for, &view.scale, colors);
            return;
        }
        if data.line {
            self.draw_series(painter, layout.plot, scene.shown, &x_for, &view.scale);
            return;
        }
        let recolour = |index: usize| scene.recolour(index);
        let bar_color: Option<&dyn Fn(usize) -> Option<Color32>> =
            (!layout.bar_color_outputs.is_empty()).then_some(&recolour);
        series::paint(&SeriesFrame {
            painter,
            plot: layout.plot,
            bars: scene.shown,
            synthetic: scene.shown_synthetic(),
            box_size: data.constructed.and_then(|built| built.series.size),
            previous_close: scene.previous_close(),
            slot_width: view.slot_width,
            width_for: &|index| scene.width(index),
            x_for: &x_for,
            scale: &view.scale,
            palette: theme::candle_palette(&self.appearance),
            style: &self.appearance.style,
            chart_type: data.chart_type,
            recolor: bar_color,
            price_format: self.price_format(),
        });
    }

    /// The drawings on the price plot and the event markers at its foot, with what floats over
    /// both. Returns where the DegenView mark stands, if the plot carries it.
    fn paint_drawings(
        &self,
        scene: &Scene,
        state: &mut FrameState,
        projection: &Projection,
        event_markers: &[PlacedEvent],
        main_painter: &egui::Painter,
        clipped: &egui::Painter,
    ) -> Option<Rect> {
        let layout = scene.layout;
        let (style, rect) = (&layout.style, layout.rect);
        let FrameState {
            layer,
            drawing,
            overlays,
        } = state;
        layer.begin_paint();
        drawing.pane = None;
        let surface = theme::chart_surface();
        drawing.backdrop = canvas::Backdrop::new(style.fill, surface, rect.y_range());
        // A plot with no room can be inside out, which the drawings' geometry is not made for.
        if layout.main_visible {
            layer.paint_pane(clipped, projection, drawing, Pass::All);
            // Before the last price's and the lines' tags, which stand on it.
            layer.paint_axis_bands(main_painter, rect, layout.plot, projection, style);
            self.paint_event_markers(clipped, event_markers, style.fill.foot());
        }
        // The mark and the navigation group float over everything else on the plot's foot: the
        // event markers stand under them and never lift them.
        let mark = match layout.mark_pane() {
            None => brand_mark::paint(clipped, layout.foot(0.0), style),
            Some(_) => None,
        };
        overlays.after_drawings(layer, projection, drawing, layout);
        mark
    }

    /// The prices the chart marks across the plot and on its axis: the highest and lowest in view,
    /// a constructed chart's own last close, the last price, the extended-hours one and the
    /// compared markets'.
    fn paint_price_tags(
        &self,
        scene: &Scene,
        main_painter: &egui::Painter,
        clipped: &egui::Painter,
        compared: &OverlayFrame,
    ) {
        let (data, layout, scale) = (scene.data, scene.layout, &scene.view.scale);
        let (style, plot, rect) = (&layout.style, layout.plot, layout.rect);
        // Under the last price's own line, which stands over them where they meet.
        let mut price_tags = self.draw_high_low(main_painter, plot, scale, scene.shown, style);
        if data.constructed.is_some()
            && let Some(bar) = data.bars.last()
        {
            price_tags.extend(self.draw_constructed_last(main_painter, plot, scale, bar, style));
        }
        let last_price_tag = self.draw_last_price(
            main_painter,
            plot,
            rect,
            scene.backdrop(),
            scale,
            data.candles,
            data.countdown.filter(|_| style.bar_countdown),
            style,
            data.chart_type,
        );
        price_tags.extend(self.draw_extended_line(main_painter, plot, scale, data.extended));
        // The band of a late market's price, which its "D" stands beside.
        let delayed_tag = last_price_tag.filter(|_| data.delay.is_some());
        if let (Some(tag), Some(last)) = (delayed_tag, data.candles.last()) {
            Self::paint_delay_chip(main_painter, tag, scale.y(last.close), style);
        }
        self.paint_overlay_tags(
            main_painter,
            clipped,
            plot,
            rect,
            compared,
            scene.view,
            style,
            last_price_tag,
            price_tags,
            delayed_tag,
        );
    }

    fn corner(&self, scene: &Scene, decor: &Decor) -> Corner {
        let (bars, layout) = (scene.data.bars, scene.layout);
        let plot = layout.plot;
        Corner {
            // The header covers the plot's top, so the status line and the legend start under it.
            area: Rect::from_min_max(
                Pos2::new(
                    plot.left(),
                    (plot.top() + layout.top_inset).min(plot.bottom()),
                ),
                plot.max,
            ),
            values_line: layout.style.ohlc_readout && layout.main_visible && !bars.is_empty(),
            bar: decor
                .crosshair
                .filter(|_| self.cursor.caps().readout)
                .and_then(|crosshair| self.crosshair_bar(scene, crosshair, decor.chart_id))
                .or_else(|| bars.len().checked_sub(1)),
        }
    }

    /// The script panes under the price chart, top to bottom.
    fn paint_panes(
        &self,
        scene: &Scene,
        state: &mut FrameState,
        context: &PaneContext,
    ) -> PanesDrawn {
        let (painter, layout) = (scene.painter, scene.layout);
        let style = &layout.style;
        let mut all = PanesDrawn::default();
        for (index, (pane_rect, (id, _))) in layout
            .pane_rects
            .iter()
            .zip(&layout.pane_outputs)
            .enumerate()
        {
            if index > 0 || !layout.heights.main_collapsed || pane_rect.top() > layout.rect.bottom()
            {
                // The line between this pane and what lies above it.
                if let Some(separator) = style.separator {
                    canvas::horizontal(
                        painter,
                        (pane_rect.left(), pane_rect.right()),
                        pane_rect.top(),
                        separator,
                    );
                }
            }
            let drawn = self.paint_pane_contents(scene, state, context, index);
            all.tooltip = all.tooltip.or(drawn.tooltip);
            if layout.mark_pane() == Some(index) {
                all.mark = brand_mark::paint(painter, layout.foot(0.0), style);
            }
            // The price axis' edge runs on through the pane.
            canvas::vertical(
                painter,
                layout.plot.right(),
                (pane_rect.top(), pane_rect.bottom()),
                canvas::solid(style.scale_line),
            );
            if *id != PREVIEW_INSTANCE {
                let legend = context
                    .legend
                    .stacks
                    .iter()
                    .find(|stack| stack.pane == Some(*id))
                    .map_or(Rect::NOTHING, |stack| {
                        legend_ui::row_reach(painter, stack, context.look)
                    });
                state.overlays.pane(
                    painter,
                    layout,
                    &PaneSlot {
                        index,
                        count: layout.pane_rects.len(),
                        id: *id,
                        rect: *pane_rect,
                        collapsed: layout.pane_specs[index].collapsed,
                        maximized: layout.maximized == Some(*id),
                        legend,
                        tables: &drawn.tables,
                    },
                );
            }
        }
        all
    }

    /// What one script pane shows: the script and the user's drawings on it, or the drawings
    /// alone. A strip (folded, or squeezed beside a maximized pane) has no room for a chart.
    fn paint_pane_contents(
        &self,
        scene: &Scene,
        state: &mut FrameState,
        context: &PaneContext,
        index: usize,
    ) -> DrawnPane {
        let (data, layout) = (scene.data, scene.layout);
        let (id, _) = layout.pane_outputs[index];
        if !shows_values(layout.pane_rects[index]) {
            return DrawnPane::default();
        }
        // Asked of the frame's own scripts: a picture's are frozen, whatever the live ones have
        // done since, and it has none waiting.
        let hidden = data
            .scripts
            .unwrap_or(&self.instances)
            .iter()
            .any(|script| script.id == id && !script.visible);
        // A script that still waits for its inputs has drawn nothing: not even a scale.
        let waiting = data.scripts.is_none() && self.pending_script(id).is_some();
        // Shown but with no output (it failed, or has not answered since it was edited): the
        // pane stands on the scale it last had.
        let held = data.held_panes.contains_key(&id);
        // The pane's drawings, which a script shown or not keeps: they are the user's.
        if hidden || waiting || held {
            if id != PREVIEW_INSTANCE
                && let Some(pane) = scene.readable_pane(index)
            {
                self.paint_pane_drawings(scene, state, Pass::Under, &pane);
                self.paint_pane_drawings(scene, state, Pass::Over, &pane);
            }
            return DrawnPane::default();
        }
        let drawn = draw_script_pane(
            scene,
            index,
            &context.ticks.xs,
            context.pointer,
            context.click.map(|(at, _)| at),
            &mut |pass, pane| self.paint_pane_drawings(scene, state, pass, pane),
        );
        if let Some((_, click)) = context
            .click
            .filter(|_| drawn.clicked && !state.layer.is_over_drawing() && id != PREVIEW_INSTANCE)
        {
            state
                .overlays
                .clicked_indicator(IndicatorKey::Script(id), click);
        }
        drawn
    }

    fn paint_pane_drawings(
        &self,
        scene: &Scene,
        state: &mut FrameState,
        pass: Pass,
        pane: &PaneInput,
    ) {
        let (painter, layout) = (scene.painter, scene.layout);
        let (style, plot, rect) = (&layout.style, layout.plot, layout.rect);
        let projection = scene.pane_projection(pane);
        state.drawing.pane = Some(pane.id);
        state
            .layer
            .paint_pane(painter, &projection, state.drawing, pass);
        if pass == Pass::Over {
            let time_text = |time_ms| self.time_text(time_ms, layout.grid);
            state
                .layer
                .paint_axis_bands(painter, rect, plot, &projection, style);
            state
                .layer
                .paint_tags(painter, rect, plot, &projection, style, &time_text);
            state
                .overlays
                .pane_overlay(state.layer, &projection, state.drawing);
        }
    }

    /// The values line and the legend, which name one bar in the plot's corner. Returns how far
    /// down they reach.
    fn paint_readouts(
        &self,
        scene: &Scene,
        main_painter: &egui::Painter,
        overlays: &mut dyn Overlays,
        info: &CrosshairBars,
        corner: &Corner,
        (mut legend, look): (legend_ui::Plan, legend_ui::Look),
    ) -> f32 {
        let (data, bars) = (scene.data, scene.data.bars);
        // The line says the volume only while no legend row does.
        let volume_listed = !legend.collapsed
            && legend.stacks.iter().any(|stack| {
                stack.rows.iter().any(|row| {
                    row.key == IndicatorKey::BuiltIn(BuiltIn::Volume) && !row.values.is_empty()
                })
            });
        let mut bottom = corner.area.top() - 4.0;
        if let Some(index) = corner.bar.filter(|_| corner.values_line) {
            // All the bars, so the last one can be named while it is panned out of view.
            let whole = CrosshairBars {
                synthetic: data.synthetic(),
                previous_close: None,
                shown_len: bars.len(),
                tail: 0,
                ..info.clone()
            };
            let previous = index.checked_sub(1).map(|before| bars[before].close);
            bottom = bottom.max(self.paint_values_line(
                main_painter,
                corner.area,
                &scene.layout.style,
                &whole,
                (index, &bars[index], previous),
                self.has_volume(data.source) && !volume_listed,
            ));
        }
        legend.stacks.retain(|stack| !stack.rows.is_empty());
        overlays.legend(scene.painter, &legend, look);
        bottom.max(legend_ui::bottom(&legend))
    }
}

/// The indicator a click at `at` is on: a strategy's trades, which lie in front of everything, or
/// else the source seen there.
fn indicator_at(
    at: Pos2,
    clipped: &egui::Painter,
    scripts: &[ScriptLayer],
    stack: &Stack,
) -> Option<IndicatorKey> {
    let traded = scripts.iter().rev().find(|script| {
        indicator_hit::covers(clipped, at, Targets::LINES_AND_MESHES, |painter| {
            script.layer.draw_trades_in_front(painter);
        })
    });
    let hit = match traded {
        Some(script) => Some(script.source()),
        None => stack.under(clipped, at, None),
    };
    match hit {
        Some(Source::Indicator(key)) if key != IndicatorKey::Script(PREVIEW_INSTANCE) => Some(key),
        _ => None,
    }
}

/// The tooltip a script gave the label or table cell at `pointer`, the one painted last first.
fn tooltip_at(
    pointer: Pos2,
    painter: &egui::Painter,
    scripts: &[ScriptLayer],
    stack: &Stack,
) -> Option<HoverTarget> {
    let painted: Vec<&PineLayer> = stack
        .sources()
        .filter_map(|source| {
            let script = scripts.iter().find(|script| script.source() == source)?;
            Some(&script.layer)
        })
        .collect();
    let targets = hover_targets_in_order(&painted, painter);
    target_at(&targets, pointer).cloned()
}

/// What the readouts name a bar in view with.
fn crosshair_bars<'a>(
    scene: &'a Scene,
    scripts: &[ScriptLayer<'a>],
    compared: &'a OverlayFrame,
    built_ins: &'a BuiltIns,
) -> CrosshairBars<'a> {
    let (data, layout) = (scene.data, scene.layout);
    CrosshairBars {
        calendar: scene.calendar(),
        chart_type: data.chart_type,
        synthetic: scene.shown_synthetic(),
        previous_close: scene.previous_close(),
        source_candles: data.candles,
        pine: scripts.iter().map(|script| script.layer.pine).collect(),
        shown_len: scene.shown.len(),
        tail: scene.tail(),
        overlays: (compared, scene.view),
        grid: layout.grid,
        indicators: &built_ins.shown,
        indicator_config: &built_ins.config,
        // What a pane without an output remembers is a scale, not values to read.
        pane_pine: layout
            .pane_outputs
            .iter()
            .filter(|(id, _)| !data.held_panes.contains_key(id))
            .map(|(_, output)| &***output)
            .collect(),
    }
}
