//! The crosshair: its lines and tags, and the readout naming the bar under it.

use super::*;
use crate::i18n::{tr, tr_c};
use crate::model::chart::viewport::zoom::Slots;
use degenview_market_core::market::bucket::{Calendar, Grid};

/// A part of the chart the crosshair's lines run through.
#[derive(Clone, Copy, PartialEq)]
enum Area {
    Plot,
    /// The script pane at this place under the plot.
    Pane(usize),
}

impl ChartCard {
    /// Where the crosshair's column lies on this chart's plot: always the middle of a slot. The
    /// owner's is the slot under its pointer, as TradingView's, which jumps from bar to bar.
    /// Any other chart's is on its own bar that holds the time of the bar under that pointer; a chart
    /// without a time scale, or one that does not reach the instant on screen, has none.
    pub(super) fn crosshair_column(
        &self,
        crosshair: &CrosshairInfo,
        chart_id: u64,
        source: DataSource,
        plot: Rect,
        slots: Slots,
        bars: &[Kline],
    ) -> Option<f32> {
        if crosshair.owner_id == chart_id {
            let pointer = plot.left() + plot.width() * crosshair.x_fraction as f32;
            return Some(slots.middle_under(pointer, (plot.left(), plot.right())));
        }
        if !self.takes_part_in_sync(source) {
            return None;
        }
        let slot = self.sync_axis(source, bars).slot_of(crosshair.time?)?;
        let x = slots.x(slot + 0.5);
        plot.x_range().contains(x).then_some(x)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_crosshair(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        pane_rects: &[Rect],
        pane_outputs: &[(u64, &Arc<VisualOutput>)],
        visible: VisibleBars,
        crosshair: &CrosshairInfo,
        chart_id: u64,
        x: f32,
        scale: &PriceScale,
        candles: &[Kline],
        slot_width: f32,
        lead: f32,
        show_volume: bool,
        style: &CanvasStyle,
        main_visible: bool,
        info: &CrosshairBars,
    ) {
        let line = style.crosshair;
        let caps = self.cursor.caps();
        let asked = self
            .setup
            .pick
            .as_ref()
            .filter(|_| crosshair.owner_id == chart_id);
        // While the chart asks for a script's point, the area a click answers shows only the lines
        // of what the click sets, for as long as the pointer is on it. Everywhere else the
        // crosshair is the ordinary one.
        let answering = asked.and_then(|pick| {
            let (area, bounds) = match pick.pane {
                Some(id) => {
                    let index = self.pane_ids.iter().position(|pane| *pane == id)?;
                    (Area::Pane(index), *pane_rects.get(index)?)
                }
                None => (Area::Plot, plot),
            };
            let pointer = painter.ctx().input(|input| input.pointer.hover_pos())?;
            bounds.contains(pointer).then_some((area, &pick.axes))
        });
        let vertical_in = |area: Area| !matches!(answering, Some((on, axes)) if on == area && axes.time().is_none());

        // Vertical line — every chart draws it at the shared column, through the price chart and
        // on through each script pane under it.
        if caps.lines && vertical_in(Area::Plot) && main_visible && !crosshair.frozen {
            canvas::vertical(painter, x, (plot.top(), plot.bottom()), line);
        }
        for (index, pane) in pane_rects.iter().enumerate() {
            if caps.lines
                && !crosshair.frozen
                && vertical_in(Area::Pane(index))
                && pane.height() > crate::model::chart::canvas::COLLAPSED_PANE_HEIGHT
            {
                canvas::vertical(painter, x, (pane.top(), pane.bottom()), line);
            }
        }

        // Horizontal line + value tag: only the chart the pointer is over, in the part of it the
        // pointer is on, read on that part's scale.
        let level = crosshair
            .level
            .filter(|_| crosshair.owner_id == chart_id && !crosshair.frozen)
            .and_then(|level| match level {
                HoverLevel::Price(price) => {
                    let y = scale.y(price);
                    (main_visible && plot.y_range().contains(y)).then(|| {
                        let label = scale.tag_label(self.price_format(), price);
                        (Area::Plot, y, label)
                    })
                }
                HoverLevel::Pane { id, value } => {
                    let index = pane_outputs.iter().position(|(pane, _)| *pane == id)?;
                    let pane = *pane_rects.get(index)?;
                    let scale = readable_pane_scale(
                        pane_outputs[index].1,
                        visible,
                        candles,
                        plot,
                        pane,
                        slot_width,
                    )?;
                    let y = scale.y(value);
                    pane.y_range()
                        .contains(y)
                        .then(|| (Area::Pane(index), y, pane_tag_label(&scale, value)))
                }
            })
            .filter(|(area, ..)| {
                !matches!(answering, Some((on, axes)) if on == *area && axes.price().is_none())
            });
        if let Some((_, y, label)) = level {
            if caps.lines {
                canvas::horizontal(painter, (plot.left(), plot.right()), y, line);
            }
            if caps.axis_tags {
                paint_value_tag(painter, (plot.right(), rect.right()), y, &label, style);
            }
        }

        let raw_index = ((x - plot.left()) / slot_width - lead).floor() as isize;
        let bar = usize::try_from(raw_index)
            .ok()
            .and_then(|index| candles.get(index).map(|candle| (index, candle)));
        // Past the newest bar the axis goes on, so the time is named there too; and a point can
        // be picked where there is no bar at all.
        let ahead = info.calendar.is_some() && raw_index >= candles.len() as isize;
        let time = bar.map(|(_, candle)| candle.open_time).or_else(|| {
            (ahead || asked.is_some())
                .then(|| TimeIndex::new(candles, info.calendar).time_at(raw_index as f64))
        });
        if let Some(time_ms) = time
            && caps.axis_tags
            // A price pick sets no time, so it names none.
            && asked.is_none_or(|pick| pick.axes.time().is_some())
            && !crosshair.frozen
        {
            self.paint_time_tag(painter, plot, rect, x, time_ms, style, info.grid);
        }
        let Some((index, candle)) = bar else {
            return;
        };

        // The header covers the plot's top, so the readouts start under it.
        let below_header = self.below_header(plot);
        // The readout is the price chart's: a pane maximized over it leaves nothing to label.
        let readout_bottom = if style.ohlc_readout && caps.readout && main_visible {
            let previous_close = match index.checked_sub(1) {
                Some(before) => Some(candles[before].close),
                None => info.previous_close,
            };
            self.draw_readout(
                painter,
                below_header,
                info,
                (index, candle, previous_close),
                show_volume,
            )
        } else {
            below_header.top() - 4.0
        };
        let (overlay_frame, overlay_view) = info.overlays;
        self.paint_overlay_rings(painter, below_header, overlay_frame, overlay_view, index, x);
        overlay_card::remember(painter.ctx(), chart_id, index, readout_bottom);
        if self.shows_values_tooltip() && crosshair.owner_id == chart_id && !crosshair.frozen {
            let previous_close = match index.checked_sub(1) {
                Some(before) => Some(candles[before].close),
                None => info.previous_close,
            };
            self.draw_values_tooltip(
                painter,
                plot,
                info,
                (index, candle, previous_close),
                show_volume,
            );
        }

        // Line, area and baseline charts follow one value: ring it on the bar under the pointer.
        if info.chart_type.data_class() == DataClass::StandardLine
            && info.chart_type != ChartType::Columns
        {
            let value = if info.chart_type == ChartType::HlcArea {
                candle.close
            } else {
                self.appearance.style.value_source().value(candle)
            };
            let centre = Pos2::new(
                plot.left() + slot_width * (index as f32 + 0.5) + slot_width * lead,
                scale.y(value),
            );
            if plot.contains(centre) {
                painter.circle(
                    centre,
                    4.0,
                    theme::surface(),
                    Stroke::new(2.0, theme::text_primary()),
                );
            }
        }
    }

    /// The time `time_ms` on the time axis, at `x`. `rect` is the chart above its script panes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_time_tag(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        x: f32,
        time_ms: i64,
        style: &CanvasStyle,
        grid: Grid,
    ) {
        let time_tag = Rect::from_center_size(
            Pos2::new(x, rect.bottom() - style.time_axis_height() / 2.0),
            Vec2::new(self.time_tag_width(style), style.time_axis_height() - 6.0),
        )
        .intersect(Rect::from_min_max(
            Pos2::new(plot.left(), plot.bottom()),
            Pos2::new(plot.right(), rect.bottom()),
        ));
        painter.rect_filled(time_tag, 3.0, Color32::from_gray(79));
        painter.text(
            time_tag.center(),
            Align2::CENTER_CENTER,
            self.time_text(time_ms, grid),
            style.time_font(),
            Color32::WHITE,
        );
    }

