use super::*;
use crate::model::chart::canvas::{PaneFit, PaneScaling};
use degenview_pine::outputs::{HorizontalLine, LineStyle};

#[test]
fn contained_center_keeps_an_item_inside_the_bounds() {
    use super::paint::contained_center;
    assert_eq!(contained_center(50.0, 0.0, 100.0, 20.0), Some(50.0));
    assert_eq!(contained_center(-5.0, 0.0, 100.0, 20.0), Some(10.0));
    assert_eq!(contained_center(500.0, 0.0, 100.0, 20.0), Some(90.0));
    assert_eq!(contained_center(50.0, 0.0, 10.0, 20.0), None);
}

#[test]
fn the_refresh_warning_names_rate_limits() {
    use super::{DataSource, ProviderError, refresh_warning_text};
    use degenview_market::ports::http;
    let source = DataSource::CoinMarketCap;
    let limited = ProviderError::http(source, http::Error::Status(429));
    assert_eq!(
        refresh_warning_text(&limited, source, true),
        "CoinMarketCap rate limit reached · showing the last result"
    );
    let timeout = ProviderError::http(source, http::Error::Network("timeout".to_owned()));
    assert!(refresh_warning_text(&timeout, source, true).ends_with("(Network error: timeout)"));
    assert!(!refresh_warning_text(&timeout, source, false).contains("timeout"));
}

#[test]
fn preview_inputs_set_before_the_source_still_apply() {
    let mut card = ChartCard::default();
    let mut inputs = HashMap::new();
    inputs.insert("len".to_owned(), InputValue::Int(30));
    card.set_pine_inputs(inputs.clone());
    card.set_pine_source(Some("indicator(\"x\")".into()));
    assert_eq!(card.instances[0].input_values(), inputs);
    // Clearing the script keeps the overrides for the next source.
    card.set_pine_source(None);
    card.set_pine_source(Some("indicator(\"x\")".into()));
    assert_eq!(card.instances[0].input_values(), inputs);
}

fn candle(open: f64, close: f64) -> Kline {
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

fn point(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 0.0,
    }
}

fn choice(token_id: &str, label: &str) -> PmSeries {
    PmSeries {
        token_id: token_id.into(),
        label: label.into(),
    }
}

fn two_lines() -> Vec<SeriesLine> {
    SeriesLine::build(
        &[choice("a", "Cut"), choice("b", "Hold")],
        vec![
            ("b".into(), vec![point(0, 0.5), point(1, 0.9)]),
            ("a".into(), vec![point(0, 0.1), point(1, 0.2)]),
        ],
    )
}

#[test]
fn lines_follow_the_order_of_the_choices_and_skip_empty_histories() {
    let lines = SeriesLine::build(
        &[choice("a", "A"), choice("gone", "Gone"), choice("c", "C")],
        vec![
            ("c".into(), vec![point(0, 0.3)]),
            ("a".into(), vec![point(0, 0.1)]),
            ("gone".into(), Vec::new()),
        ],
    );
    let labels: Vec<&str> = lines.iter().map(|line| line.label.as_str()).collect();
    assert_eq!(labels, ["A", "C"]);
    // The color is the choice's place among those ticked, even when an earlier one is empty.
    assert_eq!(lines[0].color, SERIES_PALETTE[0]);
    assert_eq!(lines[1].color, SERIES_PALETTE[2]);
}

#[test]
fn slots_an_overlay_script_reserves_past_the_last_bar_narrow_every_slot_and_extend_the_scale() {
    let mut card = ChartCard::default();
    card.set_visible_candles(100);
    card.appearance_mut().canvas.margins.right = 0;
    let candles: Vec<Kline> = (0..100).map(|i| point(i, 1.0)).collect();
    let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(550.0, 200.0));
    let alone = card
        .view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view");
    assert_eq!(alone.slot_width, 5.5);
    card.script_extent = OverlayExtent {
        future_bars: 10,
        values: vec![9.0],
        ..OverlayExtent::default()
    };
    let with_script = card
        .view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view");
    assert_eq!(with_script.slot_width, 5.0, "550 px over 100 + 10 slots");
    assert!(
        with_script.scale.maximum > 9.0,
        "a drawn price fits the scale"
    );
}

#[test]
fn scale_price_chart_only_fits_the_candles_and_leaves_a_script_off_the_scale() {
    let mut card = ChartCard::default();
    card.set_visible_candles(100);
    card.appearance_mut().canvas.margins.right = 0;
    let candles: Vec<Kline> = (0..100).map(|i| point(i, 1.0 + i as f64 * 0.01)).collect();
    let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(550.0, 200.0));
    let view = |card: &ChartCard| {
        card.view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view")
    };
    let bare = view(&card);
    // A script drawn at ten times the price, with a marker that wants room above it.
    card.script_extent = OverlayExtent {
        future_bars: 10,
        values: vec![10.0],
        markers: vec![crate::ui::pine::geometry::ShownMarker {
            location: degenview_pine::outputs::MarkerLocation::AboveBar,
            shape: degenview_pine::outputs::MarkerShape::Square,
            size: degenview_pine::outputs::Size::Huge,
            character: false,
            lines: 0,
        }],
        ..OverlayExtent::default()
    };
    let stretched = view(&card);
    assert!(stretched.scale.maximum > 10.0, "off, the script is fitted");

    card.appearance_mut().canvas.scale_chart_only = true;
    let only = view(&card);
    // The candles alone decide the range: the same one a chart with no script has, to the price.
    let alone = {
        let mut other = ChartCard::default();
        other.set_visible_candles(100);
        other.appearance_mut().canvas.margins.right = 0;
        view(&other).scale
    };
    assert_eq!(
        (only.scale.minimum, only.scale.maximum),
        (alone.minimum, alone.maximum)
    );
    assert!(only.scale.maximum < bare.scale.maximum + 1e-9);
    // The slots the script keeps free past the last bar are about time, not price.
    assert_eq!(only.slot_width, 5.0, "550 px over 100 + 10 slots");
}

