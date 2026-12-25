//! Host services for the clean-room MQL5 engine: input schemas, the chart runner and the
//! adapter from neutral MQL outputs to DegenView's renderer types.

pub mod alert;
pub mod chart;
pub mod compile;
pub mod inputs;
pub(super) mod timeframes;