    /// The box of values for the bar under the crosshair, in the plot's top-left corner.
    fn draw_readout(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        info: &CrosshairBars,
        bar: (usize, &Kline, Option<f64>),
        show_volume: bool,
    ) -> f32 {
        let color = self.bar_colors(info.chart_type).of(bar.1, bar.2);
        let items = self.readout_rows(info, bar.0, bar.1, show_volume);
        paint_ohlc_readout(painter, plot, &items, color)
    }

    /// The `(label, value)` pairs naming the bar at `index`: what the box in the corner shows, and
    /// the first rows of the values tooltip.
    pub(super) fn readout_rows(
        &self,
        info: &CrosshairBars,
        index: usize,
        candle: &Kline,
        show_volume: bool,
    ) -> Vec<(String, String)> {
        let constructed = info.synthetic.and_then(|bars| bars.get(index));
        let price_format = self.price_format();
        let mut items = readout_items(info, constructed, candle, price_format, &|time| {
            self.time_text(time, info.grid)
        });
        if show_volume {
            items.push((
                tr_c!("readout label", "Vol").to_owned(),
                crate::model::watchlist::quote::compact_number(candle.volume),
            ));
        }
        // The market's own price, apart from the constructed bar's.
        if constructed.is_some()
            && let Some(last) = info.source_candles.last()
        {
            items.push((
                tr_c!("readout label", "Mkt").to_owned(),
                price_format.format(last.close),
            ));
        }
        // The script's own candles and bars under the pointer, apart from the chart's.
        let hovered_from_end = info.shown_len + info.tail;
        for pine in &info.pine {
            for output in pine
                .candles
                .iter()
                .filter(|output| output.display & crate::pine::outputs::DISPLAY_PANE != 0)
            {
                let Some(bar) = crate::ui::pine::geometry::series_index(
                    output.bars.len(),
                    hovered_from_end,
                    index,
                )
                .and_then(|slot| output.bars[slot].as_ref()) else {
                    continue;
                };
                let name = output
                    .title
                    .clone()
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| {
                        if output.bar_style {
                            tr!("Bars")
                        } else {
                            tr!("Candles")
                        }
                        .to_owned()
                    });
                items.push((
                    name,
                    format!(
                        "{} {} {} {}",
                        price_format.format(bar.open),
                        price_format.format(bar.high),
                        price_format.format(bar.low),
                        price_format.format(bar.close)
                    ),
                ));
            }
        }
        items
    }
}

