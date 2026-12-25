//! Host services for the clean-room MQL5 engine: input schemas, the chart runner and the
//! adapter from neutral MQL outputs to DegenView's renderer types.

pub mod alert;
pub mod chart;
pub mod compile;
pub mod inputs;
mod session;
pub(super) mod timeframes;

pub(crate) use inputs::debug_inputs;
pub(crate) use session::build_session_host;