#[test]
fn scale_price_chart_only_still_fits_a_line_drawn_on_the_price_scale() {
    let mut card = ChartCard::default();
    card.appearance_mut().canvas.scale_chart_only = true;
    let candles: Vec<Kline> = (0..50).map(|i| point(i, 1.0 + i as f64 * 0.01)).collect();
    let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 400.0));
    let view = |card: &ChartCard| {
        card.view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view")
    };
    let before = view(&card).scale.maximum;
    // TradingView counts every series on the scale, the main one's companions included: only
    // studies are left out.
    card.set_series(SeriesLine::build(
        &[choice("a", "A")],
        vec![("a".into(), (0..50).map(|i| point(i, 20.0)).collect())],
    ));
    let after = view(&card).scale.maximum;
    assert!(after > 20.0 && before < 2.0, "{before} then {after}");
}

#[test]
fn room_for_markers_is_added_over_the_highest_price_by_its_share_of_the_plot() {
    let mut card = ChartCard::default();
    let candles: Vec<Kline> = (0..50).map(|i| point(i, 1.0 + i as f64 * 0.01)).collect();
    let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 400.0));
    let view = |card: &ChartCard| {
        card.view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view")
    };
    let bare = view(&card);
    let highest = 1.49;
    let before = bare.scale.y(highest);
    // A huge square over its bar: 75 points to its centre, half its 51, and 3 past it.
    let huge = crate::ui::pine::geometry::ShownMarker {
        location: degenview_pine::outputs::MarkerLocation::AboveBar,
        shape: degenview_pine::outputs::MarkerShape::Square,
        size: degenview_pine::outputs::Size::Huge,
        character: false,
        lines: 0,
    };
    card.script_extent.markers = vec![huge];
    let roomy = view(&card);
    let after = roomy.scale.y(highest);
    // The margins are shares of the plot, so the price lands that much lower exactly.
    assert!(
        (after - before - 103.5).abs() < 0.5,
        "{before} then {after}"
    );
    // The bottom margin stays where it was.
    let low = |view: &super::view::View| view.scale.y(1.0);
    assert!((low(&roomy) - low(&bare)).abs() < 0.5);
    // A `label.new` bubble asks too, and beside a marker the larger of the two counts.
    let bubble = crate::ui::pine::geometry::ShownLabel {
        style: degenview_pine::outputs::LabelStyle::LabelDown,
        size: degenview_pine::outputs::Size::Huge,
        yloc: degenview_pine::outputs::YLocation::Price,
    };
    card.script_extent.labels = vec![bubble];
    assert_eq!(
        view(&card).scale.y(highest),
        after,
        "the marker asks for more"
    );
    card.script_extent.markers = Vec::new();
    let labelled = view(&card).scale.y(highest);
    assert!(
        (labelled - before - 25.0).abs() < 0.5,
        "{before} then {labelled}"
    );
    card.script_extent.labels = Vec::new();
    // However much the markers ask for, the candles keep what TradingView leaves them.
    card.script_extent.markers = vec![crate::ui::pine::geometry::ShownMarker {
        lines: 1_000,
        ..huge
    }];
    let crowded = view(&card);
    let share = (crowded.scale.y(1.0) - crowded.scale.y(highest)) / plot.height();
    let margins = card.appearance.canvas.margins;
    let left = 1.0 - f64::from(margins.top + margins.bottom) / 100.0;
    let kept = (1.0 - crate::model::chart::canvas::MARKER_ROOM_SHARE) * left;
    assert!((f64::from(share) - kept).abs() < 0.01, "{share} {kept}");
}

#[test]
fn a_script_panes_scale_makes_room_for_its_markers() {
    use crate::ui::pine::geometry::VisibleBars;
    use degenview_pine::compiler::program::VisualOutput;
    use degenview_pine::outputs::{
        DISPLAY_PANE, MarkerKind, MarkerLocation, MarkerOutput, MarkerShape, Size,
    };
    let marker = |location| MarkerOutput {
        ahead: Default::default(),
        id: 0,
        kind: MarkerKind::Shape,
        title: None,
        values: vec![true, true],
        character: None,
        color: 0xFF00_00FF,
        location,
        style: MarkerShape::Square,
        prices: vec![Some(10.0), Some(20.0)],
        colors: Vec::new(),
        size: Size::Huge,
        texts: Vec::new(),
        text_colors: Vec::new(),
        offset: 0,
        show_last: None,
        display: DISPLAY_PANE,
        force_overlay: false,
        editable: true,
    };
    let visible = VisibleBars {
        count: 2,
        tail: 0,
        future: 0,
    };
    let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 200.0));
    // How far under the pane's top the value 20 is drawn.
    let under_top = |location| {
        let pine = VisualOutput {
            bar_count: 2,
            markers: vec![marker(MarkerLocation::Absolute), marker(location)],
            ..VisualOutput::default()
        };
        super::scripts::pane_scale(&pine, visible, &[], plot, 6.0, PaneScaling::default()).y(20.0)
    };
    // A stretch of the pane's axis shows half the span about the same middle.
    let pine = VisualOutput {
        bar_count: 2,
        markers: vec![marker(MarkerLocation::Absolute)],
        ..VisualOutput::default()
    };
    let fitted = super::scripts::pane_scale(&pine, visible, &[], plot, 6.0, PaneScaling::default());
    let stretched = PaneScaling {
        zoom: 2.0,
        ..PaneScaling::default()
    };
    let taller = super::scripts::pane_scale(&pine, visible, &[], plot, 6.0, stretched);
    let span = |scale: &PriceScale| scale.maximum - scale.minimum;
    assert!((span(&taller) - span(&fitted) / 2.0).abs() < 1e-9);
    let middle = |scale: &PriceScale| (scale.maximum + scale.minimum) / 2.0;
    assert!((middle(&taller) - middle(&fitted)).abs() < 1e-9);
    // Fitted to the visible data, a marker at a bar's price is off the scale and asks for no room.
    let visible_data = PaneScaling {
        fit: PaneFit::Visible,
        ..PaneScaling::default()
    };
    let mut plotted = marker(MarkerLocation::Absolute);
    plotted.size = Size::Tiny;
    let with = |others: Vec<MarkerOutput>| {
        let pine = VisualOutput {
            bar_count: 2,
            markers: std::iter::once(plotted.clone()).chain(others).collect(),
            ..VisualOutput::default()
        };
        span(&super::scripts::pane_scale(
            &pine,
            visible,
            &[],
            plot,
            6.0,
            visible_data,
        ))
    };
    assert_eq!(
        with(vec![marker(MarkerLocation::AboveBar)]),
        with(Vec::new())
    );
    // With nothing plotted the setting changes nothing.
    let level = VisualOutput {
        bar_count: 2,
        hlines: [30.0, 70.0]
            .map(|value| HorizontalLine {
                id: 0,
                value,
                color: 0,
                title: None,
                style: LineStyle::Dashed,
                width: 1,
                display: DISPLAY_PANE,
                editable: true,
            })
            .to_vec(),
        ..VisualOutput::default()
    };
    let levels = |scaling| {
        let scale = super::scripts::pane_scale(&level, visible, &[], plot, 6.0, scaling);
        (scale.minimum, scale.maximum)
    };
    assert_eq!(levels(visible_data), levels(PaneScaling::default()));
    // Half of a huge square and 3 points, past the usual padding on each side.
    let roomy = under_top(MarkerLocation::Absolute);
    assert!(roomy > 28.5 + 10.0, "{roomy}");
    // A marker on the margin line grows inwards and asks for nothing more.
    assert_eq!(under_top(MarkerLocation::Top), roomy);
    // One hanging off a bar asks for its room, as on the chart.
    assert!(under_top(MarkerLocation::AboveBar) > roomy);
}

