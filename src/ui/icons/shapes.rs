//! The drawings that are worked out rather than listed: curves, stars and repeated marks. The
//! icons of the [catalogue](super::catalogue) reach them through
//! [`Part::Draw`](super::part::Part::Draw).

use super::pen::{At, Pen, polar};
use eframe::egui::Pos2;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_8, PI, TAU};

const MIDDLE: At = (8.0, 8.0);

/// `tips` tips at `outer` from `centre`, with points at `inner` between them, the first tip at the
/// angle `start` in radians.
fn star(pen: &Pen, centre: At, tips: usize, start: f32, outer: f32, inner: f32) -> Vec<Pos2> {
    (0..2 * tips)
        .map(|i| {
            let radius = if i % 2 == 0 { outer } else { inner };
            pen.at(polar(centre, radius, start + i as f32 * PI / tips as f32))
        })
        .collect()
}

/// The five-pointed star, a little below the middle so that it looks centred.
pub(super) fn five_pointed(pen: &Pen, outer: f32, inner: f32) -> Vec<Pos2> {
    star(pen, (8.0, 8.6), 5, -FRAC_PI_2, outer, inner)
}

pub(super) fn sparkle(pen: &Pen, centre: At, radius: f32) {
    pen.fill(&star(pen, centre, 4, 0.0, radius, radius * 0.3));
}

/// A seal's edge, in twelve small waves.
pub(super) fn seal(pen: &Pen) {
    pen.closed(star(pen, MIDDLE, 12, 0.0, 7.1, 6.1));
}

pub(super) fn octagon(pen: &Pen) {
    pen.fill(&star(pen, MIDDLE, 4, FRAC_PI_8, 7.4, 7.4));
}

/// A hexagon standing on a corner.
pub(super) fn hexagon(pen: &Pen, radius: f32) {
    let corner = |k: u8| polar(MIDDLE, radius, (-90.0 + f32::from(k) * 60.0).to_radians());
    pen.closed((0..6).map(|k| pen.at(corner(k))).collect());
}

pub(super) fn dashed_circle(pen: &Pen) {
    for i in 0..8_u8 {
        let from = f32::from(i) * FRAC_PI_4;
        let to = from + FRAC_PI_4 * 0.55;
        let point = |k: u8| polar(MIDDLE, 6.0, from + (to - from) * f32::from(k) / 4.0);
        pen.line((0..=4).map(|k| pen.at(point(k))).collect());
    }
}

/// The two halves of a turning circle, without their arrow heads.
pub(super) fn half_turns(pen: &Pen) {
    pen.line(pen.arc_in(10, MIDDLE, 5.6, 200.0, 340.0).collect());
    pen.line(pen.arc_in(10, MIDDLE, 5.6, 20.0, 160.0).collect());
}

/// A dial with its needle at `angle` degrees.
pub(super) fn gauge(pen: &Pen, angle: f32) {
    let hub = (8.0, 9.0);
    pen.line(pen.arc(hub, 6.4, 135.0, 405.0).collect());
    pen.line(pen.points(&[hub, polar(hub, 4.3, angle.to_radians())]));
    pen.dot(hub, 1.3);
}

pub(super) fn sun_rays(pen: &Pen) {
    for k in 0..8_u8 {
        let angle = (f32::from(k) * 45.0).to_radians();
        pen.line(pen.points(&[polar(MIDDLE, 5.0, angle), polar(MIDDLE, 7.0, angle)]));
    }
}

/// A strip between the outer disc's lit edge and the shadow disc's edge, horn to horn (the
/// circles' intersections), so the concave crescent fills cleanly.
pub(super) fn moon(pen: &Pen) {
    // Down the outer arc, back up the inner one; the horns are shared by both.
    let mut outline: Vec<Pos2> = pen.arc_in(24, MIDDLE, 6.3, 6.9, 263.1).collect();
    let shadow = pen.arc_in(24, (11.2, 4.8), 5.0, 52.3, 217.6);
    outline.extend(shadow.rev().skip(1).take(23));
    let n = outline.len() as u32;
    // Outer point `k` stands across from inner point `n - k`.
    let across = move |k: u32| if k == 0 || k == 24 { k } else { n - k };
    let strip =
        (1..=24_u32).flat_map(|k| [[k - 1, across(k - 1), k], [across(k - 1), k, across(k)]]);
    pen.fill_triangles(&outline, None, strip);
}

/// An ellipse about the middle, its radii across and down, in `steps` strokes. `closing` ends it on
/// its first point once more.
fn ellipse(pen: &Pen, (across, down): At, steps: u8, closing: bool) {
    let point = |k: u8| {
        let angle = f32::from(k) / f32::from(steps) * TAU;
        pen.at((8.0 + across * angle.cos(), 8.0 + down * angle.sin()))
    };
    pen.closed((0..steps + u8::from(closing)).map(point).collect());
}

pub(super) fn wide_ellipse(pen: &Pen) {
    ellipse(pen, (6.4, 4.2), 28, false);
}

pub(super) fn meridian(pen: &Pen) {
    ellipse(pen, (3.0, 6.4), 24, true);
}

/// The golden spiral, from its middle out: sampled from the curve itself, then fitted to the
/// icon's box.
pub(super) fn golden_spiral(pen: &Pen) {
    let raw: Vec<At> = (0..=120)
        .map(|k| {
            let t = -2.0 + 6.2 * k as f32 / 120.0;
            let r = 1.618_f32.powf(t);
            let a = (t * 90.0 + 180.0).to_radians();
            (r * a.cos(), r * a.sin())
        })
        .collect();
    let low = raw
        .iter()
        .fold((f32::MAX, f32::MAX), |m, v| (m.0.min(v.0), m.1.min(v.1)));
    let high = raw
        .iter()
        .fold((f32::MIN, f32::MIN), |m, v| (m.0.max(v.0), m.1.max(v.1)));
    let fit = 11.4 / (high.0 - low.0).max(high.1 - low.1);
    let mid = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
    pen.line(
        raw.iter()
            .map(|(x, y)| pen.at((8.0 + (x - mid.0) * fit, 8.0 + (y - mid.1) * fit)))
            .collect(),
    );
}

