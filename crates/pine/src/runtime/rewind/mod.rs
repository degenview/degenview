//! Running something on a state and taking it back without copying the state.
//!
//! Two things run that may have to be undone: a bar of the chart (an unconfirmed realtime tick,
//! which the next one replaces, or a bar that fails) and a request's evaluation of a candle that is
//! still developing or read ahead. A state holds a value per bar in its histories, `ta.*` sites,
//! outputs and trade list, and every array or object the script ever made, so a copy to go back to
//! costs as much as the history is long. Instead the run happens on the state itself: `checkpoint`
//! marks it, `rewind` puts it back, `release` keeps what happened and drops the mark.
//!
//! What grows with the chart records only what changes after the mark: [`Log`] (a value per bar,
//! appended), [`Table`] (objects by handle) and the outputs' per-bar series (`outputs`). Everything
//! else is small and copied by `checkpoint` (see `state`). Marks nest: a request inside a tick, or
//! inside another request. `rewind` returns false for a part that was never marked, which is one
//! made after the checkpoint: its owner drops it.

mod log;
mod outputs;
mod state;
mod table;

#[cfg(test)]
mod tests;

pub use log::Log;
pub use state::{SiteMark, StateMark};
pub use table::{Lent, Table};
