//! The live chart's layers under the crosshair: the grid, the series, volume, the built-in
//! indicators, trend-flip markers, the last price and the time axis.

use super::overlays::SessionTag;
use super::*;
use crate::model::IndicatorConfig;
use crate::model::VOLUME_FOLLOW_ALPHA;
use crate::ui::chart::price_text::on_color;
use crate::ui::chart::series::snap_column;
use crate::ui::chart::time_tag;
use degenview_market_core::market::bucket::Grid;

/// The bars whose volume is drawn and the colours it is drawn in.
pub(super) struct VolumeBars<'a> {
    candles: &'a [Kline],
    /// The close of the bar before the first one shown, for colouring it by the previous close.
    previous_close: Option<f64>,
    up: Color32,
    down: Color32,
    by_previous_close: bool,
}

impl<'a> VolumeBars<'a> {
    /// `candles` with the volume colours `indicators` asks for. A colour picked for the volume is
    /// painted as picked; one that follows the bars (`colors`) is translucent, so the candles
    /// behind it show.
    pub(super) fn new(
        candles: &'a [Kline],
        previous_close: Option<f64>,
        colors: BarColors,
        indicators: &IndicatorConfig,
    ) -> Self {
        let follow = |bar_color: Color32| theme::with_alpha_byte(bar_color, VOLUME_FOLLOW_ALPHA);
        Self {
            candles,
            previous_close,
            up: indicators
                .volume_up
                .map_or_else(|| follow(colors.up), series::color),
            down: indicators
                .volume_down
                .map_or_else(|| follow(colors.down), series::color),
            by_previous_close: indicators.volume_by_previous_close,
        }
    }
}

impl ChartCard {
    /// The price labels and the grid lines behind the series. One tick list serves both, so a
    /// line is always on its label; the vertical lines stand on the time axis' own ticks. The
    /// grid is drawn from the scale and never feeds back into it.
    pub(super) fn draw_grid(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        scale: &PriceScale,
        style: &CanvasStyle,
        tick_xs: &[f32],
    ) {
        let AxisTicks { prices, bold, step } = scale.axis_ticks(style.price_label_gap());
        let half = style.tag_half_height();
        for (price, bold) in prices.into_iter().zip(bold) {
            let y = scale.y(price);
            if !y.is_finite() || y < plot.top() || y > plot.bottom() {
                continue;
            }
            if let Some(grid) = style.horizontal_grid {
                canvas::horizontal(painter, (plot.left(), plot.right()), y, grid);
            }
            // A label that would hang over the plot's edge waits for the scale to move.
            if y - half >= plot.top() - half && y + half <= plot.bottom() + half {
                price_text::paint_weighted(
                    painter,
                    Pos2::new(rect.right() - 7.0, y),
                    Align2::RIGHT_CENTER,
                    &scale.tick_label(self.price_format(), price, step),
                    style.price_font(),
                    style.text_color,
                    bold,
                );
            }
        }
        if let Some(grid) = style.vertical_grid {
            for x in tick_xs {
                if *x >= plot.left() && *x <= plot.right() {
                    canvas::vertical(painter, *x, (plot.top(), plot.bottom()), grid);
                }
            }
        }
    }

    pub(super) fn draw_line(
        &self,
        painter: &egui::Painter,
        candles: &[Kline],
        x_for: &dyn Fn(usize) -> f32,
        scale: &PriceScale,
        colors: BarColors,
    ) {
        if candles.len() < 2 {
            if let Some(candle) = candles.first() {
                painter.circle_filled(Pos2::new(x_for(0), scale.y(candle.close)), 2.0, colors.up);
            }
            return;
        }
        let points: Vec<Pos2> = candles
            .iter()
            .enumerate()
            .map(|(index, candle)| Pos2::new(x_for(index), scale.y(candle.close)))
            .collect();
        for (index, pair) in points.windows(2).enumerate() {
            let color = colors.segment(candles[index].close, candles[index + 1].close);
            painter.line_segment([pair[0], pair[1]], Stroke::new(1.5, color));
        }
    }

