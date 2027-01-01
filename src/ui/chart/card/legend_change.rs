//! The change of one bar, beside the chart's title, read as TradingView's legend reads it
//! (measured on its charts): the bar's close against the previous bar's close, for the bar under
//! the crosshair and else the last one. Where the plot draws bars it takes the bar's colour, not
//! the change's sign; on a line or area it is green or red by the close against the one before.
//! On a chart of several outcomes it is the leading one's, as the header's price is.

use super::frame::{FrameData, FrameLayout};
use super::view::View;
use super::*;

/// What one bar moved from the close before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BarChange {
    amount: f64,
    percent: f64,
    /// The bar's close: the amount is printed to its places.
    price: f64,
    pub(super) color: Color32,
}

impl BarChange {
    /// `None` for a bar with nothing before it: there is nothing it moved from.
    pub(super) fn new(bar: &Kline, previous_close: Option<f64>, color: Color32) -> Option<Self> {
        let previous = previous_close.filter(|close| close.is_finite() && *close != 0.0)?;
        let amount = bar.close - previous;
        amount.is_finite().then(|| Self {
            amount,
            percent: amount / previous.abs() * 100.0,
            price: bar.close,
            color,
        })
    }

    /// `+7.60 (+2.94%)`, or the percent alone without a `format` for the amount. A bar that did
    /// not move has no sign.
    pub(super) fn text(&self, format: Option<PriceFormat>) -> String {
        let sign = if self.amount > 0.0 {
            "+"
        } else if self.amount < 0.0 {
            "−"
        } else {
            ""
        };
        let percent = format!("{sign}{:.2}%", self.percent.abs());
        match format {
            Some(format) => format!(
                "{sign}{} ({percent})",
                format.difference(self.amount.abs(), self.price)
            ),
            None => percent,
        }
    }
}

impl ChartCard {
    /// The index in `bars` of the bar in view under the crosshair.
    pub(super) fn crosshair_bar(
        &self,
        crosshair: Option<&CrosshairInfo>,
        chart_id: u64,
        market: (&str, DataSource),
        plot: Rect,
        view: &View,
        bars: &[Kline],
    ) -> Option<usize> {
        let slots = view.geometry(plot, bars.len()).slots();
        let x = self.crosshair_column(crosshair?, chart_id, market, plot, slots, bars)?;
        let index = usize::try_from(view.slots(plot).at(x).floor() as isize).ok()?;
        (index >= view.start && index < view.end).then_some(index)
    }

    /// What the header of this live frame names: the change of the bar at `hovered`, else of the
    /// last one.
    pub(super) fn header_change(
        &self,
        painter: &egui::Painter,
        data: &FrameData,
        layout: &FrameLayout,
        view: &View,
        hovered: Option<usize>,
    ) -> Option<BarChange> {
        let bars = data.bars;
        let style = &layout.style;
        // The header stands on the top of the backdrop.
        let behind = theme::chart_surface().blend(style.fill.head());
        let colors = self.bar_colors(data.chart_type, behind, style.text_color);
        if data.line && !self.series.is_empty() {
            return self.leader_change(hovered.map(|index| bars[index].open_time), colors);
        }
        let index = hovered.or_else(|| bars.len().checked_sub(1))?;
        let previous = index.checked_sub(1).map(|before| bars[before].close);
        // Up or down from the close before: the colour where no bar is drawn.
        let direction =
            || previous.map_or(colors.up, |from| colors.segment(from, bars[index].close));
        if data.line {
            return BarChange::new(&bars[index], previous, direction());
        }
        // The bars the painter was given: those in view, or all of them for a last bar panned
        // out of it.
        let (start, end) = if (view.start..view.end).contains(&index) {
            (view.start, view.end)
        } else {
            (0, bars.len())
        };
        let shown = &bars[start..end];
        let recolor = |at: usize| {
            layout.bar_color_outputs.iter().find_map(|pine| {
                chart_render::bar_color_at(pine, shown.len(), bars.len() - end, at)
            })
        };
        let x_for = |_: usize| 0.0;
        let color = SeriesFrame {
            painter,
            plot: layout.plot,
            bars: shown,
            synthetic: data.synthetic().map(|all| &all[start..end]),
            box_size: data.constructed.and_then(|built| built.series.size),
            previous_close: start.checked_sub(1).map(|before| bars[before].close),
            slot_width: view.slot_width,
            width_for: &|_| view.slot_width,
            x_for: &x_for,
            scale: &view.scale,
            palette: theme::candle_palette(&self.appearance),
            style: &self.appearance.style,
            chart_type: data.chart_type,
            recolor: Some(&recolor),
            price_format: self.price_format(),
        }
        .tint(index - start)
        .unwrap_or_else(direction);
        // A script's `barcolor()` is what the script says; the chart's own colours are to be seen.
        let color = if recolor(index - start).is_some() || bar_colors::is_seen(color, behind) {
            color
        } else {
            colors.of(&bars[index], previous)
        };
        BarChange::new(&bars[index], previous, color)
    }