#[test]
fn the_price_scale_starts_below_the_header_while_the_plot_reaches_the_top() {
    let card = ChartCard::default();
    let candles: Vec<Kline> = (0..50).map(|i| point(i, 1.0 + i as f64 * 0.01)).collect();
    let plot = Rect::from_min_size(Pos2::new(0.0, 10.0), Vec2::new(500.0, 300.0));
    let bare = card
        .view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view");
    let covered = card
        .view(
            card.framing(),
            &candles,
            (plot, HEADER_HEIGHT),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view");
    assert_eq!(bare.scale.top, plot.top());
    assert_eq!(covered.scale.top, plot.top() + HEADER_HEIGHT);
    assert_eq!(covered.scale.height, plot.height() - HEADER_HEIGHT);
    assert_eq!(covered.scale.maximum, bare.scale.maximum, "the same prices");
    // The highest price lands at the same distance below the scale's top, so the bars clear
    // the header by default.
    let top = covered.scale.y(covered.scale.maximum);
    assert!(top >= plot.top() + HEADER_HEIGHT - 0.01, "{top}");
    // The part of the card under the header is still the plot: a snapshot loses it.
    let mut card = ChartCard::default();
    card.set_top_inset(HEADER_HEIGHT);
    card.set_snapshot_size_for_tests(Vec2::new(500.0, 345.0));
    assert_eq!(
        card.snapshot_size(),
        Vec2::new(500.0, 345.0 - HEADER_HEIGHT)
    );
    assert_eq!(card.below_header(plot).top(), plot.top() + HEADER_HEIGHT);
}

#[test]
fn the_price_range_covers_every_line_not_only_the_candles() {
    let mut card = ChartCard::default();
    let candles = [point(0, 0.2), point(1, 0.3)];
    let plot = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0));
    let alone = card
        .view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view")
        .scale
        .maximum;
    card.set_series(two_lines());
    let with_lines = card
        .view(
            card.framing(),
            &candles,
            (plot, 0.0),
            PriceScaleMode::Regular,
            ChartType::Candles,
        )
        .expect("view")
        .scale
        .maximum;
    assert!(with_lines > 0.9 && with_lines > alone);
}

#[test]
fn high_and_low_cover_every_line_up_to_the_replay_cutoff() {
    let mut card = ChartCard::default();
    let candles = [point(0, 0.5), point(1, 0.9)];
    card.set_series(two_lines());
    assert_eq!(card.high_low(&candles), Some((0.1, 0.9)));
    card.set_series_cutoff(Some(0));
    assert_eq!(card.high_low(&candles), Some((0.1, 0.5)));
}

/// The leading choice's name and newest value.
fn leader(card: &ChartCard) -> Option<(&str, f64)> {
    card.leading_line()
        .map(|(line, last)| (line.label.as_str(), last.close))
}

#[test]
fn replay_cuts_lines_at_the_cutoff_and_the_leader_follows() {
    let mut card = ChartCard::default();
    card.set_series(two_lines());
    assert_eq!(leader(&card), Some(("Hold", 0.9)));
    card.set_series_cutoff(Some(0));
    assert_eq!(leader(&card), Some(("Hold", 0.5)));
    assert_eq!(card.series_points(&card.series[0]).count(), 1);
}

#[test]
fn long_labels_are_cut_with_an_ellipsis() {
    assert_eq!(truncated("Yes", 5), "Yes");
    assert_eq!(truncated("abcdefgh", 5), "abcd…");
}

#[test]
fn a_title_replaces_the_market_id_in_the_header() {
    let mut card = ChartCard::default();
    assert_eq!(card.display_title("12345", DataSource::Polymarket), "12345");
    card.set_title(Some("Fed decision".into()));
    assert_eq!(
        card.display_title("12345", DataSource::Polymarket),
        "Fed decision"
    );
}

#[test]
fn the_visible_change_uses_visible_closes_after_pan_and_zoom() {
    let candles = [
        candle(80.0, 100.0),
        candle(105.0, 110.0),
        candle(95.0, 90.0),
        candle(115.0, 120.0),
    ];
    let percent = |count, offset| {
        visible_price_move(&candles, count, offset, 0, None).map(|(_, percent)| percent)
    };
    assert_eq!(percent(2, 0.0), Some(30.0 / 90.0 * 100.0));
    assert_eq!(percent(2, 1.0), Some(-20.0 / 110.0 * 100.0));
    assert_eq!(percent(1, 0.0), None);
    assert_eq!(visible_price_move(&[], 2, 0.0, 0, None), None);
}