/// What the crosshair needs to name the bar under it: how the chart is drawn and, for a
/// price-based type, the bars it constructed with the candles they came from.
pub(super) struct CrosshairBars<'a> {
    /// The frame's bar calendar, for a time where there is no bar.
    pub(super) calendar: Option<Calendar>,
    pub(super) chart_type: ChartType,
    pub(super) synthetic: Option<&'a [SyntheticBar]>,
    /// The close of the bar before the first one in view, for colouring by the previous close.
    pub(super) previous_close: Option<f64>,
    /// The market's own candles, whole.
    pub(super) source_candles: &'a [Kline],
    /// The scripts drawing on the chart: their `plotcandle()` and `plotbar()` values show too.
    pub(super) pine: Vec<&'a VisualOutput>,
    /// Bars in view, and how many lie after them.
    pub(super) shown_len: usize,
    pub(super) tail: usize,
    /// The comparison lines, and the view they were resolved for.
    pub(super) overlays: (&'a overlays::OverlayFrame<'a>, &'a View),
    /// Where the market cuts its buckets: the date a bar of a day or longer is written as.
    pub(super) grid: Grid,
    /// The built-in indicators over the bars in view, already computed for the frame, and the
    /// settings they were computed with.
    pub(super) indicators: &'a IndicatorSeries,
    pub(super) indicator_config: &'a IndicatorConfig,
    /// The scripts with a pane of their own, whose plots the values tooltip lists too.
    pub(super) pane_pine: Vec<&'a VisualOutput>,
}

