//! Where a card dragged over a column would land.

/// The row a card dropped at `y` takes among cards spanning `rows` from top to bottom: above the
/// card whose upper half is under the pointer, below it for the lower half. `rows.len()` is the
/// end of the column.
pub fn drop_row(rows: &[(f32, f32)], y: f32) -> usize {
    rows.iter()
        .position(|(top, bottom)| y < (top + bottom) / 2.0)
        .unwrap_or(rows.len())
}
