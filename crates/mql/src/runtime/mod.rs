//! Bounded deterministic interpreter for the checked MQL5 program (stage 3).

pub mod builtins;
pub mod chart;
pub mod host;
pub mod indicator;
pub mod interpreter;
pub mod value;

pub use chart::{ChartObject, ChartState};
pub use host::{Bar, FixedHost, Host};
pub use indicator::{IndicatorBuffer, IndicatorResult};
pub use interpreter::{CallArg, Interpreter, RuntimeOutput};
pub use value::{ArrayValue, ObjectInstance, Value};
