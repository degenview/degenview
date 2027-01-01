//! The geometry a tool makes of the anchors placed with it, finished or not.

use super::{Anchor, Geometry};
use crate::model::drawings::MAX_POINTS;
use crate::model::drawings::tool::{Placed, Tool};

impl Geometry {
    /// What `tool` would draw if the pointer sat on the last of `anchors` now: the anchors
    /// placed so far plus the one following the pointer, with any still missing filled in so
    /// the preview is already a recognisable shape (a curve starts out straight, a triangle as a
    /// line). Never rejected for being degenerate, because a preview may be; `None` only for a
    /// tool that draws no geometry of its anchors alone (the layer previews copied bars) or for no
    /// anchors.
    pub fn preview(tool: Tool, anchors: &[Anchor]) -> Option<Self> {
        let outline = tool.spec().outline?;
        let mut geometry = (outline.geometry)(Placed::new(anchors)?);
        geometry.align_followers();
        Some(geometry)
    }

    /// The geometry `tool` draws through `anchors`, or `None` when they do not fit it (wrong
    /// count, not finite, or a shape with no extent such as a rectangle of one point).
    pub fn from_anchors(tool: Tool, anchors: &[Anchor]) -> Option<Self> {
        let spec = tool.spec();
        let fits =
            anchors.len() <= MAX_POINTS && spec.outline?.needs.met_by(anchors, spec.placement);
        fits.then(|| Self::preview(tool, anchors))?
    }
}