    /// Each choice as a plain line, labelled at its right end.
    pub(super) fn draw_series(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        shown: &[Kline],
        x_for: &dyn Fn(usize) -> f32,
        scale: &PriceScale,
    ) {
        let (Some(first), Some(last)) = (shown.first(), shown.last()) else {
            return;
        };
        let mut ends: Vec<(f32, &SeriesLine)> = Vec::new();
        for line in &self.series {
            let mut previous: Option<Pos2> = None;
            for candle in self
                .series_points(line)
                .filter(|candle| (first.open_time..=last.open_time).contains(&candle.open_time))
            {
                let index = shown
                    .partition_point(|shown| shown.open_time < candle.open_time)
                    .min(shown.len() - 1);
                let point = Pos2::new(x_for(index), scale.y(candle.close));
                if let Some(previous) = previous {
                    painter.line_segment([previous, point], Stroke::new(1.5, line.color));
                }
                previous = Some(point);
            }
            if let Some(end) = previous {
                ends.push((end.y, line));
            }
        }
        // Top to bottom, pushed apart so neighbouring labels do not stack, and kept in the plot.
        ends.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut top = f32::MIN;
        for (y, line) in ends {
            let y = crate::ui::kit::fit::keep_within(
                y.max(top + SERIES_LABEL_GAP),
                plot.top() + 6.0,
                plot.bottom() - 6.0,
            );
            top = y;
            let label = painter.layout_no_wrap(
                truncated(&line.label, SERIES_LABEL_CHARS),
                FontId::proportional(9.0),
                theme::text_primary(),
            );
            let text = Rect::from_min_size(
                Pos2::new(
                    plot.right() - 4.0 - label.size().x,
                    y - label.size().y / 2.0,
                ),
                label.size(),
            );
            painter.rect_filled(
                text.expand2(Vec2::new(11.0, 2.0))
                    .translate(Vec2::new(-4.0, 0.0)),
                4.0,
                theme::with_alpha(theme::surface(), 0.85),
            );
            painter.circle_filled(Pos2::new(text.left() - 6.0, y), 3.0, line.color);
            painter.galley(text.min, label, theme::text_primary());
        }
    }

    pub(super) fn draw_volume(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        x_for: &dyn Fn(usize) -> f32,
        width_for: &dyn Fn(usize) -> f32,
        bars: VolumeBars<'_>,
    ) {
        let VolumeBars {
            candles,
            previous_close,
            up,
            down,
            by_previous_close,
        } = bars;
        let peak = candles
            .iter()
            .map(|candle| candle.volume)
            .fold(0.0, f64::max);
        if peak <= 0.0 {
            return;
        }
        let pane_height = plot.height() * 0.22;
        let pane_bottom = plot.bottom();
        let ppp = painter.ctx().pixels_per_point();
        // Zoomed out far enough, several bars share a pixel column. Translucent bars painted over
        // each other would darken it, so a column shows its tallest bar once.
        let mut column: Option<(Rect, Color32)> = None;
        let paint = |(bar, color): (Rect, Color32)| painter.rect_filled(bar, 0.0, color);
        for (index, candle) in candles.iter().enumerate() {
            if candle.volume <= 0.0 {
                continue;
            }
            let height = (pane_height * (candle.volume / peak) as f32).max(1.0);
            let (left, right) = snap_column(x_for(index), width_for(index), ppp);
            let last_close = index
                .checked_sub(1)
                .map_or(previous_close, |before| Some(candles[before].close));
            let rising = chart::look::is_rising(candle, last_close, by_previous_close);
            let color = if rising { up } else { down };
            let bar = Rect::from_min_max(
                Pos2::new(left, pane_bottom - height),
                Pos2::new(right, pane_bottom),
            );
            match column.as_mut() {
                Some(shared) if shared.0.left() == left => {
                    if bar.height() > shared.0.height() {
                        *shared = (bar, color);
                    }
                }
                _ => {
                    if let Some(done) = column.replace((bar, color)) {
                        paint(done);
                    }
                }
            }
        }
        if let Some(last) = column {
            paint(last);
        }
    }

    pub(super) fn draw_ema(
        &self,
        painter: &egui::Painter,
        x_for: &dyn Fn(usize) -> f32,
        scale: &PriceScale,
        values: &[Option<f64>],
    ) {
        let stroke = Stroke::new(1.5, theme::EMA);
        let mut previous: Option<Pos2> = None;
        for (index, value) in values.iter().enumerate() {
            let Some(value) = value else { continue };
            let point = Pos2::new(x_for(index), scale.y(*value));
            if let Some(previous) = previous {
                painter.line_segment([previous, point], stroke);
            }
            previous = Some(point);
        }
    }

