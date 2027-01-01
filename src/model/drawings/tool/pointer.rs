//! The crosshair and the ruler, which are in no menu of tools.

use super::ToolGroup;
use super::spec::{Caps, Placement, ToolSpec};
use crate::i18n::tr;
use crate::model::drawings::style::DrawingStyle;

pub(super) const CURSOR: ToolSpec = ToolSpec::new(
    || tr!("Crosshair"),
    ToolGroup::Pointer,
    Placement::Single,
    Caps::NONE,
    DrawingStyle::default,
    None,
);

pub(super) const RULER: ToolSpec = ToolSpec::new(
    || tr!("Ruler"),
    ToolGroup::Measure,
    Placement::Points(2),
    Caps::NONE,
    DrawingStyle::default,
    None,
);
