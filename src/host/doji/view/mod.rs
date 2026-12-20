//! What the window shows of a chat: the transcript as a list of items, built from a conversation and
//! kept up to date as a run reports progress.

use degenview_doji::agent::{Ended, Limit, Progress};
use degenview_doji::chat::{Block, Conversation, Role};
use std::collections::HashMap;

/// The most of a tool's answer kept for the window to show when the step is opened, in characters.
const OUTPUT_CHARS: usize = 4000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StepState {
    Running,
    Done {
        ok: bool,
        /// The answer, cut at `OUTPUT_CHARS`.
        output: String,
        /// Pictures the tool returned.
        images: usize,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolStep {
    pub id: String,
    /// The tool's name, as the model called it (`degenview_list_charts`).
    pub name: String,
    /// Its arguments, as JSON text.
    pub input: String,
    pub state: StepState,
}

/// What a notice is about, so the window words it in the user's language.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Notice {
    /// The run was stopped.
    Stopped,
    /// 40 steps without an end: the user decides whether to go on.
    StepLimit,
    /// The same call again and again.
    Repeating,
    /// The model or the provider's filter declined the request, seen again in a saved chat.
    Declined,
    /// The reply hit the model's token limit.
    Truncated,
    /// A failure, in the provider's own words.
    Failed(String),
    /// Something that stops a request being made, in our own words (English; the window words the
    /// kinds it knows).
    Setup(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Item {
    User(String),
    /// The files that came with the next message: name and size in bytes.
    Attached(Vec<(String, usize)>),
    Assistant(String),
    Tool(ToolStep),
    Notice(Notice),
}

/// The transcript, and what is streaming into it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct View {
    pub items: Vec<Item>,
    /// The reply as far as it has arrived.
    pub streaming: String,
}

impl View {
    /// The transcript of a saved chat.
    pub fn of(conversation: &Conversation) -> Self {
        let mut items = Vec::new();
        for (at, message) in conversation.messages.iter().enumerate() {
            let text = message.text();
            match message.role {
                Role::User if message.is_typed() => {
                    let files = message.files();
                    if !files.is_empty() {
                        items.push(Item::Attached(
                            files
                                .into_iter()
                                .map(|file| (file.name.clone(), file.text.len()))
                                .collect(),
                        ));
                    }
                    if !text.trim().is_empty() {
                        items.push(Item::User(text));
                    }
                    if message.refused {
                        items.push(Item::Notice(Notice::Declined));
                    }
                }
                Role::User => {}
                Role::Assistant => {
                    if !text.trim().is_empty() {
                        items.push(Item::Assistant(text));
                    }
                    // A call is answered by the message right after it. Ids are only unique
                    // within a turn: some servers number them from one again each time.
                    let answers: HashMap<&str, _> = conversation
                        .messages
                        .get(at + 1)
                        .into_iter()
                        .flat_map(|next| &next.blocks)
                        .filter_map(|block| match block {
                            Block::ToolResult(result) => Some((result.id.as_str(), result)),
                            _ => None,
                        })
                        .collect();
                    for block in &message.blocks {
                        if let Block::ToolUse(call) = block {
                            let state = match answers.get(call.id.as_str()) {
                                Some(result) => StepState::Done {
                                    ok: !result.is_error,
                                    output: output(&result.content),
                                    images: result.images.len(),
                                },
                                None => StepState::Done {
                                    ok: false,
                                    output: String::new(),
                                    images: 0,
                                },
                            };
                            items.push(Item::Tool(ToolStep {
                                id: call.id.clone(),
                                name: call.name.clone(),
                                input: call.input.to_string(),
                                state,
                            }));
                        }
                    }
                }
            }
        }
        Self {
            items,
            streaming: String::new(),
        }
    }

    /// Takes in what a run just reported.
    pub fn apply(&mut self, progress: Progress) {
        match progress {
            Progress::Text(piece) => self.streaming.push_str(&piece),
            // What the model said before it called tools is part of the transcript, not of the
            // reply still streaming.
            Progress::Said(text) => {
                self.streaming.clear();
                self.items.push(Item::Assistant(text));
            }
            Progress::ToolStarted { id, name, input } => {
                self.streaming.clear();
                self.items.push(Item::Tool(ToolStep {
                    id,
                    name,
                    input,
                    state: StepState::Running,
                }));
            }
            Progress::ToolDone {
                id,
                ok,
                content,
                images,
                ..
            } => {
                let step = self.items.iter_mut().rev().find_map(|item| match item {
                    Item::Tool(step) if step.id == id => Some(step),
                    _ => None,
                });
                if let Some(step) = step {
                    step.state = StepState::Done {
                        ok,
                        output: output(&content),
                        images,
                    };
                }
            }
        }
    }

    /// A run reached its end: the last reply becomes part of the transcript.
    pub fn finish(&mut self, ended: &Ended) {
        self.streaming.clear();
        if !ended.text.trim().is_empty() {
            self.items.push(Item::Assistant(ended.text.clone()));
        }
        if ended.truncated {
            self.items.push(Item::Notice(Notice::Truncated));
        }
        match ended.limit {
            Some(Limit::Steps) => self.items.push(Item::Notice(Notice::StepLimit)),
            Some(Limit::Repeating) => self.items.push(Item::Notice(Notice::Repeating)),
            None => {}
        }
    }

    /// A run ended another way: what was streaming stays, then the notice.
    pub fn end_with(&mut self, notice: Notice) {
        let partial = std::mem::take(&mut self.streaming);
        if !partial.trim().is_empty() {
            self.items.push(Item::Assistant(partial));
        }
        // Whatever was still running did not finish.
        for item in &mut self.items {
            if let Item::Tool(step) = item
                && step.state == StepState::Running
            {
                step.state = StepState::Done {
                    ok: false,
                    output: String::new(),
                    images: 0,
                };
            }
        }
        self.items.push(Item::Notice(notice));
    }
}

fn output(content: &str) -> String {
    if content.chars().count() <= OUTPUT_CHARS {
        return content.to_owned();
    }
    let mut cut: String = content.chars().take(OUTPUT_CHARS).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests;
