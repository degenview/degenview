//! One column of the grid, and every way its cards come and go. Membership changes only through
//! here, so a card's height can never drift from its card.

use super::sizes::{average_share, column_shares, normalize, set_widths, widen_narrow};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One ordered column in the chart grid. Chart membership is keyed by the stable chart id, not by
/// a symbol.
///
/// Sizes are written only once the user has given them: an even grid is saved exactly as it was
/// before columns had sizes.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChartColumn {
    pub id: u64,
    pub(super) chart_ids: Vec<u64>,
    /// This column's share of the grid's width. `None` in every column: an even split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) width: Option<u32>,
    /// Each card's share of the column's height, in the order of `chart_ids`. Empty: even.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) heights: Vec<u32>,
}

impl ChartColumn {
    pub fn new(id: u64, chart_ids: Vec<u64>) -> Self {
        Self {
            id,
            chart_ids,
            width: None,
            heights: Vec::new(),
        }
    }

    /// The charts, top to bottom.
    pub fn chart_ids(&self) -> &[u64] {
        &self.chart_ids
    }

    /// Each card's share of the height, one per card.
    pub fn row_shares(&self) -> Vec<u32> {
        if self.heights.len() == self.chart_ids.len() {
            self.heights.clone()
        } else {
            vec![1; self.chart_ids.len()]
        }
    }

    /// Puts `chart` at `row`. A column the user has sized gives the newcomer the average height.
    fn insert(&mut self, row: usize, chart: u64) {
        let row = row.min(self.chart_ids.len());
        if !self.heights.is_empty() {
            let share = average_share(&self.heights);
            self.heights.insert(row, share);
        }
        self.chart_ids.insert(row, chart);
    }

    /// Takes the card at `row` out, with its height.
    fn take(&mut self, row: usize) -> (u64, Option<u32>) {
        let height = (!self.heights.is_empty()).then(|| self.heights.remove(row));
        (self.chart_ids.remove(row), height)
    }

    fn row_of(&self, chart: u64) -> Option<usize> {
        self.chart_ids.iter().position(|id| *id == chart)
    }
}

/// The column `chart` is in, and its row there.
fn find(columns: &[ChartColumn], chart: u64) -> Option<(usize, usize)> {
    columns
        .iter()
        .enumerate()
        .find_map(|(index, column)| column.row_of(chart).map(|row| (index, row)))
}

/// The chart to turn to when `chart` goes: the one below it, else the one above, else the first of
/// the rest. Ask while `chart` is still in the grid.
pub fn neighbour(columns: &[ChartColumn], chart: u64) -> Option<u64> {
    let (column, row) = find(columns, chart)?;
    let beside = &columns[column].chart_ids;
    beside
        .get(row + 1)
        .or_else(|| row.checked_sub(1).and_then(|above| beside.get(above)))
        .or_else(|| {
            columns
                .iter()
                .flat_map(|column| &column.chart_ids)
                .find(|&&other| other != chart)
        })
        .copied()
}

fn fresh(next_id: &mut u64) -> u64 {
    let id = *next_id;
    *next_id += 1;
    id
}

/// Adds a column at the right edge. In a grid the user has sized it takes the average width.
fn push_column(columns: &mut Vec<ChartColumn>, id: u64, chart: u64) {
    let widths: Vec<u32> = columns.iter().filter_map(|column| column.width).collect();
    let mut column = ChartColumn::new(id, vec![chart]);
    column.width = (!widths.is_empty()).then(|| average_share(&widths));
    columns.push(column);
}

/// Where a new chart goes: the first two get a column each, the rest fill the shortest column.
pub fn place(columns: &mut Vec<ChartColumn>, chart: u64, next_id: &mut u64) {
    let shortest = columns
        .iter()
        .enumerate()
        .min_by_key(|(index, column)| (column.chart_ids.len(), *index))
        .map(|(index, _)| index);
    match shortest {
        Some(index) if columns.len() >= 2 => {
            let end = columns[index].chart_ids.len();
            columns[index].insert(end, chart);
        }
        _ => push_column(columns, fresh(next_id), chart),
    }
    normalize(columns);
}

