//! The anchored VWAP and the volume profiles projected onto the plot.
//!
//! Both are worked from the bars the chart draws (constructed bars on a Renko chart, and only what
//! a replay has shown), by `model::forecast::volume_profile`. A shape is built once per drawing and
//! projection and reused, so the arithmetic is not redone while the pointer moves; a bar whose
//! volume changes rebuilds it (the projection key reads the newest bar's volume). A market with no
//! volume has none to show, and the shape says so instead of drawing a line it made up.

use super::Projection;
use super::shape::{
    Band, ColorBox, LabelLook, LabelPlace, PivotLabel, Screen, Styled, vertex_handles,
};
use crate::i18n::tr;
use crate::model::chart::kind::{LineDash, Rgba};
use crate::model::drawings::style::DrawingStyle;
use crate::model::forecast;
use crate::model::forecast::style::{ProfileOptions, ProfileVolume, RowsLayout};
use crate::model::forecast::volume_profile::{Row, RowSize};
use crate::model::{Anchor, Geometry};
use crate::ui::drawing::geometry::line as lines;
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// How far (px) beyond the shape its labels may reach, for its bounds.
const REACH: f32 = 60.0;
/// The share of its colour's opacity a row outside the value area keeps.
const OUTSIDE_VALUE_AREA: f32 = 0.55;
/// The opacity of the shade between a VWAP's bands.
const BAND_SHADE: f32 = 0.12;
/// Space (px) between a note and the point or histogram it stands above.
const NOTE_GAP: f32 = 7.0;

/// Builds the screen shape of an anchored VWAP or a volume profile. `anchors` are the geometry's
/// anchors on screen, already checked to be finite.
pub(super) fn project(
    geometry: &Geometry,
    style: &DrawingStyle,
    proj: &Projection,
    anchors: Vec<Pos2>,
) -> Option<Screen> {
    let screen = match geometry {
        Geometry::Vwap { at } => vwap(*at, style, proj, &anchors),
        Geometry::FixedProfile { a, b } => profile(Range::Fixed(*a, *b), style, proj, &anchors),
        Geometry::AnchoredProfile { at } => profile(Range::Anchored(*at), style, proj, &anchors),
        _ => return None,
    }?;
    screen.finish(style.stroke.width / 2.0 + REACH)
}

/// The bar a time falls on, as an index into the bars the chart draws (never before the first).
fn bar_at(proj: &Projection, time_ms: i64) -> usize {
    proj.times.index_of(time_ms).max(0.0) as usize
}

