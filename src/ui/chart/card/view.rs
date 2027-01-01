//! What a frame shows: the slice of the bars in view, the price range it is scaled to, and the
//! plot area under the header.

use super::scripts::PaneInput;
use super::*;
use crate::model::chart::snapshot::framing::Base;
use crate::model::chart::viewport::zoom::{self, Selection, Slots};
use crate::model::chart::viewport::{BarWidths, HorizontalViewport, VerticalViewport};
use crate::ui::pine::geometry::{label_room, marker_room};
use degenview_market_core::market::bucket::Calendar;

/// What the two series of a projection count their bars on ([`ChartCard::clocks`]). They differ on
/// a price-based chart: its bars follow no clock, the market's candles do.
#[derive(Clone, Copy, Default)]
pub(super) struct Clocks {
    bars: Option<Calendar>,
    market: Option<Calendar>,
}

impl Clocks {
    /// That of the bars drawn.
    pub(super) fn bars(self) -> Option<Calendar> {
        self.bars
    }
}

/// The bars a projection places things in time by.
#[derive(Clone, Copy)]
pub(super) struct Timeline<'a> {
    /// What the chart draws.
    pub(super) bars: &'a [Kline],
    /// The market's own candles.
    pub(super) market: &'a [Kline],
    pub(super) clocks: Clocks,
}

/// The geometry of the last frame, as a test needs it to aim a pointer.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(super) struct Probe {
    pub(super) plot: Rect,
    pub(super) start: usize,
    pub(super) lead: f32,
    pub(super) slot_width: f32,
    pub(super) reference: Option<f64>,
    pub(super) minimum: f64,
    pub(super) maximum: f64,
}

/// The visible slice of the data and the scales that map it onto the plot.
pub(super) struct View {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) scale: PriceScale,
    /// The width of an ordinary slot; see [`Self::slots`] for a bar's own.
    pub(super) slot_width: f32,
    pub(super) lead: f32,
    /// Uneven slots (Volume Candles).
    pub(super) widths: Option<Arc<BarWidths>>,
    /// The free slots kept past the newest bar.
    pub(super) reserved: usize,
    /// The market's money for one point of its price, for what a drawing works out.
    pub(super) point_value: f64,
    /// The script bars on screen: what every script value range is fitted to.
    pub(super) visible: VisibleBars,
}

/// What frames a view besides the data: the bars and prices the viewer chose, the free slots
/// past the newest bar and how far the overlay scripts reach. The live chart frames itself ([`ChartCard::framing`]); a
/// snapshot may be framed otherwise without touching the card.
#[derive(Clone, Copy)]
pub(super) struct Framing<'a> {
    pub(super) viewport: &'a ChartViewport,
    pub(super) extent: &'a OverlayExtent,
    /// The free slots past the newest bar. The viewport's offset counts from them, so a
    /// snapshot framed against a view's slots keeps them whatever it leaves out.
    pub(super) reserved: usize,
    /// An extended-hours price, which has to fit while the newest bar is on screen: an
    /// earnings move is the one most worth seeing, and the furthest from the candles.
    pub(super) extended: Option<f64>,
    /// A zoom on its way: what the plot shows at this frame of it. The fit (the prices
    /// the view reaches for) still reads the viewport, which is the zoom's destination.
    pub(super) eased: Option<Eased>,
}

/// One frame of a zoom's transition, drawn in place of the viewport's own window.
#[derive(Clone, Copy, Debug)]
pub(super) struct Eased {
    /// Slots across the plot, free slots past the newest bar included, and the right offset.
    pub(super) span: f64,
    pub(super) right_offset: f64,
    /// The prices the transition left, and how far it has got toward the fitted ones.
    pub(super) from_prices: PriceRange,
    pub(super) from_logarithmic: bool,
    pub(super) from_axis_width: f32,
    pub(super) progress: f64,
}

impl Eased {
    /// The axis column's width: it eases from the old width so a label gaining a digit does not
    /// move every bar in one frame. A card too narrow for it takes the final width at once.
    pub(super) fn axis_width(&self, width: f32, card: f32) -> f32 {
        let eased = egui::lerp(self.from_axis_width..=width, self.progress as f32);
        if eased.is_finite() && eased < card {
            eased
        } else {
            width
        }
    }
}