/// A low arch with a dot at each end.
pub(super) fn arch(pen: &Pen) {
    let (centre, radius, from, to) = ((8.0, 13.5), 8.6, -152.0_f32, -28.0_f32);
    pen.line(pen.arc(centre, radius, from, to).collect());
    for end in [from, to] {
        pen.dot(polar(centre, radius, end.to_radians()), 1.3);
    }
}

/// One bow: a quadratic curve.
pub(super) fn bow(pen: &Pen) {
    let ((x0, y0), (cx, cy), (x1, y1)) = ((2.0, 12.4), (8.0, -1.4), (14.0, 12.4));
    let point = |i: u8| {
        let t = f32::from(i) / 18.0;
        let u = 1.0 - t;
        pen.at((
            u * u * x0 + 2.0 * u * t * cx + t * t * x1,
            u * u * y0 + 2.0 * u * t * cy + t * t * y1,
        ))
    };
    pen.line((0..=18).map(point).collect());
}

/// Two bows, one up and one down: a cubic curve.
pub(super) fn double_bow(pen: &Pen) {
    let ((x0, y0), (x1, y1)) = ((2.0, 12.6), (5.6, -1.6));
    let ((x2, y2), (x3, y3)) = ((10.4, 17.6), (14.0, 3.4));
    let point = |i: u8| {
        let t = f32::from(i) / 24.0;
        let u = 1.0 - t;
        pen.at((
            u * u * u * x0 + 3.0 * u * u * t * x1 + 3.0 * u * t * t * x2 + t * t * t * x3,
            u * u * u * y0 + 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t * y3,
        ))
    };
    pen.line((0..=24).map(point).collect());
}

pub(super) fn sine_wave(pen: &Pen) {
    let point = |k: u8| {
        let t = f32::from(k) / 28.0;
        pen.at((1.4 + 13.2 * t, 8.0 - 4.6 * (TAU * t).sin()))
    };
    pen.line((0..=28).map(point).collect());
}

/// One link of a chain about `(x, y)`: a rounded bar on the rising diagonal.
pub(super) fn chain_link(pen: &Pen, (x, y): At) {
    let (half, radius, tilt) = (2.3, 2.3, -45.0_f32);
    let (dx, dy) = (
        tilt.to_radians().cos() * half,
        tilt.to_radians().sin() * half,
    );
    let mut points: Vec<Pos2> = pen
        .arc((x + dx, y + dy), radius, tilt - 90.0, tilt + 90.0)
        .collect();
    points.extend(pen.arc((x - dx, y - dy), radius, tilt + 90.0, tilt + 270.0));
    pen.closed(points);
}

/// Three open-high-low-close bars.
pub(super) fn bars(pen: &Pen) {
    for (x, top, bottom, open, close) in [
        (3.6, 5.0, 12.0, 8.2, 6.4),
        (8.0, 3.0, 10.0, 8.6, 4.6),
        (12.4, 6.0, 13.4, 10.4, 8.0),
    ] {
        pen.line(pen.points(&[(x, top), (x, bottom)]));
        pen.line(pen.points(&[(x - 1.8, open), (x, open)]));
        pen.line(pen.points(&[(x, close), (x + 1.8, close)]));
    }
}

/// Three candles with dashed wicks.
pub(super) fn ghost_candles(pen: &Pen) {
    for (x, top, body_top, body_bottom, bottom) in [
        (4.0, 6.0, 7.6, 11.0, 12.6),
        (8.0, 4.0, 5.6, 9.4, 11.6),
        (12.0, 2.8, 4.4, 8.0, 9.6),
    ] {
        pen.dashed((x, top), (x, bottom), 1.4, 1.2);
        pen.frame((x - 1.7, body_top), (x + 1.7, body_bottom), 0.4);
    }
}

/// The rows of a volume profile, growing from its left edge.
pub(super) fn profile_rows(pen: &Pen) {
    for (y, width) in [(3.4, 5.0), (6.0, 8.6), (8.6, 10.8), (11.2, 6.4)] {
        pen.block((2.4, y - 0.8), (2.4 + width, y + 0.8), 0.3);
    }
}

pub(super) fn bug_legs(pen: &Pen) {
    for (side, sign) in [(4.7, -1.0), (11.3, 1.0)] {
        pen.line(pen.points(&[(side, 8.2), (8.0 + sign * 6.4, 6.8)]));
        pen.line(pen.points(&[(side - sign * 0.2, 9.8), (8.0 + sign * 7.0, 9.8)]));
        pen.line(pen.points(&[(side, 11.4), (8.0 + sign * 6.4, 13.0)]));
    }
}

/// The ticks along a ruler that lies on the rising diagonal, every second one longer.
pub(super) fn ruler_ticks(pen: &Pen) {
    for k in 0..5_u8 {
        let along = f32::from(k) * 1.75;
        let (x, y) = (4.3 + along, 7.7 - along);
        let reach = if k % 2 == 0 { 2.4 } else { 1.4 };
        let base = pen.at((x, y));
        pen.line(vec![base, base + pen.span(reach, reach)]);
    }
}

/// The dot at a bell's shoulder, cut clear of the bell.
pub(super) fn bell_badge(pen: &Pen) {
    pen.dot_in((12.5, 4.0), 2.8, crate::ui::theme::surface());
    pen.dot((12.5, 4.0), 1.7);
}
