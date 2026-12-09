//! Which indicator is under a point. An indicator's lines and marks are painted once more, by the
//! chart's own painters, into a painter that shows nothing, and the shapes left there are tested:
//! what can be hit is what is seen. Fills are not targets, as on TradingView.

use crate::ui::drawing::geometry as geo;
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape};

/// How far (px) from a line or an outline still counts.
const REACH: f32 = 5.0;
/// The same for a filled mark, which is a target as it is.
const SOLID_REACH: f32 = 2.0;

/// Whether the meshes painted are targets: a script's histogram, columns and area plots are
/// meshes, and so is the tint inside Bollinger's bands, which is not one.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Meshes {
    Targets,
    Ignored,
}

/// Whether anything `paint` draws lies under `at`.
pub(super) fn covers(
    painter: &Painter,
    at: Pos2,
    meshes: Meshes,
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
                .any(|entry| hits(&entry.shape, at, meshes))
        })
    })
}

fn hits(shape: &Shape, at: Pos2, meshes: Meshes) -> bool {
    match shape {
        Shape::Vec(shapes) => shapes.iter().any(|shape| hits(shape, at, meshes)),
        Shape::LineSegment { points, stroke } => {
            geo::distance_to_segment(at, points[0], points[1]) <= REACH + stroke.width / 2.0
        }
        Shape::Path(path) => {
            let solid = path.closed && path.fill != Color32::TRANSPARENT;
            (solid && geo::polygon_contains(&path.points, at))
                || geo::distance_to_polyline(at, &path.points, path.closed)
                    <= REACH + path.stroke.width / 2.0
        }
        Shape::Circle(circle) => at.distance(circle.center) <= circle.radius + SOLID_REACH,
        Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => {
            rect.rect.expand(SOLID_REACH).contains(at)
        }
        Shape::Rect(rect) => {
            rect.rect.expand(REACH).contains(at) && !rect.rect.shrink(REACH).contains(at)
        }
        Shape::Text(_) => shape.visual_bounding_rect().contains(at),
        Shape::Mesh(mesh) => {
            meshes == Meshes::Targets
                && mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
                    let corners =
                        [0, 1, 2].map(|corner| mesh.vertices[triangle[corner] as usize].pos);
                    geo::polygon_contains(&corners, at)
                        || geo::distance_to_polyline(at, &corners, true) <= SOLID_REACH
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
        assert!(hits(&column, pos2(12.5, 50.0), Meshes::Targets));
        assert!(!hits(&column, pos2(16.0, 50.0), Meshes::Targets));
        assert!(!hits(&column, pos2(10.5, 50.0), Meshes::Ignored));
    }
}
