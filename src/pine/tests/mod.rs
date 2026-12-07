//! End-to-end tests of the engine that belong to no single module.

#[cfg(test)]
mod array_slice;
#[cfg(test)]
pub(in crate::pine) mod bar_end;
#[cfg(test)]
pub(in crate::pine) mod bench;
#[cfg(test)]
pub(in crate::pine) mod chart_type;
#[cfg(test)]
pub(in crate::pine) mod configured_timeframe;
#[cfg(feature = "corpus")]
pub(in crate::pine) mod corpus;
#[cfg(test)]
mod forex_session;
#[cfg(test)]
pub(in crate::pine) mod language;
#[cfg(test)]
mod loop_values;
#[cfg(test)]
mod matrix_for_in;
#[cfg(test)]
pub(in crate::pine) mod request_builtin_history;
#[cfg(test)]
mod request_symbol;
#[cfg(test)]
pub(in crate::pine) mod security;
#[cfg(test)]
pub(in crate::pine) mod stock_session;
#[cfg(test)]
pub(in crate::pine) mod ta_reference;
#[cfg(test)]
mod ta_windows;
#[cfg(test)]
pub(in crate::pine) mod tick_rollback;
#[cfg(test)]
pub(in crate::pine) mod varip;
