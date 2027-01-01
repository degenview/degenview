//! How a drawing is stored: the format it says it is, and reading back rows this build may not know.

#[cfg(test)]
mod saved_tests;
#[cfg(test)]
mod tests;

use super::{Anchor, Drawing, MAX_POINTS};

/// The newest drawing format this build reads.
///
/// A new tool needs nothing here: it is a new `Geometry` variant, which an older build cannot
/// decode, so it keeps the drawing as [`Drawing::Unreadable`] and writes it back untouched. A new
/// field on a tool that already exists is the dangerous change: an older build would decode the
/// drawing, ignore the field, and write it back without it (and sync the stripped copy over the
/// newer one). So a build that adds a field an older build would drop must write `"since": N`
/// (N = this constant plus one, and this constant raised to N) inside the drawing's body, and an
/// older build then treats the drawing as unreadable. See `docs/agent-guides/charts.md`.
///
/// 2: every drawing carries the market it was drawn on ([`super::market::MarketDrawings`]).
/// 3: a drawing may carry a name and the groups it is in ([`super::filing::Filing`]); only one that
/// does says so, so the others stay readable to older builds.
/// 4: a drawing may be on a script pane ([`super::filing::Filing::pane`]): an older build would
/// show its pane values as prices on the price plot, so only a pane drawing says 4 and an older
/// build keeps it unread.
pub const DRAWING_FORMAT: u32 = PANE_FORMAT;
/// What a drawing on a script pane is written as.
pub const PANE_FORMAT: u32 = 4;
/// What a drawing with a name or a group is written as.
pub const FILED_FORMAT: u32 = 3;
/// What every other drawing is written as.
pub const MARKET_FORMAT: u32 = 2;

/// Whether a stored drawing says it was written for a newer format than this build reads: a
/// `since` number in its body (`{"Shape": {"id": 1, "since": 2, ...}}`) above [`DRAWING_FORMAT`].
fn written_for_a_newer_format(value: &serde_json::Value) -> bool {
    value
        .as_object()
        .and_then(|variant| variant.values().next())
        .and_then(|body| body.get("since"))
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|since| since > u64::from(DRAWING_FORMAT))
}

/// Serde adapter for a chart's stored drawings that decodes each one on its own. A row this
/// version cannot read stays in the list as [`Drawing::Unreadable`] and is written back as it
/// was, instead of failing the whole chart (and with it the tab or layout that holds it).
pub mod lenient {
    use super::Drawing;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(
        drawings: &[Drawing],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let values: Result<Vec<serde_json::Value>, _> = drawings
            .iter()
            .map(|drawing| match drawing {
                Drawing::Unreadable(raw) => Ok(raw.clone()),
                other => serde_json::to_value(other),
            })
            .collect();
        values
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Drawing>, D::Error> {
        let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
        Ok(values.into_iter().map(read).collect())
    }

    /// One stored drawing: as it was drawn, or [`Drawing::Unreadable`] when this build cannot
    /// draw it (a newer tool or format, damage).
    pub(in crate::model::drawings) fn read(value: serde_json::Value) -> Drawing {
        if super::written_for_a_newer_format(&value) {
            return Drawing::Unreadable(value);
        }
        serde_json::from_value::<Drawing>(value.clone())
            .ok()
            .filter(drawing_is_sane)
            .map(|mut drawing| {
                // Rows saved with a follower left behind are lined up again.
                if let Some(geometry) = drawing.geometry_mut() {
                    geometry.align_followers();
                }
                // A damaged or crafted row does not bring in a name the app would not type.
                if let Some(filing) = drawing.filing_mut() {
                    filing.sanitize();
                }
                drawing
            })
            .unwrap_or(Drawing::Unreadable(value))
    }

    /// A decoded drawing that still could not be drawn (a shape with no vertices, a
    /// non-finite price) is kept as unreadable too rather than reaching the renderer.
    fn drawing_is_sane(drawing: &Drawing) -> bool {
        match drawing {
            Drawing::Shape { geometry, .. } => geometry.is_valid(),
            Drawing::Brush { points, .. } => {
                points.len() <= super::MAX_POINTS && points.iter().all(super::Anchor::is_finite)
            }
            other => other.anchors().iter().all(super::Anchor::is_finite),
        }
    }
}
