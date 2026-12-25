//! The countdown on the last price's tag, drawn headlessly: where its row sits, that the price
//! stays where it was, and that the axis keeps its width as the digits change.

use super::canvas_tests::{Drawn, Harness};
use crate::model::ChartCanvas;
use crate::model::chart::countdown::Countdown;
use crate::model::chart::kind::ChartType;
use crate::ui::theme;
use degenview_market_core::DataSource;
use degenview_market_core::Timeframe;
use eframe::egui::Pos2;

fn countdown(remaining_ms: i64) -> Countdown {
    Countdown {
        close_ms: 1_000_000 + remaining_ms,
        remaining_ms,
    }
}

fn harness_with(countdown: Option<Countdown>) -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_countdown(countdown);
    harness
}

/// The countdown's text and the price row it hangs under (or over), in the axis column.
fn tag_rows(drawn: &Drawn, text: &str) -> Option<((Pos2, f32), (Pos2, f32))> {
    let (at, _, size) = drawn.texts.iter().find(|(_, shown, _)| shown == text)?;
    // The nearest other text in the column: ticks are further apart than a tag is tall.
    let price = drawn
        .texts
        .iter()
        .filter(|(price_at, shown, _)| shown != text && (price_at.x - at.x).abs() < 40.0)
        .min_by(|a, b| (a.0.y - at.y).abs().total_cmp(&(b.0.y - at.y).abs()))
        .filter(|(price_at, _, _)| (price_at.y - at.y).abs() < 24.0)?;
    Some(((*at, *size), (price.0, price.2)))
}

#[test]
fn the_countdown_is_a_second_row_in_the_size_of_the_price() {
    let (drawn, _) = harness_with(Some(countdown(125_000))).draw();
    let ((count, count_size), (price, price_size)) =
        tag_rows(&drawn, "02:05").expect("the countdown is drawn under a price");
    assert_eq!(count_size, price_size, "TradingView sets both in one size");
    assert!(count.y > price.y + price_size, "a row of its own");
}

#[test]
fn the_price_and_the_countdown_start_at_one_left_edge() {
    let (drawn, _) = harness_with(Some(countdown(125_000))).draw();
    let ((count, size), (price, _)) = tag_rows(&drawn, "02:05").expect("drawn");
    let price_text = drawn
        .texts
        .iter()
        .find(|(at, _, _)| *at == price)
        .map(|(_, text, _)| text.chars().count())
        .expect("the price");
    assert!(price_text > 5, "the price is the wider row: {price_text}");
    // Centres of two texts in one face: with equal left edges, the centres differ by half the
    // difference of their widths, which per extra character is about a glyph.
    let glyph = 2.0 * (price.x - count.x) / (price_text as f32 - 5.0);
    assert!(
        glyph > size * 0.4 && glyph < size * 0.8,
        "equal left edges give a glyph of {glyph} for a {size} point face"
    );
}

#[test]
fn the_tag_text_is_dark_on_the_greens_and_white_on_the_reds() {
    use crate::ui::chart::price_text::on_color;
    use eframe::egui::Color32;
    assert_eq!(on_color(Color32::from_rgb(48, 209, 88)), Color32::BLACK);
    assert_eq!(on_color(Color32::from_rgb(242, 54, 69)), Color32::WHITE);
    assert_eq!(on_color(Color32::from_rgb(20, 20, 20)), Color32::WHITE);
    assert_eq!(on_color(Color32::from_rgb(250, 250, 250)), Color32::BLACK);
}

#[test]
fn the_price_stays_on_its_line_with_or_without_the_countdown() {
    let (without, _) = harness_with(None).draw();
    let (with, _) = harness_with(Some(countdown(125_000))).draw();
    let (_, (price, _)) = tag_rows(&with, "02:05").expect("the countdown is drawn");
    assert!(
        without
            .texts
            .iter()
            .any(|(at, _, _)| (at.x - price.x).abs() < 0.5 && (at.y - price.y).abs() < 0.01),
        "the price row is where the price tag was"
    );
}

#[test]
fn the_axis_keeps_its_width_as_the_digits_change() {
    let left_edge = |remaining_ms| {
        let (drawn, _) = harness_with(Some(countdown(remaining_ms))).draw();
        let text = crate::model::chart::countdown::format(remaining_ms);
        tag_rows(&drawn, &text).expect("drawn").0.0.x
    };
    let (none, _) = harness_with(None).draw();
    let widest = none
        .texts
        .iter()
        .map(|(at, _, _)| at.x)
        .fold(f32::MIN, f32::max);
    assert_eq!(left_edge(599_000), left_edge(600_000), "09:59 and 10:00");
    assert_eq!(left_edge(59_000), left_edge(3_599_000), "00:59 and 59:59");
    assert!(
        (left_edge(59_000) - widest).abs() < 40.0,
        "the countdown is in the axis column"
    );
}

