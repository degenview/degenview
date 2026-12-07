//! The IBKR fills: at the bar each fill's moment falls in, a small arrow with the price it was made
//! at — under the price for a buy, over it for a sell, pointing to the right either way. They answer
//! what the cost-basis line cannot — when the position was built, and at what prices — so they carry
//! no pointer behaviour and no menu: the IBKR tab is where a statement is read, and where a wrong one
//! is refreshed.
//!
//! The fills are the statement's, not a live feed: an arrow moves when a new statement is read, and
//! nowhere else.

use super::frame::FrameData;
use super::*;
use crate::model::chart::events;
use degenview_broker_core::TradeSide;
use eframe::egui::{pos2, vec2};

/// The arrow's head: how long it is, half its height, and the line running into it.
const HEAD: f32 = 10.5;
const HEAD_HALF: f32 = 5.25;
const TAIL: f32 = 9.0;
/// The weight of the line, as heavy as the chart's own.
const WEIGHT: f32 = 1.5;
/// The room the head leaves the price it points at.
const GAP: f32 = 1.5;
/// The price beside the arrow: its text, the padding either side, and the pill it stands in.
const FONT: f32 = 10.5;
const PAD_X: f32 = 6.0;
const PILL_HEIGHT: f32 = 15.0;
/// How far the arrow stands off its price: clear of the head and of the price's pill both.
const ROW: f32 = GAP + PILL_HEIGHT / 2.0;
/// Fills of one side that land within this of one another are one arrow: at a zoom that leaves no
/// room between them they would otherwise be drawn over one another. Vertically, a fill at another
/// price stays its own arrow.
const MERGE_X: f32 = 1.0;
const MERGE_Y: f32 = 9.0;

/// One fill to paint: a side at one place on the plot, in points, and the price it was made at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Arrow {
    pub x: f32,
    pub y: f32,
    pub quantity: f64,
    pub price: f64,
    pub side: TradeSide,
}

/// One arrow laid out: the line and head of it, and — where the plot leaves room — the price beside
/// them, in a pill whose corner is `PAD_X` out from the text's own.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mark {
    pub side: TradeSide,
    pub line: [Pos2; 2],
    pub head: [Pos2; 3],
    pub label: Option<(String, Rect)>,
}

impl ChartCard {
    /// The arrows of this statement's fills of this chart's market, where each lies this frame.
    /// Empty for a chart that is not a market, a statement with no fills of it, and a fill the plot
    /// has no room for.
    pub(super) fn trade_arrows(&self, data: &FrameData, view: &View, plot: Rect) -> Vec<Arrow> {
        if self.ibkr_trades.is_empty() || !self.broker_marks.trades {
            return Vec::new();
        }
        let Some(calendar) = self.calendar(data) else {
            return Vec::new();
        };
        // A type that closes its bars by price movement has bars of its own: a fill's moment names
        // a candle, which went into one of them.
        let by_price = data
            .constructed
            .filter(|built| !built.series.chart_type.is_time_based());
        // A fill inside its bar moves across the candle's own ink, not the whole slot, so the head
        // never stands in the gap beside the candle.
        let ink = candle_ink(view.slot_width);
        let mut arrows: Vec<Arrow> = self
            .ibkr_trades
            .iter()
            .filter_map(|trade| {
                let (source, inside) = moment::bar_of_moment(trade.at_ms, data.candles, calendar)?;
                let (bar, inside) = match by_price {
                    Some(built) => (events::constructed_bar_of(source, &built.series.bars)?, 0.5),
                    None => (source, inside),
                };
                let y = view.scale.y(trade.price);
                if !y.is_finite() || !plot.y_range().contains(y) {
                    return None;
                }
                let across = 0.5 + (inside - 0.5) * ink;
                let x = moment::x_of(plot, view, bar as f32 + across);
                (plot.left()..=plot.right()).contains(&x).then_some(Arrow {
                    x,
                    y,
                    quantity: trade.quantity,
                    price: trade.price,
                    side: trade.side,
                })
            })
            .collect();
        arrows.sort_by(|left, right| left.x.total_cmp(&right.x));
        merged(arrows)
    }
}

/// What share of its slot a candle's body takes: a fill at either end of its bar lands on the
/// candle's ink, which is narrower than the slot once the candles have room between them.
fn candle_ink(slot_width: f32) -> f32 {
    if slot_width <= 0.0 {
        return 1.0;
    }
    2.0 * series::candle_half_width(slot_width) / slot_width
}

