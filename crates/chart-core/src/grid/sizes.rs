//! How the grid's width is shared among its columns and a column's height among its cards.
//!
//! A share is relative to its neighbours'. Nothing is stored while a split is even, so one way of
//! writing "even" exists and an untouched grid never looks changed.

use super::column::ChartColumn;
use serde::{Deserialize, Serialize};

/// The narrowest a drag leaves a column, and the narrowest a new column may start at.
pub const MIN_COLUMN_WIDTH: f32 = 280.0;
/// The shortest a drag leaves a card.
pub const MIN_ROW_HEIGHT: f32 = 120.0;

/// The sum the shares of a dragged split are written against: fine enough that a point on the
/// largest screen is many units.
const WHOLE: u64 = 1_000_000;

/// The sizes of one column, apart from what is in it: what makes two arrangements of the same
/// charts differ.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ColumnSizes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heights: Vec<u32>,
}

/// The sizes the user has given, column by column; nothing at all for an even grid.
pub fn sizes(columns: &[ChartColumn]) -> Vec<ColumnSizes> {
    if columns
        .iter()
        .all(|column| column.width.is_none() && column.heights.is_empty())
    {
        return Vec::new();
    }
    columns
        .iter()
        .map(|column| ColumnSizes {
            width: column.width,
            heights: column.heights.clone(),
        })
        .collect()
}

/// The share a newcomer takes among `shares`.
pub fn average_share(shares: &[u32]) -> u32 {
    let sum: u64 = shares.iter().map(|&share| u64::from(share)).sum();
    let average = sum / shares.len().max(1) as u64;
    u32::try_from(average).unwrap_or(u32::MAX).max(1)
}

/// Each column's share of the width, one per column.
pub fn column_shares(columns: &[ChartColumn]) -> Vec<u32> {
    columns
        .iter()
        .map(|column| column.width.unwrap_or(1))
        .collect()
}

/// Brings `columns` back to the one form each arrangement has: widths in every column or in none,
/// heights for every card of a column or for none, and nothing stored for an even split.
pub(super) fn normalize(columns: &mut [ChartColumn]) {
    let widths: Vec<u32> = columns
        .iter()
        .filter_map(|column| column.width)
        .filter(|&width| width > 0)
        .collect();
    let average = (!widths.is_empty()).then(|| average_share(&widths));
    for column in columns.iter_mut() {
        column.width = column.width.filter(|&width| width > 0).or(average);
    }
    if columns
        .windows(2)
        .all(|pair| pair[0].width == pair[1].width)
    {
        for column in columns.iter_mut() {
            column.width = None;
        }
    }
    for column in columns.iter_mut() {
        let usable = column.heights.len() == column.chart_ids.len()
            && column.heights.iter().all(|&height| height > 0);
        if !usable || column.heights.windows(2).all(|pair| pair[0] == pair[1]) {
            column.heights.clear();
        }
    }
}

/// Gives the columns the widths `shares`, one per column.
pub fn set_widths(columns: &mut [ChartColumn], shares: &[u32]) {
    if shares.len() != columns.len() {
        return;
    }
    for (column, &share) in columns.iter_mut().zip(shares) {
        column.width = Some(share);
    }
    normalize(columns);
}

/// Gives the cards of the column with id `column` the heights `shares`, one per card.
pub fn set_row_heights(columns: &mut [ChartColumn], column: u64, shares: &[u32]) {
    if let Some(found) = columns.iter_mut().find(|found| found.id == column)
        && found.chart_ids.len() == shares.len()
    {
        found.heights = shares.to_vec();
        normalize(columns);
    }
}

/// Whether `width` points have room for one more column, however the columns are sized now.
pub fn can_add_column(width: f32, columns: &[ChartColumn]) -> bool {
    width / (columns.len() + 1) as f32 >= MIN_COLUMN_WIDTH
}

/// `shares` with every column given [`MIN_COLUMN_WIDTH`] on `total` points, the room for it taken
/// from the wider ones in proportion. Left as they are where all are wide enough already, or where
/// `total` cannot hold them all at the minimum.
pub fn widen_narrow(total: f32, shares: &[u32]) -> Vec<u32> {
    let narrow = |(from, to): &(f32, f32)| to - from < MIN_COLUMN_WIDTH - 0.01;
    if total < MIN_COLUMN_WIDTH * shares.len() as f32 || !spans(total, shares).iter().any(narrow) {
        return shares.to_vec();
    }
    // Giving one column the minimum leaves less for the rest, which can put another under it.
    let mut held = vec![false; shares.len()];
    loop {
        let room = total - MIN_COLUMN_WIDTH * held.iter().filter(|&&held| held).count() as f32;
        let sum: u64 = shares
            .iter()
            .zip(&held)
            .filter(|(_, held)| !**held)
            .map(|(&share, _)| u64::from(share))
            .sum();
        let length = |share: u32| room * share as f32 / sum.max(1) as f32;
        let mut more = false;
        for (&share, held) in shares.iter().zip(&mut held) {
            if !*held && length(share) < MIN_COLUMN_WIDTH {
                *held = true;
                more = true;
            }
        }
        if !more {
            return shares
                .iter()
                .zip(&held)
                .map(|(&share, &held)| {
                    let length = if held {
                        MIN_COLUMN_WIDTH
                    } else {
                        length(share)
                    };
                    (f64::from(length / total) * WHOLE as f64).round().max(1.0) as u32
                })
                .collect();
        }
    }
}

/// Where each share begins and ends along `total` points. Every edge comes from the running sum,
/// so neighbours meet exactly and the last ends at `total`.
pub fn spans(total: f32, shares: &[u32]) -> Vec<(f32, f32)> {
    let sum: u64 = shares.iter().map(|&share| u64::from(share)).sum();
    if sum == 0 {
        return vec![(0.0, 0.0); shares.len()];
    }
    let at = |before: u64| (f64::from(total.max(0.0)) * before as f64 / sum as f64) as f32;
    let mut before = 0;
    shares
        .iter()
        .map(|&share| {
            let from = at(before);
            before += u64::from(share);
            (from, at(before))
        })
        .collect()
}

/// The shares after dragging the edge between `edge` and the one after it by `delta` points
/// (towards the end when positive), measured from the split `start` the drag began on. The two
/// beside the edge trade room and the rest keep theirs. Neither goes under `min` points, and one
/// already under it does not jump up to it. A drag that moves nothing returns `start` itself.
pub fn drag_edge(start: &[u32], edge: usize, delta: f32, total: f32, min: f32) -> Vec<u32> {
    let sum: u64 = start.iter().map(|&share| u64::from(share)).sum();
    if edge + 1 >= start.len() || sum == 0 || !delta.is_finite() || total.is_nan() || total <= 0.0 {
        return start.to_vec();
    }
    let length = |share: u32| total * share as f32 / sum as f32;
    let grow = (length(start[edge + 1]) - min).max(0.0);
    let shrink = (length(start[edge]) - min).max(0.0);
    let moved = delta.clamp(-shrink, grow);
    if moved == 0.0 {
        return start.to_vec();
    }
    let mut shares: Vec<u32> = start
        .iter()
        .map(|&share| (u64::from(share) * WHOLE / sum).max(1) as u32)
        .collect();
    let pair = shares[edge] + shares[edge + 1];
    let wanted = i64::from(shares[edge]) + (f64::from(moved / total) * WHOLE as f64) as i64;
    shares[edge] = wanted.clamp(1, i64::from(pair) - 1) as u32;
    shares[edge + 1] = pair - shares[edge];
    shares
}