fn hourly(closes: &[f64]) -> Vec<Kline> {
    closes
        .iter()
        .enumerate()
        .map(|(index, close)| Kline {
            open_time: index as i64 * 3_600_000,
            close_time: (index as i64 + 1) * 3_600_000 - 1,
            open: *close,
            high: *close,
            low: *close,
            close: *close,
            volume: 1.0,
        })
        .collect()
}

fn renko_card(amount: f64) -> ChartCard {
    let mut card = ChartCard::default();
    let style = card.chart_style_mut();
    style.chart_type = ChartType::Renko;
    style.renko.size = crate::model::chart::kind::SizeRule {
        method: crate::model::chart::kind::SizeMethod::Traditional,
        amount,
        ..Default::default()
    };
    card
}

const MARKET: (&str, DataSource) = ("BTCUSDT", DataSource::Binance);

#[test]
fn constructed_bars_are_kept_until_the_candles_or_the_construction_change() {
    let candles = hourly(&[10.0, 12.5, 11.0, 9.0]);
    let mut card = renko_card(1.0);
    let first = card
        .constructed_series(&candles, ChartType::Renko, MARKET)
        .expect("renko builds bars");
    // Source candles and bricks are different series.
    assert_eq!(first.klines.len(), 4);
    let again = card
        .constructed_series(&candles, ChartType::Renko, MARKET)
        .unwrap();
    assert!(Arc::ptr_eq(&first, &again), "a repaint does not rebuild");

    // Colours and visibility are the chart's looks: the bars stay.
    card.chart_style_mut().renko.candle.up_body = Some([1, 2, 3, 255]);
    card.chart_style_mut().renko.candle.wick = false;
    let restyled = card
        .constructed_series(&candles, ChartType::Renko, MARKET)
        .unwrap();
    assert!(
        Arc::ptr_eq(&first, &restyled),
        "appearance-only changes keep the bars"
    );

    card.chart_style_mut().renko.size.amount = 2.0;
    let resized = card
        .constructed_series(&candles, ChartType::Renko, MARKET)
        .unwrap();
    assert!(!Arc::ptr_eq(&first, &resized));
    assert_ne!(resized.klines.len(), first.klines.len());

    let mut more = candles.clone();
    more.extend(hourly(&[4.0]).into_iter().map(|mut bar| {
        bar.open_time = 4 * 3_600_000;
        bar.close_time = 5 * 3_600_000 - 1;
        bar
    }));
    let grown = card
        .constructed_series(&more, ChartType::Renko, MARKET)
        .unwrap();
    assert!(!Arc::ptr_eq(&resized, &grown), "new candles rebuild");

    // Standard types draw the candles as they are and drop the constructed bars.
    assert!(
        card.constructed_series(&candles, ChartType::Line, MARKET)
            .is_none()
    );
    assert!(card.constructed.is_none());
}

#[test]
fn a_replay_prefix_builds_the_prefix_of_the_bars_without_the_future() {
    let candles = hourly(&[10.0, 12.5, 11.0, 9.0, 14.0, 6.0]);
    let mut card = renko_card(1.0);
    let full = card
        .constructed_series(&candles, ChartType::Renko, MARKET)
        .unwrap();
    let replayed = card
        .constructed_series(&candles[..4], ChartType::Renko, MARKET)
        .unwrap();
    assert!(replayed.klines.len() < full.klines.len());
    assert_eq!(full.klines[..replayed.klines.len()], replayed.klines[..]);
    // The prefix's bars know nothing past it.
    assert!(replayed.series.bars.iter().all(|bar| bar.last_source < 4));
}

#[test]
fn switching_between_standard_and_price_based_types_resets_the_scroll() {
    let mut card = ChartCard::default();
    card.viewport.horizontal.right_offset = 30.0;
    card.set_chart_type(ChartType::Line);
    let offset = |card: &ChartCard| card.viewport.horizontal.right_offset;
    assert_eq!(offset(&card), 30.0, "a line follows the same candles");
    card.set_chart_type(ChartType::Renko);
    assert_eq!(offset(&card), 0.0);
    card.viewport.horizontal.right_offset = 5.0;
    card.set_chart_type(ChartType::Kagi);
    assert_eq!(offset(&card), 0.0);
}

#[test]
fn a_source_that_cannot_show_a_type_falls_back_to_candles() {
    let mut card = ChartCard::default();
    card.set_chart_type(ChartType::VolumeCandles);
    assert_eq!(
        card.effective_chart_type(DataSource::Binance),
        ChartType::VolumeCandles
    );
    assert_eq!(
        card.effective_chart_type(DataSource::CoinGecko),
        ChartType::Candles
    );
    assert_eq!(
        card.appearance().style.chart_type,
        ChartType::VolumeCandles,
        "the choice is kept for when the market allows it"
    );
}

/// The colours of `card` on a black backdrop, where each the test picks is seen.
fn picked(card: &ChartCard, chart_type: ChartType) -> BarColors {
    card.bar_colors(chart_type, Color32::BLACK, Color32::WHITE)
}

#[test]
fn shared_colours_follow_the_painted_types_colours_or_the_saved_palette() {
    let mut card = ChartCard::default();
    let saved = picked(&card, ChartType::Candles);
    assert_eq!(saved.up, Color32::from_rgb(8, 153, 129));
    card.chart_style_mut().kagi.up = Some([10, 200, 30, 255]);
    assert_eq!(picked(&card, ChartType::Candles).up, saved.up);
    let kagi = picked(&card, ChartType::Kagi);
    assert_eq!(kagi.up, Color32::from_rgb(10, 200, 30));
    assert_eq!(
        kagi.down, saved.down,
        "an unset side keeps the saved palette"
    );
    card.appearance_mut().bearish = Some([200, 2, 3]);
    assert_eq!(
        picked(&card, ChartType::Kagi).down,
        Color32::from_rgb(200, 2, 3)
    );
}

