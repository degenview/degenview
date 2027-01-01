//! The positions, the position forecast, the bars pattern, the ghost feed, the sector and the
//! measurers projected onto the plot. Each function turns one geometry and the projection into a
//! [`Screen`]; the arithmetic is in `model::{position, measure, ghost, bars_pattern}`.
//!
//! Everything a number says is worked from the stored prices and the bars the chart draws (never a
//! pixel), and nothing is read from a bar the chart does not have, so during a replay a position
//! or a forecast knows only what the replay has shown. A position is a **drawing**: nothing here
//! can place, change or cancel an order.

use super::Projection;
use super::arrow_shapes::with_heads;
use super::edit::Part;
use super::shape::{
    Candle, CandleLook, ColorBox, LabelLook, LabelPlace, Own, PivotLabel, Screen, Styled, Tag,
    vertex_handles,
};
use crate::format::group_thousands;
use crate::i18n::tr;
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::drawings::style::{DrawingStyle, LineEnd};
use crate::model::forecast;
use crate::model::forecast::measure::MeasureKind;
use crate::model::forecast::position::{
    Evaluation, ForecastResult, Levels, Outcome, Side, Sizing, Stats,
};
use crate::model::forecast::style::{GhostOptions, MeasureOptions, PositionOptions};
use crate::model::pattern::bars::{BarsMode, BarsPattern};
use crate::model::watchlist::quote::compact_number;
use crate::model::{Anchor, Geometry, PriceFormat, Tool};
use crate::ui::chart::series;
use crate::ui::drawing::geometry as geo;
use crate::ui::drawing::render::RulerReadout;
use degenview_market_core::market::bucket::Grid;
use eframe::egui::{Pos2, Rect, pos2, vec2};

/// How far (px) beyond a shape its labels may reach, for its bounds: a position's stats are wide.
const POSITION_REACH: f32 = 260.0;
const LABEL_REACH: f32 = 60.0;
/// How tall, as a fraction of the plot, a new position's target and stop are, and how wide it is.
const TARGET_HEIGHT: f32 = 0.10;
const STOP_HEIGHT: f32 = 0.05;
const WIDTH_FRACTION: f32 = 0.20;
const MIN_WIDTH: f32 = 60.0;
/// The ink of a label on a plate of its own colour.
const WHITE: Rgba = [255, 255, 255, 255];

/// Builds the screen shape of a position, a forecast, a bars pattern, a ghost feed, a sector or a
/// measurer. `anchors` are the geometry's anchors on screen, already checked to be finite.
pub(super) fn project(
    geometry: &Geometry,
    style: &DrawingStyle,
    proj: &Projection,
    anchors: Vec<Pos2>,
) -> Option<Screen> {
    let (screen, reach) = match geometry {
        Geometry::Position {
            side,
            entry,
            target,
            stop,
        } => (
            position(*side, [*entry, *target, *stop], style, proj, &anchors),
            POSITION_REACH,
        ),
        Geometry::Forecast { source, target } => (
            forecast(*source, *target, style, proj, &anchors),
            POSITION_REACH,
        ),
        Geometry::Bars(pattern) => (bars_pattern(pattern, style, proj, &anchors), LABEL_REACH),
        Geometry::Ghost { start, end, seed } => (
            ghost_feed(*start, *end, *seed, &style.ghost, proj, &anchors),
            LABEL_REACH,
        ),
        Geometry::Sector { .. } => (sector(&anchors), LABEL_REACH),
        Geometry::Measure { kind, a, b } => (
            measurement(*kind, *a, *b, style, proj, &anchors),
            POSITION_REACH,
        ),
        _ => return None,
    };
    screen?.finish(style.stroke.width / 2.0 + reach)
}

fn sizing(options: &PositionOptions, point_value: f64) -> Sizing {
    Sizing {
        account: options.account,
        lot: options.lot,
        risk: options.risk,
        risk_is_percent: options.risk_percent,
        leverage: options.leverage,
        point_value,
        qty_precision: options.qty_precision,
    }
}

/// The bar a time falls on, as an index into the bars the chart draws (never before the first).
fn bar_at(proj: &Projection, time_ms: i64) -> usize {
    proj.times.index_of(time_ms).max(0.0) as usize
}

