//! Chart logic as pure arithmetic: nothing here draws, reads a clock or knows a language. The width
//! of a text, the names of the months, the clock text and the time zone are passed in, so the crate
//! builds for any target, a browser's included.
//!
//! * [`axis`]: which times and prices an axis labels, and which labels are bold.
//! * [`grid`]: the columns a tab arranges its charts in, their sizes, and how they change.

pub mod axis;
pub mod grid;