#[test]
fn a_bars_colour_follows_the_reference_the_painted_type_colours_from() {
    let bar = |open, close| Kline {
        open_time: 0,
        close_time: 1,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        volume: 1.0,
    };
    let mut card = ChartCard::default();
    let colors = |card: &ChartCard| picked(card, ChartType::Candles);
    let (up, down) = (colors(&card).up, colors(&card).down);
    // Closes above its open, below the previous close.
    let (rising_bar, previous) = (bar(95.0, 98.0), Some(100.0));
    assert_eq!(colors(&card).of(&rising_bar, previous), up);
    card.chart_style_mut().candles.color_by_previous_close = true;
    assert_eq!(colors(&card).of(&rising_bar, previous), down);
    assert_eq!(
        colors(&card).of(&rising_bar, None),
        up,
        "no previous bar: against its own open"
    );
}

/// What is drawn in a bar's colour alone: its body, else its border, its wick, the text's colour.
#[test]
fn a_bars_colour_drawn_alone_is_one_that_is_seen() {
    let (white, blue, orange) = (Color32::WHITE, [30, 90, 220, 255], [230, 120, 20, 255]);
    let shown = |[r, g, b, _]: [u8; 4]| Color32::from_rgb(r, g, b);
    let mut card = ChartCard::default();
    let text = Color32::from_gray(40);
    let color = |card: &ChartCard, chart_type| card.bar_colors(chart_type, white, text).up;
    let default = picked(&card, ChartType::Candles).up;
    assert_eq!(
        color(&card, ChartType::Candles),
        default,
        "the default is seen"
    );
    card.chart_style_mut().candles.up_body = Some([255, 255, 255, 255]);
    assert_eq!(
        color(&card, ChartType::Candles),
        text,
        "an unset border is the body's"
    );
    let candles = &mut card.chart_style_mut().candles;
    candles.up_border = Some(blue);
    candles.up_wick = Some(orange);
    assert_eq!(color(&card, ChartType::Candles), shown(blue));
    card.chart_style_mut().candles.border = false;
    assert_eq!(color(&card, ChartType::Candles), shown(orange));
    card.chart_style_mut().candles.wick = false;
    assert_eq!(color(&card, ChartType::Candles), text);

    // A rising hollow candle keeps its outline with borders switched off.
    let hollow = &mut card.chart_style_mut().hollow;
    (hollow.up_body, hollow.up_border) = (Some([255, 255, 255, 255]), Some(blue));
    hollow.border = false;
    assert_eq!(color(&card, ChartType::HollowCandles), shown(blue));

    // Every type, its colours left to a palette that is the backdrop's: neither side vanishes,
    // even where the scale's text would too.
    let mut card = ChartCard::default();
    card.appearance_mut().bullish = Some([255, 255, 255]);
    card.appearance_mut().bearish = Some([255, 255, 255]);
    for chart_type in ChartType::ALL {
        for text in [text, white] {
            let colors = card.bar_colors(chart_type, white, text);
            assert_ne!(colors.up, white, "{chart_type:?}");
            assert_ne!(colors.down, white, "{chart_type:?}");
        }
    }
}

/// The x positions along a header's middle where a press lands on a SELL or BUY pill (paper or
/// live), as `(leftmost, rightmost)`.
fn pill_span(card: &ChartCard, width: f32) -> (f32, f32) {
    use crate::ui::render_tests::Screen;
    let _restore = theme::RestoreDefaultTheme;
    let candles = [candle(64_000.0, 64_348.0)];
    let mut screen = Screen::new(Vec2::new(width, 60.0));
    // A press lands within a few points of a widget by default: only its own rect counts here.
    screen
        .ctx
        .all_styles_mut(|style| style.interaction.interact_radius = 0.0);
    let mut pressed = Vec::new();
    let mut x = 2.0;
    while x < width {
        let at = egui::pos2(x, 10.0);
        let mut action = ChartCardAction::default();
        for (pressed_now, last) in [(true, false), (false, true)] {
            let mut events = vec![egui::Event::PointerMoved(at)];
            events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: pressed_now,
                modifiers: egui::Modifiers::NONE,
            });
            let mut said = ChartCardAction::default();
            screen.run(events, |ui| {
                theme::sync(ui.ctx());
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        card.header(
                            ui,
                            "BTC-USD",
                            DataSource::Coinbase,
                            &candles,
                            false,
                            false,
                            &[],
                            &mut said,
                            1,
                        );
                    });
            });
            if last {
                action = said;
            }
        }
        if action.quick_trade.is_some() || action.live_trade.is_some() {
            pressed.push(x);
        }
        x += 1.0;
    }
    assert!(!pressed.is_empty(), "the pills can be pressed");
    (
        pressed.iter().copied().fold(f32::MAX, f32::min),
        pressed.iter().copied().fold(0.0, f32::max),
    )
}

#[test]
fn the_trade_pills_stay_left_of_the_price_axis() {
    let width = 640.0;
    let mut card = ChartCard::default();
    card.paper.trading_enabled = true;
    card.live.order_entry = Some(Ok(()));
    card.live.broker_name = "Coinbase".to_owned();
    card.live.bid = Some("74,380.32".to_owned());
    card.live.ask = Some("74,396.74".to_owned());

    // Before a plot is drawn the pills sit beside the star, as they always did.
    let (_, beside_star) = pill_span(&card, width);
    assert!(beside_star > width - 60.0, "{beside_star}");

    // A wide and a narrow axis: the right pill ends a gap before it, whatever its width.
    for axis in [64.0, 120.0] {
        card.axis_width = axis;
        let (left, right) = pill_span(&card, width);
        assert!(
            right <= width - axis - 8.0,
            "axis {axis}: the pills reach x {right}, the axis starts at {}",
            width - axis
        );
        assert!(
            right > width - axis - 8.0 - 12.0,
            "axis {axis}: the pills end close to the axis, not further left (at {right})"
        );
        assert!(
            left > 108.0,
            "the pills stay clear of the handle and the title: {left}"
        );
    }
}