#[test]
fn the_axis_is_as_wide_with_no_countdown_as_with_one() {
    let (with, _) = harness_with(Some(countdown(30_000))).draw();
    let (without, _) = harness_with(None).draw();
    let plot_right = |drawn: &Drawn| {
        drawn
            .segments
            .iter()
            .map(|(points, _)| points[1].x)
            .fold(f32::MIN, f32::max)
    };
    assert_eq!(
        plot_right(&with),
        plot_right(&without),
        "a countdown that comes and goes with the connection does not move the plot"
    );
}

#[test]
fn switched_off_the_tag_shows_the_price_alone() {
    let mut harness = harness_with(Some(countdown(125_000)));
    harness.card.appearance_mut().canvas.bar_countdown = false;
    let (drawn, _) = harness.draw();
    assert!(drawn.texts.iter().all(|(_, text, _)| text != "02:05"));
}

#[test]
fn the_last_prices_label_and_line_are_hidden_apart() {
    // A price-based chart draws its own last close too: a dashed line and an outlined tag.
    for (chart_type, tagged) in [(ChartType::Candles, 1), (ChartType::Renko, 2)] {
        // What a chart draws for its last price: its lines, and the texts on the axis.
        let drawn = |label: bool, line: bool| {
            let mut harness = harness_with(Some(countdown(125_000)));
            let appearance = harness.card.appearance_mut();
            appearance.style.chart_type = chart_type;
            appearance.canvas.last_price_label = label;
            appearance.canvas.last_price_line = line;
            let (drawn, _) = harness.draw();
            let counts = drawn.texts.iter().any(|(_, text, _)| text == "02:05");
            let dash = theme::text_secondary().gamma_multiply(0.7);
            let dashed = drawn
                .segments
                .iter()
                .any(|(_, stroke)| stroke.color == dash);
            (drawn.segments.len(), drawn.texts.len(), counts, dashed)
        };
        let constructed = chart_type == ChartType::Renko;
        let (segments, texts, counts, dashed) = drawn(true, true);
        assert!(counts);
        assert_eq!(dashed, constructed);
        let (without_line, texts_without_line, counts, dashed) = drawn(true, false);
        assert!(without_line < segments, "the line's dots are gone");
        assert!(!dashed, "and the dashes of a brick's close");
        assert_eq!(texts_without_line, texts);
        assert!(counts, "and the tag is all there");
        let (without_label, texts_without_label, counts, dashed) = drawn(false, true);
        assert_eq!(without_label, segments, "the lines are all there");
        assert_eq!(dashed, constructed);
        assert_eq!(texts_without_label, texts - tagged, "the prices are gone");
        assert!(counts, "and the countdown stays");
        assert_eq!(
            drawn(false, false),
            (without_line, texts_without_label, true, false)
        );
    }
}

/// How far in from the card's edge the plot ends: the price axis' width.
fn plot_right_of(harness: &mut Harness) -> f32 {
    super::overlay_tests::plot_right(&harness.draw().0)
}

/// A chart of a day timeframe whose prices are `scale` times the fixture's.
fn daily(scale: f64, countdown: bool) -> Harness {
    let mut harness = harness_with(None);
    harness.card.set_timeframe(Timeframe::DAY_1);
    harness.card.appearance_mut().canvas.bar_countdown = countdown;
    for candle in &mut harness.candles {
        candle.open *= scale;
        candle.high *= scale;
        candle.low *= scale;
        candle.close *= scale;
    }
    harness
}

/// The countdown at its longest, on a chart whose prices are shorter than it.
fn long_countdown() -> Harness {
    let mut harness = daily(1.0, true);
    harness.card.set_countdown(Some(countdown(86_399_000)));
    harness
}

#[test]
fn a_countdown_longer_than_the_prices_does_not_widen_the_axis() {
    let with = plot_right_of(&mut long_countdown());
    let without = plot_right_of(&mut daily(1.0, false));
    assert_eq!(with, without);
}

#[test]
fn the_tag_of_a_long_countdown_reaches_left_over_the_plot() {
    let mut harness = long_countdown();
    let (drawn, _) = harness.draw();
    let plot_right = super::overlay_tests::plot_right(&drawn);
    let (text, _) = tag_rows(&drawn, "23:59:59").expect("drawn").0;
    let (tag, _) = drawn
        .rects
        .iter()
        .find(|(rect, _)| rect.contains(text) && rect.height() < 60.0)
        .expect("the tag holds its countdown");
    assert!(
        tag.left() < plot_right,
        "{} is left of {plot_right}",
        tag.left()
    );
    assert!(tag.right() > plot_right, "and still ends on the axis");

    harness.source = DataSource::Yahoo;
    harness.symbol = "^VIX";
    let (drawn, _) = harness.draw();
    let (letter, _, _) = drawn
        .texts
        .iter()
        .find(|(_, text, _)| text == "D")
        .expect("a late market");
    let (text, _) = tag_rows(&drawn, "23:59:59").expect("drawn").0;
    let (tag, _) = drawn
        .rects
        .iter()
        .find(|(rect, _)| rect.contains(text) && rect.height() < 60.0)
        .expect("the tag");
    assert!(
        letter.x < tag.left(),
        "the D stands left of the tag, not under it"
    );
}

