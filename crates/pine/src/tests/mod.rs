//! End-to-end tests of the engine that belong to no single module.

#[cfg(test)]
mod array_slice;
#[cfg(test)]
pub(crate) mod bar_end;
#[cfg(test)]
pub(crate) mod bench;
#[cfg(test)]
pub(crate) mod chart_type;
#[cfg(test)]
pub(crate) mod configured_timeframe;
#[cfg(feature = "corpus")]
pub(crate) mod corpus;
#[cfg(test)]
mod exits;
#[cfg(test)]
mod fills;
#[cfg(test)]
pub(crate) mod language;
mod loop_values;
#[cfg(test)]
mod margin;
#[cfg(test)]
mod matrix_for_in;
mod name_rules;
#[cfg(test)]
pub(crate) mod request_builtin_history;
#[cfg(test)]
pub(crate) mod security;
#[cfg(test)]
mod show_last;
#[cfg(test)]
mod size_limits;
#[cfg(test)]
pub(crate) mod stock_session;
#[cfg(test)]
mod string_limit;
#[cfg(test)]
pub(crate) mod ta_reference;
#[cfg(test)]
mod ta_windows;
#[cfg(test)]
pub(crate) mod tick_rollback;
#[cfg(test)]
pub(crate) mod varip;
