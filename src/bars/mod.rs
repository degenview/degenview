//! What chart types are built from, below both [`crate::model`] and [`crate::pine`]: the chart
//! kinds and the bars they construct (Heikin Ashi, Renko, Kagi, …), volume profiles, and the
//! `{{placeholder}}` text alerts render from a bar.
//!
//! The Pine engine reads these and nothing else of `model`, so the two no longer import each
//! other. `model` re-exports every module here at its old path, so the rest of the app is
//! unchanged. Pure logic: no I/O, no drawing and no words for a person (their names are in
//! `model::labels`). Bars, timeframes, buckets and sources are in `degenview-market-core`.

pub mod alert_message;
pub mod kind;
pub mod session_choice;
pub mod synthetic;
pub mod volume_profile;

pub use kind::ChartKind;
