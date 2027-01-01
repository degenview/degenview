//! What a drawing is made of: the parts an icon's entry in the [catalogue](super::catalogue) lists.

use super::pen::{At, Pen};
use eframe::egui::Pos2;

/// One piece of an icon, in coordinates of the 16×16 grid. Parts are painted in the order listed.
pub(super) enum Part {
    /// An open line through the points.
    Line(&'static [At]),
    /// A line through the points and back to the first.
    Closed(&'static [At]),
    /// A filled polygon.
    Fill(&'static [At]),
    /// An open line of points and arcs.
    Path(&'static [Step]),
    /// A [`Part::Path`] closed back to its start.
    ClosedPath(&'static [Step]),
    /// Centre, radius, and the angles it runs between in degrees, clockwise from the right.
    Arc(At, f32, f32, f32),
    /// Centre and radius of a circle's outline.
    Ring(At, f32),
    /// Centre and radius of a filled circle.
    Dot(At, f32),
    /// Two opposite corners of a rectangle's outline, and its corner radius.
    Frame(At, At, f32),
    /// Two opposite corners of a filled rectangle, and its corner radius.
    Block(At, At, f32),
    /// Two opposite corners of a pane filled lightly, just inside its outline.
    Tint(At, At),
    /// A straight stroke that keeps to the pixels when it is level or upright.
    Segment(At, At),
    /// A straight stroke in dashes: its ends, the length of a dash and of a gap.
    Dashed(At, At, f32, f32),
    /// A character, the top left of its box and its height.
    Letter(char, At, f32),
    /// Parts in half the ink: what stands behind the icon's subject.
    Faint(&'static [Part]),
    /// Parts cut out of a filled shape in a dark stroke this wide.
    Cut(f32, &'static [Part]),
    /// Parts in a stroke this wide.
    Stroked(f32, &'static [Part]),
    /// The mirror image of parts.
    Mirrored(&'static [Part]),
    /// What must be worked out rather than listed: curves, stars, tilted shapes.
    Draw(fn(&Pen)),
}

/// One step of a [`Part::Path`].
pub(super) enum Step {
    To(At),
    /// Around an arc, given as [`Part::Arc`] is.
    Around(At, f32, f32, f32),
}

pub(super) fn paint(pen: &Pen, parts: &[Part]) {
    for part in parts {
        part.paint(pen);
    }
}

impl Part {
    fn paint(&self, pen: &Pen) {
        match *self {
            Self::Line(points) => pen.line(pen.points(points)),
            Self::Closed(points) => pen.closed(pen.points(points)),
            Self::Fill(points) => pen.fill(&pen.points(points)),
            Self::Path(steps) => pen.line(trace(pen, steps)),
            Self::ClosedPath(steps) => pen.closed(trace(pen, steps)),
            Self::Arc(centre, radius, from, to) => {
                pen.line(pen.arc(centre, radius, from, to).collect());
            }
            Self::Ring(centre, radius) => pen.ring(centre, radius),
            Self::Dot(centre, radius) => pen.dot(centre, radius),
            Self::Frame(a, b, corner) => pen.frame(a, b, corner),
            Self::Block(a, b, corner) => pen.block(a, b, corner),
            Self::Tint(a, b) => pen.tint(a, b),
            Self::Segment(a, b) => pen.segment(a, b),
            Self::Dashed(a, b, dash, gap) => pen.dashed(a, b, dash, gap),
            Self::Letter(letter, corner, height) => pen.letter(letter, corner, height),
            Self::Faint(parts) => paint(&pen.faint(), parts),
            Self::Cut(width, parts) => paint(&pen.cutter(width), parts),
            Self::Stroked(width, parts) => paint(&pen.stroked(width), parts),
            Self::Mirrored(parts) => paint(&pen.mirror(), parts),
            Self::Draw(draw) => draw(pen),
        }
    }
}

fn trace(pen: &Pen, steps: &[Step]) -> Vec<Pos2> {
    let mut points = Vec::with_capacity(steps.len());
    for step in steps {
        match *step {
            Step::To(point) => points.push(pen.at(point)),
            Step::Around(centre, radius, from, to) => {
                points.extend(pen.arc(centre, radius, from, to));
            }
        }
    }
    points
}
