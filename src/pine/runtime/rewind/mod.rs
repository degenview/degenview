//! Running something on a state and taking it back without copying the state.
//!
//! A request evaluates a candle that is still developing, or one it reads ahead, on the call site's
//! own state and then throws the result away. That state holds a value per bar in its histories and
//! `ta.*` sites, and every array or object the expression ever made, so copying it for each such
//! evaluation makes a run quadratic in the length of the chart. Instead the evaluation runs on the
//! state itself: `checkpoint` marks it, `rewind` puts it back.
//!
//! What grows with the chart records only what changes after the mark: [`Log`] (a value per bar,
//! appended) and [`Table`] (objects by handle). Everything else is small and copied by `checkpoint`
//! (see `state`). Marks nest, for a request inside a request. `rewind` returns false for a part that
//! was never marked, which is one made after the checkpoint: its owner drops it.

mod log;
mod state;
mod table;

#[cfg(test)]
mod tests;

pub use log::Log;
pub use state::{SiteMark, StateMark};
pub use table::Table;