/// Where a view's bars and prices lie on its plot, in points: what a rectangle drawn over the
/// plot is read against, and what a picture of the chart is framed by.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewGeometry {
    /// The first bar drawn and one past the last.
    pub start: usize,
    pub end: usize,
    /// Slots between the plot's left edge and the first drawn bar's own slot.
    pub lead: f32,
    /// Points per ordinary bar slot.
    pub slot_width: f32,
    /// Uneven slots (Volume Candles).
    pub widths: Option<Arc<BarWidths>>,
    /// The prices at the bottom and top of the price scale.
    pub minimum: f64,
    pub maximum: f64,
    pub logarithmic: bool,
    /// Whether prices grow downward: `minimum` is then at the top of the scale.
    pub inverted: bool,
    pub plot: Rect,
    /// What the header covers of the plot's top: the price scale starts below it.
    pub top_inset: f32,
    /// The bars the chart holds, and the free slots kept past the newest.
    pub total: usize,
    pub reserved: usize,
}

impl ViewGeometry {
    pub(super) fn slots(&self) -> Slots {
        Slots {
            first: self.start as f64 - f64::from(self.lead),
            left: f64::from(self.plot.left()),
            width: f64::from(self.slot_width),
            widths: self.widths.clone(),
        }
    }

    pub(super) fn scale(&self) -> PriceScale {
        PriceScale {
            minimum: self.minimum,
            maximum: self.maximum,
            top: self.plot.top() + self.top_inset,
            height: (self.plot.height() - self.top_inset).max(1.0),
            logarithmic: self.logarithmic,
            inverted: self.inverted,
            mode: PriceScaleMode::Regular,
            reference: None,
        }
    }

    /// The prices between `selection`'s top and bottom, if it is tall enough to choose any and
    /// they can be drawn.
    pub(super) fn zoomed_prices(&self, selection: &Selection) -> Option<PriceRange> {
        let scale = self.scale();
        selection
            .spans_price()
            .then(|| {
                zoom::price_range(
                    scale.price(selection.top),
                    scale.price(selection.bottom),
                    self.logarithmic,
                )
            })
            .flatten()
    }

    /// The bars across `selection`, kept to a chart's own limits (what Zoom In shows). `None` for
    /// a rectangle too narrow to be a choice.
    pub(super) fn zoomed_bars(
        &self,
        selection: &Selection,
        shown: usize,
    ) -> Option<HorizontalViewport> {
        zoom::horizontal(selection, &self.slots(), self.total, self.reserved, shown)
    }

    /// The view as the Studio reframes it: where it starts, how many slots it spans across the
    /// plot, the prices it shows and the plot's size. Drawing the chart with
    /// `Framing::default().viewport(&base, plot)`, drawn with
    /// [`SnapshotFrame::exactly`](super::SnapshotFrame::exactly), shows what this shows.
    pub fn framing_base(&self) -> Base {
        let slots = f64::from(self.plot.width() / self.slot_width);
        let first = self.start as f64 - f64::from(self.lead);
        Base {
            start_bar_center: self.slots().units_at(first) + slots / 2.0,
            bars_in_view: slots,
            price: PriceRange::new(self.minimum, self.maximum),
            logarithmic: self.logarithmic,
            total_bars: self.total,
            reserved: self.reserved,
            plot: self.plot.size(),
            widths: self.widths.clone(),
        }
    }

    /// The viewport that shows exactly what `selection` (a rectangle on the plot) covers: the bars
    /// across it, however few, and the prices between its edges as a manual range (autoscale when
    /// it is too flat to choose any). Reads, never changes, the chart it was measured on. It
    /// reserves no slots: draw it with [`SnapshotFrame::exactly`](super::SnapshotFrame::exactly).
    pub fn viewport_for(&self, selection: &Selection) -> Option<ChartViewport> {
        let horizontal = zoom::portion(selection, &self.slots(), self.total)?;
        Some(ChartViewport {
            margin_folded: false,
            horizontal,
            vertical: VerticalViewport {
                manual: self.zoomed_prices(selection),
                ..VerticalViewport::default()
            },
        })
    }
}

impl View {
    /// How this view's bars lie across `plot`.
    pub(super) fn slots(&self, plot: Rect) -> Slots {
        Slots {
            first: self.start as f64 - f64::from(self.lead),
            left: f64::from(plot.left()),
            width: f64::from(self.slot_width),
            widths: self.widths.clone(),
        }
    }

