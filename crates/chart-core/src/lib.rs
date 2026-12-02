//! The axes of a chart as pure arithmetic: which times and which prices are labelled, and which of
//! those labels are bold.
//!
//! Both modules port the rules TradingView's chart applies (measured against its live chart on
//! 2026-12-02, see `docs/chart-canvas.md`), so a chart reads the same in both:
//!
//! * [`time_axis`]: every bar gets a calendar weight; the labels are picked from the heaviest
//!   level down so that none overlaps another, and zoomed far out only months and years are left.
//! * [`price_axis`]: the step between two price labels, the labelled prices and the round ones
//!   among them, which are drawn bold.
//!
//! Nothing here draws, reads a clock or knows a language: the width of a text, the names of the
//! months and the time zone are passed in, so the crate builds for any target.

pub mod price_axis;
pub mod time_axis;
