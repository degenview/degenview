//! Which rows the table shows, and in which order.

use super::filter::{Filter, keeps_all};
use super::row::Row;
use super::spec::{Sort, SortKey};
use crate::model::watchlist::layout::natural_cmp;
use std::cmp::Ordering;

/// The indexes of the `rows` that pass every filter, sorted. Ties keep the watchlist's order, and a
/// row with no value for the sorted plot goes last whichever way it is sorted.
pub fn visible(rows: &[Row], filters: &[Filter], sort: Option<Sort>) -> Vec<usize> {
    let mut shown: Vec<usize> = (0..rows.len())
        .filter(|&index| keeps_all(filters, &rows[index]))
        .collect();
    let Some(Sort { key, descending }) = sort else {
        return shown;
    };
    shown.sort_by(|&a, &b| {
        let (a, b) = (&rows[a], &rows[b]);
        match key {
            SortKey::Symbol => {
                let order = natural_cmp(&a.label, &b.label);
                if descending { order.reverse() } else { order }
            }
            SortKey::Plot(site) => {
                let value = |row: &Row| row.cell(site).and_then(|cell| cell.last);
                match (value(a), value(b)) {
                    (Some(x), Some(y)) => {
                        let order = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
                        if descending { order.reverse() } else { order }
                    }
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                }
            }
        }
    });
    shown
}