fn faded(color: Rgba, factor: f32) -> Rgba {
    [
        color[0],
        color[1],
        color[2],
        (f32::from(color[3]) * factor).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Whether a time is before the first bar the chart has loaded: older bars page in as the chart is
/// scrolled back, so what is drawn then covers only the bars there are.
fn before_the_loaded_bars(proj: &Projection, time_ms: i64) -> bool {
    proj.times.index_of(time_ms) < -0.5
}

/// A grey note on a plate, for what cannot be shown, on `at` as `edge` says
/// ([`PivotLabel::edge`]) and always whole in the plot below the header and the values line.
fn note(at: Pos2, edge: Vec2, text: &str) -> PivotLabel {
    PivotLabel {
        at,
        text: text.to_owned(),
        look: LabelLook::Plate {
            fill: [88, 88, 88, 255],
            ink: [255, 255, 255, 255],
        },
        place: LabelPlace::Within,
        push: vec2(0.0, -1.0),
        edge,
        on_select: false,
        on_lines: 0..0,
    }
}

/// A note standing above a point.
fn note_above(at: Pos2, text: &str) -> PivotLabel {
    note(at - vec2(0.0, NOTE_GAP), vec2(0.0, 1.0), text)
}

/// Whether anything drawn from `left` to `right` is in sight across the plot: what a note of it
/// goes by.
fn reaches(proj: &Projection, left: f32, right: f32) -> bool {
    right >= proj.plot.left() && left <= proj.plot.right()
}

// MARK: Anchored VWAP

fn vwap(
    anchor: Anchor,
    style: &DrawingStyle,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let options = &style.vwap;
    let bars = proj.times.bars();
    let first = bar_at(proj, anchor.time_ms);
    let series = forecast::volume_profile::anchored_vwap(bars, first, options.source);
    let mut screen = Screen::empty();

    // Only the stretch the plot can see (with a bar of margin) is made into a path: counted in
    // bars, as a slot past an edge may be far wider than an ordinary one.
    let (from, to) = (
        proj.index_at(proj.plot.left()) - 1.0,
        proj.index_at(proj.plot.right()) + 1.0,
    );
    let visible: Vec<&forecast::volume_profile::VwapPoint> = series
        .iter()
        .filter(|point| (from..=to).contains(&(point.index as f64)))
        .collect();
    let path = |offset: f64| -> Vec<Pos2> {
        visible
            .iter()
            .filter_map(|point| {
                let price = point.vwap + offset * point.deviation;
                // A band under zero has no place on a logarithmic scale.
                (!proj.scale.logarithmic || price > 0.0)
                    .then(|| pos2(proj.x_at_index(point.index as f64), proj.scale.y(price)))
            })
            .collect()
    };
    let main = path(0.0);
    if main.len() >= 2 {
        screen.lines.push(main);
    }
    for band in options.bands.iter().filter(|band| band.enabled) {
        let multiplier = f64::from(band.multiplier);
        let (upper, lower) = (path(multiplier), path(-multiplier));
        for edge in [&upper, &lower] {
            if edge.len() >= 2 {
                screen.styled.push(Styled {
                    path: edge.clone(),
                    color: band.color,
                    width: 1.0,
                    dash: LineDash::Solid,
                });
            }
        }
        if options.fill && upper.len() >= 2 && upper.len() == lower.len() {
            let mut polygon = upper;
            polygon.extend(lower.into_iter().rev());
            let polygon = lines::clip_polygon(&polygon, proj.plot);
            if polygon.len() >= 3 {
                screen.shades.push(Band {
                    polygon,
                    color: faded(band.color, BAND_SHADE),
                });
            }
        }
    }

    // The handle sits on the line at the anchor's bar, or where the anchor was put when there is no
    // line to sit on.
    let at = series.first().map_or(points[0], |start| {
        pos2(
            proj.x_at_index(start.index as f64),
            proj.scale.y(start.vwap),
        )
    });
    screen.handles = vertex_handles(&[at]);
    // A VWAP runs from its anchor to the newest bar.
    let newest = bars.len().saturating_sub(1) as f64;
    let end = proj.x_at_index(newest) + proj.width_at(newest) / 2.0;
    if reaches(proj, at.x, end) {
        if series.is_empty() && first < bars.len() {
            screen.labels.push(note_above(at, tr!("No volume data")));
        } else if before_the_loaded_bars(proj, anchor.time_ms) {
            screen
                .labels
                .push(note_above(at, tr!("From the loaded bars only")));
        }
    }
    Some(screen)
}

// MARK: Volume profile

/// Which bars a profile covers.
enum Range {
    /// Between two times.
    Fixed(Anchor, Anchor),
    /// From a time to the latest bar.
    Anchored(Anchor),
}

fn profile(
    range: Range,
    style: &DrawingStyle,
    proj: &Projection,
    points: &[Pos2],
) -> Option<Screen> {
    let options = &style.profile;
    let bars = proj.times.bars();
    let mut screen = Screen::empty();
    screen.handles = vertex_handles(points);
    if bars.is_empty() {
        return Some(screen);
    }
    let (first, last) = match range {
        Range::Fixed(a, b) => {
            let (a, b) = (bar_at(proj, a.time_ms), bar_at(proj, b.time_ms));
            (a.min(b), a.max(b))
        }
        Range::Anchored(at) => (bar_at(proj, at.time_ms), bars.len() - 1),
    };
    if first >= bars.len() {
        return Some(screen);
    }
    let last = last.min(bars.len() - 1);

    // The rows: a number of them, or rows of so many of the chart's price steps.
    let size = match options.layout {
        RowsLayout::Rows => RowSize::Count(options.rows),
        RowsLayout::Ticks => {
            RowSize::Height(f64::from(options.ticks) * proj.format.tick_size(bars[first].close))
        }
    };
    let left = proj.x_at_index(first as f64) - proj.width_at(first as f64) / 2.0;
    let right = proj.x_at_index(last as f64) + proj.width_at(last as f64) / 2.0;
    // A range scrolled out of sight takes its notes with it.
    let on_plot = reaches(proj, left, right);
    let Some(built) = forecast::volume_profile::profile(
        bars,
        first,
        last,
        size,
        f64::from(options.value_area) / 100.0,
    ) else {
        // Where the histogram was asked for: between the two points, or above the only one.
        let text = tr!("No volume data");
        match points {
            [a, b] if on_plot => screen.labels.push(note(a.lerp(*b, 0.5), Vec2::ZERO, text)),
            [at] if on_plot => screen.labels.push(note_above(*at, text)),
            _ => {}
        }
        return Some(screen);
    };

    histogram(&mut screen, &built, options, proj, left, right);
    // The point of control and the edges of the value area, across the range.
    let line = |price: f64, to: f32, color: Rgba, width: f32, dash: LineDash| Styled {
        path: vec![
            pos2(left, proj.scale.y(price)),
            pos2(to, proj.scale.y(price)),
        ],
        color,
        width,
        dash,
    };
    // An extended point of control stays in sight after the range has left the plot.
    let line_end = if options.poc && options.extend_poc {
        proj.plot.right().max(right)
    } else {
        right
    };
    if options.poc {
        screen.styled.push(line(
            built.poc_price(),
            line_end,
            options.poc_color,
            1.5,
            options.poc_dash,
        ));
    }
    if options.value_area_lines {
        for price in [built.value_area_high(), built.value_area_low()] {
            screen.styled.push(line(
                price,
                right,
                options.value_area_color,
                1.0,
                options.value_area_dash,
            ));
        }
    }
    // The range, drawn while the profile is selected.
    let (top, bottom) = (
        proj.scale.y(built.rows[built.rows.len() - 1].high),
        proj.scale.y(built.rows[0].low),
    );
    let (top, bottom) = (top.min(bottom), top.max(bottom));
    let starts = match range {
        Range::Fixed(a, b) => a.time_ms.min(b.time_ms),
        Range::Anchored(at) => at.time_ms,
    };
    if reaches(proj, left, line_end) && before_the_loaded_bars(proj, starts) {
        screen.labels.push(note(
            pos2(left, top - NOTE_GAP),
            vec2(-1.0, 1.0),
            tr!("From the loaded bars only"),
        ));
    }
    screen.guides.extend([
        [pos2(left, top), pos2(right, top)],
        [pos2(left, bottom), pos2(right, bottom)],
        [pos2(left, top), pos2(left, bottom)],
        [pos2(right, top), pos2(right, bottom)],
    ]);
    Some(screen)
}

/// A row of the histogram as it is drawn, between two pixel edges.
struct DrawnRow {
    /// Index into the profile's rows.
    index: usize,
    top: f32,
    bottom: f32,
}

/// The rows as they fall on whole pixels, `edge` giving a price's pixel edge: each begins where the
/// one below it ends, so no two overlap or leave a slit between them. Of the rows that share a
/// pixel the longest is drawn (`volume` is what a row's length shows), so the point of control
/// never drops out. A profile always covers at least one `pixel`.
fn rows_on_pixels(
    rows: &[Row],
    volume: impl Fn(&Row) -> f64,
    edge: impl Fn(f64) -> f32,
    pixel: f32,
) -> Vec<DrawnRow> {
    let longer = |index: usize, than: usize| {
        if volume(&rows[index]) > volume(&rows[than]) {
            index
        } else {
            than
        }
    };
    let mut drawn: Vec<DrawnRow> = Vec::new();
    let Some(mut from) = rows.first().map(|row| edge(row.low)) else {
        return drawn;
    };
    // The longest of the rows since the last one drawn.
    let mut longest: Option<usize> = None;
    for (index, row) in rows.iter().enumerate() {
        let shown = longest.map_or(index, |other| longer(index, other));
        let to = edge(row.high);
        if to == from {
            longest = Some(shown);
            continue;
        }
        drawn.push(DrawnRow {
            index: shown,
            top: from.min(to),
            bottom: from.max(to),
        });
        from = to;
        longest = None;
    }
    // Rows left over at the far end share the last pixel drawn.
    match (longest, drawn.last_mut()) {
        (Some(index), Some(last)) => last.index = longer(index, last.index),
        (Some(index), None) => drawn.push(DrawnRow {
            index,
            top: from,
            bottom: from + pixel,
        }),
        (None, _) => {}
    }
    drawn
}

/// The bars of the histogram, from the range's left edge (or its right, leftwards) as wide as the
/// longest bar is allowed, each in its mode's colours, those outside the value area faded.
fn histogram(
    screen: &mut Screen,
    built: &forecast::volume_profile::Profile,
    options: &ProfileOptions,
    proj: &Projection,
    left: f32,
    right: f32,
) {
    let longest = (right - left).abs() * options.width / 100.0;
    let (origin, direction) = if options.right {
        (right, -1.0)
    } else {
        (left, 1.0)
    };
    // What a row's length shows.
    let volume = |row: &Row| match options.volume {
        ProfileVolume::Delta => (row.up - row.down).abs(),
        ProfileVolume::Total | ProfileVolume::UpDown => row.total(),
    };
    let scale = built.rows.iter().map(volume).fold(0.0, f64::max);
    if !(scale.is_finite() && scale > 0.0) {
        return;
    }
    let pixels = proj.pixels_per_point;
    let snap = |at: f32| (at * pixels).round() / pixels;
    let x = |volume: f64| snap(origin + direction * (volume / scale) as f32 * longest);
    let rows = rows_on_pixels(
        &built.rows,
        volume,
        |price| snap(proj.scale.y(price)),
        1.0 / pixels,
    );
    for DrawnRow { index, top, bottom } in rows {
        if bottom < proj.plot.top() - 1.0 || top > proj.plot.bottom() + 1.0 {
            continue;
        }
        let row = &built.rows[index];
        let inside = index >= built.value_area.0 && index <= built.value_area.1;
        let tint = |color: Rgba| faded(color, if inside { 1.0 } else { OUTSIDE_VALUE_AREA });
        let mut bar = |from: f64, to: f64, color: Rgba| {
            let (from, to) = (x(from), x(to));
            if from != to {
                screen.boxes.push(ColorBox {
                    rect: Rect::from_two_pos(pos2(from, top), pos2(to, bottom)),
                    color: tint(color),
                });
            }
        };
        match options.volume {
            ProfileVolume::Total => bar(0.0, row.total(), options.up),
            ProfileVolume::UpDown => {
                bar(0.0, row.up, options.up);
                bar(row.up, row.total(), options.down);
            }
            ProfileVolume::Delta => {
                let side = if row.up >= row.down {
                    options.up
                } else {
                    options.down
                };
                bar(0.0, volume(row), side);
            }
        }
    }
}