#[test]
fn a_card_with_no_workspace_does_what_its_pane_buttons_ask() {
    use crate::ui::chart::buttons::PaneAction;
    let mut card = ChartCard::default();
    card.add_pine_instance(
        None,
        "Preview",
        "//@version=6\nindicator(\"x\")\nplot(close)",
    );
    let id = card.pine_instances()[0].id;
    card.apply_pane_action(id, PaneAction::Remove);
    card.run_script_commands();
    assert!(card.pine_instances().is_empty());
}

#[test]
fn a_stock_header_reads_company_timeframe_and_exchange() {
    use degenview_market::venue::search::StockListing;
    let mut card = ChartCard::default();
    card.set_timeframe(Timeframe::DAY_1);
    // Until the listing is known the header is the ticker and the timeframe.
    assert_eq!(card.header_name("AAPL", DataSource::Alpaca), "AAPL");
    assert_eq!(card.header_contexts(DataSource::Alpaca), ["1D"]);
    card.set_listing(Some(StockListing {
        company: "Apple Inc.".to_owned(),
        exchange: Some("NASDAQ".to_owned()),
    }));
    assert_eq!(card.header_name("AAPL", DataSource::Alpaca), "Apple Inc.");
    assert_eq!(
        card.header_contexts(DataSource::Alpaca),
        ["1D · NASDAQ", "1D"],
        "the exchange goes first when room is short"
    );
    // A listing without an exchange, or an explicit title, changes only what it names.
    card.set_listing(Some(StockListing {
        company: "Old Corp".to_owned(),
        exchange: None,
    }));
    assert_eq!(card.header_contexts(DataSource::Alpaca), ["1D"]);
    card.set_title(Some("My title".to_owned()));
    assert_eq!(card.header_name("OLD", DataSource::Alpaca), "My title");
}

#[test]
fn only_a_price_series_has_a_timeframe_after_its_name() {
    let mut card = ChartCard::default();
    card.set_timeframe(Timeframe::HOUR_1);
    assert_eq!(card.header_contexts(DataSource::Binance), ["1h"]);
    assert!(card.header_contexts(DataSource::Polymarket).is_empty());
    assert!(card.header_contexts(DataSource::CoinMarketCap).is_empty());
    // A stock's listing never names another venue's market.
    card.set_listing(Some(degenview_market::venue::search::StockListing {
        company: "Apple Inc.".to_owned(),
        exchange: Some("NASDAQ".to_owned()),
    }));
    assert_eq!(card.header_name("BTCUSDT", DataSource::Binance), "BTCUSDT");
    assert_eq!(card.header_contexts(DataSource::Binance), ["1h"]);
}

/// Pictures of a stock's header from wide to tight, to look at by hand: `DEGENVIEW_GALLERY_DIR`
/// names the folder.
#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_stock_header() {
    for width in [900, 450, 400, 360, 320, 260] {
        let (screen, output) = stock_header_frame(width as f32, "MSFT", "Microsoft Corporation");
        let mut screen = screen;
        screen.save(&format!("stock-header-{width}"), output);
    }
}

/// The words the header paints for a stock whose company is known, in a card `width` wide, and
/// whether the company's name was cut short. Only the name: egui's own placeholder for an image
/// that did not load (these screens install no loaders) is elided in the small source badge.
fn stock_header_words(width: f32) -> (Vec<String>, bool) {
    use crate::ui::render_tests::Screen;
    let company = "Microsoft Corporation";
    let (_, output) = stock_header_frame(width, "MSFT", company);
    let cut = Screen::truncated_text(&output)
        .iter()
        .any(|text| text == company);
    (Screen::words(&output), cut)
}

fn stock_header_frame(
    width: f32,
    ticker: &str,
    company: &str,
) -> (crate::ui::render_tests::Screen, egui::FullOutput) {
    use crate::ui::render_tests::Screen;
    use degenview_market::venue::search::StockListing;
    let mut card = ChartCard::default();
    card.set_timeframe(Timeframe::DAY_1);
    card.set_listing(Some(StockListing {
        company: company.to_owned(),
        exchange: Some("NASDAQ".to_owned()),
    }));
    let bar = candle(258.50, 266.10);
    let candles = [bar.clone()];
    card.bar_change = BarChange::new(&bar, Some(258.50), theme::up());
    let mut screen = Screen::new(egui::vec2(width, 60.0));
    let mut output = None;
    for _ in 0..3 {
        output = Some(screen.run(Vec::new(), |ui| {
            card.header(
                ui,
                ticker,
                DataSource::Alpaca,
                &candles,
                false,
                false,
                &[],
                &mut ChartCardAction::default(),
                1,
            );
        }));
    }
    (screen, output.expect("ran"))
}

#[test]
fn a_stock_headers_suffix_gives_way_before_its_name_is_cut() {
    // Narrowing the card: the full suffix, then the timeframe alone, then nothing, and the name is
    // cut only once nothing follows it.
    let mut stage = 0;
    let mut seen = [false; 4];
    for width in (200..=900).rev().step_by(10) {
        let (words, cut) = stock_header_words(width as f32);
        let has = |text: &str| words.iter().any(|word| word == text);
        let now = if has("1D · NASDAQ") {
            0
        } else if has("1D") {
            1
        } else {
            2
        };
        assert!(now >= stage, "the suffix came back at {width}: {words:?}");
        stage = now;
        seen[now] = true;
        if now < 2 {
            assert!(!cut, "the name was cut beside its suffix at {width}");
        }
        if cut {
            seen[3] = true;
        }
    }
    assert_eq!(seen, [true; 4], "every stage shows at some width: {seen:?}");
}

#[test]
fn the_headers_change_follows_the_title_and_wraps_under_it_on_a_narrow_card() {
    use crate::ui::render_tests::Screen;
    // How far down the header the change stands.
    let change_at = |width: f32| {
        let (_, output) = stock_header_frame(width, "MSFT", "Microsoft Corporation");
        assert!(
            !Screen::words(&output)
                .iter()
                .any(|word| word.contains("266.10") && !word.contains('%')),
            "no price under the title at {width}"
        );
        Screen::position_of(&output, "+7.60 (+2.94%)")
            .unwrap_or_else(|| panic!("the change is lost at {width}"))
            .y
    };
    assert!(
        change_at(360.0) - change_at(900.0) > 8.0,
        "beside the title where it fits, else on a row under it"
    );
}