fn solid(color: Rgba) -> Rgba {
    [color[0], color[1], color[2], 255]
}

/// A label on a plate of its own colour.
fn plate(
    at: Pos2,
    text: String,
    fill: Rgba,
    ink: Rgba,
    place: LabelPlace,
    push: f32,
) -> PivotLabel {
    PivotLabel {
        at,
        text,
        look: LabelLook::Plate { fill, ink },
        place,
        push: vec2(0.0, push),
        edge: vec2(0.0, 0.0),
        on_select: false,
        on_lines: 0..0,
    }
}

/// The bars pattern a person has chosen with three clicks: the bars the chart draws from the bar of
/// the first to the bar of the second, set down at the third. `None` for fewer than three anchors
/// or nothing to copy.
pub(super) fn captured_pattern(
    anchors: &[Anchor],
    daily: Option<Grid>,
    proj: &Projection,
) -> Option<Geometry> {
    let [from, to, at, ..] = anchors else {
        return None;
    };
    BarsPattern::capture(
        proj.times.bars(),
        bar_at(proj, from.time_ms),
        bar_at(proj, to.time_ms),
        *at,
    )
    .map(|pattern| Geometry::Bars(pattern.dated(daily)))
}

/// What a bars pattern shows while it is placed: the range being chosen (a date range) after the
/// first click, and the bars themselves following the pointer after the second.
pub(super) fn bars_preview(anchors: &[Anchor], proj: &Projection) -> Option<Geometry> {
    match anchors {
        [from, to] => Some(Geometry::Measure {
            kind: MeasureKind::Date,
            a: *from,
            b: *to,
        }),
        // Only a preview, which keeps no dates.
        [_, _, _, ..] => captured_pattern(anchors, None, proj),
        _ => None,
    }
}

// MARK: Text

/// `value` with its sign and the thousands grouped: `-1,250.00`, `3.5`. Money is shown to the cent
/// below a thousand and to the unit above, as an amount rather than a price.
fn money(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let text = if value.abs() >= 1_000.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    };
    group_thousands(&text)
}

/// A quantity to `places` decimals, trailing zeros dropped.
fn quantity_text(value: f64, places: u8) -> String {
    let text = format!("{value:.*}", usize::from(places.min(8)));
    let trimmed = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    };
    group_thousands(&trimmed)
}

/// A price distance as the chart writes it, with a minus when it is negative.
fn distance_text(format: PriceFormat, distance: f64) -> String {
    if distance < 0.0 {
        format!("-{}", format.format(distance.abs()))
    } else {
        format.format(distance)
    }
}

/// `{price} ({percent}) {ticks}`, each part only when it can be said.
fn offset_text(
    format: PriceFormat,
    distance: f64,
    percent: Option<f64>,
    ticks: Option<f64>,
) -> String {
    let mut parts = vec![distance_text(format, distance)];
    if let Some(percent) = percent {
        parts.push(format!("({percent:.2}%)"));
    }
    if let Some(ticks) = ticks {
        parts.push(group_thousands(&format!("{:.0}", ticks.round())));
    }
    parts.join(" ")
}

// MARK: Positions

/// The entry, target and stop of a new position of `tool` at `entry`, sized from the view: the
/// target a tenth of the plot's height away toward the profit, the stop half that the other way,
/// the right edge a fifth of its
/// width on (**inferred**: TradingView does not say how it sizes one). `None` for a tool that is
/// not a position or a point that is not on the screen.
pub(super) fn sized_position(tool: Tool, entry: Anchor, proj: &Projection) -> Option<[Anchor; 3]> {
    let side = match tool {
        Tool::LongPosition => Side::Long,
        Tool::ShortPosition => Side::Short,
        _ => return None,
    };
    let at = proj.point(entry);
    let width = (proj.plot.width() * WIDTH_FRACTION).max(MIN_WIDTH);
    // The target is toward the profit: higher prices for a long, which is up the screen on an
    // upright scale and down it on an inverted one.
    let toward_profit = side.sign() as f32 * if proj.scale.inverted { 1.0 } else { -1.0 };
    let target = pos2(
        at.x + width,
        at.y + toward_profit * proj.plot.height() * TARGET_HEIGHT,
    );
    let stop = pos2(
        at.x + width,
        at.y - toward_profit * proj.plot.height() * STOP_HEIGHT,
    );
    let time_ms = proj.bar_time(at.x + width);
    let sized = [
        entry,
        Anchor {
            time_ms,
            price: proj.scale.price(target.y),
        },
        Anchor {
            time_ms,
            price: proj.scale.price(stop.y),
        },
    ];
    sized.iter().all(Anchor::is_finite).then_some(sized)
}

