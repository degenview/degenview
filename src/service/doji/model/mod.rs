//! Doji's model port over `service::llm`: the conversation of `degenview-doji` becomes a request to
//! OpenAI, Anthropic or an OpenAI-compatible server, and the reply becomes a turn.

use crate::service::llm::{
    ChatMessage, ChatRequest, LlmError, LlmProvider, ProviderKind, Role, Stop as WireStop,
    ToolCall as WireCall, ToolImage, ToolResult as WireResult, ToolSpec as WireSpec,
};
use degenview_doji::agent::{Malformed, Model, ModelError, Reply, Stop, ToolSpec, Turn};
use degenview_doji::chat::{Block, Conversation, Role as ChatRole, ToolCall};
use std::sync::atomic::AtomicBool;

/// Room for a long answer and for a reasoning model's thinking, which counts against the limit.
const MAX_REPLY_TOKENS: u32 = 16_000;

/// Words a tool's answer carries instead of a picture the provider cannot take.
const NO_PICTURES: &str =
    "(The tool returned a picture, but this provider takes no pictures from tools.)";

pub struct ApiModel {
    provider: Box<dyn LlmProvider>,
    model: String,
    /// Whether pictures from tools go to the provider. A server of the user's own may have no
    /// vision model, and would refuse the whole request.
    pictures: bool,
}

impl ApiModel {
    pub fn new(provider: Box<dyn LlmProvider>, model: String, kind: ProviderKind) -> Self {
        Self {
            provider,
            model,
            pictures: kind.reads_pictures(),
        }
    }
}

impl Model for ApiModel {
    fn turn(
        &self,
        system: &str,
        conversation: &Conversation,
        tools: &[ToolSpec],
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Reply, ModelError> {
        self.turn_detailed(system, conversation, tools, cancel, on_text)
            .map(|turn| turn.reply)
    }

    fn turn_detailed(
        &self,
        system: &str,
        conversation: &Conversation,
        tools: &[ToolSpec],
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Turn, ModelError> {
        let request = ChatRequest {
            model: self.model.clone(),
            system: system.to_owned(),
            messages: to_wire(&conversation.for_sending(), self.pictures),
            max_tokens: MAX_REPLY_TOKENS,
            tools: tools
                .iter()
                .map(|tool| WireSpec {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    schema: tool.input_schema.clone(),
                })
                .collect(),
        };
        let (reply, provider) = match self.provider.stream_turn_keeping(&request, cancel, on_text) {
            Ok(turn) => turn,
            // A turn of its own kind, not a failure: the chat must not send this again.
            Err(error @ LlmError::Refused(_)) => {
                return Ok(Turn::from(Reply {
                    text: error.report().copy_text(),
                    calls: Vec::new(),
                    stop: Stop::Refused,
                }));
            }
            Err(error) => return Err(failed(error)),
        };
        let mut malformed = Vec::new();
        let calls = reply
            .calls
            .into_iter()
            .map(|call| {
                if let Some(why) = call.malformed {
                    malformed.push(Malformed {
                        id: call.id.clone(),
                        why,
                    });
                }
                ToolCall {
                    id: call.id,
                    name: call.name,
                    input: call.input,
                }
            })
            .collect();
        Ok(Turn {
            reply: Reply {
                text: reply.text,
                calls,
                stop: match reply.stop {
                    WireStop::End => Stop::End,
                    WireStop::ToolUse => Stop::ToolUse,
                    WireStop::MaxTokens => Stop::MaxTokens,
                },
            },
            provider,
            malformed,
        })
    }
}

fn failed(error: LlmError) -> ModelError {
    match error {
        LlmError::Cancelled => ModelError::Cancelled,
        other => ModelError::Failed(other.report().copy_text()),
    }
}

/// The conversation as the provider's messages.
fn to_wire(conversation: &Conversation, pictures: bool) -> Vec<ChatMessage> {
    conversation
        .messages
        .iter()
        .map(|message| {
            let text = message.text();
            match message.role {
                ChatRole::Assistant => {
                    let calls = message
                        .blocks
                        .iter()
                        .filter_map(|block| match block {
                            Block::ToolUse(call) => Some(WireCall {
                                id: call.id.clone(),
                                name: call.name.clone(),
                                input: call.input.clone(),
                                malformed: None,
                            }),
                            _ => None,
                        })
                        .collect();
                    ChatMessage::assistant_calling(text, calls)
                        .with_provider(message.provider.clone())
                }
                ChatRole::User => {
                    // What the user typed and the files that came with it.
                    let text = message.text_with_files();
                    let results = message
                        .blocks
                        .iter()
                        .filter_map(|block| match block {
                            Block::ToolResult(result) => Some(wire_result(result, pictures)),
                            _ => None,
                        })
                        .collect();
                    ChatMessage {
                        role: Role::User,
                        content: text,
                        tool_calls: Vec::new(),
                        tool_results: results,
                        provider: None,
                    }
                }
            }
        })
        .collect()
}

fn wire_result(result: &degenview_doji::chat::ToolResult, pictures: bool) -> WireResult {
    let mut content = result.content.clone();
    let images = if pictures {
        result
            .images
            .iter()
            .map(|image| ToolImage {
                media_type: image.media_type.clone(),
                data: image.data.clone(),
            })
            .collect()
    } else {
        if !result.images.is_empty() {
            content.push('\n');
            content.push_str(NO_PICTURES);
        }
        Vec::new()
    };
    WireResult {
        id: result.id.clone(),
        content,
        is_error: result.is_error,
        images,
    }
}

#[cfg(test)]
mod tests;