/// Draws the arrows over `plot`: `[100 x 187.40] --->` at each fill, under the price for a buy and over it
/// for a sell, so the arrow never covers the candle it came from.
pub(in crate::ui) fn paint(
    painter: &egui::Painter,
    plot: Rect,
    arrows: &[Arrow],
    format: PriceFormat,
) {
    let painter = painter.with_clip_rect(plot);
    let font = FontId::proportional(FONT);
    // Measured by the painter itself, so a pill is as wide as the price drawn in it.
    let marks = marks(arrows, plot, format, |text| {
        painter
            .layout_no_wrap(text.to_owned(), font.clone(), theme::UP)
            .size()
            .x
    });
    for mark in marks {
        let colour = colour(mark.side);
        if let Some((text, pill)) = mark.label {
            // The plot's own backdrop under the tint, so a price over a candle still reads.
            painter.rect_filled(pill, 3.0, theme::with_alpha(theme::surface(), 0.75));
            painter.rect_filled(pill, 3.0, theme::with_alpha(colour, 0.14));
            painter.text(
                pos2(pill.left() + PAD_X, pill.center().y),
                Align2::LEFT_CENTER,
                text,
                font.clone(),
                colour,
            );
        }
        painter.line_segment(mark.line, Stroke::new(WEIGHT, colour));
        painter.add(Shape::convex_polygon(
            mark.head.to_vec(),
            colour,
            Stroke::NONE,
        ));
    }
}

/// Where each arrow's line, head and price go, and which prices are left out for want of room: one
/// that would hang past the plot, or stand over an arrow and its price. `measure` is handed to an
/// arrow's price text, so a caller that lays the text out and a test that counts it both place the
/// arrow the same way. `arrows` runs left to right, as [`merged`] leaves it.
fn marks(
    arrows: &[Arrow],
    plot: Rect,
    format: PriceFormat,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::with_capacity(arrows.len());
    // What the arrows laid out so far hold, price and line both.
    let mut taken: Vec<Rect> = Vec::with_capacity(arrows.len());
    for arrow in arrows {
        // Under the price for a buy and over it for a sell: the candle the fill made stays clear.
        let y = match arrow.side {
            TradeSide::Buy => arrow.y + ROW,
            TradeSide::Sell => arrow.y - ROW,
        };
        // Either side points to the right, its head on the bar itself, so the newest fill is not
        // drawn past the plot's right edge.
        let back = arrow.x - HEAD;
        let text = format!(
            "{} x {}",
            shares(arrow.quantity),
            format.format(arrow.price)
        );
        let half = PILL_HEIGHT / 2.0;
        let width = measure(&text) + 2.0 * PAD_X;
        // The price stands before the tail, or after the head where the place before it is taken: an
        // arrow that names its price says more than one that only repeats a place taken already.
        let label = [back - TAIL - GAP - width, arrow.x + GAP]
            .into_iter()
            .map(|left| Rect::from_min_size(pos2(left, y - half), vec2(width, PILL_HEIGHT)))
            .find(|pill| {
                plot.contains_rect(*pill) && taken.iter().all(|used| !used.intersects(*pill))
            });
        let mut held = Rect::from_min_max(pos2(back - TAIL, y - half), pos2(arrow.x, y + half));
        let label = label.map(|pill| {
            held = held.union(pill);
            (text, pill)
        });
        taken.push(held);
        marks.push(Mark {
            side: arrow.side,
            line: [pos2(back - TAIL, y), pos2(back, y)],
            head: [
                pos2(arrow.x, y),
                pos2(back, y - HEAD_HALF),
                pos2(back, y + HEAD_HALF),
            ],
            label,
        });
    }
    marks
}

