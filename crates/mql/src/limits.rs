//! Execution and compilation bounds. Every stage is limited so untrusted script text can never
//! exhaust the host's memory, CPU or stack.

/// Bounds for preprocessing, parsing and execution of one script.
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub max_source_bytes: usize,
    pub max_tokens: usize,
    pub max_ast_nodes: usize,
    pub max_nesting: usize,
    pub max_macro_expansions: usize,
    pub max_macro_depth: usize,
    pub max_include_depth: usize,
    pub max_includes: usize,
    pub max_instructions: u64,
    pub max_memory_bytes: usize,
    pub deadline_seconds: f64,
    pub max_call_depth: usize,
}

impl Limits {
    /// Defaults for a single script: 1 MiB source, 200k tokens, 100k AST nodes, 128 nesting levels,
    /// 20k macro expansions, 32 include depth, 256 includes, 50M instructions, 64 MiB, 10 s, 128
    /// call frames.
    pub const DEFAULT: Limits = Limits {
        max_source_bytes: 1 << 20,
        max_tokens: 200_000,
        max_ast_nodes: 100_000,
        max_nesting: 128,
        max_macro_expansions: 20_000,
        max_macro_depth: 64,
        max_include_depth: 32,
        max_includes: 256,
        max_instructions: 50_000_000,
        max_memory_bytes: 64 << 20,
        deadline_seconds: 10.0,
        max_call_depth: 128,
    };

    /// Smaller limits for fuzzing and stress tests that still exercise every limit check.
    pub const SMALL: Limits = Limits {
        max_source_bytes: 64 << 10,
        max_tokens: 4_000,
        max_ast_nodes: 2_000,
        max_nesting: 32,
        max_macro_expansions: 500,
        max_macro_depth: 16,
        max_include_depth: 8,
        max_includes: 16,
        max_instructions: 100_000,
        max_memory_bytes: 1 << 20,
        deadline_seconds: 0.5,
        max_call_depth: 16,
    };
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}
