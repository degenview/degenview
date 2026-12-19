//! The Pine engine: lexer, parser, compiler and type checker, the interpreter and its runtime, the
//! builtins, the strategy broker, the debugger and profiler, and the outputs a chart draws. Pure:
//! no drawing, no I/O and no words for a person; the app's hosts run it and its views draw what it
//! returns.

#[cfg(test)]
mod alloc_count;
pub mod builtins;
pub mod check;
pub mod compiler;
pub mod debug;
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
pub mod footprint;
pub mod inputs;
pub mod language;
pub mod logs;
pub mod outputs;
pub mod profile;
pub mod runtime;
pub mod strategy;
pub mod syntax;
#[cfg(test)]
pub mod tests;
pub mod time;

pub use syntax::lexer::Lexer;
pub use syntax::parser::Parser;
pub use syntax::token::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, Limits, SourcePosition, SourceRange, Token,
    TokenKind, ValueType,
};
