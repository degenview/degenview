//! The pen icons are drawn with: it turns coordinates of the 16×16 grid into points of the target
//! rect, and carries the colour and the stroke.

use eframe::egui::{
    Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
    epaint::PathShape, pos2, vec2,
};

/// A point on the 16×16 grid.
pub(super) type At = (f32, f32);

/// Stroke width on the grid.
const WIDTH: f32 = 1.35;

/// Draws on the grid. A copy with another ink or stroke ([`Pen::faint`], [`Pen::stroked`]…) draws on
/// the same one.
#[derive(Clone, Copy)]
pub(super) struct Pen<'a> {
    painter: &'a Painter,
    origin: Pos2,
    /// Points of the screen to one unit of the grid.
    scale: f32,
    color: Color32,
    stroke: Stroke,
    /// Left and right swapped about the middle of the grid.
    mirrored: bool,
}

impl<'a> Pen<'a> {
    /// A pen whose grid is the largest square centred in `rect`.
    pub(super) fn new(painter: &'a Painter, rect: Rect, color: Color32) -> Self {
        let side = rect.width().min(rect.height());
        Self {
            painter,
            origin: rect.center() - Vec2::splat(side / 2.0),
            scale: side / 16.0,
            color,
            stroke: Stroke::NONE,
            mirrored: false,
        }
        .stroked(WIDTH)
    }

    /// The same pen with a stroke `width` wide on the grid, never under a point on the screen.
    pub(super) fn stroked(self, width: f32) -> Self {
        let stroke = Stroke::new((width * self.scale).max(1.0), self.color);
        Self { stroke, ..self }
    }

    /// The same pen in half its ink: the lines that stand behind an icon's subject.
    pub(super) fn faint(self) -> Self {
        let color = self.color.gamma_multiply(0.5);
        let stroke = Stroke::new(self.stroke.width, color);
        Self {
            color,
            stroke,
            ..self
        }
    }

    /// A dark pen `width` wide, for a mark cut out of a filled shape.
    pub(super) fn cutter(self, width: f32) -> Self {
        let color = Color32::from_black_alpha(200);
        Self { color, ..self }.stroked(width)
    }

    /// The same pen drawing the mirror image.
    pub(super) fn mirror(self) -> Self {
        Self {
            mirrored: !self.mirrored,
            ..self
        }
    }

    /// Where `(x, y)` of the grid lies on the screen.
    pub(super) fn at(&self, (x, y): At) -> Pos2 {
        let point = self.origin + vec2(x, y) * self.scale;
        if self.mirrored {
            pos2(2.0 * (self.origin.x + 8.0 * self.scale) - point.x, point.y)
        } else {
            point
        }
    }

    /// How far `x` across and `y` down the grid reach on the screen.
    pub(super) fn span(&self, x: f32, y: f32) -> Vec2 {
        let span = vec2(x, y) * self.scale;
        if self.mirrored {
            vec2(-span.x, span.y)
        } else {
            span
        }
    }

    pub(super) fn points(&self, points: &[At]) -> Vec<Pos2> {
        points.iter().map(|&point| self.at(point)).collect()
    }

    fn rect(&self, a: At, b: At) -> Rect {
        Rect::from_two_pos(self.at(a), self.at(b))
    }

    fn corner(&self, radius: f32) -> CornerRadius {
        CornerRadius::same((radius * self.scale).round().clamp(0.0, 255.0) as u8)
    }

    pub(super) fn line(&self, points: Vec<Pos2>) {
        self.painter
            .add(Shape::Path(PathShape::line(points, self.stroke)));
    }

    pub(super) fn closed(&self, points: Vec<Pos2>) {
        self.painter
            .add(Shape::Path(PathShape::closed_line(points, self.stroke)));
    }

    /// Fills a polygon, fanned from its centroid so concave star shapes fill without artifacts.
    pub(super) fn fill(&self, points: &[Pos2]) {
        let centre = points.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / points.len() as f32;
        let n = points.len() as u32;
        let fan = (0..n).map(|i| [2 * n, i, (i + 1) % n]);
        self.fill_triangles(points, Some(centre.to_pos2()), fan);
    }

    /// Fills `outline` with a soft edge one pixel wide. epaint feathers its own shapes but draws a
    /// mesh as it is given, which leaves a small glyph jagged and drops its sharp tips on a 1x
    /// display. `triangles` cover the inside: indices below `outline.len()` are its points, and
    /// `2 * len` is `hub`, if there is one.
    pub(super) fn fill_triangles(
        &self,
        outline: &[Pos2],
        hub: Option<Pos2>,
        triangles: impl Iterator<Item = [u32; 3]>,
    ) {
        let n = outline.len();
        let half = 0.5 / self.painter.pixels_per_point();
        // Which way round the points go decides which side of an edge is outside.
        let area: f32 = (0..n)
            .map(|i| {
                let (a, b) = (outline[i], outline[(i + 1) % n]);
                a.x * b.y - b.x * a.y
            })
            .sum();
        let outward = |from: Pos2, to: Pos2| {
            let edge = (to - from).normalized();
            vec2(edge.y, -edge.x) * area.signum()
        };
        let offsets: Vec<Vec2> = (0..n)
            .map(|i| {
                let before = outward(outline[(i + n - 1) % n], outline[i]);
                let after = outward(outline[i], outline[(i + 1) % n]);
                let miter = (before + after) / (1.0 + before.dot(after)).max(0.1);
                // A sharp tip's miter would reach far past it.
                miter * half * (2.0 / miter.length().max(2.0))
            })
            .collect();
        let mut mesh = Mesh::default();
        for (point, offset) in outline.iter().zip(&offsets) {
            mesh.colored_vertex(*point - *offset, self.color);
        }
        for (point, offset) in outline.iter().zip(&offsets) {
            mesh.colored_vertex(*point + *offset, Color32::TRANSPARENT);
        }
        if let Some(hub) = hub {
            mesh.colored_vertex(hub, self.color);
        }
        for [a, b, c] in triangles {
            mesh.add_triangle(a, b, c);
        }
        let n = n as u32;
        for i in 0..n {
            let next = (i + 1) % n;
            mesh.add_triangle(i, next, n + i);
            mesh.add_triangle(next, n + next, n + i);
        }
        self.painter.add(Shape::mesh(mesh));
    }

