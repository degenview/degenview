//! The crosshair: its lines and tags, and the readout naming the bar under it.

use super::*;
use crate::i18n::{tr, tr_c};
use crate::model::app_theme::AppColor;
use crate::model::chart::viewport::zoom::Slots;
use crate::ui::chart::time_tag;
use degenview_market_core::market::bucket::{Calendar, Grid};

/// A part of the chart the crosshair's lines run through.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Area {
    Plot,
    /// The script pane at this place under the plot.
    Pane(usize),
}

impl ChartCard {
    /// Where the crosshair's column lies on this chart's plot: always the middle of a slot. The
    /// owner's is the slot under its pointer, as TradingView's, which jumps from bar to bar.
    /// Any other chart's is on its own bar that holds the time of the bar under that pointer; one
    /// that does not reach the instant on screen has none.
    pub(super) fn crosshair_column(
        &self,
        crosshair: &CrosshairInfo,
        chart_id: u64,
        market: (&str, DataSource),
        plot: Rect,
        slots: Slots,
        bars: &[Kline],
    ) -> Option<f32> {
        if crosshair.owner_id == chart_id {
            let pointer = plot.left() + plot.width() * crosshair.x_fraction as f32;
            return Some(slots.middle_under(pointer, (plot.left(), plot.right())));
        }
        let slot = self.shared_slot(market, bars, crosshair.time?)?;
        let x = slots.centre(slot);
        plot.x_range().contains(x).then_some(x)
    }

