//! The Brush and the Highlighter projected onto the plot: a smoothed stroke, painted as a mesh or,
//! when it is translucent, as an image.

use super::Projection;
use super::shape::{Ink, Own, Screen};
use crate::model::Anchor;
use crate::model::drawings::style::DrawingStyle;
use crate::ui::chart::series;
use crate::ui::drawing::geometry as geo;
use eframe::egui::{Pos2, vec2};
use std::sync::{Arc, OnceLock};

/// Builds the screen shape of a stroke through `points`.
pub(super) fn project(
    points: &[Anchor],
    smooth: bool,
    style: &DrawingStyle,
    proj: &Projection,
) -> Option<Screen> {
    // The samples of an older stroke stand between bars too.
    let raw: Vec<Pos2> = points
        .iter()
        .map(|point| proj.place(*point, smooth))
        .collect();
    if !geo::all_finite(&raw) {
        return None;
    }
    let smoothed = if smooth {
        geo::brush_curve(&raw)
    } else {
        geo::smooth(&raw, 2, 40_000)
    };
    // Smoothing multiplies the points; most are now on straight runs, so drop them again.
    let smoothed: Vec<Pos2> = geo::simplify_indices(&smoothed, 0.15)
        .into_iter()
        .map(|index| smoothed[index])
        .collect();
    let width = style.stroke.width;
    let mut screen = Screen::empty();
    // A stroke wholly off the plot is neither painted nor picked, so nothing is built for it;
    // panning it into view builds it then.
    let on_plot =
        geo::bounds(&smoothed).is_some_and(|bounds| bounds.expand(width).intersects(proj.plot));
    if on_plot && let Some(ink) = ink(&smoothed, style, proj) {
        screen.own = Own::Freehand(ink);
    }
    screen.lines = vec![if smoothed.len() == 1 {
        // A dot: give it a hair of length so distance tests treat it as a segment.
        vec![smoothed[0], smoothed[0] + vec2(0.01, 0.0)]
    } else {
        smoothed
    }];
    screen.finish(width / 2.0 + 2.0)
}

/// Translucent strokes are painted from a coverage map so a stroke that crosses itself stays one
/// even alpha; opaque ones are a plain mesh.
fn ink(path: &[Pos2], style: &DrawingStyle, proj: &Projection) -> Option<Ink> {
    let width = style.stroke.width;
    if style.stroke.color[3] < 255
        && let Some(mask) = geo::rasterize_stroke(path, width, proj.pixels_per_point)
    {
        return Some(Ink::Mask {
            mask,
            texture: OnceLock::new(),
        });
    }
    geo::stroke_mesh(path, width, series::color(style.stroke.color), 1.0)
        .map(|mesh| Ink::Mesh(Arc::new(mesh)))
}
