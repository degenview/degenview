//! Doji's ways of reaching a model: an API key the user saved in Settings ▸ AI, through
//! `service::llm` (the same providers and keys the Pine editor's assistant uses), or the user's own
//! Claude Code, run as a process.

pub mod claude;
pub mod model;