    /// The crosshair on this chart: the lines, their tags and the rings on the bar under them.
    /// `column` is [`Self::crosshair_column`]'s answer; without one only the horizontal line is
    /// drawn, as the price needs no time. Returns the bar under the column, among `candles`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_crosshair(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        pane_rects: &[Rect],
        pane_specs: &[PaneSpec],
        pane_outputs: &[(u64, &Arc<VisualOutput>)],
        visible: VisibleBars,
        crosshair: &CrosshairInfo,
        chart_id: u64,
        column: Option<f32>,
        scale: &PriceScale,
        candles: &[Kline],
        slot_width: f32,
        slots: &Slots,
        start: usize,
        style: &CanvasStyle,
        main_visible: bool,
        info: &CrosshairBars,
    ) -> Option<usize> {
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

        // Vertical line — every chart with a column draws it there, through the price chart and
        // on through each script pane under it.
        if let Some(x) = column {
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
        }

        // Horizontal line + value tag: a price is read on every chart's own scale, so charts of
        // the same market share the level. A value in a script pane belongs to that pane, which
        // only the chart the pointer is over has.
        let level = crosshair
            .level
            .filter(|_| !crosshair.frozen)
            // A value in a script pane belongs to that pane, which only the chart the pointer is
            // over has.
            .filter(|level| {
                matches!(level, HoverLevel::Price(_)) || crosshair.owner_id == chart_id
            })
            .and_then(|level| {
                self.level_on_screen(
                    level,
                    plot,
                    pane_rects,
                    pane_specs,
                    pane_outputs,
                    visible,
                    candles,
                    slot_width,
                    scale,
                    main_visible,
                )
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

        // Everything below stands on the column.
        let x = column?;
        // An index among the bars shown, as `candles` are.
        let raw_index = slots.at(x).floor() as isize - start as isize;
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
        let (index, candle) = bar?;

        let below_header = self.below_header(plot);
        let (overlay_frame, overlay_view) = info.overlays;
        self.paint_overlay_rings(painter, below_header, overlay_frame, overlay_view, index, x);

        // Line, area and baseline charts follow one value: ring it on the bar under the pointer.
        if info.chart_type.data_class() == DataClass::StandardLine
            && info.chart_type != ChartType::Columns
        {
            let value = if info.chart_type == ChartType::HlcArea {
                candle.close
            } else {
                self.appearance.style.value_source().value(candle)
            };
            let centre = Pos2::new(slots.centre((start + index) as f64), scale.y(value));
            if plot.contains(centre) {
                painter.circle(
                    centre,
                    4.0,
                    theme::surface(),
                    Stroke::new(2.0, theme::text_primary()),
                );
            }
        }
        Some(index)
    }

    /// Where `level` lies on this chart, with the text its tag carries; `None` when it is out of
    /// sight.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn level_on_screen(
        &self,
        level: HoverLevel,
        plot: Rect,
        pane_rects: &[Rect],
        pane_specs: &[PaneSpec],
        pane_outputs: &[(u64, &Arc<VisualOutput>)],
        visible: VisibleBars,
        candles: &[Kline],
        slot_width: f32,
        scale: &PriceScale,
        main_visible: bool,
    ) -> Option<(Area, f32, String)> {
        match level {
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
                    pane_specs.get(index)?.zoom,
                )?;
                let y = scale.y(value);
                pane.y_range().contains(y).then(|| {
                    let label = pane_tag_label(pane_outputs[index].1, &scale, value);
                    (Area::Pane(index), y, label)
                })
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
        time_tag::paint(
            painter,
            plot,
            rect,
            x,
            time_tag::text(time_ms, self.timeframe, grid, moment_format::active()),
            theme::color(AppColor::ChartCrosshairTag),
            style,
        );
    }

    /// The `(label, value)` pairs naming the bar at `index`: the first rows of the values tooltip.
    pub(super) fn readout_rows(
        &self,
        info: &CrosshairBars,
        index: usize,
        candle: &Kline,
        show_volume: bool,
    ) -> Vec<(String, String)> {
        let (mut rows, made_from) = self.bar_items(info, index, candle);
        rows.extend(made_from);
        rows.extend(self.carried_items(info, index, candle, show_volume));
        rows.extend(self.script_bar_items(info, index));
        rows
    }

    /// The values line's pairs, in the order it keeps them while it narrows: the candles that
    /// made a constructed bar go first.
    pub(super) fn line_items(
        &self,
        info: &CrosshairBars,
        index: usize,
        candle: &Kline,
        show_volume: bool,
    ) -> Vec<(String, String)> {
        let (mut items, made_from) = self.bar_items(info, index, candle);
        items.extend(self.carried_items(info, index, candle, show_volume));
        items.extend(made_from);
        items
    }

    /// The bar's own values and, for a constructed bar, which candles made it and whether it can
    /// still change.
    fn bar_items(&self, info: &CrosshairBars, index: usize, candle: &Kline) -> (Pairs, Pairs) {
        let constructed = info.synthetic.and_then(|bars| bars.get(index));
        readout_items(
            info,
            constructed,
            candle,
            self.price_format(),
            &|from, to| {
                time_tag::span(from, to, self.timeframe, info.grid, moment_format::active())
            },
        )
    }

    /// What goes with the bar: its volume, and the market's price beside a constructed bar.
    fn carried_items(
        &self,
        info: &CrosshairBars,
        index: usize,
        candle: &Kline,
        show_volume: bool,
    ) -> Vec<(String, String)> {
        let constructed = info.synthetic.and_then(|bars| bars.get(index));
        let price_format = self.price_format();
        let mut items = Vec::new();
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
        items
    }

    /// The scripts' own candles and bars under the pointer, apart from the chart's. The values
    /// line leaves them to the legend's rows.
    fn script_bar_items(&self, info: &CrosshairBars, index: usize) -> Vec<(String, String)> {
        let price_format = self.price_format();
        let mut items = Vec::new();
        // The script's own candles and bars under the pointer, apart from the chart's.
        let hovered_from_end = info.shown_len + info.tail;
        for pine in &info.pine {
            for output in pine
                .candles
                .iter()
                .filter(|output| output.display & degenview_pine::outputs::DISPLAY_PANE != 0)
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

/// `(label, value)` pairs naming a bar.
pub(super) type Pairs = Vec<(String, String)>;

/// What the crosshair needs to name the bar under it: how the chart is drawn and, for a
/// price-based type, the bars it constructed with the candles they came from.
#[derive(Clone)]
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
    span: &dyn Fn(i64, i64) -> String,
) -> (Pairs, Pairs) {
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
        return (ohlc(), Vec::new());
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
    (items, made_from_items(info.source_candles, made, span))
}

/// Whether a constructed bar can still change, and the candles that made it, as one range. The
/// state comes first: a narrow values line drops its last pairs.
fn made_from_items(
    source_candles: &[Kline],
    made: &SyntheticBar,
    span: &dyn Fn(i64, i64) -> String,
) -> Pairs {
    let mut items = Vec::new();
    if !made.confirmed {
        items.push((tr!("Live").to_owned(), String::new()));
    }
    if let (Some(first), Some(last)) = (
        source_candles.get(made.first_source),
        source_candles.get(made.last_source),
    ) {
        items.push((
            tr!("From candle").to_owned(),
            span(first.open_time, last.open_time),
        ));
    }
    items
}

pub(super) const READOUT_MARGIN: f32 = 8.0;
pub(super) const READOUT_PAD: Vec2 = Vec2::new(8.0, 5.0);
pub(super) const READOUT_ROW_GAP: f32 = 2.0;

/// A value on the price axis, which runs from `axis.0` to `axis.1`, at height `y`.
pub(super) fn paint_value_tag(
    painter: &egui::Painter,
    axis: (f32, f32),
    y: f32,
    label: &str,
    style: &CanvasStyle,
) {
    let half = style.tag_half_height();
    let ends = (y - half, y + half);
    let tag = price_text::axis_tag(painter, axis, ends, &[label], &style.price_font());
    let fill = theme::color(AppColor::ChartCrosshairTag);
    painter.rect_filled(tag, 3.0, fill);
    price_text::paint(
        painter,
        tag.center(),
        Align2::CENTER_CENTER,
        label,
        style.price_font(),
        price_text::on_color(fill),
    );
}

#[cfg(test)]
mod made_from_tests {
    use super::*;

    fn candle(open_time: i64) -> Kline {
        Kline {
            open_time,
            close_time: open_time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    #[test]
    fn the_source_candles_are_one_range_after_the_state() {
        let candles = [candle(10), candle(20), candle(30)];
        let made = SyntheticBar {
            open_time: 10,
            close_time: 30,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
            shape: BarShape::Ohlc,
            confirmed: false,
            first_source: 0,
            last_source: 2,
        };
        let span = |from: i64, to: i64| format!("{from}-{to}");
        assert_eq!(
            made_from_items(&candles, &made, &span),
            [
                ("Live".to_owned(), String::new()),
                ("From candle".to_owned(), "10-30".to_owned()),
            ]
        );
    }
}
