//! Which card is where. The rules are `degenview_chart_core::grid`'s; this names the workspace's
//! columns and its id counter to them.

use crate::workspace::ChartWorkspace;
use degenview_chart_core::grid;

impl ChartWorkspace {
    /// Gives a chart just added its place in the grid.
    pub(in crate::workspace) fn place_in_grid(&mut self, chart_id: u64) {
        grid::place(&mut self.columns, chart_id, &mut self.next_id);
    }

    pub(super) fn move_chart(&mut self, chart_id: u64, to_column: u64, before: Option<u64>) {
        grid::move_chart(&mut self.columns, chart_id, to_column, before);
    }

    pub(super) fn move_to_new_trailing_column(&mut self, chart_id: u64, grid_width: f32) {
        grid::move_to_new_column(&mut self.columns, chart_id, &mut self.next_id, grid_width);
    }
}