#[test]
fn a_last_price_at_the_bottom_of_the_plot_carries_its_countdown_above_it() {
    let mut harness = harness_with(Some(countdown(125_000)));
    harness.card.appearance_mut().canvas.margins.bottom = 0;
    // The newest bar is the lowest of all: its price sits on the plot's bottom edge.
    let last = harness.candles.len() - 1;
    harness.candles[last].close = 0.0;
    harness.candles[last].low = 0.0;
    harness.candles[last].open = 1.0;
    let (drawn, _) = harness.draw();
    let ((count, _), (price, _)) = tag_rows(&drawn, "02:05").unwrap_or_else(|| {
        // The row went above the price: look for a price under the countdown instead.
        let (at, _, size) = drawn
            .texts
            .iter()
            .find(|(_, text, _)| text == "02:05")
            .expect("the countdown is drawn");
        let price = drawn
            .texts
            .iter()
            .find(|(p, text, _)| {
                text != "02:05" && (p.x - at.x).abs() < 0.5 && p.y > at.y && p.y - at.y < 24.0
            })
            .expect("a price under it");
        ((*at, *size), (price.0, price.2))
    });
    assert!(
        count.y < price.y,
        "the countdown is above the price near the bottom edge"
    );
}

#[test]
fn a_heikin_ashi_chart_counts_down_with_its_candles() {
    let mut harness = harness_with(Some(countdown(125_000)));
    harness.card.appearance_mut().style.chart_type = ChartType::HeikinAshi;
    let (drawn, _) = harness.draw();
    let shown = drawn
        .texts
        .iter()
        .filter(|(_, text, _)| text == "02:05")
        .count();
    assert_eq!(shown, 1, "one countdown, on the market's last price");
    assert!(tag_rows(&drawn, "02:05").is_some());
}

#[test]
fn a_card_nobody_resolved_a_countdown_for_draws_none() {
    // The Pine Studio preview is one: it has no data age to count against.
    let (drawn, _) = harness_with(None).draw();
    assert!(
        drawn
            .texts
            .iter()
            .all(|(_, text, _)| !(text.len() == 5 && text.as_bytes()[2] == b':')),
        "no MM:SS text on the axis"
    );
}

mod placement {
    use super::super::axis_tags::{TagBand, make_room, spread};
    use eframe::egui::{Pos2, Rect};

    const HALF: f32 = 9.0;