    pub(super) fn draw_bollinger(
        &self,
        painter: &egui::Painter,
        x_for: &dyn Fn(usize) -> f32,
        scale: &PriceScale,
        bands: &BollingerSeries,
    ) {
        let mut upper_points = Vec::new();
        let mut lower_points = Vec::new();
        for index in 0..bands.upper.len() {
            if let (Some(upper), Some(lower)) = (bands.upper[index], bands.lower[index]) {
                let x = x_for(index);
                upper_points.push(Pos2::new(x, scale.y(upper)));
                lower_points.push(Pos2::new(x, scale.y(lower)));
            }
        }
        if upper_points.len() < 2 {
            return;
        }

        // Tint the channel as a strip of quads. One `PathShape` around the whole band is a
        // concave polygon, which egui fills as a fan from its first vertex, so it paints
        // spokes from the far-left point to every other vertex.
        let tint = theme::with_alpha_byte(theme::BOLLINGER, 26);
        let mut channel = egui::epaint::Mesh::default();
        for (upper, lower) in upper_points.iter().zip(&lower_points) {
            channel.colored_vertex(*upper, tint);
            channel.colored_vertex(*lower, tint);
        }
        for column in 0..(upper_points.len() as u32 - 1) {
            let top = column * 2;
            channel.add_triangle(top, top + 1, top + 2);
            channel.add_triangle(top + 1, top + 3, top + 2);
        }
        painter.add(egui::Shape::mesh(channel));

        let rail = Stroke::new(1.0, theme::with_alpha_byte(theme::BOLLINGER, 180));
        for pair in upper_points.windows(2) {
            painter.line_segment([pair[0], pair[1]], rail);
        }
        for pair in lower_points.windows(2) {
            painter.line_segment([pair[0], pair[1]], rail);
        }

        let mut previous: Option<Pos2> = None;
        for (index, value) in bands.middle.iter().enumerate() {
            let Some(value) = value else { continue };
            let point = Pos2::new(x_for(index), scale.y(*value));
            if let Some(previous) = previous {
                painter.add(egui::Shape::dashed_line(
                    &[previous, point],
                    Stroke::new(1.0, theme::with_alpha_byte(theme::BOLLINGER, 115)),
                    4.0,
                    3.0,
                ));
            }
            previous = Some(point);
        }
    }