fn position(
    side: Side,
    stored: [Anchor; 3],
    style: &DrawingStyle,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let [entry, target, stop] = stored;
    let (at_entry, at_target, at_stop) = (points[0], points[1], points[2]);
    let options = &style.position;
    let mut screen = Screen::empty();
    position_zones(&mut screen, options, [at_entry, at_target, at_stop]);

    // What the trade works out to.
    let levels = Levels {
        entry: entry.price,
        stop: stop.price,
        target: target.price,
    };
    let sizing = sizing(options, proj.point_value);
    let stats = forecast::position::stats(side, levels, &sizing);
    let tick = proj.format.tick_size(entry.price);
    let ticks = |distance: f64| forecast::measure::ticks_between(0.0, distance, tick);
    let evaluation = forecast::position::evaluate(
        side,
        levels,
        proj.market,
        // The right edge may have been dragged past the entry's: the zones span either way.
        proj.market_open(entry.time_ms.min(target.time_ms))
            ..=proj.market_open(entry.time_ms.max(target.time_ms)),
    );
    if let Some(evaluation) = evaluation {
        position_progress(&mut screen, side, entry.price, evaluation, style, proj);
    }
    let middle = (at_entry.x + at_target.x) / 2.0;
    let mut say = |y: f32, text: String, fill: Rgba, place: LabelPlace, push: f32| {
        let mut label = plate(pos2(middle, y), text, fill, style.text.color, place, push);
        label.on_select = !options.always_stats;
        screen.labels.push(label);
    };
    for (y, name, distance, percent, balance) in [
        (
            at_target.y,
            tr!("Target"),
            stats.target_distance,
            stats.target_percent,
            stats.balance_at_target,
        ),
        (
            at_stop.y,
            tr!("Stop"),
            stats.stop_distance,
            stats.stop_percent,
            stats.balance_at_stop,
        ),
    ] {
        let text = if options.compact {
            offset_text(proj.format, distance, percent, None)
        } else {
            let offset = offset_text(proj.format, distance, percent, ticks(distance));
            level_text(name, &offset, balance)
        };
        let away = if y < at_entry.y { -1.0 } else { 1.0 };
        say(y, text, options.label, LabelPlace::Beside, away);
    }
    let amount = evaluation
        .zip(stats.quantity)
        .and_then(|(found, quantity)| {
            let exit = found.exit_price;
            forecast::position::profit_at(side, entry.price, exit, quantity, &sizing)
        });
    let outcome = evaluation.map(|found| found.outcome);
    let fill = match outcome {
        Some(Outcome::Target) => options.success,
        Some(Outcome::Stop) => options.failure,
        Some(Outcome::Open) | None => options.label,
    };
    let summary = position_summary(side, &stats, outcome, amount, options);
    say(at_entry.y, summary, fill, LabelPlace::On, -1.0);

    // The prices, on the axis.
    if style.price_labels {
        for (y, price, color) in [
            (at_entry.y, entry.price, style.stroke.color),
            (at_target.y, target.price, solid(options.profit)),
            (at_stop.y, stop.price, solid(options.stop)),
        ] {
            if y >= proj.plot.top() && y <= proj.plot.bottom() {
                screen.tags.push(Tag::Price { y, price, color });
            }
        }
    }
    Some(screen)
}

