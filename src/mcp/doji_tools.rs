//! The tools of the built-in assistant as `degenview-doji` sees them: the tool list a model is
//! offered, and a call run through the in-process session ([`inapp::Session`]), so each one passes
//! every check an MCP client's does.
//!
//! What is listed is what the session may do now: a tool the user has not turned on is not shown to
//! the model, and in Ask mode only the ones that look. The refusal does not depend on that: the
//! session enforces both again on every call.

#![cfg_attr(not(test), allow(dead_code))]

use super::inapp::{Session, SessionError};
use crate::model::mcp::InAppMode;
use degenview_doji::agent::{ToolHost, ToolOutcome, ToolSpec};
use degenview_doji::chat::{Image, Mode, ToolCall};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a call is told when it was stopped.
pub const STOPPED: &str = "Stopped by the user.";

pub struct DojiTools {
    session: Session,
    acting: AtomicBool,
}

impl DojiTools {
    pub fn new(session: Session, mode: Mode) -> Self {
        let tools = Self {
            session,
            acting: AtomicBool::new(false),
        };
        tools.set_mode(mode);
        tools
    }

    /// Takes effect for the next tool list and the next call.
    pub fn set_mode(&self, mode: Mode) {
        self.acting.store(mode == Mode::Act, Ordering::Relaxed);
        self.session.set_mode(match mode {
            Mode::Ask => InAppMode::Ask,
            Mode::Act => InAppMode::Act,
        });
    }

    pub fn mode(&self) -> Mode {
        if self.acting.load(Ordering::Relaxed) {
            Mode::Act
        } else {
            Mode::Ask
        }
    }
}

impl ToolHost for DojiTools {
    fn specs(&self) -> Vec<ToolSpec> {
        let acting = self.acting.load(Ordering::Relaxed);
        // A list that cannot be read is an empty one: the model answers without tools, and says so.
        self.session
            .tools()
            .unwrap_or_default()
            .into_iter()
            .filter(|tool| tool.granted && (acting || tool.read_only))
            .map(|tool| ToolSpec {
                name: tool.name,
                description: tool.description,
                input_schema: tool.input_schema,
            })
            .collect()
    }

    fn run(&self, call: &ToolCall, cancel: &AtomicBool) -> ToolOutcome {
        let arguments = match &call.input {
            Value::Object(map) => Some(map.clone()),
            _ => {
                return ToolOutcome::error(
                    "The arguments were not a JSON object. Call the tool again with its arguments as one object.",
                );
            }
        };
        match self.session.call(&call.name, arguments, cancel) {
            Ok(outcome) => ToolOutcome {
                content: outcome.text,
                images: outcome
                    .images
                    .into_iter()
                    .map(|image| Image {
                        media_type: image.mime_type,
                        data: image.data,
                    })
                    .collect(),
                is_error: outcome.is_error,
            },
            Err(SessionError::Cancelled) => ToolOutcome::error(STOPPED),
            Err(SessionError::Unavailable(reason)) => ToolOutcome::error(reason),
        }
    }
}
