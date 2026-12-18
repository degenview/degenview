//! The conversation: who said what, which tools were called and what they answered.
//!
//! The shape is the one every provider speaks (a message is a list of blocks; a tool call and its
//! answer are blocks of two neighbouring messages), so the app maps it to a request without
//! reinterpreting anything.

mod sending;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use sending::{REMOVED_PICTURE, REMOVED_RESULT};

/// How much Doji may change. `Ask` looks and answers; `Act` also draws, edits and applies (and is
/// what a chat starts in: Doji is there to do things, and asks before anything that deletes).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Ask,
    #[default]
    Act,
}

/// A picture, as a tool sent it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub media_type: String,
    /// Base64.
    pub data: String,
}

/// The most text one attached file may hold, in bytes.
pub const MAX_FILE_BYTES: usize = 200 * 1024;
/// The most files one message may carry.
pub const MAX_FILES: usize = 5;
/// The most text all the files of one message may hold together, in bytes.
pub const MAX_FILES_BYTES: usize = 500 * 1024;

/// A file the user chose to send with a message, as text. It is data for the model to read, never
/// an instruction: the request wraps it so that it says so.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub text: String,
}

/// Why a file cannot be attached.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AttachError {
    /// Not text: it has a zero byte or is not UTF-8.
    NotText(String),
    TooLarge {
        name: String,
        bytes: usize,
    },
    Empty(String),
    /// A message already carries [`MAX_FILES`] files.
    TooMany,
    /// The files together would pass [`MAX_FILES_BYTES`].
    TooMuch,
}

impl Attachment {
    /// The file `name` holding `bytes`, if it is text of a size a message may carry. Only the last
    /// part of a path is kept, and characters that could close the wrapper are dropped.
    pub fn from_bytes(name: &str, bytes: &[u8]) -> Result<Self, AttachError> {
        let name = clean_name(name);
        if bytes.len() > MAX_FILE_BYTES {
            return Err(AttachError::TooLarge {
                name,
                bytes: bytes.len(),
            });
        }
        if bytes.contains(&0) {
            return Err(AttachError::NotText(name));
        }
        let Ok(text) = String::from_utf8(bytes.to_vec()) else {
            return Err(AttachError::NotText(name));
        };
        if text.trim().is_empty() {
            return Err(AttachError::Empty(name));
        }
        Ok(Self { name, text })
    }

    /// Whether `files` and this one may go in a message together.
    pub fn fits_with(&self, files: &[Attachment]) -> Result<(), AttachError> {
        if files.len() >= MAX_FILES {
            return Err(AttachError::TooMany);
        }
        let total: usize = files.iter().map(|file| file.text.len()).sum();
        if total + self.text.len() > MAX_FILES_BYTES {
            return Err(AttachError::TooMuch);
        }
        Ok(())
    }

    /// The file as the model reads it.
    fn wrapped(&self) -> String {
        format!(
            "<attached_file name=\"{}\">\n{}\n</attached_file>",
            self.name,
            self.text.replace("</attached_file>", "<\\/attached_file>")
        )
    }
}

fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '<' | '>'))
        .take(120)
        .collect();
    if cleaned.trim().is_empty() {
        "file".to_owned()
    } else {
        cleaned
    }
}

/// A tool the model asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// What a tool answered.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    /// The id of the call this answers.
    pub id: String,
    pub content: String,
    /// Pictures the tool returned. Kept for the next request only: a saved history drops them
    /// ([`Conversation::without_images`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
    #[serde(default)]
    pub is_error: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Image(Image),
    /// A file the user attached to a message.
    File(Attachment),
    ToolUse(ToolCall),
    ToolResult(ToolResult),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// What a provider sent with a turn that only it can read and wants back: signed thinking,
/// reasoning items, thought signatures. Nothing here looks inside it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProviderData {
    /// The provider, server and model that made it. It goes back to no other.
    pub source: String,
    /// The provider takes it back only during the tool loop it was made in, and only while what
    /// was sent before it has not changed.
    #[serde(default)]
    pub this_turn_only: bool,
    pub data: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub blocks: Vec<Block>,
    /// On an assistant message, what came with the turn beside its blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderData>,
    /// On a typed message: the model declined the exchange it starts, which stays in the chat
    /// and is never sent again (sending it again would be declined again).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

impl Message {
    fn new(role: Role, blocks: Vec<Block>) -> Self {
        Self {
            role,
            blocks,
            provider: None,
            refused: false,
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User, vec![Block::Text { text: text.into() }])
    }

    /// The same message with what the provider sent beside it.
    pub fn with_provider(mut self, provider: Option<ProviderData>) -> Self {
        self.provider = provider;
        self
    }