    /// Labelled up/down triangles at confirmed Supertrend regime changes. Each marker (triangle
    /// plus "Bullish"/"Bearish" pill) is clamped inside the plot so a flip at a price extreme
    /// stays readable.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_trend_flips(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        x_for: &dyn Fn(usize) -> f32,
        scale: &PriceScale,
        candles: &[Kline],
        flips: &[Option<bool>],
        colors: BarColors,
    ) {
        let half = TREND_FLIP_MARKER_SIZE / 2.0;
        for (index, flip) in flips.iter().enumerate() {
            let Some(bullish) = *flip else { continue };
            let Some(candle) = candles.get(index) else {
                continue;
            };
            let x = x_for(index);
            let color = colors.side(bullish);
            let galley = painter.layout_no_wrap(
                if bullish {
                    tr!("Bullish")
                } else {
                    tr!("Bearish")
                }
                .to_owned(),
                FontId::proportional(TREND_FLIP_LABEL_FONT_SIZE),
                Color32::WHITE,
            );
            let label_size = galley.size() + TREND_FLIP_LABEL_PAD * 2.0;
            let group_height = TREND_FLIP_MARKER_SIZE + TREND_FLIP_LABEL_GAP + label_size.y;
            let price_y = scale.y(if bullish { candle.low } else { candle.high });
            let raw_center = if bullish {
                price_y + TREND_FLIP_MARKER_GAP + group_height / 2.0
            } else {
                price_y - TREND_FLIP_MARKER_GAP - group_height / 2.0
            };
            let (Some(group_center), Some(label_center_x)) = (
                contained_center(raw_center, plot.top(), plot.bottom(), group_height),
                contained_center(x, plot.left(), plot.right(), label_size.x),
            ) else {
                continue;
            };
            // The triangle sits on the candle's side of the group, the label beyond it.
            let side = if bullish { 1.0 } else { -1.0 };
            let triangle_y = group_center - side * (group_height - TREND_FLIP_MARKER_SIZE) / 2.0;
            let label_y = group_center + side * (group_height - label_size.y) / 2.0;
            let points = if bullish {
                vec![
                    Pos2::new(x, triangle_y - half),
                    Pos2::new(x - half, triangle_y + half),
                    Pos2::new(x + half, triangle_y + half),
                ]
            } else {
                vec![
                    Pos2::new(x, triangle_y + half),
                    Pos2::new(x - half, triangle_y - half),
                    Pos2::new(x + half, triangle_y - half),
                ]
            };
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));

            let pill = Rect::from_center_size(Pos2::new(label_center_x, label_y), label_size);
            painter.rect_filled(pill, label_size.y / 2.0, color);
            painter.galley(pill.min + TREND_FLIP_LABEL_PAD, galley, Color32::WHITE);
        }
    }

    /// The last price: a dotted line across the plot and a tag on the axis, which carries the
    /// time the forming bar has left on a second row when there is a `countdown`. The canvas can
    /// hide the line and the price, not the countdown with them. Returns where the tag stands, so
    /// what else sits on the axis keeps clear of it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_last_price(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        scale: &PriceScale,
        candles: &[Kline],
        constructed_last: Option<&Kline>,
        countdown: Option<Countdown>,
        style: &CanvasStyle,
        colors: BarColors,
    ) -> Option<TagBand> {
        // A price-based chart's own last close is not what the market last traded at: it gets its
        // own dashed line and an outlined tag, and the solid tag stays the market's.
        if let Some(bar) = constructed_last {
            let y = scale.y(bar.close);
            if plot.y_range().contains(y) {
                let tint = theme::text_secondary();
                if style.last_price_line.is_some() {
                    painter.extend(Shape::dashed_line(
                        &[Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                        Stroke::new(1.0, tint.gamma_multiply(0.7)),
                        3.0,
                        3.0,
                    ));
                }
                if style.last_price_label {
                    let half = style.tag_half_height();
                    let tag = Rect::from_min_max(
                        Pos2::new(plot.right() + 3.0, y - half),
                        Pos2::new(rect.right() - 3.0, y + half),
                    );
                    painter.rect_stroke(tag, 3.0, Stroke::new(1.0, tint), StrokeKind::Inside);
                    price_text::paint(
                        painter,
                        tag.center(),
                        Align2::CENTER_CENTER,
                        &scale.tag_label(self.price_format(), bar.close),
                        style.price_font(),
                        tint,
                    );
                }
            }
        }
        let last = candles.last()?;
        let y = scale.y(last.close);
        if !plot.y_range().contains(y) {
            return None;
        }
        let previous_close = candles
            .len()
            .checked_sub(2)
            .map(|before| candles[before].close);
        let color = colors.of(last, previous_close);
        // The line and its tag keep their default colours by default, so the default look is
        // unchanged; an explicitly picked colour overrides both at once.
        let line_color = style
            .last_price_line_color_override
            .unwrap_or(color.gamma_multiply(0.65));
        let tag_color = style.last_price_line_color_override.unwrap_or(color);
        // Dotted, so the line that follows the price reads apart from the grid and the drawings.
        if let Some(line_style) = &style.last_price_line {
            canvas::horizontal(
                painter,
                (plot.left(), plot.right()),
                y,
                canvas::LineStyle {
                    stroke: Stroke::new(line_style.stroke.width, line_color),
                    dash: line_style.dash,
                },
            );
        }
        let price = style
            .last_price_label
            .then(|| scale.tag_label(self.price_format(), last.close));
        Self::paint_last_price_tag(painter, plot, rect, y, price, countdown, tag_color, style)
    }

    /// The highest and the lowest price in view: each has an optional tag on the price axis and an
    /// optional line across the plot. Painted before the candles, so neither covers them.
    pub(super) fn draw_extreme_prices(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        scale: &PriceScale,
        candles: &[Kline],
        style: &CanvasStyle,
    ) {
        let mut max_price: Option<f64> = None;
        let mut min_price: Option<f64> = None;
        for bar in candles {
            if max_price.is_none_or(|value| bar.high > value) {
                max_price = Some(bar.high);
            }
            if min_price.is_none_or(|value| bar.low < value) {
                min_price = Some(bar.low);
            }
        }
        if let Some(price) = max_price {
            self.paint_extreme(
                painter,
                plot,
                rect,
                scale,
                price,
                style.max_price_label,
                style.max_price_line,
                style.max_price_line_color_override,
                style,
            );
        }
        if let Some(price) = min_price {
            self.paint_extreme(
                painter,
                plot,
                rect,
                scale,
                price,
                style.min_price_label,
                style.min_price_line,
                style.min_price_line_color_override,
                style,
            );
        }
    }

    /// One extreme price: its line across the plot and its tag on the axis.
    #[allow(clippy::too_many_arguments)]
    fn paint_extreme(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        scale: &PriceScale,
        price: f64,
        label_on: bool,
        line: Option<canvas::LineStyle>,
        color_override: Option<Color32>,
        style: &CanvasStyle,
    ) {
        let y = scale.y(price);
        if !plot.y_range().contains(y) {
            return;
        }
        // Line colour: user override if picked, else theme text softened with gamma
        // (0.65 is a brightness multiplier, not alpha), matching the last price line treatment.
        let line_color = color_override.unwrap_or(style.text_color.gamma_multiply(0.65));
        // Tag colour: user override if picked, else full theme text for readability.
        let tag_color = color_override.unwrap_or(style.text_color);
        if let Some(line_style) = line {
            canvas::horizontal(
                painter,
                (plot.left(), plot.right()),
                y,
                canvas::LineStyle {
                    stroke: Stroke::new(line_style.stroke.width, line_color),
                    dash: line_style.dash,
                },
            );
        }
        if label_on {
            self.paint_extreme_tag(painter, plot, rect, scale, y, price, tag_color, style);
        }
    }

    /// The tag on the price axis for one extreme price: a stroked outline and centred text.
    #[allow(clippy::too_many_arguments)]
    fn paint_extreme_tag(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        scale: &PriceScale,
        y: f32,
        price: f64,
        color: Color32,
        style: &CanvasStyle,
    ) {
        let half = style.tag_half_height();
        let tag = Rect::from_min_max(
            Pos2::new(plot.right() + 3.0, y - half),
            Pos2::new(rect.right() - 3.0, y + half),
        );
        painter.rect_filled(tag, 3.0, color);
        price_text::paint(
            painter,
            tag.center(),
            Align2::CENTER_CENTER,
            &scale.tag_label(self.price_format(), price),
            style.price_font(),
            on_color(color),
        );
    }

    /// The solid tag on the axis beside the last price's line at `y`: the `price`, the `countdown`,
    /// or both on two rows. None of the two, no tag.
    #[allow(clippy::too_many_arguments)]
    fn paint_last_price_tag(
        painter: &egui::Painter,
        plot: Rect,
        rect: Rect,
        y: f32,
        price: Option<String>,
        countdown: Option<Countdown>,
        color: Color32,
        style: &CanvasStyle,
    ) -> Option<TagBand> {
        if price.is_none() && countdown.is_none() {
            return None;
        }
        let half = style.tag_half_height();
        // The price stays on the line it is the price of; the countdown hangs under it, or over
        // it where the plot ends too soon for a second row. Alone, it takes the line itself. Both
        // rows start at the same left edge, the widest of the two centred in the tag.
        let pitch = if price.is_some() && countdown.is_some() {
            style.countdown_pitch()
        } else {
            0.0
        };
        let below = y + half + pitch <= plot.bottom();
        let (top, bottom) = if below {
            (y - half, y + half + pitch)
        } else {
            (y - half - pitch, y + half)
        };
        let ink = on_color(color);
        let rows = [
            price.map(|price| (price, y)),
            countdown
                .map(|countdown| (countdown.text(), if below { y + pitch } else { y - pitch })),
        ];
        let laid_out: Vec<_> = rows
            .into_iter()
            .flatten()
            .map(|(text, row_y)| {
                (
                    price_text::PriceText::new(painter, &text, style.price_font(), ink),
                    row_y,
                    text,
                )
            })
            .collect();
        let lines: Vec<&str> = laid_out.iter().map(|(_, _, line)| line.as_str()).collect();
        let tag = price_text::axis_tag(
            painter,
            (plot.right(), rect.right()),
            (top, bottom),
            &lines,
            &style.price_font(),
        );
        painter.rect_filled(tag, 3.0, color);
        let shown = laid_out
            .iter()
            .fold(0.0f32, |widest, (text, _, _)| widest.max(text.size().x));
        let left = tag.center().x - shown / 2.0;
        for (text, row_y, _) in &laid_out {
            text.paint(painter, Align2::LEFT_CENTER, Pos2::new(left, *row_y));
        }
        Some(TagBand {
            top,
            bottom,
            left: tag.left(),
        })
    }

    /// The "D" beside the last price's `tag`, on the line at `y`: the price is published late.
    pub(super) fn paint_delay_chip(
        painter: &egui::Painter,
        tag: TagBand,
        y: f32,
        style: &CanvasStyle,
    ) {
        let half = style.tag_half_height();
        let ink = on_color(theme::ORANGE);
        let letter = painter.layout_no_wrap(
            crate::model::labels::delay_badge().to_owned(),
            style.price_font(),
            ink,
        );
        let chip = Rect::from_min_max(
            Pos2::new(tag.left - letter.size().x - 10.0, y - half),
            Pos2::new(tag.left - 2.0, y + half),
        );
        painter.rect_filled(chip, 3.0, theme::ORANGE);
        painter.galley(chip.center() - letter.size() / 2.0, letter, ink);
    }

    /// The dotted line of an extended-hours price, in the session's colour. Returns the tag
    /// it wants on the axis, which is placed with the others ([`Self::paint_overlay_tags`]).
    pub(super) fn draw_extended_line(
        &self,
        painter: &egui::Painter,
        plot: Rect,
        scale: &PriceScale,
        extended: Option<ExtendedQuote>,
    ) -> Option<SessionTag> {
        let extended = extended?;
        let y = scale.y(extended.price);
        if !plot.y_range().contains(y) {
            return None;
        }
        let color = theme::extended_session(extended.session);
        canvas::horizontal(
            painter,
            (plot.left(), plot.right()),
            y,
            canvas::LineStyle {
                stroke: Stroke::new(1.0, color.gamma_multiply(0.65)),
                dash: crate::model::chart::kind::LineDash::Dotted,
            },
        );
        Some(SessionTag {
            y,
            color,
            price: scale.tag_label(self.price_format(), extended.price),
            name: crate::model::labels::extended_tag(extended.session),
        })
    }

    /// A bar's time as the chart writes it in its readouts and on its marker: the words of the
    /// time-axis tag ([`time_tag::text`]).
    pub(super) fn time_text(&self, epoch_ms: i64, grid: Grid) -> String {
        time_tag::text(epoch_ms, self.timeframe, grid, moment_format::active())
    }

    /// Whether the candles are shorter than a minute, so times carry their seconds.
    pub(super) fn shows_seconds(&self) -> bool {
        self.timeframe.is_some_and(Timeframe::is_subminute)
    }

    /// The time labels, on the bars the vertical grid stands on: the heaviest on screen bold.
    pub(super) fn draw_time_axis(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        labels: &[TimeLabel],
        x_for: &dyn Fn(usize) -> f32,
        plot_right: f32,
        style: &CanvasStyle,
    ) {
        let y = rect.bottom() - style.time_axis_height() / 2.0;
        for label in labels {
            let x = x_for(label.index);
            // A label that would hang over the plot's right edge waits for the chart to move, as a
            // price label does at the plot's top and bottom: it would run into the price axis and
            // the scale button in the corner. So does one cut by the left edge.
            let text = price_text::PriceText::weighted(
                painter,
                &label.text,
                style.time_font(),
                style.text_color,
                label.bold,
            );
            let half = text.size().x / 2.0;
            if x + half > plot_right || x - half < rect.left() {
                continue;
            }
            text.paint(painter, Align2::CENTER_CENTER, Pos2::new(x, y));
        }
    }
}

const TREND_FLIP_MARKER_SIZE: f32 = 7.0;
const TREND_FLIP_MARKER_GAP: f32 = 4.0;
const TREND_FLIP_LABEL_FONT_SIZE: f32 = 10.5;
const TREND_FLIP_LABEL_PAD: Vec2 = Vec2::new(5.0, 2.0);
const TREND_FLIP_LABEL_GAP: f32 = 2.0;

/// `center` moved so an item `length` long stays within `lower..=upper`, or `None` when it does
/// not fit at all.
pub(super) fn contained_center(center: f32, lower: f32, upper: f32, length: f32) -> Option<f32> {
    let (low, high) = (lower + length / 2.0, upper - length / 2.0);
    (length >= 0.0 && low <= high).then(|| center.clamp(low, high))
}
