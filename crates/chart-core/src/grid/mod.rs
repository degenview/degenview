//! How a tab's charts are arranged: ordered columns of cards, and how the room is shared among
//! them. Every column fills the grid's height and every share is relative, so the same numbers lay
//! out a window of any size.
//!
//! Charts are named by number only. Nothing here knows what a chart shows.

mod column;
mod drop;
mod preset;
mod sizes;

pub use column::{ChartColumn, move_chart, move_to_new_column, neighbour, place, remove, resolved};
pub use drop::drop_row;
pub use preset::{PRESETS, Plan, Preset, reading_order};
pub use sizes::{
    ColumnSizes, MIN_COLUMN_WIDTH, MIN_ROW_HEIGHT, average_share, can_add_column, column_shares,
    drag_edge, set_row_heights, set_widths, sizes, spans, widen_narrow,
};

#[cfg(test)]
mod tests;