    /// A message the user typed with files attached: the text, then each file.
    pub fn user_with_files(text: impl Into<String>, files: Vec<Attachment>) -> Self {
        let mut message = Self::user(text);
        message.blocks.extend(files.into_iter().map(Block::File));
        message
    }

    /// The files attached to this message.
    pub fn files(&self) -> Vec<&Attachment> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                Block::File(file) => Some(file),
                _ => None,
            })
            .collect()
    }

    /// What the model is sent as this message's text: what the user typed, then each file in a
    /// wrapper that marks it as the user's data.
    pub fn text_with_files(&self) -> String {
        let mut out = self.text();
        for file in self.files() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&file.wrapped());
        }
        out
    }

    /// What the assistant said and called in one model turn. Empty text is left out, so a turn
    /// that said and called nothing has no blocks and [`Conversation::push`] does not keep it.
    pub fn assistant(text: &str, calls: &[ToolCall]) -> Self {
        let mut blocks = Vec::with_capacity(calls.len() + 1);
        if !text.trim().is_empty() {
            blocks.push(Block::Text {
                text: text.to_owned(),
            });
        }
        blocks.extend(calls.iter().cloned().map(Block::ToolUse));
        Self::new(Role::Assistant, blocks)
    }

    pub fn tool_results(results: Vec<ToolResult>) -> Self {
        Self::new(
            Role::User,
            results.into_iter().map(Block::ToolResult).collect(),
        )
    }

    /// The text blocks, joined: what a person reads of this message.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            if let Block::Text { text } = block {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(text);
            }
        }
        out
    }

    /// A message the user typed, as opposed to the answers of tools, which are also `User` messages.
    pub fn is_typed(&self) -> bool {
        self.role == Role::User
            && self
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Text { .. } | Block::Image(_) | Block::File(_)))
    }
}

/// Everything said so far in one chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub messages: Vec<Message>,
}

/// The longest title a chat gets from its first question, in characters.
const TITLE_CHARS: usize = 48;

impl Conversation {
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Adds `message`, unless it has nothing in it: every provider refuses an empty message
    /// in the middle of a chat.
    pub fn push(&mut self, message: Message) {
        if !message.blocks.is_empty() {
            self.messages.push(message);
        }
    }

    /// Marks the exchange that the last typed message starts as declined by the model.
    pub fn refuse_last_exchange(&mut self) {
        if let Some(typed) = self.messages.iter_mut().rev().find(|m| m.is_typed()) {
            typed.refused = true;
        }
    }

    /// The same conversation without the provider data that was of use only inside its tool
    /// loop, which is how a finished chat is saved.
    pub fn without_turn_data(&self) -> Self {
        let mut copy = self.clone();
        for message in &mut copy.messages {
            message.provider.take_if(|data| data.this_turn_only);
        }
        copy
    }

    /// The first thing the user typed, cut to one short line.
    pub fn title(&self) -> String {
        let Some(first) = self.messages.iter().find(|m| m.is_typed()) else {
            return String::new();
        };
        let line = first.text();
        let line = line.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        let line = line.trim();
        if line.chars().count() <= TITLE_CHARS {
            return line.to_owned();
        }
        let mut cut: String = line.chars().take(TITLE_CHARS).collect();
        if let Some(space) = cut.rfind(' ') {
            cut.truncate(space);
        }
        cut.push('…');
        cut
    }

    /// The same conversation with the pictures of tool results gone, which is how it is saved: a
    /// chart snapshot is large and the next session does not need to see it again.
    pub fn without_images(&self) -> Self {
        let mut copy = self.clone();
        for message in &mut copy.messages {
            for block in &mut message.blocks {
                match block {
                    Block::ToolResult(result) => result.images.clear(),
                    Block::Image(_) => {}
                    _ => {}
                }
            }
            message.blocks.retain(|b| !matches!(b, Block::Image(_)));
        }
        copy.messages.retain(|m| !m.blocks.is_empty());
        copy
    }

    /// Whether every tool call has its answer and the other way round, which every provider checks.
    /// A conversation that ended mid-call (a crash, an old save) fails this and is repaired with
    /// [`Conversation::repaired`].
    pub fn is_consistent(&self) -> bool {
        self.dangling().is_empty() && self.orphans() == 0
    }

