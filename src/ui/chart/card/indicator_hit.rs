//! Whether a source is under a point. Its lines and marks are painted once more, by the chart's
//! own painters, into a painter that shows nothing, and the shapes left there are tested: what
//! can be hit is what is seen. Fills are not targets, as on TradingView.

use crate::ui::drawing::geometry as geo;
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape};

/// What of a source's shapes can be hit, and how near the pointer has to come.
#[derive(Clone, Copy)]
pub(super) struct Targets {
    /// Whether the meshes painted count: a script's histogram, columns and area plots are
    /// meshes, and so are the tints inside Bollinger's bands and under an area chart, which are
    /// not targets.
    meshes: bool,
    /// How far (px) from a line or an outline still counts.
    reach: f32,
    /// The same for a filled mark, which is a target as it is.
    solid_reach: f32,
}

impl Targets {
    /// An indicator's thin lines, which are given room.
    pub const LINES: Self = Self {
        meshes: false,
        reach: 5.0,
        solid_reach: 2.0,
    };
    /// The same where meshes are marks.
    pub const LINES_AND_MESHES: Self = Self {
        meshes: true,
        ..Self::LINES
    };
    /// The candles: only what they paint, or they would take every line that runs beside them.
    pub const SERIES: Self = Self {
        meshes: false,
        reach: 1.0,
        solid_reach: 0.5,
    };
}

/// Whether anything `paint` draws lies under `at`.
pub(super) fn covers(
    painter: &Painter,
    at: Pos2,
    targets: Targets,
    paint: impl FnOnce(&Painter),
) -> bool {
    // An empty clip, which a narrower one inside `paint` cannot widen: nothing reaches the screen.
    let unseen = painter.with_clip_rect(Rect::NOTHING);
    let next = || {
        unseen.ctx().graphics(|layers| {
            layers
                .get(unseen.layer_id())
                .map_or(0, |list| list.next_idx().0)
        })
    };
    let start = next();
    paint(&unseen);
    unseen.ctx().graphics(|layers| {
        layers.get(unseen.layer_id()).is_some_and(|list| {
            list.all_entries()
                .skip(start)
                .any(|entry| hits(&entry.shape, at, targets))
        })
    })
}

fn hits(shape: &Shape, at: Pos2, targets: Targets) -> bool {
    let Targets {
        meshes,
        reach,
        solid_reach,
    } = targets;
    match shape {
        Shape::Vec(shapes) => shapes.iter().any(|shape| hits(shape, at, targets)),
        Shape::LineSegment { points, stroke } => {
            geo::distance_to_segment(at, points[0], points[1]) <= reach + stroke.width / 2.0
        }
        Shape::Path(path) => {
            let solid = path.closed && path.fill != Color32::TRANSPARENT;
            (solid && geo::polygon_contains(&path.points, at))
                || geo::distance_to_polyline(at, &path.points, path.closed)
                    <= reach + path.stroke.width / 2.0
        }
        Shape::Circle(circle) => at.distance(circle.center) <= circle.radius + solid_reach,
        Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => {
            rect.rect.expand(solid_reach).contains(at)
        }
        Shape::Rect(rect) => {
            rect.rect.expand(reach).contains(at) && !rect.rect.shrink(reach).contains(at)
        }
        Shape::Text(_) => shape.visual_bounding_rect().contains(at),
        Shape::Mesh(mesh) => {
            meshes
                && mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
                    let corners =
                        [0, 1, 2].map(|corner| mesh.vertices[triangle[corner] as usize].pos);
                    geo::polygon_contains(&corners, at)
                        || geo::distance_to_polyline(at, &corners, true) <= solid_reach
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{epaint::Mesh, pos2};

    #[test]
    fn a_thin_column_is_caught_just_beside_it() {
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(
            Rect::from_min_max(pos2(10.0, 10.0), pos2(11.0, 90.0)),
            Color32::GREEN,
        );
        let column = Shape::mesh(mesh);
        assert!(hits(&column, pos2(12.5, 50.0), Targets::LINES_AND_MESHES));
        assert!(!hits(&column, pos2(16.0, 50.0), Targets::LINES_AND_MESHES));
        assert!(!hits(&column, pos2(10.5, 50.0), Targets::LINES));
    }
}