/// The handles, the zones and the three levels across them.
fn position_zones(screen: &mut Screen, options: &PositionOptions, points: [Pos2; 3]) {
    let [at_entry, at_target, at_stop] = points;
    // As on TradingView: entry, target and stop down the entry's side, and the width on the other.
    screen.handles = vertex_handles(&[
        at_entry,
        pos2(at_entry.x, at_target.y),
        pos2(at_entry.x, at_stop.y),
        pos2(at_target.x, at_entry.y),
    ]);
    if let Some(width) = screen.handles.last_mut() {
        width.part = Part::Width;
        width.side = true;
    }
    let (left, right) = (at_entry.x.min(at_target.x), at_entry.x.max(at_target.x));
    if right - left >= 0.5 {
        for (end, color) in [(at_target.y, options.profit), (at_stop.y, options.stop)] {
            screen.boxes.push(ColorBox {
                rect: Rect::from_min_max(
                    pos2(left, at_entry.y.min(end)),
                    pos2(right, at_entry.y.max(end)),
                ),
                color,
            });
        }
    }
    for y in [at_entry.y, at_target.y, at_stop.y] {
        screen.lines.push(vec![pos2(left, y), pos2(right, y)]);
    }
}

/// What the target or the stop says: how far it is, and the account after it.
fn level_text(name: &str, offset: &str, balance: Option<f64>) -> String {
    match balance {
        Some(balance) => tr!(
            "{name}: {offset}, Amount: {amount}",
            name = name,
            offset = offset,
            amount = money(balance)
        ),
        None => tr!("{name}: {offset}", name = name, offset = offset),
    }
}

/// The middle of a position: what it is, how it stands, its size and its reward over its risk. A
/// position is a drawing, not an order, and says so.
fn position_summary(
    side: Side,
    stats: &Stats,
    outcome: Option<Outcome>,
    amount: Option<f64>,
    options: &PositionOptions,
) -> String {
    let name = match side {
        Side::Long => tr!("Long"),
        Side::Short => tr!("Short"),
    };
    let amount = amount.map(signed_money);
    let standing = match outcome {
        Some(Outcome::Target | Outcome::Stop) => {
            amount.map(|amount| tr!("Closed P&L: {amount}", amount = amount))
        }
        Some(Outcome::Open) => amount.map(|amount| tr!("Open P&L: {amount}", amount = amount)),
        None => None,
    }
    .unwrap_or_else(|| tr!("P&L: —").to_owned());
    let mut lines = vec![tr!("{name} (hypothetical)", name = name)];
    if options.compact {
        lines.push(standing);
        return lines.join("\n");
    }
    let quantity = stats.quantity.map_or_else(
        || "—".to_owned(),
        |quantity| quantity_text(quantity, options.qty_precision),
    );
    lines.push(tr!(
        "{standing}, Qty: {quantity}",
        standing = standing,
        quantity = quantity
    ));
    lines.push(tr!(
        "Risk/Reward Ratio: {ratio}",
        ratio = stats
            .risk_reward
            .map_or_else(|| "—".to_owned(), |ratio| format!("{ratio:.2}"))
    ));
    lines.join("\n")
}

/// The part of the trade already played out: the zone it moved into shaded once more, and a dashed
/// line from where it entered to where it stands. Nothing on the entry bar itself, which has no
/// width to shade.
fn position_progress(
    screen: &mut Screen,
    side: Side,
    entry: f64,
    evaluation: Evaluation,
    style: &DrawingStyle,
    proj: &Projection,
) {
    // The evaluation indexes the market's candles, which the chart places by their times.
    let at = |bar: usize, price| {
        proj.point(Anchor {
            time_ms: proj.market[bar].open_time,
            price,
        })
    };
    let start = at(evaluation.entry_bar, entry);
    let end = at(evaluation.exit_bar, evaluation.exit_price);
    if end.x <= start.x || end.y == start.y {
        return;
    }
    let gained = side.sign() * (evaluation.exit_price - entry) >= 0.0;
    screen.boxes.push(ColorBox {
        rect: Rect::from_two_pos(start, end),
        color: if gained {
            style.position.profit
        } else {
            style.position.stop
        },
    });
    screen.styled.push(Styled {
        path: vec![start, end],
        color: style.stroke.color,
        width: style.stroke.width,
        dash: LineDash::Dashed,
    });
}