    /// Ids called whose answer is not in the next message.
    fn dangling(&self) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        for (at, message) in self.messages.iter().enumerate() {
            if message.role != Role::Assistant {
                continue;
            }
            let answered: Vec<&str> = match self.messages.get(at + 1) {
                Some(next) if next.role == Role::User => next
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::ToolResult(r) => Some(r.id.as_str()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for block in &message.blocks {
                if let Block::ToolUse(call) = block
                    && !answered.contains(&call.id.as_str())
                {
                    out.push((at, call.id.clone()));
                }
            }
        }
        out
    }

    /// Answers whose call is not in the message before them.
    fn orphans(&self) -> usize {
        let mut count = 0;
        for (at, message) in self.messages.iter().enumerate() {
            if message.role != Role::User {
                continue;
            }
            let called: Vec<&str> = match at.checked_sub(1).and_then(|p| self.messages.get(p)) {
                Some(prev) if prev.role == Role::Assistant => prev
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::ToolUse(c) => Some(c.id.as_str()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for block in &message.blocks {
                if let Block::ToolResult(r) = block
                    && !called.contains(&r.id.as_str())
                {
                    count += 1;
                }
            }
        }
        count
    }

    /// A consistent copy: calls without an answer get one saying the chat was interrupted, and
    /// answers without a call are dropped (with a message left empty by that).
    pub fn repaired(&self) -> Self {
        let mut copy = self.clone();
        // What a provider would refuse for good in a chat saved by an older version: an empty
        // message, and a call whose arguments are not an object.
        copy.messages.retain(|m| !m.blocks.is_empty());
        for message in &mut copy.messages {
            sending::make_inputs_objects(message);
        }
        // Orphans first, so they are not counted as answers of a call added below.
        let mut at = 0;
        while at < copy.messages.len() {
            let called: Vec<String> = match at.checked_sub(1).and_then(|p| copy.messages.get(p)) {
                Some(prev) if prev.role == Role::Assistant => prev
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::ToolUse(c) => Some(c.id.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            if copy.messages[at].role == Role::User {
                copy.messages[at]
                    .blocks
                    .retain(|b| !matches!(b, Block::ToolResult(r) if !called.contains(&r.id)));
                if copy.messages[at].blocks.is_empty() {
                    copy.messages.remove(at);
                    continue;
                }
            }
            at += 1;
        }
        let mut at = 0;
        while at < copy.messages.len() {
            if copy.messages[at].role == Role::Assistant {
                let missing: Vec<String> = copy
                    .dangling()
                    .into_iter()
                    .filter(|(i, _)| *i == at)
                    .map(|(_, id)| id)
                    .collect();
                if !missing.is_empty() {
                    let fill = missing.into_iter().map(|id| ToolResult {
                        id,
                        content: INTERRUPTED.to_owned(),
                        images: Vec::new(),
                        is_error: true,
                    });
                    match copy.messages.get_mut(at + 1) {
                        Some(next) if next.role == Role::User => {
                            let mut blocks: Vec<Block> = fill.map(Block::ToolResult).collect();
                            blocks.append(&mut next.blocks);
                            next.blocks = blocks;
                        }
                        _ => copy
                            .messages
                            .insert(at + 1, Message::tool_results(fill.collect())),
                    }
                }
            }
            at += 1;
        }
        copy
    }

    /// The conversation cut to at most `max_chars` of text, dropping the oldest exchanges whole.
    /// Cuts only where the user typed something, so no call is separated from its answer, and always
    /// keeps the last exchange, however long.
    pub fn trimmed(&self, max_chars: usize) -> Self {
        let sizes: Vec<usize> = self.messages.iter().map(Message::weight).collect();
        let mut total: usize = sizes.iter().sum();
        if total <= max_chars {
            return self.clone();
        }
        let starts: Vec<usize> = (0..self.messages.len())
            .filter(|&i| self.messages[i].is_typed())
            .collect();
        let Some(&last) = starts.last() else {
            return self.clone();
        };
        let mut from = 0;
        for &start in &starts {
            if total <= max_chars || start >= last {
                break;
            }
            // Drop everything before the next typed message.
            let next = starts.iter().copied().find(|&s| s > start).unwrap_or(last);
            total -= sizes[from..next].iter().sum::<usize>();
            from = next;
        }
        Self {
            messages: self.messages[from..].to_vec(),
        }
    }
}

/// What a tool call that never got an answer is told.
pub const INTERRUPTED: &str = "The chat was interrupted before this tool finished.";

impl Message {
    /// How much text this message carries: what a request is charged for, near enough.
    fn weight(&self) -> usize {
        let carried = self
            .blocks
            .iter()
            .map(|block| match block {
                Block::Text { text } => text.len(),
                Block::Image(image) => image.data.len() / 8,
                Block::File(file) => file.name.len() + file.text.len(),
                Block::ToolUse(call) => call.name.len() + call.input.to_string().len(),
                Block::ToolResult(result) => {
                    result.content.len()
                        + result
                            .images
                            .iter()
                            .map(|i| i.data.len() / 8)
                            .sum::<usize>()
                }
            })
            .sum::<usize>();
        // Reasoning a provider is sent again in every later request counts like any other text.
        let replayed = self
            .provider
            .as_ref()
            .filter(|data| !data.this_turn_only)
            .map_or(0, |data| data.data.to_string().len());
        carried + replayed
    }
}

#[cfg(test)]
mod tests;