/// The crosshair's values for one bar. A candle chart reads open, high, low and close; a
/// constructed bar says what it is first, then what is meaningful for its shape (a Kagi segment
/// has a start and an end, not a body), then which candles made it and whether it can still
/// change.
fn readout_items(
    info: &CrosshairBars,
    constructed: Option<&SyntheticBar>,
    bar: &Kline,
    price_format: PriceFormat,
    time_text: &dyn Fn(i64) -> String,
) -> Vec<(String, String)> {
    let ohlc = || {
        vec![
            (
                tr_c!("readout label: open", "O").to_owned(),
                price_format.format(bar.open),
            ),
            (
                tr_c!("readout label: high", "H").to_owned(),
                price_format.format(bar.high),
            ),
            (
                tr_c!("readout label: low", "L").to_owned(),
                price_format.format(bar.low),
            ),
            (
                tr_c!("readout label: close", "C").to_owned(),
                price_format.format(bar.close),
            ),
        ]
    };
    let Some(made) = constructed else {
        return ohlc();
    };
    let mut items = vec![(
        match info.chart_type {
            ChartType::HeikinAshi => tr!("Heikin Ashi"),
            ChartType::Renko => tr_c!("readout label", "Brick"),
            ChartType::LineBreak => tr_c!("readout label", "Line"),
            ChartType::Range => tr!("Range bar"),
            ChartType::Kagi => tr!("Kagi"),
            _ => tr!("Point & Figure"),
        }
        .to_owned(),
        String::new(),
    )];
    match made.shape {
        BarShape::Ohlc => items.extend(ohlc()),
        BarShape::Kagi { thick, .. } => {
            items.push((
                tr_c!("readout label", "From").to_owned(),
                price_format.format(made.open),
            ));
            items.push((
                tr_c!("readout label", "To").to_owned(),
                price_format.format(made.close),
            ));
            items.push((
                tr_c!("readout label", "Line").to_owned(),
                if thick { tr!("thick") } else { tr!("thin") }.to_owned(),
            ));
        }
        BarShape::Column { rising, boxes } => {
            items.push((
                tr_c!("readout label", "From").to_owned(),
                price_format.format(made.open),
            ));
            items.push((
                tr_c!("readout label", "To").to_owned(),
                price_format.format(made.close),
            ));
            items.push((if rising { "X" } else { "O" }.to_owned(), boxes.to_string()));
        }
    }
    if let (Some(first), Some(last)) = (
        info.source_candles.get(made.first_source),
        info.source_candles.get(made.last_source),
    ) {
        let (first, last) = (time_text(first.open_time), time_text(last.open_time));
        items.push((tr!("From candle").to_owned(), first[5..].to_owned()));
        if made.last_source != made.first_source {
            items.push((
                tr_c!("readout label", "to").to_owned(),
                last[5..].to_owned(),
            ));
        }
    }
    if !made.confirmed {
        items.push((tr!("Live").to_owned(), String::new()));
    }
    items
}

