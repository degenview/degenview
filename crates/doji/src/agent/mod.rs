//! The loop that lets a model use tools: ask the model, run what it calls, give it the answers, and
//! ask again until it has nothing more to call.
//!
//! The model and the tools are ports ([`Model`], [`ToolHost`]). The loop owns the rules that do not
//! depend on either: how many steps, what counts as repeating, what a stop leaves behind. Whatever
//! way a run ends, the conversation it was given is left consistent (every call answered), so the
//! next question can be sent as it is.

mod repeats;

use crate::chat::{Conversation, Image, Message, ProviderData, ToolCall, ToolResult};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

pub use repeats::{MAX_REPEATS, Repeats};

/// Model turns in one run before Doji stops and lets the user decide whether to go on. Each turn
/// resends the whole chat, so this bounds the cost as well as a runaway.
pub const MAX_STEPS: usize = 40;

/// What the model is told a tool is.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// The JSON Schema of the arguments.
    pub input_schema: Value,
}

/// How a model turn ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// It finished what it had to say.
    End,
    /// It wants its tool calls answered.
    ToolUse,
    /// The reply hit the token limit.
    MaxTokens,
    /// The model or its provider declined the request. The reply's text says so to the user; what
    /// the model had written is not kept.
    Refused,
}

/// One model turn.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<ToolCall>,
    pub stop: Stop,
}

/// A reply with what else the provider said about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub reply: Reply,
    /// What the provider wants back with this turn.
    pub provider: Option<ProviderData>,
    /// The calls whose arguments could not be read. They are answered without being run.
    pub malformed: Vec<Malformed>,
}

/// A call whose arguments were not a JSON object; its input is empty.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Malformed {
    /// The call's id.
    pub id: String,
    /// What the model is told.
    pub why: String,
}

impl From<Reply> for Turn {
    fn from(reply: Reply) -> Self {
        Self {
            reply,
            provider: None,
            malformed: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ModelError {
    #[error("stopped")]
    Cancelled,
    /// The provider's own words, already fit for a person.
    #[error("{0}")]
    Failed(String),
}

/// Something that can answer: a provider's API, or the user's Claude Code.
pub trait Model {
    /// One turn. `on_text` hears the reply as it arrives. Returns [`ModelError::Cancelled`] soon
    /// after `cancel` is set.
    fn turn(
        &self,
        system: &str,
        conversation: &Conversation,
        tools: &[ToolSpec],
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError>;

    /// [`Model::turn`] with what else the provider said, which is what [`run`] asks. A model with
    /// nothing to add leaves this as it is.
    fn turn_detailed(
        &self,
        system: &str,
        conversation: &Conversation,
        tools: &[ToolSpec],
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Turn, ModelError> {
        self.turn(system, conversation, tools, cancel, on_text)
            .map(Turn::from)
    }
}

/// What a tool answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutcome {
    pub content: String,
    pub images: Vec<Image>,
    pub is_error: bool,
}

impl ToolOutcome {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            content: message.into(),
            images: Vec::new(),
            is_error: true,
        }
    }
}

/// What the tools are and how to run them. Runs on the calling thread and may wait for the user
/// (an approval); it returns soon after `cancel` is set.
pub trait ToolHost {
    fn specs(&self) -> Vec<ToolSpec>;
    fn run(&self, call: &ToolCall, cancel: &AtomicBool) -> ToolOutcome;
}

/// What a run tells whoever shows it, one piece at a time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Progress {
    /// A piece of the reply, as it streams.
    Text(String),
    /// A turn that ended in tool calls: what the model said before calling them.
    Said(String),
    ToolStarted {
        id: String,
        name: String,
        input: String,
    },
    ToolDone {
        id: String,
        name: String,
        ok: bool,
        content: String,
        /// The tool sent pictures (a chart snapshot).
        images: usize,
    },
}

/// Why a run stopped without the model finishing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Limit {
    /// [`MAX_STEPS`] turns. A check-in: say "continue" to go on.
    Steps,
    /// The same calls [`MAX_REPEATS`] times in a row ([`Repeats`]).
    Repeating,
}