    /// Where this view lies on `plot`.
    pub(super) fn geometry(&self, plot: Rect, total: usize) -> ViewGeometry {
        ViewGeometry {
            start: self.start,
            end: self.end,
            lead: self.lead,
            slot_width: self.slot_width,
            widths: self.widths.clone(),
            minimum: self.scale.minimum,
            maximum: self.scale.maximum,
            logarithmic: self.scale.logarithmic,
            inverted: self.scale.inverted,
            plot,
            top_inset: self.scale.top - plot.top(),
            total,
            reserved: self.reserved,
        }
    }

    /// Where times and prices lie on the price plot.
    pub(super) fn projection<'a>(
        &'a self,
        plot: Rect,
        format: PriceFormat,
        time: Timeline<'a>,
        ctx: &egui::Context,
    ) -> Projection<'a> {
        Projection {
            pane: None,
            plot,
            header_bottom: self.scale.top,
            pixels_per_point: ctx.pixels_per_point(),
            measure: TextMeasure::new(ctx),
            format,
            point_value: self.point_value,
            scale: &self.scale,
            times: TimeIndex::new(time.bars, time.clocks.bars),
            market: time.market,
            market_clock: time.clocks.market,
            start: self.start,
            slot_width: self.slot_width,
            lead: self.lead,
            widths: self.widths.clone(),
        }
    }

    /// Where times and values lie on a script pane, which has a value scale of its own.
    pub(super) fn projection_on<'a>(
        &'a self,
        pane: &'a PaneInput,
        time: Timeline<'a>,
        ctx: &egui::Context,
    ) -> Projection<'a> {
        Projection {
            pane: Some(pane.id),
            header_bottom: pane.scale.top,
            // A script pane's values are not the market's prices, so no contract sizes them.
            point_value: 1.0,
            scale: &pane.scale,
            ..self.projection(pane.area, pane.format, time, ctx)
        }
    }
}

impl ChartCard {
    /// The uneven slots `bars` are drawn in as `chart_type`: those of Volume Candles, which
    /// follow each bar's volume. `None` for every other type, and without volume.
    pub(super) fn weigh(&self, bars: &[Kline], chart_type: ChartType) -> Option<Arc<BarWidths>> {
        (chart_type == ChartType::VolumeCandles)
            .then(|| self.width_cache.of(bars))
            .flatten()
    }

    /// [`Self::weigh`] as the chart is set now: for what measures the view outside the passes
    /// that are told the type they draw.
    pub(super) fn bar_widths(&self, bars: &[Kline]) -> Option<Arc<BarWidths>> {
        let chart_type = self.appearance.style.chart_type;
        self.market
            .has_volume
            .then(|| self.weigh(bars, chart_type))
            .flatten()
    }

    /// The clock the bars a frame draws follow; `None` for a price-based chart, a series whose
    /// times no grid tells (`DataSource::bar_clock`) and before a timeframe is set.
    pub(super) fn bar_calendar(
        &self,
        chart_type: ChartType,
        (symbol, source): (&str, DataSource),
    ) -> Option<Calendar> {
        let timeframe = self.timeframe?;
        source.bar_clock(symbol)?;
        let grid = self.grid(symbol, source);
        chart_type
            .is_time_based()
            .then_some(Calendar { grid, timeframe })
    }

    /// The calendar the bars this card draws of `market` follow, if one does.
    pub fn calendar(&self, market: (&str, DataSource)) -> Option<Calendar> {
        self.bar_calendar(self.plotted_type(market.1), market)
    }

    /// The clocks of the bars a frame draws as `chart_type` and of the market's own candles.
    pub(super) fn clocks(&self, chart_type: ChartType, market: (&str, DataSource)) -> Clocks {
        Clocks {
            bars: self.bar_calendar(chart_type, market),
            market: self.bar_calendar(ChartType::Candles, market),
        }
    }

    /// Whether the header has a cross that asks to remove the chart.
    pub fn set_closable(&mut self, closable: bool) {
        self.closable = closable;
    }

    /// Tells the card how much of the plot's top the header covers (zero when there is none). The
    /// plot reaches the card's top edge; the price scale starts below the header.
    pub fn set_top_inset(&mut self, inset: f32) {
        self.top_inset = inset.max(0.0);
    }

    /// `plot` less the part the header covers: what top-anchored readouts and tags are placed in.
    pub(in crate::ui) fn below_header(&self, plot: Rect) -> Rect {
        Rect::from_min_max(
            Pos2::new(plot.min.x, (plot.min.y + self.top_inset).min(plot.max.y)),
            plot.max,
        )
    }