pub(super) const READOUT_MARGIN: f32 = 8.0;
pub(super) const READOUT_PAD: Vec2 = Vec2::new(8.0, 5.0);
const READOUT_GAP: f32 = 12.0;
pub(super) const READOUT_ROW_GAP: f32 = 2.0;

/// Flows items of the given widths left to right, starting a new row whenever the next one would
/// pass `max_width`. Returns each item's `(row, x offset)` within its row. An item wider than a
/// whole row sits alone on its own row.
pub(super) fn flow_readout(widths: &[f32], gap: f32, max_width: f32) -> Vec<(usize, f32)> {
    let mut placed = Vec::with_capacity(widths.len());
    let (mut row, mut x) = (0, 0.0_f32);
    for &width in widths {
        if x > 0.0 && x + width > max_width {
            row += 1;
            x = 0.0;
        }
        placed.push((row, x));
        x += width + gap;
    }
    placed
}

/// The crosshair's O/H/L/C(/Vol) box in the plot's top-left corner. Each item is a `(label,
/// value)` pair: the label in the theme's ink (white on dark, black on light), the value in
/// `color`. The box is measured from the text, so it hugs it at any price magnitude, and the
/// items wrap onto more rows when the plot is too narrow for one line — it never spills past
/// the plot.
fn paint_ohlc_readout(
    painter: &egui::Painter,
    plot: Rect,
    items: &[(String, String)],
    color: Color32,
) -> f32 {
    let font = FontId::monospace(10.0);
    let label_color = theme::pick(Color32::WHITE, Color32::BLACK);
    let galleys: Vec<_> = items
        .iter()
        .map(|(label, value)| {
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &format!("{label} "),
                0.0,
                egui::TextFormat::simple(font.clone(), label_color),
            );
            job.append(value, 0.0, egui::TextFormat::simple(font.clone(), color));
            painter.layout_job(job)
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|galley| galley.size().x).collect();
    let max_width = (plot.width() - 2.0 * (READOUT_MARGIN + READOUT_PAD.x)).max(0.0);
    let placed = flow_readout(&widths, READOUT_GAP, max_width);

    let rows = placed.last().map_or(0, |(row, _)| row + 1);
    let row_height = galleys.iter().map(|g| g.size().y).fold(0.0, f32::max);
    let content_width = placed
        .iter()
        .zip(&widths)
        .map(|((_, x), width)| x + width)
        .fold(0.0, f32::max);
    let content = Vec2::new(
        content_width,
        rows as f32 * row_height + rows.saturating_sub(1) as f32 * READOUT_ROW_GAP,
    );

    let origin = plot.min + Vec2::splat(READOUT_MARGIN) - Vec2::new(0.0, 1.0);
    let boxed = Rect::from_min_size(origin, content + READOUT_PAD * 2.0);
    painter.rect(
        boxed,
        4.0,
        theme::chrome().gamma_multiply(0.94),
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    for (galley, (row, x)) in galleys.into_iter().zip(placed) {
        let at = origin + READOUT_PAD + Vec2::new(x, row as f32 * (row_height + READOUT_ROW_GAP));
        painter.galley(at, galley, color);
    }
    boxed.bottom()
}

/// A value on the price axis, which runs from `axis.0` to `axis.1`, at height `y`.
pub(super) fn paint_value_tag(
    painter: &egui::Painter,
    axis: (f32, f32),
    y: f32,
    label: &str,
    style: &CanvasStyle,
) {
    let half = style.tag_half_height();
    let tag = Rect::from_min_max(
        Pos2::new(axis.0 + 3.0, y - half),
        Pos2::new(axis.1 - 3.0, y + half),
    );
    painter.rect_filled(tag, 3.0, Color32::from_gray(79));
    price_text::paint(
        painter,
        tag.center(),
        Align2::CENTER_CENTER,
        label,
        style.price_font(),
        Color32::WHITE,
    );
}