    fn plot(height: f32) -> Rect {
        Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, height))
    }

    fn place(ys: &[f32], plot: Rect, band: Option<TagBand>) -> Vec<f32> {
        let tags = ys.iter().map(|y| (*y, ())).collect();
        spread(tags, HALF, plot, band)
            .into_iter()
            .map(|tag| tag.0)
            .collect()
    }

    /// The last price's two-row tag with its price on `line`.
    fn band(line: f32) -> TagBand {
        TagBand {
            top: line - HALF,
            bottom: line + HALF + 13.0,
            left: 0.0,
            line,
        }
    }

    /// Gives the band room for `ys` and places them around it: the tags' heights and the band.
    fn around(ys: &[f32], plot: Rect, band: TagBand) -> (Vec<f32>, TagBand) {
        let above = ys.iter().filter(|y| **y < band.line).count();
        let top = make_room(band, (above, ys.len() - above), HALF, plot);
        let band = TagBand {
            top,
            bottom: band.bottom + (top - band.top),
            ..band
        };
        let placed = place(ys, plot, Some(band));
        for y in &placed {
            assert!(
                y + HALF <= band.top || y - HALF >= band.bottom,
                "a tag at {y} overlaps the band {band:?}"
            );
        }
        // Higher on the axis than the band is higher than the price, and so for lower.
        assert_eq!(placed.iter().filter(|y| **y < band.top).count(), above);
        (placed, band)
    }

    fn apart(placed: &[f32]) {
        let mut sorted = placed.to_vec();
        sorted.sort_by(f32::total_cmp);
        for pair in sorted.windows(2) {
            assert!(pair[1] - pair[0] >= 2.0 * HALF + 1.0 - 1e-3, "{sorted:?}");
        }
    }

    fn inside(placed: &[f32], plot: Rect) {
        for y in placed {
            assert!(*y >= plot.top() + HALF && *y <= plot.bottom() - HALF, "{y}");
        }
    }

    #[test]
    fn a_tag_stays_on_its_side_of_the_price_even_beside_the_countdown_row() {
        // 118 is under the price line at 109 but above the middle of the two rows.
        let (placed, moved) = around(&[95.0, 105.0, 118.0, 140.0], plot(400.0), band(109.0));
        assert_eq!(moved, band(109.0), "with room, the price stays on its line");
        apart(&placed);
    }

    #[test]
    fn the_last_price_tag_gives_way_when_an_edge_leaves_its_neighbours_no_room() {
        let plot = plot(200.0);
        for (line, ys) in [(20.0, [2.0, 6.0, 10.0]), (170.0, [185.0, 190.0, 195.0])] {
            let (placed, moved) = around(&ys, plot, band(line));
            assert_ne!(moved, band(line));
            apart(&placed);
            inside(&placed, plot);
        }
    }

    #[test]
    fn more_tags_than_the_axis_holds_overlap_inside_the_plot_without_panicking() {
        let plot = plot(120.0);
        let many: Vec<f32> = (0..10).map(|i| 5.0 + 11.0 * i as f32).collect();
        // Tags on both sides of the price, only above it, only below it.
        for line in [60.0, 118.0, 2.0] {
            let band = band(line);
            let above = many.iter().filter(|y| **y < line).count();
            let top = make_room(band, (above, many.len() - above), HALF, plot);
            let bottom = top + (band.bottom - band.top);
            assert!(
                top >= plot.top() && bottom <= plot.bottom(),
                "{top}..{bottom}"
            );
            let moved = TagBand {
                top,
                bottom,
                ..band
            };
            let placed = place(&many, plot, Some(moved));
            assert_eq!(placed.len(), many.len());
            inside(&placed, plot);
        }
    }

    #[test]
    fn tags_with_nothing_to_avoid_are_left_where_they_are_and_keep_their_spacing_at_an_edge() {
        assert_eq!(place(&[50.0, 100.0], plot(400.0), None), [50.0, 100.0]);
        let piled = place(&[395.0, 396.0, 397.0], plot(400.0), None);
        apart(&piled);
        inside(&piled, plot(400.0));
    }
}

#[test]
fn an_extended_price_has_its_own_tag_and_name_clear_of_the_last_prices() {
    use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
    let mut harness = harness_with(None);
    let last = harness.candles.last().expect("candles").close;
    // On the last price itself, so its tag has to step aside.
    harness.card.set_extended_quote(Some(ExtendedQuote {
        session: ExtendedSession::Pre,
        price: last,
        timestamp_ms: 0,
        regular_close: last,
        previous_close: None,
        regular_close_ms: 0,
    }));
    let (drawn, _) = harness.draw();
    let (name, _, size) = drawn
        .texts
        .iter()
        .find(|(_, text, _)| text == "Pre")
        .expect("the session's name is drawn");
    let beside = drawn
        .texts
        .iter()
        .find(|(at, text, _)| text != "Pre" && at.x > name.x && (at.y - name.y).abs() < 1.0)
        .expect("the price tag beside the name");
    let apart = drawn
        .texts
        .iter()
        .filter(|(at, text, _)| *text == beside.1 && (at.x - beside.0.x).abs() < 20.0)
        .any(|(at, _, _)| (at.y - beside.0.y).abs() >= *size);
    assert!(apart, "the two tags of one price stand apart");
}

#[test]
fn an_extended_price_far_from_the_candles_is_still_drawn() {
    use degenview_market_core::market::quote::{ExtendedQuote, ExtendedSession};
    let mut harness = harness_with(None);
    let last = harness.candles.last().expect("candles").close;
    // An earnings move: well above anything on screen.
    harness.card.set_extended_quote(Some(ExtendedQuote {
        session: ExtendedSession::Post,
        price: last * 1.5,
        timestamp_ms: 0,
        regular_close: last,
        previous_close: None,
        regular_close_ms: 0,
    }));
    let (drawn, _) = harness.draw();
    assert!(
        drawn.texts.iter().any(|(_, text, _)| text == "Post"),
        "the range makes room for the price"
    );
}

/// Prices around 0.1 to 0.17, whose range ends under 0.1 while every label is at or above it: the
/// labels are written like the fixture's hundreds (five digits and a point), and only a price under
/// the lowest of them takes one more place.
const ENDS_UNDER_A_DECADE: f64 = 0.000_6;

#[test]
fn the_axis_is_as_wide_as_what_stays_on_it_not_what_the_crosshair_could_read() {
    let hundreds = plot_right_of(&mut daily(1.0, false));
    let small = plot_right_of(&mut daily(ENDS_UNDER_A_DECADE, false));
    assert_eq!(small, hundreds, "both read five digits and a point");
}