#[test]
fn a_forex_pairs_change_is_written_to_the_places_it_is_quoted_in() {
    use crate::ui::render_tests::Screen;
    let mut card = ChartCard::default();
    let bar = candle(1.14000, 1.14123);
    let candles = [bar.clone()];
    card.bar_change = BarChange::new(&bar, Some(1.14000), theme::up());
    let mut screen = Screen::new(egui::vec2(700.0, 60.0));
    let output = screen.run(Vec::new(), |ui| {
        card.header(
            ui,
            "eurusd",
            DataSource::Tiingo,
            &candles,
            false,
            false,
            &[],
            &mut ChartCardAction::default(),
            1,
        );
    });
    let words = Screen::words(&output);
    assert!(
        words.iter().any(|word| word == "+0.00123 (+0.11%)"),
        "{words:?}"
    );
}

/// A market with no volume at the chart's timeframe draws candles, and keeps the choice for the
/// timeframes that have it.
#[test]
fn volume_candles_wait_for_a_market_that_has_volume() {
    let mut card = ChartCard::default();
    card.set_chart_type(ChartType::VolumeCandles);
    card.set_market_volume(false);
    assert_eq!(
        card.effective_chart_type(DataSource::Yahoo),
        ChartType::Candles
    );
    card.set_market_volume(true);
    assert_eq!(
        card.effective_chart_type(DataSource::Yahoo),
        ChartType::VolumeCandles
    );
}

/// The room after a name, with contexts of 90 and 30 and marks of 80 and 20.
fn fit_late(room: f32) -> super::header::TitleFit {
    super::header::fit_title(
        room,
        &[90.0, 30.0],
        Some(super::header::DelayWidths {
            words: 80.0,
            badge: 20.0,
        }),
    )
}

#[test]
fn a_late_markets_title_shortens_its_context_before_its_words() {
    use super::header::{DelayMark, TitleFit};
    let fit = |context, mark| TitleFit {
        context,
        delay: Some(mark),
    };
    assert_eq!(fit_late(170.0), fit(Some(0), DelayMark::Words));
    assert_eq!(fit_late(169.0), fit(Some(1), DelayMark::Words));
    assert_eq!(fit_late(110.0), fit(Some(1), DelayMark::Words));
    assert_eq!(fit_late(109.0), fit(Some(1), DelayMark::Badge));
    assert_eq!(fit_late(50.0), fit(Some(1), DelayMark::Badge));
    assert_eq!(fit_late(49.0), fit(None, DelayMark::Badge));
    assert_eq!(fit_late(-30.0), fit(None, DelayMark::Badge));
}

#[test]
fn a_late_markets_header_always_says_so() {
    use crate::ui::render_tests::Screen;
    let words = |width: f32, symbol: &str| {
        let mut card = ChartCard::default();
        card.set_timeframe(Timeframe::DAY_1);
        let candles = [candle(18.0, 19.0)];
        let mut screen = Screen::new(egui::vec2(width, 60.0));
        let mut output = None;
        for _ in 0..3 {
            output = Some(screen.run(Vec::new(), |ui| {
                card.header(
                    ui,
                    symbol,
                    DataSource::Yahoo,
                    &candles,
                    false,
                    false,
                    &[],
                    &mut ChartCardAction::default(),
                    1,
                );
            }));
        }
        Screen::words(&output.expect("ran"))
    };
    let has = |words: &[String], text: &str| words.iter().any(|word| word == text);
    assert!(has(&words(900.0, "^VIX"), "15 min delayed"));
    for width in (200..=900).step_by(10) {
        let said = words(width as f32, "^VIX");
        assert!(
            has(&said, "15 min delayed") != has(&said, "D"),
            "one mark at {width}: {said:?}"
        );
    }
    let on_time = words(900.0, "^GSPC");
    assert!(!has(&on_time, "D") && !has(&on_time, "15 min delayed"));
}

/// Hovering the words of a late chart's header says what they mean.
#[test]
fn a_late_markets_header_words_explain_themselves() {
    use crate::ui::render_tests::Screen;
    let mut card = ChartCard::default();
    card.set_timeframe(Timeframe::DAY_1);
    let candles = [candle(18.0, 19.0)];
    let mut screen = Screen::new(egui::vec2(900.0, 200.0));
    let mut frame = |events: Vec<egui::Event>| {
        screen.run(events, |ui| {
            card.header(
                ui,
                "^VIX",
                DataSource::Yahoo,
                &candles,
                false,
                false,
                &[],
                &mut ChartCardAction::default(),
                1,
            );
        })
    };
    let drawn = (0..3).map(|_| frame(Vec::new())).last().expect("drawn");
    let at = Screen::position_of(&drawn, "15 min delayed").expect("the words");
    let over = at + egui::vec2(10.0, 6.0);
    frame(vec![egui::Event::PointerMoved(over)]);
    let said = (0..12)
        .map(|_| Screen::words(&frame(Vec::new())))
        .any(|words| words.iter().any(|word| word == "Data is delayed"));
    assert!(said);
}

#[test]
fn a_removed_script_releases_what_was_compiled_for_it() {
    const SOURCE: &str = "//@version=6\nindicator(\"T\")\nplot(close)";
    let compiled = |card: &ChartCard, id: u64| {
        let instance = card.pine_instances().iter().find(|i| i.id == id);
        Arc::downgrade(&card.declaration(instance.expect("on the chart")))
    };
    let mut card = ChartCard::default();
    let removed = card.add_pine_instance(None, "A", SOURCE);
    let kept = card.add_pine_instance(None, "B", SOURCE);

    let first = compiled(&card, removed);
    let second = compiled(&card, kept);
    card.remove_pine_instance(removed);
    assert!(first.upgrade().is_none());
    assert!(second.upgrade().is_some());

    card.set_pine_instances(Vec::new());
    assert!(second.upgrade().is_none());

    card.set_pine_source(Some(SOURCE.to_owned()));
    let preview = compiled(&card, PREVIEW_INSTANCE);
    card.set_pine_source(None);
    assert!(preview.upgrade().is_none());
}

