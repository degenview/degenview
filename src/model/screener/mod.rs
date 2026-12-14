//! The Screener tab's model: one Pine indicator run over a watchlist, one row per market, and the
//! filters that keep some of those rows. TradingView's Pine Screener is the reference
//! ([`docs/pine-screener.md`](../../../docs/pine-screener.md)).
//!
//! Pure data and rules: what a screen is ([`ScreenSpec`]), which columns a script offers before
//! anything has run ([`columns`]), what a market's run left in a row ([`Row`]) and which rows a
//! filter keeps ([`Filter`]). The scan that fills the rows is `host::screener`.

mod columns;
mod csv;
mod filter;
mod row;
mod spec;
mod table;
pub mod text;

#[cfg(test)]
mod tests;

pub use columns::{Column, ColumnKind, Columns};
pub use csv::export;
pub use filter::{Condition, Filter, FilterKind, Target};
pub use row::{Bar, Cell, Row, RowError, RowState};
pub use spec::{SCAN_BARS, ScreenSpec, Sort, SortKey, TIMEFRAMES};
pub use table::visible;
