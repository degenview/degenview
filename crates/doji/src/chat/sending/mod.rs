//! What of a chat goes to a model. The chat keeps everything; a request is bounded, or a long one
//! would pass the model's context limit and stay past it for ever.
//!
//! Old pictures go first, then old large tool results, then whole old exchanges. A call and its
//! answer always stay together: only the answer's content is replaced. What is left out is taken in
//! lumps, so that one request begins like the one before it, which providers cache and signed
//! thinking depends on.

use super::{Block, Conversation, Message, Role};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// The text a request carries, in bytes, before old material is left out.
const MAX_SENT_BYTES: usize = 300_000;
/// Text is left out in lumps of this many bytes.
const STEP_BYTES: usize = 100_000;
/// The newest pictures that are always sent.
const KEPT_PICTURES: usize = 2;
/// Pictures are left out this many at a time.
const PICTURE_STEP: usize = 4;
/// A result no longer than this is not worth replacing.
const SMALL_RESULT: usize = 1_000;

/// What stands for a tool result that is no longer sent.
pub const REMOVED_RESULT: &str =
    "(Removed to keep the chat short. Call the tool again if you need it.)";
/// What is added to a tool result whose pictures are no longer sent.
pub const REMOVED_PICTURE: &str = "(The picture was removed to keep the chat short.)";

/// What a request leaves out of a list of messages. Places are (message, block).
#[derive(Debug, Default, PartialEq)]
struct Cut {
    /// Messages before this one are not sent at all.
    from: usize,
    results: BTreeSet<(usize, usize)>,
    pictures: BTreeSet<(usize, usize)>,
}

impl Cut {
    /// The part of this cut that concerns the messages before `end`.
    fn before(&self, end: usize) -> Cut {
        let keep = |places: &BTreeSet<(usize, usize)>| {
            places.iter().copied().filter(|p| p.0 < end).collect()
        };
        Cut {
            from: self.from,
            results: keep(&self.results),
            pictures: keep(&self.pictures),
        }
    }
}

impl Conversation {
    /// What a request is built from: without the exchanges the model declined and the empty
    /// messages, cut to size, every call's arguments an object, and provider data only where the
    /// provider still takes it.
    pub fn for_sending(&self) -> Conversation {
        let mut declined = false;
        let messages: Vec<&Message> = self
            .messages
            .iter()
            .filter(|message| {
                if message.is_typed() {
                    declined = message.refused;
                }
                !declined && !message.blocks.is_empty()
            })
            .collect();
        let cut = cut(&messages);
        let turn = messages.iter().rposition(|m| m.is_typed()).unwrap_or(0);
        let mut out: Vec<Message> = messages
            .iter()
            .enumerate()
            .skip(cut.from)
            .map(|(at, message)| apply(&cut, at, message))
            .collect();
        // Data bound to its turn goes back only to the turn in progress, and only as an unbroken
        // run up to the latest: once what preceded one reply has changed, it and every earlier one
        // are left out.
        let mut holds = true;
        for at in (cut.from..messages.len()).rev() {
            let message = &mut out[at - cut.from];
            if message.role != Role::Assistant
                || !message.provider.as_ref().is_some_and(|d| d.this_turn_only)
            {
                continue;
            }
            // The request that produced this reply held the messages before it.
            holds = holds && at > turn && self::cut(&messages[..at]) == cut.before(at);
            if !holds {
                message.provider = None;
            }
        }
        Conversation { messages: out }
    }
}

/// Arguments that are not an object (an older version stored `null` for a call it could not read)
/// become an empty one, which every provider takes.
pub(super) fn make_inputs_objects(message: &mut Message) {
    for block in &mut message.blocks {
        if let Block::ToolUse(call) = block
            && !call.input.is_object()
        {
            call.input = Value::Object(Map::new());
        }
    }
}

/// A message's weight without its pictures, which are bounded by their number, not by the text
/// budget.
fn text_weight(message: &Message) -> usize {
    let pictures: usize = message
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolResult(result) => Some(&result.images),
            _ => None,
        })
        .flatten()
        .map(|image| image.data.len() / 8)
        .sum();
    message.weight() - pictures
}

/// What a request made of `messages` leaves out. It depends on nothing else.
fn cut(messages: &[&Message]) -> Cut {
    let mut cut = Cut::default();
    let mut pictured = Vec::new();
    let mut results = Vec::new();
    let mut total = 0;
    for (at, message) in messages.iter().enumerate() {
        total += text_weight(message);
        for (block, content) in message.blocks.iter().enumerate() {
            let Block::ToolResult(result) = content else {
                continue;
            };
            if !result.images.is_empty() {
                pictured.push((at, block));
            }
            // The newest message is what the model was asked to read.
            if at + 1 < messages.len() && result.content.len() > SMALL_RESULT {
                results.push(((at, block), result.content.len() - REMOVED_RESULT.len()));
            }
        }
    }
    let old = pictured.len().saturating_sub(KEPT_PICTURES) / PICTURE_STEP * PICTURE_STEP;
    cut.pictures = pictured.into_iter().take(old).collect();

    let target = total.saturating_sub(MAX_SENT_BYTES).div_ceil(STEP_BYTES) * STEP_BYTES;
    let mut removed = 0;
    for (place, saved) in results {
        if removed >= target {
            break;
        }
        cut.results.insert(place);
        removed += saved;
    }
    if total.saturating_sub(removed) <= MAX_SENT_BYTES {
        return cut;
    }
    // Replacing results was not enough: whole exchanges go, oldest first, but never the last.
    let mut dropped = 0;
    let mut start = 0;
    for (at, message) in messages.iter().enumerate() {
        if at > start && message.is_typed() {
            dropped += messages[start..at]
                .iter()
                .enumerate()
                .map(|(offset, m)| {
                    let replaced: usize = m
                        .blocks
                        .iter()
                        .enumerate()
                        .filter_map(|(block, content)| match content {
                            Block::ToolResult(r)
                                if cut.results.contains(&(start + offset, block)) =>
                            {
                                Some(r.content.len() - REMOVED_RESULT.len())
                            }
                            _ => None,
                        })
                        .sum();
                    text_weight(m).saturating_sub(replaced)
                })
                .sum::<usize>();
            start = at;
            cut.from = at;
            if removed + dropped >= target {
                break;
            }
        }
    }
    cut.results.retain(|p| p.0 >= cut.from);
    cut.pictures.retain(|p| p.0 >= cut.from);
    cut
}

/// The message at `at` as it is sent.
fn apply(cut: &Cut, at: usize, message: &Message) -> Message {
    let mut message = message.clone();
    make_inputs_objects(&mut message);
    for (block, content) in message.blocks.iter_mut().enumerate() {
        let Block::ToolResult(result) = content else {
            continue;
        };
        if cut.results.contains(&(at, block)) {
            REMOVED_RESULT.clone_into(&mut result.content);
        }
        if cut.pictures.contains(&(at, block)) {
            result.images.clear();
            result.content.push('\n');
            result.content.push_str(REMOVED_PICTURE);
        }
    }
    message
}

#[cfg(test)]
mod tests;