    /// The live chart's own framing: its viewport and the extent its scripts last reached.
    pub(super) fn framing(&self) -> Framing<'_> {
        Framing {
            viewport: &self.viewport,
            extent: &self.script_extent,
            reserved: self.reserved_slots(),
            extended: self.shown_extended_quote().map(|extended| extended.price),
            eased: None,
        }
    }

    /// Visible range and price scale for `framing`'s pan/zoom, if anything is shown, on the
    /// card's own scale orientation.
    pub(super) fn view(
        &self,
        framing: Framing,
        candles: &[Kline],
        plot: (Rect, f32),
        mode: PriceScaleMode,
        chart_type: ChartType,
    ) -> Option<View> {
        self.view_with(
            framing,
            candles,
            plot,
            (mode, self.scale_inverted),
            chart_type,
        )
    }

    /// [`Self::view`] with the scale's orientation given: a picture of the chart reads the
    /// chart's, which may not be the one this card was last told.
    pub(super) fn view_with(
        &self,
        framing: Framing,
        candles: &[Kline],
        (plot, top_inset): (Rect, f32),
        (mode, inverted): (PriceScaleMode, bool),
        chart_type: ChartType,
    ) -> Option<View> {
        let widths = self.weigh(candles, chart_type);
        // What the viewport asks for decides the prices; a zoom in motion only moves what is drawn.
        let fit = self.window(framing, candles.len(), widths.as_deref());
        let (start, end) = (fit.start, fit.end);
        let shown = &candles[start..end];
        if shown.is_empty() {
            return None;
        }
        let (mut low, mut high) = self.value_range(shown, chart_type);
        if low > high {
            (low, high) = (0.0, 1.0);
        }
        // Every line has to fit, not only the first choice the candles come from.
        let (from, to) = (shown[0].open_time, shown[shown.len() - 1].open_time);
        for line in &self.series {
            for candle in self
                .series_points(line)
                .filter(|candle| (from..=to).contains(&candle.open_time))
            {
                low = low.min(candle.low);
                high = high.max(candle.high);
            }
        }
        // The marked high and low stand within the scale, a line chart's wicks included.
        let canvas = &self.appearance.canvas;
        if (canvas.high_low_label || canvas.high_low_line)
            && let Some((bottom, top)) = self.high_low(shown)
        {
            low = low.min(bottom);
            high = high.max(top);
        }
        if end == candles.len()
            && let Some(price) = framing.extended
        {
            low = low.min(price);
            high = high.max(price);
        }
        // So does every comparison line drawn on the chart's own scale, rebased as it will be drawn.
        let reference = chart::price_scale::reference_from(shown[0].close);
        if let Some((from, to)) = self
            .overlay_frame(candles, start, end, chart_type, reference)
            .extent(mode.is_logarithmic())
        {
            low = low.min(from);
            high = high.max(to);
        }
        // Whatever an overlay script draws has to fit too, unless the chart scales its price
        // series alone: then a script is drawn off the scale where it falls outside it.
        let scripts = if self.appearance.canvas.scale_chart_only {
            &OverlayExtent::default()
        } else {
            framing.extent
        };
        for value in &scripts.values {
            low = low.min(*value);
            high = high.max(*value);
        }
        // A logarithm takes no price at or below zero. Such a view is drawn linear, the mode
        // staying chosen so the log scale comes back with the data.
        let logarithmic = mode.is_logarithmic() && chart::price_scale::can_draw_logarithmic(low);
        let height = (plot.height() - top_inset).max(1.0);
        let slot_width = self.slot_width(framing, plot);
        // `price_range` reads its margins and room in prices: above is the high side. The
        // margins and a label's style are of the screen, so an inverted scale, with the high
        // prices at the bottom, swaps them. A marker hangs off its bar toward higher or lower
        // prices, which is already a price.
        let screen = |above: f32, below: f32| {
            let (above, below) = (f64::from(above / height), f64::from(below / height));
            if inverted {
                (below, above)
            } else {
                (above, below)
            }
        };
        let markers = marker_room(scripts.markers.iter().copied(), slot_width);
        let labels = label_room(scripts.labels.iter().copied(), slot_width);
        let labels = screen(labels.above, labels.below);
        let room = (
            f64::from(markers.above / height).max(labels.0),
            f64::from(markers.below / height).max(labels.1),
        );
        let margins = {
            let margins = self.appearance.canvas.margins;
            if inverted {
                chart::canvas::ChartMargins {
                    top: margins.bottom,
                    bottom: margins.top,
                    ..margins
                }
            } else {
                margins
            }
        };
        let (minimum, maximum) = chart::canvas::price_range(low, high, margins, room, logarithmic);
        let fitted = framing
            .viewport
            .vertical
            .resolve(PriceRange::new(minimum, maximum), logarithmic);
        // A transition from a log axis to a linear one (a bar at or below zero came into the
        // window or left it) has no common space to ease in: the new view is drawn at once.
        let eased = framing
            .eased
            .filter(|eased| eased.from_logarithmic == logarithmic)
            .and_then(|eased| {
                let window = chart::canvas::window_for_span(
                    candles.len(),
                    eased.span,
                    eased.right_offset,
                    framing.reserved,
                    widths.as_deref(),
                );
                (window.start < window.end).then_some((eased, window))
            });
        let (window, slot_width, PriceRange { minimum, maximum }, reference) = match eased {
            Some((eased, window)) => (
                window,
                plot.width() / eased.span as f32,
                eased
                    .from_prices
                    .interpolate(fitted, eased.progress, logarithmic),
                // The first bar the moving window shows, as every pan moves it.
                chart::price_scale::reference_from(candles[window.start].close),
            ),
            None => (fit, slot_width, fitted, reference),
        };
        Some(View {
            start: window.start,
            end: window.end,
            scale: PriceScale {
                minimum,
                maximum,
                // Below what covers the plot's top, so the bars clear the header by default.
                top: plot.top() + top_inset,
                height,
                logarithmic,
                inverted,
                mode,
                // Percent and Indexed measure from the first bar shown, so a pan moves the
                // reference and the axis follows; the map itself does not change.
                reference,
            },
            slot_width,
            lead: window.lead,
            widths,
            reserved: framing.reserved,
            point_value: self.market.money_point_value,
            visible: VisibleBars::from_window(window, candles.len()),
        })
    }

    /// The open times of the first and last candle the plot shows: what `chart.left_visible_bar_time`
    /// and `chart.right_visible_bar_time` read. A run that reads them is given this range.
    pub(crate) fn visible_open_range(&self, candles: &[Kline]) -> Option<(i64, i64)> {
        let widths = self.bar_widths(candles);
        let window = self.window(self.framing(), candles.len(), widths.as_deref());
        candles
            .get(window.start..window.end)
            .and_then(|visible| Some((visible.first()?.open_time, visible.last()?.open_time)))
    }

    /// The bars the plot shows out of `len`, and where they sit in its slots.
    fn window(&self, framing: Framing, len: usize, widths: Option<&BarWidths>) -> Window {
        chart::canvas::visible_window_of(
            len,
            framing.viewport.horizontal.visible,
            framing.viewport.horizontal.right_offset,
            framing.reserved,
            widths,
        )
    }

    /// The prices the main series spans over `shown`, which the scale has to reach. Only what is
    /// drawn counts: a line chart follows its one value, not the bars' wicks.
    pub(super) fn value_range(&self, shown: &[Kline], chart_type: ChartType) -> (f64, f64) {
        let style = &self.appearance.style;
        let reach = |value: fn(&Kline) -> f64| {
            shown
                .iter()
                .map(value)
                .filter(|value| value.is_finite())
                .fold((f64::MAX, f64::MIN), |(low, high), value| {
                    (low.min(value), high.max(value))
                })
        };
        match chart_type.data_class() {
            DataClass::StandardLine => match chart_type {
                ChartType::HlcArea => {
                    let (low, _) = reach(|bar| bar.low);
                    let (_, high) = reach(|bar| bar.high);
                    (low, high)
                }
                _ => {
                    let source = style.value_source();
                    shown
                        .iter()
                        .map(|bar| source.value(bar))
                        .filter(|value| value.is_finite())
                        .fold((f64::MAX, f64::MIN), |(low, high), value| {
                            (low.min(value), high.max(value))
                        })
                }
            },
            // The wicks are drawn to the open and close when a bar's own high and low stop short.
            _ => shown
                .iter()
                .map(|bar| chart::look::drawn_extremes(bar.open, bar.high, bar.low, bar.close))
                .filter(|(high, low)| high.is_finite() && low.is_finite())
                .fold((f64::MAX, f64::MIN), |(low, high), drawn| {
                    (low.min(drawn.1), high.max(drawn.0))
                }),
        }
    }

    /// The lowest and highest prices that "High and low" marks over the bars `shown`: a market's
    /// wicks whatever the chart type draws, as on TradingView, and every line's on a chart of
    /// several choices. `None` when no bar has a price.
    pub(super) fn high_low(&self, shown: &[Kline]) -> Option<(f64, f64)> {
        let (from, to) = (shown.first()?.open_time, shown.last()?.open_time);
        let lines = self
            .series
            .iter()
            .flat_map(|line| self.series_points(line))
            .filter(|bar| (from..=to).contains(&bar.open_time));
        let bars: &[Kline] = if self.series.is_empty() { shown } else { &[] };
        // `min` and `max` pass over a bar with no price.
        let (low, high) = bars
            .iter()
            .chain(lines)
            .fold((f64::NAN, f64::NAN), |(low, high), bar| {
                (f64::min(low, bar.low), f64::max(high, bar.high))
            });
        (low.is_finite() && high.is_finite()).then_some((low, high))
    }

    /// The width of one ordinary candle slot: the plot shared by the visible candles and the free slots an
    /// overlay script reserves past the last one.
    pub(super) fn slot_width(&self, framing: Framing, plot: Rect) -> f32 {
        plot.width() / (framing.viewport.horizontal.visible + framing.reserved) as f32
    }

    /// Back to the newest bars at the natural scale, autoscale on.
    pub fn reset_view(&mut self) {
        self.viewport.reset();
        self.reset_pane_scales();
        self.gesture = None;
        self.bars_drawn.seen = None;
        self.forget_zoom_history();
    }

    /// [`Self::reset_view`] as the user asks for it outside the chart's own draw (the menu row,
    /// the shortcut): linked charts follow it, as they follow the Reset button. A market or
    /// timeframe change is not the user's navigation and calls `reset_view` itself.
    pub fn reset_view_for_user(&mut self) {
        self.sync
            .scrolled_from
            .get_or_insert(self.viewport.horizontal);
        self.reset_view();
    }

    /// Scrolls to the newest bar and keeps the zoom and the price range, as TradingView's
    /// "Scroll to the most recent bar" does.
    pub(super) fn scroll_to_latest(&mut self) {
        self.viewport.horizontal.follow_latest();
        self.viewport.margin_folded = false;
        self.gesture = None;
    }

    /// [`Self::scroll_to_latest`] as the user asks for it outside the chart's own draw (the
    /// shortcut): linked charts follow it, as they follow [`Self::reset_view_for_user`].
    pub fn scroll_to_latest_for_user(&mut self) {
        self.sync
            .scrolled_from
            .get_or_insert(self.viewport.horizontal);
        self.scroll_to_latest();
    }

    /// Whether the newest bar is out of view, so a way back to it is worth showing.
    pub(super) fn latest_is_away(&self) -> bool {
        !self.viewport.horizontal.shows_newest(self.reserved_slots())
    }

    /// Drops a drawing being placed or moved, and the Demonstration marks: their anchors belong
    /// to the market that was shown.
    pub fn abort_drawing(&mut self) {
        self.layer.abandon();
        self.demo.clear();
        self.events.pin = None;
        self.events.hits.clear();
    }

    /// Whether the price axis follows the bars on screen (no range placed by dragging).
    #[cfg(test)]
    pub(crate) fn prices_are_autoscaled(&self) -> bool {
        self.viewport.vertical.manual.is_none()
    }

    /// Places the price range as a drag of the chart would.
    #[cfg(test)]
    pub(crate) fn place_prices_for_test(&mut self, minimum: f64, maximum: f64) {
        self.viewport.vertical.manual = Some(crate::model::chart::viewport::PriceRange::new(
            minimum, maximum,
        ));
    }

    /// Whether the price axis fits the data to the screen: no range placed by dragging and no
    /// stretch, so the range is the automatic one. TradingView's checked "Auto".
    pub fn prices_fit_screen(&self) -> bool {
        self.viewport.vertical.is_default()
    }

    /// Price scale back to autoscale at the natural zoom, leaving the time window where it is.
    pub fn reset_price_scale(&mut self) {
        self.viewport.vertical.reset();
    }

    /// TradingView's "Auto": fitting the data to the screen turns it off by pinning the range as
    /// drawn, and a pinned or stretched range turns it back on. Before the first frame there is
    /// no range to pin, so the scale stays automatic.
    pub fn toggle_price_autoscale(&mut self) {
        if !self.prices_fit_screen() {
            self.reset_price_scale();
        } else if let Some(shown) = self.last.view.as_ref() {
            self.viewport.vertical.manual = Some(PriceRange::new(shown.minimum, shown.maximum));
        }
    }
}