    /// The leading outcome's move into its newest point, or its newest at the time `at`.
    fn leader_change(&self, at: Option<i64>, colors: BarColors) -> Option<BarChange> {
        let (line, _) = self.leading_line()?;
        let (before, last) = self
            .series_points(line)
            .take_while(|point| at.is_none_or(|at| point.open_time <= at))
            .fold((None, None), |(_, last), point| (last, Some(point)));
        let last = last?;
        let previous = before.map(|point: &Kline| point.close);
        let color = previous.map_or(colors.up, |from| colors.segment(from, last.close));
        BarChange::new(last, previous, color)
    }
}

#[cfg(test)]
mod tests {
    use super::super::canvas_tests::{Harness, SIZE, wait_for_run};
    use super::*;
    use crate::model::ChartCanvas;

    fn bar(open: f64, close: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 1,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            volume: 1.0,
        }
    }

    fn text(close: f64, previous: f64) -> String {
        BarChange::new(&bar(previous, close), Some(previous), Color32::WHITE)
            .expect("a change")
            .text(Some(PriceFormat::AUTO))
    }

    #[test]
    fn a_change_reads_from_the_previous_close_to_the_places_of_the_price() {
        assert_eq!(text(266.10, 258.50), "+7.60 (+2.94%)");
        assert_eq!(text(344.60, 350.95), "−6.35 (−1.81%)");
        assert_eq!(text(67_432.0, 67_000.0), "+432.00 (+0.64%)");
        assert_eq!(text(1.00112, 1.00114), "−0.00 (−0.00%)");
        assert_eq!(text(0.5012, 0.5), "+0.0012 (+0.24%)");
        assert_eq!(text(1.0, 1.0), "0.00 (0.00%)");
    }

    #[test]
    fn the_percent_stands_alone_and_a_first_bar_has_no_change() {
        let moved = BarChange::new(&bar(5.0, 11.0), Some(10.0), Color32::WHITE);
        assert_eq!(moved.map(|c| c.text(None)).as_deref(), Some("+10.00%"));
        assert_eq!(BarChange::new(&bar(5.0, 11.0), None, Color32::WHITE), None);
        assert_eq!(
            BarChange::new(&bar(5.0, 11.0), Some(0.0), Color32::WHITE),
            None
        );
    }

    #[test]
    fn the_header_follows_the_last_bar_and_then_the_one_under_the_crosshair() {
        let mut harness = Harness::new(ChartCanvas::default());
        let named = |harness: &mut Harness| {
            harness.draw();
            let change = harness.card.last.bar_change.expect("a change");
            (change.price, change.price - change.amount)
        };
        let closes: Vec<f64> = harness.candles.iter().map(|bar| bar.close).collect();
        let last = closes.len() - 1;
        let (close, previous) = named(&mut harness);
        assert_eq!(close, closes[last]);
        assert!((previous - closes[last - 1]).abs() < 1e-9);

        harness.crosshair = Some(CrosshairInfo {
            frozen: false,
            owner_id: 1,
            x_fraction: 0.5,
            time: None,
            level: None,
        });
        harness.pointer = Some(Pos2::new(SIZE.x * 0.5, SIZE.y * 0.4));
        let (close, previous) = named(&mut harness);
        let hovered = closes
            .iter()
            .position(|value| *value == close)
            .expect("one of the bars");
        assert!(hovered < last);
        assert!((previous - closes[hovered - 1]).abs() < 1e-9);
    }

    /// Flat points, as an index or a probability history gives them: open and close alike.
    fn points(closes: &[f64]) -> Vec<Kline> {
        closes
            .iter()
            .enumerate()
            .map(|(index, &close)| Kline {
                open_time: index as i64 * 3_600_000,
                close_time: (index as i64 + 1) * 3_600_000 - 1,
                ..bar(close, close)
            })
            .collect()
    }

    /// The candles' colours on the default dark backdrop, where they are all seen.
    fn on_dark(harness: &Harness) -> BarColors {
        harness
            .card
            .bar_colors(ChartType::Candles, Color32::BLACK, Color32::WHITE)
    }

    fn drawn(harness: &mut Harness) -> BarChange {
        harness.draw();
        harness.card.last.bar_change.expect("a change")
    }

    #[test]
    fn several_outcomes_name_the_change_of_the_one_whose_probability_is_shown() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.source = DataSource::Polymarket;
        harness.candles = points(&[0.10, 0.20]);
        let line = |label: &str, color, closes: &[f64]| SeriesLine {
            label: label.to_owned(),
            color,
            candles: points(closes),
        };
        harness.card.set_series(vec![
            line("A", Color32::RED, &[0.10, 0.20]),
            line("B", Color32::GOLD, &[0.90, 0.80]),
        ]);
        let change = drawn(&mut harness);
        let leader = harness
            .card
            .leading_line()
            .map(|(line, last)| (line.label.as_str(), last.close));
        assert_eq!(leader, Some(("B", 0.80)));
        assert_eq!(change.price, 0.80);
        assert_eq!(change.text(None), "−11.11%");
        let down = on_dark(&harness).down;
        assert_eq!(change.color, down, "its line fell");
    }

    #[test]
    fn a_line_charts_drop_is_red() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.source = DataSource::CoinMarketCap;
        harness.candles = points(&[58.0, 60.0, 54.0]);
        let down = on_dark(&harness).down;
        assert_eq!(drawn(&mut harness).color, down);
    }

    /// A line market's header takes no candle from the painter, and is seen all the same.
    #[test]
    fn a_line_charts_drop_is_seen_on_a_backdrop_of_its_colour() {
        let mut canvas = ChartCanvas::default();
        canvas.background.solid = Some([255, 255, 255, 255]);
        let mut harness = Harness::new(canvas);
        harness.source = DataSource::CoinMarketCap;
        harness.candles = points(&[58.0, 60.0, 54.0]);
        harness.card.appearance_mut().bearish = Some([255, 255, 255]);
        assert_ne!(drawn(&mut harness).color, Color32::WHITE);
    }

    #[test]
    fn the_change_takes_the_colour_a_script_gives_the_bar() {
        let mut harness = Harness::new(ChartCanvas::default());
        let id = harness.card.add_pine_instance(
            None,
            "Paint",
            "//@version=6\nindicator(\"Paint\", overlay = true)\nbarcolor(color.rgb(1, 2, 3))\n",
        );
        wait_for_run(&mut harness, id);
        assert_eq!(drawn(&mut harness).color, Color32::from_rgb(1, 2, 3));
    }

    #[test]
    fn a_line_or_area_is_green_or_red_whatever_colour_its_line_is() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.candles = points(&[58.0, 60.0, 54.0]);
        let colors = on_dark(&harness);
        let style = harness.card.chart_style_mut();
        style.line.color = Some([1, 2, 3, 255]);
        style.area.line = Some([1, 2, 3, 255]);
        for chart_type in [
            ChartType::Line,
            ChartType::LineWithMarkers,
            ChartType::StepLine,
            ChartType::Area,
            ChartType::HlcArea,
        ] {
            harness.card.set_chart_type(chart_type);
            assert_eq!(drawn(&mut harness).color, colors.down, "{chart_type:?}");
        }
    }

    #[test]
    fn the_change_takes_the_colour_of_the_bars_drawn() {
        let mut harness = Harness::new(ChartCanvas::default());
        harness.card.set_chart_type(ChartType::Columns);
        harness.card.chart_style_mut().columns.up = Some([200, 100, 50, 255]);
        harness.card.chart_style_mut().columns.down = Some([200, 100, 50, 255]);
        assert_eq!(drawn(&mut harness).color, Color32::from_rgb(200, 100, 50));
    }
}