/// How a run that reached its end ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ended {
    /// The model's last reply. Empty when a limit ended the run: that reply ended in tool calls,
    /// and its words were already reported as [`Progress::Said`].
    pub text: String,
    /// That reply hit the token limit.
    pub truncated: bool,
    pub limit: Option<Limit>,
}

/// What a tool call that was not run is told.
pub const NOT_RUN_STOPPED: &str = "Stopped by the user before this ran.";
pub const NOT_RUN_REPEATING: &str = "Not run: the same calls were already made several times.";

/// Runs the conversation to its end. `conversation` ends with the user's message; the model's turns
/// and the tools' answers are appended to it as they happen.
pub fn run(
    model: &dyn Model,
    host: &dyn ToolHost,
    system: &str,
    conversation: &mut Conversation,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(Progress),
) -> Result<Ended, ModelError> {
    run_with(model, host, system, conversation, cancel, MAX_STEPS, emit)
}

/// [`run`] with the number of steps chosen.
pub fn run_with(
    model: &dyn Model,
    host: &dyn ToolHost,
    system: &str,
    conversation: &mut Conversation,
    cancel: &AtomicBool,
    max_steps: usize,
    emit: &mut dyn FnMut(Progress),
) -> Result<Ended, ModelError> {
    let tools = host.specs();
    let mut repeats = Repeats::default();
    for _ in 0..max_steps {
        if cancel.load(Ordering::Relaxed) {
            return Err(ModelError::Cancelled);
        }
        let Turn {
            reply,
            provider,
            malformed,
        } = model.turn_detailed(system, conversation, &tools, cancel, &mut |text| {
            emit(Progress::Text(text.to_owned()));
        })?;
        if reply.stop == Stop::Refused {
            conversation.refuse_last_exchange();
            return Err(ModelError::Failed(reply.text));
        }
        if reply.stop != Stop::ToolUse || reply.calls.is_empty() {
            conversation.push(Message::assistant(&reply.text, &[]).with_provider(provider));
            return Ok(Ended {
                text: reply.text,
                truncated: reply.stop == Stop::MaxTokens,
                limit: None,
            });
        }
        if !reply.text.trim().is_empty() {
            emit(Progress::Said(reply.text.clone()));
        }
        conversation.push(Message::assistant(&reply.text, &reply.calls).with_provider(provider));
        let mut results: Vec<ToolResult> = Vec::with_capacity(reply.calls.len());
        let mut ended: Option<Result<Ended, ModelError>> = None;
        for call in &reply.calls {
            if ended.is_some() {
                results.push(not_run(call, NOT_RUN_STOPPED));
                continue;
            }
            if cancel.load(Ordering::Relaxed) {
                ended = Some(Err(ModelError::Cancelled));
                results.push(not_run(call, NOT_RUN_STOPPED));
                continue;
            }
            let why = malformed.iter().find(|m| m.id == call.id).map(|m| &m.why);
            let key = format!("{}\u{0}{}\u{0}{why:?}", call.name, call.input);
            if repeats.add(key) {
                ended = Some(Ok(Ended {
                    text: String::new(),
                    truncated: false,
                    limit: Some(Limit::Repeating),
                }));
                results.push(not_run(call, NOT_RUN_REPEATING));
                continue;
            }
            emit(Progress::ToolStarted {
                id: call.id.clone(),
                name: call.name.clone(),
                input: call.input.to_string(),
            });
            let outcome = match why {
                Some(why) => ToolOutcome::error(why.clone()),
                None => host.run(call, cancel),
            };
            emit(Progress::ToolDone {
                id: call.id.clone(),
                name: call.name.clone(),
                ok: !outcome.is_error,
                content: outcome.content.clone(),
                images: outcome.images.len(),
            });
            results.push(ToolResult {
                id: call.id.clone(),
                content: outcome.content,
                images: outcome.images,
                is_error: outcome.is_error,
            });
        }
        conversation.push(Message::tool_results(results));
        if let Some(ended) = ended {
            return ended;
        }
    }
    Ok(Ended {
        text: String::new(),
        truncated: false,
        limit: Some(Limit::Steps),
    })
}

fn not_run(call: &ToolCall, why: &str) -> ToolResult {
    ToolResult {
        id: call.id.clone(),
        content: why.to_owned(),
        images: Vec::new(),
        is_error: true,
    }
}

#[cfg(test)]
mod tests;
