//! Looks that tools of several families start out with.

use crate::model::chart::kind::Rgba;
use crate::model::drawings::style::DrawingStyle;

/// The opacity of a shape's fill: 20 %.
pub(super) const FILL_ALPHA: u8 = 51;
pub(super) const GREEN: Rgba = [8, 153, 129, 255];
pub(super) const RED: Rgba = [242, 54, 69, 255];
pub(super) const ORANGE: Rgba = [255, 152, 0, 255];
pub(super) const TURQUOISE: Rgba = [0, 188, 212, 255];
pub(super) const PURPLE: Rgba = [103, 58, 183, 255];
pub(super) const WHITE: Rgba = [255, 255, 255, 255];

/// A line in `color`.
pub(super) fn tinted(color: Rgba) -> DrawingStyle {
    DrawingStyle::colored(color, FILL_ALPHA, false)
}

/// The same with a background in the same colour.
pub(super) fn filled(color: Rgba) -> DrawingStyle {
    DrawingStyle::colored(color, FILL_ALPHA, true)
}