/// Shares as the statement holds them: `120`, `40.5`, never `100.0000`.
fn shares(quantity: f64) -> String {
    let text = format!("{quantity:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What a buy and a sell are drawn in: the chart's own up and down, as a candle uses them.
fn colour(side: TradeSide) -> egui::Color32 {
    match side {
        TradeSide::Buy => theme::UP,
        TradeSide::Sell => theme::DOWN,
    }
}

/// One arrow per place: the fills of one side that would cover one another are one arrow, naming the
/// price of the last of them.
fn merged(sorted: Vec<Arrow>) -> Vec<Arrow> {
    let mut arrows: Vec<Arrow> = Vec::with_capacity(sorted.len());
    for arrow in sorted {
        match arrows.last_mut() {
            Some(last)
                if last.side == arrow.side
                    && (last.x - arrow.x).abs() < MERGE_X
                    && (last.y - arrow.y).abs() < MERGE_Y =>
            {
                last.x = arrow.x;
                last.y = arrow.y;
                last.quantity = arrow.quantity;
                last.price = arrow.price;
            }
            _ => arrows.push(arrow),
        }
    }
    arrows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fill at either end of its bar lands on the candle's ink, inside the slot, and one on a slot
    /// too narrow for a gap keeps the whole slot.
    #[test]
    fn a_fill_inside_its_bar_stays_on_the_candle() {
        let slot = 20.0;
        let ink = candle_ink(slot);
        assert!(ink < 1.0, "a slot with room between the candles: {ink}");
        let across = |inside: f32| 0.5 + (inside - 0.5) * ink;
        let half = series::candle_half_width(slot);
        let offset = |inside: f32| (across(inside) - 0.5) * slot;
        assert!((offset(0.0) + half).abs() < 1e-4, "the body's left edge");
        assert!((offset(1.0) - half).abs() < 1e-4, "its right edge");
        assert_eq!(
            across(0.5),
            0.5,
            "the middle of the bar is the candle's own"
        );
        assert_eq!(candle_ink(2.0), 1.0, "no gap to keep the head out of");
        assert_eq!(candle_ink(0.0), 1.0);
    }

    /// A fill at `(x, y)` in points, made at `price`.
    fn arrow(x: f32, y: f32, price: f64, side: TradeSide) -> Arrow {
        Arrow {
            x,
            y,
            quantity: 100.0,
            price,
            side,
        }
    }

    /// Six points a character, as the painter lays a price out.
    fn measure(text: &str) -> f32 {
        text.len() as f32 * 6.0
    }

    fn plot() -> Rect {
        Rect::from_min_size(pos2(100.0, 40.0), vec2(400.0, 300.0))
    }

    /// The arrows as they are drawn on [`plot`].
    fn laid(arrows: &[Arrow]) -> Vec<Mark> {
        marks(arrows, plot(), PriceFormat::AUTO, measure)
    }

    #[test]
    fn a_hidden_trade_mark_draws_no_arrow() {
        use crate::ui::chart::card::canvas_tests::Harness;
        use degenview_broker_core::{AssetCategory, Trade};
        let harness = Harness::new(crate::model::ChartCanvas::default());
        let candles = harness.candles.clone();
        let indicators = harness.indicators;
        let mut card = harness.card;
        card.set_ibkr_trades(Arc::from(
            vec![Trade {
                account: "U1234567".to_owned(),
                conid: Some(26_576_808),
                symbol: "AAPL".to_owned(),
                category: AssetCategory::Stock,
                currency: "USD".to_owned(),
                side: TradeSide::Buy,
                quantity: 100.0,
                price: candles[260].close,
                at_ms: candles[260].open_time + 20 * 60_000,
            }]
            .into_boxed_slice(),
        ));
        let view = card
            .view(
                card.framing(),
                &candles,
                (plot(), 0.0),
                PriceScaleMode::Regular,
                ChartType::Candles,
            )
            .expect("a view of the candles");
        let data = FrameData {
            symbol: "BTCUSDT",
            source: harness.source,
            line: false,
            chart_type: ChartType::Candles,
            scale_mode: PriceScaleMode::Regular,
            candles: &candles,
            bars: &candles,
            constructed: None,
            outputs: &[],
            indicators: &indicators,
            scripts: None,
            frozen_declared: None,
            countdown: None,
            extended: None,
            delay: None,
        };
        assert_eq!(card.trade_arrows(&data, &view, plot()).len(), 1);
        card.toggle_broker_mark(crate::model::BrokerMark::Trades);
        assert!(
            card.trade_arrows(&data, &view, plot()).is_empty(),
            "hidden, the statement's fills are not laid out at all"
        );
        // The data stays, so showing the mark again needs no new statement.
        assert_eq!(card.ibkr_trades().len(), 1);
    }

    #[test]
    fn fills_that_would_cover_one_another_are_one_arrow() {
        let buy = |x: f32, y: f32| arrow(x, y, 187.4, TradeSide::Buy);
        let sell = |x: f32, y: f32| arrow(x, y, 187.4, TradeSide::Sell);
        let arrows = merged(vec![
            buy(10.0, 100.0),
            buy(10.4, 100.0),
            buy(10.6, 130.0),
            sell(10.6, 100.0),
            buy(40.0, 100.0),
        ]);
        // Two buys on one spot, a third at another price, and a sell of its own side.
        assert_eq!(arrows.len(), 4, "{arrows:#?}");
        assert_eq!(arrows[0].price, 187.4);
    }

    #[test]
    fn the_one_arrow_of_a_merged_pair_names_the_last_fill() {
        let arrows = merged(vec![
            arrow(10.0, 100.0, 187.4, TradeSide::Buy),
            arrow(10.4, 100.2, 188.6, TradeSide::Buy),
        ]);
        assert_eq!(arrows.len(), 1, "{arrows:#?}");
        assert_eq!(arrows[0].x, 10.4);
        assert_eq!(arrows[0].price, 188.6, "the fill the arrow stands on");
    }

    #[test]
    fn a_buy_stands_below_its_price_and_a_sell_above_it() {
        let marks = laid(&[
            arrow(300.0, 200.0, 187.4, TradeSide::Buy),
            arrow(500.0, 200.0, 187.4, TradeSide::Sell),
        ]);
        assert_eq!(marks[0].line[0].y, 200.0 + ROW, "a buy, under the price");
        assert_eq!(marks[0].head[0].y, 200.0 + ROW);
        assert_eq!(marks[1].line[1].y, 200.0 - ROW, "a sell, over it");
        assert_eq!(marks[1].head[0].y, 200.0 - ROW);
        // The head is the taller of the two: it clears the price it points at.
        assert!(marks[0].line[0].y - HEAD_HALF > 200.0);
        assert!(marks[1].line[0].y + HEAD_HALF < 200.0);
    }

    #[test]
    fn the_head_lands_on_the_bar_and_the_price_stands_before_the_tail() {
        let marks = laid(&[arrow(300.0, 200.0, 1234.5, TradeSide::Buy)]);
        let mark = &marks[0];
        assert_eq!(mark.head[0].x, 300.0, "the tip points at the bar itself");
        assert_eq!(mark.line[1].x, 300.0 - HEAD);
        assert_eq!(mark.line[0].x, 300.0 - HEAD - TAIL);
        let (text, pill) = mark.label.clone().expect("room for the price");
        assert_eq!(text, format!("100 x {}", PriceFormat::AUTO.format(1234.5)));
        assert_eq!(pill.right(), 300.0 - HEAD - TAIL - GAP);
        assert_eq!(pill.height(), PILL_HEIGHT);
        assert!(pill.left() < mark.line[0].x, "left of the line it names");
    }

    /// A fill at the plot's left edge has no room before it: the price stands after the head.
    #[test]
    fn a_price_with_no_room_before_it_stands_after_the_head() {
        let x = plot().left() + HEAD + TAIL + 10.0;
        let marks = laid(&[arrow(x, 200.0, 187.4, TradeSide::Buy)]);
        assert_eq!(marks[0].head[0].x, x, "the arrow marks the fill either way");
        let (_, pill) = marks[0].label.clone().expect("room after the head");
        assert_eq!(pill.left(), x + GAP);
    }

    /// Two fills a bar apart: the first takes the place before its arrow, so the second names its own
    /// price after the head rather than over the first.
    #[test]
    fn a_price_whose_place_is_taken_stands_after_the_head() {
        let marks = laid(&[
            arrow(300.0, 200.0, 187.4, TradeSide::Buy),
            arrow(310.0, 200.0, 188.6, TradeSide::Buy),
        ]);
        let (text, first) = marks[0].label.clone().expect("the first, before its arrow");
        assert_eq!(text, format!("100 x {}", PriceFormat::AUTO.format(187.4)));
        assert_eq!(first.right(), 300.0 - HEAD - TAIL - GAP);
        let (text, second) = marks[1].label.clone().expect("the second, after its head");
        assert_eq!(text, format!("100 x {}", PriceFormat::AUTO.format(188.6)));
        assert_eq!(second.left(), 310.0 + GAP);
        assert!(
            !first.intersects(second),
            "one price does not cover another"
        );
    }

    /// A fill far enough from the one before it keeps the place before its arrow.
    #[test]
    fn a_price_with_room_before_it_takes_it() {
        let marks = laid(&[
            arrow(200.0, 200.0, 187.4, TradeSide::Buy),
            arrow(400.0, 200.0, 188.6, TradeSide::Buy),
        ]);
        assert!(marks.iter().all(|mark| mark.label.is_some()), "{marks:#?}");
        let (_, second) = marks[1].label.clone().expect("its own place");
        assert_eq!(second.right(), 400.0 - HEAD - TAIL - GAP);
    }

    /// A fill at another price has a row of its own, however near it stands in time.
    #[test]
    fn another_price_row_keeps_its_own_price() {
        let marks = laid(&[
            arrow(300.0, 200.0, 187.4, TradeSide::Buy),
            arrow(310.0, 200.0 + PILL_HEIGHT + 1.0, 188.6, TradeSide::Buy),
        ]);
        assert!(marks.iter().all(|mark| mark.label.is_some()), "{marks:#?}");
    }

    /// A fill whose price row leaves the plot keeps its arrow and loses its price.
    #[test]
    fn a_price_that_would_leave_the_plot_is_left_out() {
        let marks = laid(&[arrow(300.0, plot().bottom(), 187.4, TradeSide::Buy)]);
        assert!(
            marks[0].label.is_none(),
            "a buy at the plot's foot: {marks:#?}"
        );
        let marks = laid(&[arrow(300.0, plot().top(), 187.4, TradeSide::Sell)]);
        assert!(marks[0].label.is_none(), "a sell at its top: {marks:#?}");
    }

    /// Where neither side of an arrow has room, the arrow marks its fill alone.
    #[test]
    fn a_price_with_room_on_neither_side_is_left_out() {
        let right = plot().right();
        let marks = laid(&[
            arrow(right - 60.0, 200.0, 187.4, TradeSide::Buy),
            arrow(right - 2.0, 200.0, 188.6, TradeSide::Buy),
        ]);
        assert!(marks[0].label.is_some(), "{marks:#?}");
        assert!(
            marks[1].label.is_none(),
            "no room before it, none past the plot: {marks:#?}"
        );
    }

    /// Pictures of the fills beside the cost-basis line, to look at. Run by hand with
    /// `DEGENVIEW_GALLERY_DIR` set:
    /// `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib gallery_of_ibkr_fills -- --ignored`
    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_ibkr_fills() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        use crate::ui::chart::card::canvas_tests::{Harness, SIZE};
        use crate::ui::theme::AppTheme;
        use degenview_broker_core::{AssetCategory, Trade};
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut harness = Harness::new(crate::model::ChartCanvas::default());
            let bars = harness.candles.clone();
            // Two days of fills: single buys and sells, a pair on one bar, and two a bar apart.
            let fills: Vec<Trade> = [
                (270, TradeSide::Buy),
                (280, TradeSide::Sell),
                (288, TradeSide::Buy),
                (289, TradeSide::Buy),
                (296, TradeSide::Sell),
            ]
            .into_iter()
            .map(|(index, side)| Trade {
                account: "U1234567".to_owned(),
                conid: Some(26_576_808),
                symbol: "AAPL".to_owned(),
                category: AssetCategory::Stock,
                currency: "USD".to_owned(),
                side,
                quantity: 100.0,
                price: bars[index].close,
                at_ms: bars[index].open_time + 20 * 60_000,
            })
            .collect();
            harness
                .card
                .set_ibkr_trades(Arc::from(fills.into_boxed_slice()));
            harness.card.set_cost_basis(Some(bars[260].close));
            let mut screen = Screen::new(SIZE);
            crate::ui::theme::apply(&screen.ctx, app_theme);
            let mut draw = |screen: &mut Screen| {
                let (card, candles) = (&mut harness.card, &harness.candles);
                let (indicators, source) = (&harness.indicators, harness.source);
                screen.run(Vec::new(), |ui| {
                    let mut drawing =
                        crate::ui::DrawingFrame::new(&[], crate::model::Tool::Cursor, None, 1)
                            .with_view(Timeframe::HOUR_1, false);
                    let mut replay = crate::ui::replay::overlay::ReplayChartFrame {
                        selecting: false,
                        active: false,
                        picked_ms: None,
                        picked_range: None,
                    };
                    card.body(
                        ui,
                        "AAPL",
                        candles,
                        false,
                        None,
                        PriceScaleMode::Regular,
                        source,
                        indicators,
                        None,
                        1,
                        &mut drawing,
                        &mut replay,
                    );
                })
            };
            let mut output = draw(&mut screen);
            for _ in 0..3 {
                output = draw(&mut screen);
            }
            screen.save(&format!("ibkr-fills-{theme_name}"), output);
        }
    }

    /// The price is painted, not only laid out: what the frame wrote carries its words.
    #[test]
    fn an_arrow_paints_its_price() {
        let ctx = egui::Context::default();
        let arrows = [arrow(300.0, 200.0, 1234.5, TradeSide::Buy)];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(ui.painter(), plot(), &arrows, PriceFormat::AUTO);
        });
        output.textures_delta.clear();
        let texts = crate::ui::chart::painted_text::of(&output);
        let label = format!("100 x {}", PriceFormat::AUTO.format(1234.5));
        assert!(texts.contains(&label), "{texts:#?}");
    }
}
