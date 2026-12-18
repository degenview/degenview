//! The chats Doji keeps between sessions, and how much of them.
//!
//! The app stores the JSON this makes in one setting and syncs nothing. A chat is app-wide (it
//! follows the user across tabs), so there is one list. Pictures are never kept, only their text.

use crate::chat::Conversation;
use serde::{Deserialize, Serialize};

/// Chats kept; the least recently used go first.
pub const MAX_CHATS: usize = 30;
/// Text kept of one chat, in bytes. Older exchanges are dropped whole.
pub const MAX_CHAT_BYTES: usize = 200_000;
/// The version of the saved form, for the day it changes.
const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub id: String,
    pub title: String,
    /// When it was last written to, in milliseconds since the epoch.
    pub updated_ms: i64,
    pub conversation: Conversation,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    version: u32,
    chats: Vec<Chat>,
}

impl History {
    /// Reads what was saved. Anything unreadable is an empty history, never an error: losing old
    /// chats is better than a window that will not open. Each chat is made consistent again.
    pub fn load(json: &str) -> Self {
        let Ok(mut history) = serde_json::from_str::<Self>(json) else {
            return Self::default();
        };
        if history.version > VERSION {
            return Self::default();
        }
        for chat in &mut history.chats {
            chat.conversation = chat.conversation.repaired();
        }
        history.chats.retain(|chat| !chat.conversation.is_empty());
        history.sort();
        history.chats.truncate(MAX_CHATS);
        history
    }

    pub fn save(&self) -> String {
        let mut copy = self.clone();
        copy.version = VERSION;
        serde_json::to_string(&copy).unwrap_or_default()
    }

    fn sort(&mut self) {
        self.chats
            .sort_by_key(|chat| std::cmp::Reverse(chat.updated_ms));
    }

    /// Newest first.
    pub fn chats(&self) -> &[Chat] {
        &self.chats
    }

    pub fn get(&self, id: &str) -> Option<&Chat> {
        self.chats.iter().find(|chat| chat.id == id)
    }

    /// Stores `conversation` under `id` (a new chat or an update), without its pictures or what was
    /// of use only during a turn, and cut to [`MAX_CHAT_BYTES`]. An empty conversation is not kept.
    pub fn put(&mut self, id: &str, conversation: &Conversation, now_ms: i64) {
        self.chats.retain(|chat| chat.id != id);
        let kept = conversation
            .without_images()
            .without_turn_data()
            .trimmed(MAX_CHAT_BYTES)
            .repaired();
        if kept.is_empty() {
            return;
        }
        self.chats.push(Chat {
            id: id.to_owned(),
            title: kept.title(),
            updated_ms: now_ms,
            conversation: kept,
        });
        self.sort();
        self.chats.truncate(MAX_CHATS);
    }

    pub fn remove(&mut self, id: &str) {
        self.chats.retain(|chat| chat.id != id);
    }

    pub fn clear(&mut self) {
        self.chats.clear();
    }
}

#[cfg(test)]
mod tests;
