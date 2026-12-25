//! A source-level debugger for Pine scripts. See `docs/pine-debugger.md`.
//!
//! The interpreter stays the one interpreter: a [`Session`](super::runtime::session::Session) may carry a
//! [`DebugRuntime`], which it consults before each statement, around each user function call and at
//! the start of each bar. Without one, none of this runs. Everything here is pure engine code with
//! no UI types.

mod breakpoints;
mod commands;
mod evaluate;
mod expression;
mod frames;
mod inspect;
mod runtime;
mod session;
mod source_map;
mod state;
mod stepping;

#[cfg(test)]
mod breakpoint_tests;
#[cfg(test)]
mod inspection_tests;
#[cfg(test)]
mod pine_tests;
#[cfg(test)]
mod realtime_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod stress_tests;
#[cfg(test)]
mod tests;

pub use breakpoints::{
    BreakpointSpec, BreakpointState, BreakpointStatus, HitRule, Template,
    compile as compile_breakpoints,
};
pub use commands::DebugCommand;
#[cfg(test)]
pub use commands::Resume;
pub use expression::parse as parse_expression;
pub use frames::{FrameInfo, FrameKind, Location, timeframe_label};
pub use inspect::{Group, PAGE_LIMIT, Page, ValueRef, Variable, VariableGroup, Watched};
pub use runtime::{BarBreak, BarContext, DebugRuntime, Stop, StopReason};
#[cfg(test)]
pub use runtime::{DebugControl, DebugOptions, Debugger, StopView};
pub use session::{DebugConfig, DebugEvent, DebugSession, Outcome, PausedSnapshot, WatchRow};
pub use source_map::{DeclarationKind, LineResolution, NotExecutable, SourceMap};
pub use state::DebugState;