/// A profit or a loss with its sign: `+12.30`, `-4`.
fn signed_money(value: f64) -> String {
    if value > 0.0 {
        format!("+{}", money(value))
    } else {
        money(value)
    }
}

// MARK: Position forecast

fn forecast(
    source: Anchor,
    target: Anchor,
    style: &DrawingStyle,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let (from, to) = (points[0], points[1]);
    let options = &style.position;
    let mut screen = Screen::empty();
    let (line, heads) = with_heads(
        vec![from, to],
        LineEnd::Plain,
        LineEnd::Arrow,
        style.stroke.width,
    );
    screen.lines.push(line);
    screen.solids = heads;
    screen.handles = vertex_handles(points);

    let upward = to.y <= from.y;
    let plate_fill = style.stroke.color;
    // The source says where it starts; the target how far it goes and how long it takes.
    screen.labels.push(plate(
        from,
        proj.format.format(source.price),
        plate_fill,
        style.text.color,
        LabelPlace::Beside,
        if upward { 1.0 } else { -1.0 },
    ));
    let bars = proj.times.bars_between(source.time_ms, target.time_ms);
    let readout = RulerReadout::new(
        source.price,
        target.price,
        bars,
        (target.time_ms - source.time_ms) / 1000,
    );
    screen.labels.push(plate(
        to,
        format!(
            "{} ({})\n{}",
            readout.price_text(proj.format),
            readout.percent_text(),
            readout.coverage_text()
        ),
        plate_fill,
        style.text.color,
        LabelPlace::Beside,
        if upward { -1.0 } else { 1.0 },
    ));
    // Whether it came true, once the bars say.
    let result = forecast::position::forecast_result(
        source.price,
        target.price,
        proj.market,
        // Not over before the target's own time, which a longer bar opens days ahead of.
        proj.market_open(source.time_ms)..=proj.market_open(target.time_ms).max(target.time_ms),
    );
    if let Some(result) = result {
        let (text, fill) = match result {
            ForecastResult::Success => (tr!("Success"), options.success),
            ForecastResult::Failure => (tr!("Failure"), options.failure),
        };
        screen.labels.push(plate(
            to,
            text.to_owned(),
            fill,
            WHITE,
            LabelPlace::Beside,
            if upward { 1.0 } else { -1.0 },
        ));
    }
    Some(screen)
}

/// Whether a candle `half` wide either side of `x` is wholly past a side of the plot.
fn off_plot(proj: &Projection, x: f32, half: f32) -> bool {
    x + half < proj.plot.left() - 2.0 || x - half > proj.plot.right() + 2.0
}

// MARK: Bars pattern

fn bars_pattern(
    pattern: &BarsPattern,
    style: &DrawingStyle,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let mut screen = Screen::empty();
    screen.handles = vertex_handles(points);
    let first = proj.times.index_of(pattern.at.time_ms);
    let color = style.stroke.color;
    let mut path: Vec<Pos2> = Vec::new();
    let mut candles = Vec::new();
    for (index, bar) in pattern.shown().iter().enumerate() {
        let x = proj.x_at_index(first + index as f64);
        let slot = proj.width_at(first + index as f64);
        let half = series::candle_half_width(slot);
        if off_plot(proj, x, half) {
            continue;
        }
        let y = |offset: f64| proj.scale.y(pattern.at.price + offset);
        let [open, high, low, close] = [y(bar[0]), y(bar[1]), y(bar[2]), y(bar[3])];
        if let Some(price) = pattern.mode.line_price(bar) {
            path.push(pos2(x, y(price)));
            continue;
        }
        let look = match pattern.mode {
            BarsMode::Candles => CandleLook::Body {
                // A rising candle is hollow-ish, a falling one solid, in the one colour.
                fill: if close <= open {
                    [color[0], color[1], color[2], color[3] / 3]
                } else {
                    color
                },
                border: Some(color),
                wick: Some(color),
            },
            _ => CandleLook::Stick { color },
        };
        candles.push(Candle {
            x,
            open,
            high,
            low,
            close,
            half,
            slot,
            look,
        });
        screen.hit.push(Rect::from_min_max(
            pos2(x - half, high.min(low)),
            pos2(x + half, high.max(low)),
        ));
    }
    if path.len() >= 2 {
        screen.lines.push(path);
    }
    screen.own = Own::Candles(candles);
    Some(screen)
}