    /// One straight stroke, which epaint snaps to the pixels when it is level or upright.
    pub(super) fn segment(&self, a: At, b: At) {
        self.painter
            .line_segment([self.at(a), self.at(b)], self.stroke);
    }

    pub(super) fn dashed(&self, a: At, b: At, dash: f32, gap: f32) {
        self.painter.extend(Shape::dashed_line(
            &[self.at(a), self.at(b)],
            self.stroke,
            dash * self.scale,
            gap * self.scale,
        ));
    }

    pub(super) fn ring(&self, centre: At, radius: f32) {
        self.painter
            .circle_stroke(self.at(centre), radius * self.scale, self.stroke);
    }

    pub(super) fn dot(&self, centre: At, radius: f32) {
        self.dot_in(centre, radius, self.color);
    }

    /// A dot in another colour than the pen's.
    pub(super) fn dot_in(&self, centre: At, radius: f32, color: Color32) {
        self.painter
            .circle_filled(self.at(centre), radius * self.scale, color);
    }

    /// The outline of a rectangle with rounded corners.
    pub(super) fn frame(&self, a: At, b: At, corner: f32) {
        self.painter.rect_stroke(
            self.rect(a, b),
            self.corner(corner),
            self.stroke,
            StrokeKind::Middle,
        );
    }

    /// A filled rectangle with rounded corners.
    pub(super) fn block(&self, a: At, b: At, corner: f32) {
        self.painter
            .rect_filled(self.rect(a, b), self.corner(corner), self.color);
    }

    /// A pane's tint: a rectangle filled lightly, drawn in a little from its edges.
    pub(super) fn tint(&self, a: At, b: At) {
        self.painter.rect_filled(
            self.rect(a, b).shrink(0.6 * self.scale),
            self.corner(1.8),
            self.color.gamma_multiply(0.55),
        );
    }

    /// The points of an arc about `centre` between two angles in degrees, clockwise from the right.
    pub(super) fn arc(
        &self,
        centre: At,
        radius: f32,
        from: f32,
        to: f32,
    ) -> impl DoubleEndedIterator<Item = Pos2> + ExactSizeIterator + use<'a> {
        let steps = (((to - from).abs() / 12.0).ceil() as usize).max(4);
        self.arc_in(steps, centre, radius, from, to)
    }

    /// [`Pen::arc`] cut into exactly `steps` strokes.
    pub(super) fn arc_in(
        &self,
        steps: usize,
        centre: At,
        radius: f32,
        from: f32,
        to: f32,
    ) -> impl DoubleEndedIterator<Item = Pos2> + ExactSizeIterator + use<'a> {
        let pen = *self;
        (0..steps + 1).map(move |k| {
            let angle = (from + (to - from) * k as f32 / steps as f32).to_radians();
            pen.at(polar(centre, radius, angle))
        })
    }

    /// A character drawn as strokes in a box `height` tall with its top left at `corner`: crisp at
    /// any size, with no font to load. Only the characters the wave icons name.
    pub(super) fn letter(&self, letter: char, (x, y): At, height: f32) {
        let strokes: &[&[At]] = match letter {
            '1' => &[&[(0.4, 1.2), (1.6, 0.0), (1.6, 5.0)]],
            '5' => &[&[
                (2.7, 0.0),
                (0.5, 0.0),
                (0.3, 2.3),
                (1.5, 2.0),
                (2.5, 2.8),
                (2.7, 4.2),
                (1.6, 5.0),
                (0.0, 4.5),
            ]],
            'A' => &[
                &[(0.0, 5.0), (1.4, 0.0), (2.8, 5.0)],
                &[(0.5, 3.4), (2.3, 3.4)],
            ],
            'C' => &[&[
                (2.7, 0.9),
                (1.7, 0.0),
                (0.7, 0.3),
                (0.0, 2.5),
                (0.7, 4.7),
                (1.7, 5.0),
                (2.7, 4.1),
            ]],
            'E' => &[
                &[(2.7, 0.0), (0.0, 0.0), (0.0, 5.0), (2.7, 5.0)],
                &[(0.0, 2.5), (2.1, 2.5)],
            ],
            'W' => &[&[(0.0, 0.0), (0.8, 5.0), (1.6, 1.8), (2.4, 5.0), (3.2, 0.0)]],
            'Y' => &[
                &[(0.0, 0.0), (1.5, 2.6), (3.0, 0.0)],
                &[(1.5, 2.6), (1.5, 5.0)],
            ],
            'Z' => &[&[(0.0, 0.0), (2.8, 0.0), (0.0, 5.0), (2.8, 5.0)]],
            _ => &[],
        };
        let size = height / 5.0;
        let thin = self.stroked(WIDTH * 0.8);
        for stroke in strokes {
            thin.line(
                stroke
                    .iter()
                    .map(|(dx, dy)| self.at((x + dx * size, y + dy * size)))
                    .collect(),
            );
        }
    }
}

/// The point `radius` from `centre` at `angle` in radians, clockwise from the right.
pub(super) fn polar((x, y): At, radius: f32, angle: f32) -> At {
    (x + radius * angle.cos(), y + radius * angle.sin())
}
