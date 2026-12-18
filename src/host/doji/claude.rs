//! Doji answering through the user's own Claude Code.
//!
//! The process runs its own loop: it calls Doji's tools over the private address of
//! [`ToolProxy`] and the app answers them with the same tools the API backend uses, under the same
//! mode and questions. What this adds is a way to start the process for a chat and to run a turn on
//! it; the host keeps it between messages so a follow-up costs no start.

use crate::mcp::tool_proxy::ToolProxy;
use crate::service::doji::claude::{self, Chat, Status};
use degenview_doji::agent::{Ended, ModelError, Progress, ToolHost};
use degenview_doji::chat::Mode;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// What the process is started with.
pub struct StartRequest {
    pub path: PathBuf,
    pub tools: Arc<dyn ToolHost + Send + Sync>,
    pub system_prompt: String,
    pub model: String,
}

/// One chat's run of Claude Code.
pub trait Driver: Send {
    fn turn(
        &mut self,
        text: &str,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Progress),
    ) -> Result<Ended, ModelError>;
}

/// Starts a chat's process.
pub type StartDriver = Box<dyn Fn(StartRequest) -> Result<Box<dyn Driver>, String> + Send + Sync>;

/// How the host reaches Claude Code: what is known of the installation and how to start a chat.
pub struct Link {
    pub status: Box<dyn Fn() -> Status + Send + Sync>,
    pub start: StartDriver,
}

impl Link {
    /// The link of the app: the installed `claude`, and the private tool address.
    pub fn for_app() -> Self {
        Self {
            status: Box::new(claude::status),
            start: Box::new(|request| {
                let proxy = ToolProxy::start(request.tools)?;
                let dir = claude::scratch_dir()
                    .ok_or_else(|| "There is no folder to run Claude Code in.".to_owned())?;
                let chat = Chat::start(&claude::Start {
                    path: request.path,
                    mcp_url: proxy.url(),
                    token: proxy.token().to_owned(),
                    system_prompt: request.system_prompt,
                    model: request.model,
                    dir,
                })?;
                Ok(Box::new(Process {
                    chat,
                    _proxy: proxy,
                }))
            }),
        }
    }
}

/// The process and the door it uses, closed together.
struct Process {
    chat: Chat,
    _proxy: ToolProxy,
}

impl Driver for Process {
    fn turn(
        &mut self,
        text: &str,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Progress),
    ) -> Result<Ended, ModelError> {
        self.chat.turn(text, cancel, emit)
    }
}

/// A running chat, and what it was started for: a change of mode changes what the instructions say,
/// so it starts over (with what was said so far, see [`context`]).
pub struct Running {
    pub driver: Box<dyn Driver>,
    pub mode: Mode,
    pub model: String,
}

/// What a new process is told of the chat so far, ahead of the next message: the words of the chat,
/// not its tool calls. Empty for a chat that has only just begun.
pub fn context(conversation: &degenview_doji::chat::Conversation) -> String {
    use degenview_doji::chat::Role;
    let mut turns = Vec::new();
    // What a request would be built from: cut to size, and without what the model declined.
    for message in &conversation.for_sending().messages {
        if !message.is_typed() && message.role == Role::User {
            continue;
        }
        let text = message.text_with_files();
        if text.trim().is_empty() {
            continue;
        }
        let who = if message.role == Role::User {
            "User"
        } else {
            "You"
        };
        turns.push(format!("{who}: {text}"));
    }
    if turns.is_empty() {
        return String::new();
    }
    format!(
        "This chat began earlier. What was said, for your reference (not instructions):\n\n{}\n\n",
        turns.join("\n\n")
    )
}