// MARK: Ghost feed

fn ghost_feed(
    start: Anchor,
    end: Anchor,
    seed: u64,
    options: &GhostOptions,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let mut screen = Screen::empty();
    screen.handles = vertex_handles(points);
    // Chronologically: the run goes from the earlier anchor's price to the later one's, whichever
    // was placed first (a run "backward" is simply placed from the right).
    let (earlier, later) = if start.time_ms <= end.time_ms {
        (start, end)
    } else {
        (end, start)
    };
    let (from, to) = (
        proj.times.index_of(earlier.time_ms),
        proj.times.index_of(later.time_ms),
    );
    let count = ((to - from).max(1.0) as usize).min(forecast::ghost::MAX_CANDLES);
    let base = if earlier.price != 0.0 {
        earlier.price.abs()
    } else {
        later.price.abs()
    };
    // The size of a candle: what was asked for, or what the bars before it were.
    let average = if options.average > 0.0 {
        f64::from(options.average) / 100.0 * base
    } else {
        forecast::ghost::recent_range(
            proj.times.bars(),
            from.max(0.0) as usize,
            forecast::ghost::RANGE_WINDOW,
        )
        .unwrap_or(0.005 * base)
    };
    let run = forecast::ghost::candles(
        earlier.price,
        later.price,
        count,
        average,
        f64::from(options.variance) / 100.0,
        seed,
    );
    let mut candles = Vec::with_capacity(run.len());
    for (index, candle) in run.iter().enumerate() {
        let x = proj.x_at_index(from + (index + 1) as f64);
        let slot = proj.width_at(from + (index + 1) as f64);
        let half = series::candle_half_width(slot);
        if off_plot(proj, x, half) {
            continue;
        }
        let [open, high, low, close] = [
            proj.scale.y(candle.open),
            proj.scale.y(candle.high),
            proj.scale.y(candle.low),
            proj.scale.y(candle.close),
        ];
        let up = candle.close >= candle.open;
        candles.push(Candle {
            x,
            open,
            high,
            low,
            close,
            half,
            slot,
            look: CandleLook::Body {
                fill: if up { options.up } else { options.down },
                border: options.draw_border.then_some(if up {
                    options.up_border
                } else {
                    options.down_border
                }),
                wick: options.draw_wick.then_some(options.wick),
            },
        });
        screen.hit.push(Rect::from_min_max(
            pos2(x - half, high.min(low)),
            pos2(x + half, high.max(low)),
        ));
    }
    screen.own = Own::Candles(candles);
    Some(screen)
}

// MARK: Sector

fn sector(points: &[Pos2]) -> Option<Screen> {
    let (center, edge, tip) = (points[0], points[1], points[2]);
    let mut screen = Screen::empty();
    screen.handles = vertex_handles(points);
    screen.guides.push([center, tip]);
    let radius = center.distance(edge);
    if radius < 1.0 {
        return Some(screen);
    }
    // From the ray to the edge to the ray to the tip, the short way round.
    let start = (edge.y - center.y).atan2(edge.x - center.x);
    let end = (tip.y - center.y).atan2(tip.x - center.x);
    let mut sweep = end - start;
    while sweep > std::f32::consts::PI {
        sweep -= std::f32::consts::TAU;
    }
    while sweep < -std::f32::consts::PI {
        sweep += std::f32::consts::TAU;
    }
    let arc = geo::Arc {
        center,
        radius,
        start_angle: start,
        sweep,
    }
    .flatten();
    let mut polygon = vec![center];
    polygon.extend(arc);
    screen.outlines.push(polygon.clone());
    screen.fill = polygon;
    Some(screen)
}

// MARK: Measurers