/// A "Latest" gauge card writes its reading itself, so only the index charts that draw a series,
/// which have no price axis tag, write the value under their title.
#[test]
fn only_a_cmc_series_writes_its_value_under_the_title() {
    use crate::ui::render_tests::Screen;
    use degenview_market_core::market::cmc;
    let candles = [point(0, 56.0)];
    for (symbol, _) in cmc::CHART_TYPES {
        let card = ChartCard::default();
        let mut screen = Screen::new(egui::vec2(700.0, 60.0));
        let output = screen.run(Vec::new(), |ui| {
            card.header(
                ui,
                symbol,
                DataSource::CoinMarketCap,
                &candles,
                false,
                false,
                &[],
                &mut ChartCardAction::default(),
                1,
            );
        });
        let series = !cmc::is_latest(symbol);
        let words = Screen::words(&output);
        assert_eq!(
            words.iter().any(|word| word == "56 / 100"),
            series,
            "{symbol}: {words:?}"
        );
        assert_eq!(card.header_height() > HEADER_HEIGHT, series, "{symbol}");
    }
}

/// The header is drawn over the top of the plot, so a gauge keeps every word it writes below it.
#[test]
fn a_cmc_gauge_stays_clear_of_the_header() {
    use crate::ui::render_tests::Screen;
    use degenview_market_core::market::cmc::{self, Classification, LatestReading};
    let reading = LatestReading {
        value: 56.0,
        taken_ms: 90 * 86_400_000,
        classification: Classification::Greed,
        yearly_high: Some((68.0, "2026-12-03".to_owned())),
        yearly_low: Some((14.0, "2025-12-19".to_owned())),
        altcoin_market_cap: Some(7.5e11),
        history: (0..90)
            .map(|day| (day * 86_400_000, (day % 100) as f64))
            .collect(),
    };
    let mut card = ChartCard::default();
    card.set_top_inset(HEADER_HEIGHT);
    for symbol in [cmc::FEAR_GREED_LATEST, cmc::ALTCOIN_LATEST] {
        for size in [
            egui::vec2(360.0, 180.0),
            egui::vec2(520.0, 260.0),
            egui::vec2(900.0, 600.0),
        ] {
            let plot = Rect::from_min_size(egui::pos2(0.0, 0.0), size);
            let mut screen = Screen::new(size);
            let output = screen.run(Vec::new(), |ui| {
                card.paint_gauge(ui, ui.painter(), plot, symbol, &reading);
            });
            for word in Screen::words(&output) {
                let at = Screen::position_of(&output, &word).expect("drawn");
                assert!(
                    at.y >= HEADER_HEIGHT,
                    "{symbol} at {size:?}: {word:?} at {at:?} is under the header"
                );
            }
        }
    }
}

#[test]
fn the_headers_handle_name_and_buttons_stand_on_one_line() {
    use crate::ui::render_tests::Screen;
    let _restore = theme::RestoreDefaultTheme;
    let bar = candle(64_000.0, 64_348.0);
    let mut card = ChartCard::default();
    card.set_closable(true);
    card.bar_change = BarChange::new(&bar, Some(64_000.0), theme::up());
    let candles = [bar];
    // A wide card's header is one row; a narrow one wraps the change under the name.
    for (width, rows) in [(500.0, 1), (230.0, 2)] {
        let mut screen = Screen::new(egui::vec2(width, 60.0));
        let mut output = None;
        for _ in 0..4 {
            let height = card.header_height();
            output = Some(screen.run(Vec::new(), |ui| {
                theme::sync(ui.ctx());
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        ui.allocate_ui(egui::vec2(width, height), |ui| {
                            card.header(
                                ui,
                                "BTC-USD",
                                DataSource::Coinbase,
                                &candles,
                                false,
                                false,
                                &[],
                                &mut ChartCardAction::default(),
                                1,
                            );
                        });
                    });
            }));
        }
        assert_eq!(card.header_wraps.get(), rows == 2, "at {width}");
        let (mut handle, mut name, mut glyphs) = (Vec::new(), None, Vec::new());
        let (mut name_end, mut change_start) = (0.0_f32, None);
        for clipped in output.expect("ran").shapes {
            let rect = clipped.shape.visual_bounding_rect();
            match &clipped.shape {
                egui::Shape::Circle(circle) if circle.radius == 1.0 => handle.push(rect.center().y),
                egui::Shape::Text(text) if text.galley.text() == "BTC-USD" => {
                    name = Some(text.pos.y + text.galley.size().y / 2.0);
                    name_end = text.pos.x + text.galley.size().x;
                }
                egui::Shape::Text(text) if text.galley.text().starts_with('+') => {
                    change_start = Some(text.pos);
                }
                egui::Shape::Path(_) => glyphs.push(rect),
                _ => {}
            }
        }
        // The handle's two columns of three dots, centred on the middle pair.
        let handle = handle.iter().sum::<f32>() / handle.len() as f32;
        for (what, at) in [("handle", handle), ("name", name.expect("a name"))]
            .into_iter()
            .chain(glyphs.iter().map(|rect| ("button", rect.center().y)))
        {
            assert!(
                (at - header_buttons::TITLE_LINE).abs() < 0.6,
                "the {what} is at {at} at {width}"
            );
        }
        // The star follows the title; only the cross is in the corner.
        let star = glyphs
            .iter()
            .min_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("a star");
        assert!(star.left() > name_end, "{star:?} over the name at {width}");
        assert!(
            star.right() < width - 40.0,
            "{star:?} in the corner at {width}"
        );
        if rows == 1 {
            let change = change_start.expect("the change on the title row");
            assert!(star.right() < change.x, "{star:?} after the change");
        }
    }
}