/// Moves `chart` into the column with id `to_column`, above `before` or at its end. A move that
/// would leave the card where it is changes nothing.
pub fn move_chart(columns: &mut Vec<ChartColumn>, chart: u64, to_column: u64, before: Option<u64>) {
    let Some((from, row)) = find(columns, chart) else {
        return;
    };
    let Some(to) = columns.iter().position(|column| column.id == to_column) else {
        return;
    };
    let target = before
        .and_then(|before| columns[to].row_of(before))
        .unwrap_or(columns[to].chart_ids.len());
    if from == to {
        // Above itself or above the card below it is where it already is.
        if target == row || target == row + 1 {
            return;
        }
        // Within a column a card keeps the height it has.
        let (chart, height) = columns[from].take(row);
        let target = if target > row { target - 1 } else { target };
        columns[from].chart_ids.insert(target, chart);
        if let Some(height) = height {
            columns[from].heights.insert(target, height);
        }
    } else {
        columns[from].take(row);
        columns[to].insert(target, chart);
        columns.retain(|column| !column.chart_ids.is_empty());
    }
    normalize(columns);
}

/// Moves `chart` into a column of its own at the right edge of a grid `total` points wide. A card
/// alone in its column takes the column, and its width, with it.
pub fn move_to_new_column(
    columns: &mut Vec<ChartColumn>,
    chart: u64,
    next_id: &mut u64,
    total: f32,
) {
    let Some((from, row)) = find(columns, chart) else {
        return;
    };
    if columns[from].chart_ids.len() == 1 {
        let column = columns.remove(from);
        columns.push(column);
        return;
    }
    columns[from].take(row);
    push_column(columns, fresh(next_id), chart);
    normalize(columns);
    let widths = widen_narrow(total, &column_shares(columns));
    set_widths(columns, &widths);
}

/// Takes `chart` out of the grid, and its column with it if that was the last card there.
pub fn remove(columns: &mut Vec<ChartColumn>, chart: u64) {
    if let Some((column, row)) = find(columns, chart) {
        columns[column].take(row);
        columns.retain(|column| !column.chart_ids.is_empty());
        normalize(columns);
    }
}

/// Resolves persisted columns against the charts that actually exist. With no columns yet, lays
/// the charts out as a two-column row-major grid. Stale membership is repaired without dropping
/// charts.
///
/// `next_id` mints ids for the columns created here, and is raised past every column id kept, so a
/// column made later cannot take the id of one that is already there.
pub fn resolved(
    persisted: Option<&[ChartColumn]>,
    chart_ids: &[u64],
    next_id: &mut u64,
) -> Vec<ChartColumn> {
    if chart_ids.is_empty() {
        return Vec::new();
    }
    let persisted = persisted.unwrap_or_default();
    if let Some(highest) = persisted.iter().map(|column| column.id).max() {
        *next_id = (*next_id).max(highest.saturating_add(1));
    }
    if persisted.is_empty() {
        let count = chart_ids.len().min(2);
        let mut columns: Vec<ChartColumn> = (0..count)
            .map(|_| ChartColumn::new(fresh(next_id), Vec::new()))
            .collect();
        for (index, chart) in chart_ids.iter().enumerate() {
            columns[index % count].chart_ids.push(*chart);
        }
        return columns;
    }

    let valid: HashSet<u64> = chart_ids.iter().copied().collect();
    let mut placed = HashSet::new();
    let mut column_ids = HashSet::new();
    let mut columns = Vec::new();
    for saved in persisted {
        let sized = saved.heights.len() == saved.chart_ids.len();
        let mut column = ChartColumn::new(saved.id, Vec::new());
        column.width = saved.width;
        for (row, &chart) in saved.chart_ids.iter().enumerate() {
            if valid.contains(&chart) && placed.insert(chart) {
                column.chart_ids.push(chart);
                if sized {
                    column.heights.push(saved.heights[row]);
                }
            }
        }
        if column.chart_ids.is_empty() {
            continue;
        }
        if !column_ids.insert(column.id) {
            column.id = fresh(next_id);
        }
        columns.push(column);
    }

    for &chart in chart_ids.iter().filter(|chart| !placed.contains(chart)) {
        if columns.len() < chart_ids.len().min(2) {
            push_column(&mut columns, fresh(next_id), chart);
        } else {
            place(&mut columns, chart, next_id);
        }
    }
    normalize(&mut columns);
    columns
}