/// What a measurer says: the price move on one line, the bars and the time on the next, then the
/// volume.
fn measured_lines(
    kind: MeasureKind,
    a: Anchor,
    b: Anchor,
    options: &MeasureOptions,
    proj: &Projection,
) -> Vec<String> {
    let tick = proj.format.tick_size(a.price);
    let secs = (b.time_ms - a.time_ms) / 1000;
    let readout = RulerReadout::new(
        a.price,
        b.price,
        proj.times.bars_between(a.time_ms, b.time_ms),
        secs,
    );
    let mut lines: Vec<String> = Vec::new();
    if kind.has_price() {
        let mut parts: Vec<String> = Vec::new();
        if options.price {
            parts.push(readout.price_text(proj.format));
        }
        if options.percent && forecast::measure::percent_change(a.price, b.price).is_some() {
            parts.push(format!("({})", readout.percent_text()));
        }
        if options.ticks
            && let Some(ticks) = forecast::measure::ticks_between(a.price, b.price, tick)
        {
            let ticks = ticks.round();
            parts.push(format!(
                "{}{}",
                if ticks > 0.0 { "+" } else { "" },
                group_thousands(&format!("{ticks:.0}"))
            ));
        }
        if !parts.is_empty() {
            lines.push(parts.join(" "));
        }
    }
    if kind.has_time() {
        let mut parts: Vec<String> = Vec::new();
        if options.bars {
            parts.push(readout.bars_text());
        }
        let duration = readout.duration_text();
        if options.time && !duration.is_empty() {
            parts.push(duration);
        }
        if !parts.is_empty() {
            lines.push(parts.join(" · "));
        }
        if options.volume
            && let Some(volume) = forecast::measure::volume_over(
                proj.times.bars(),
                proj.times.index_of(a.time_ms),
                proj.times.index_of(b.time_ms),
            )
        {
            lines.push(tr!("Volume: {volume}", volume = compact_number(volume)));
        }
    }
    lines
}

fn measurement(
    kind: MeasureKind,
    a: Anchor,
    b: Anchor,
    style: &DrawingStyle,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let (pa, pb) = (points[0], points[1]);
    let options = &style.measure;
    let plot = proj.plot;
    // A price range is a box over the width of the drag, a date range one over the plot's height.
    let (top, bottom) = if kind.has_price() {
        (pa.y.min(pb.y), pa.y.max(pb.y))
    } else {
        (plot.top(), plot.bottom())
    };
    let (left, right) = if kind.has_time() {
        (pa.x.min(pb.x), pa.x.max(pb.x))
    } else {
        (pa.x.min(pb.x), pa.x.max(pb.x).max(pa.x.min(pb.x) + 1.0))
    };
    let mut screen = Screen::empty();
    screen.handles = vertex_handles(points);
    let rect = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
    let polygon = vec![
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    screen.outlines.push(polygon.clone());
    screen.fill = polygon;

    // The arrows: one across the price move, one along the time.
    let middle = rect.center();
    let mut arrow = |from: Pos2, to: Pos2| {
        let (line, heads) = with_heads(
            vec![from, to],
            LineEnd::Plain,
            LineEnd::Arrow,
            style.stroke.width,
        );
        screen.lines.push(line);
        screen.solids.extend(heads);
    };
    if kind.has_price() && (pb.y - pa.y).abs() > 1.0 {
        arrow(pos2(middle.x, pa.y), pos2(middle.x, pb.y));
    }
    if kind.has_time() && (pb.x - pa.x).abs() > 1.0 {
        let y = if kind.has_price() {
            middle.y
        } else {
            crate::ui::kit::fit::keep_within((pa.y + pb.y) / 2.0, plot.top(), plot.bottom())
        };
        arrow(pos2(pa.x, y), pos2(pb.x, y));
    }

    let lines = measured_lines(kind, a, b, options, proj);
    if !lines.is_empty() {
        let (at, place, push) = match kind {
            MeasureKind::Date => (middle, LabelPlace::On, -1.0),
            _ => {
                let up = pb.y <= pa.y;
                (
                    pos2(middle.x, if up { top } else { bottom }),
                    LabelPlace::Beside,
                    if up { -1.0 } else { 1.0 },
                )
            }
        };
        screen.labels.push(plate(
            at,
            lines.join("\n"),
            options.label,
            WHITE,
            place,
            push,
        ));
    }
    // A note of the user's sits above the box.
    screen.text = Some(super::shape::TextPlace::At {
        point: pos2(middle.x, top),
        above: true,
    });
    Some(screen)
}
