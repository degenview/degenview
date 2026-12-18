//! OpenAI's Responses API (`POST {base}/responses`), which OpenAI's own models are spoken to in.
//!
//! Its reasoning models (the GPT-5 family and later) refuse function tools on chat completions
//! unless reasoning is switched off ("Function tools with reasoning_effort are not supported ...
//! use /v1/responses"), so a request to OpenAI itself goes here. Hosts that copy OpenAI's API
//! (OpenRouter, Ollama, LM Studio, ...) only know chat completions and stay on `openai`.
//! Request building and stream decoding are pure; `HttpProvider` does the I/O.

use super::sse::Event;
use super::{ChatMessage, ChatRequest, Decoder, LlmError, Role, Step, ToolCall, WireRequest};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn build(base_url: &str, api_key: Option<&str>, request: &ChatRequest) -> WireRequest {
    let mut input = Vec::new();
    for message in &request.messages {
        push_message(&mut input, message);
    }
    let mut body = json!({
        "model": request.model,
        "instructions": request.system,
        "input": input,
        "stream": true,
        // Nothing is kept on OpenAI's side: the whole conversation is sent each time.
        "store": false,
        "max_output_tokens": request.max_tokens,
    });
    if !request.tools.is_empty() {
        body["tools"] = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.schema,
                })
            })
            .collect();
    }
    WireRequest {
        url: format!("{}/responses", base_url.trim_end_matches('/')),
        headers: super::openai::auth_headers(api_key),
        body: body.to_string().into_bytes(),
    }
}

/// One message as input items. A call is its own item and so is its answer, which has no error
/// flag, so a failure says so in its text; a picture a tool returned follows as a user message.
fn push_message(out: &mut Vec<Value>, message: &ChatMessage) {
    if !message.tool_results.is_empty() {
        for result in &message.tool_results {
            let output = if result.is_error {
                format!("Error: {}", result.content)
            } else {
                result.content.clone()
            };
            out.push(json!({
                "type": "function_call_output",
                "call_id": result.id,
                "output": output,
            }));
        }
        let images: Vec<Value> = message
            .tool_results
            .iter()
            .flat_map(|result| &result.images)
            .map(|image| {
                json!({
                    "type": "input_image",
                    "image_url": format!("data:{};base64,{}", image.media_type, image.data),
                })
            })
            .collect();
        if !images.is_empty() {
            let mut parts = vec![json!({
                "type": "input_text",
                "text": "The pictures the tools above returned:",
            })];
            parts.extend(images);
            out.push(json!({"role": "user", "content": parts}));
        }
        if !message.content.is_empty() {
            out.push(json!({"role": "user", "content": message.content}));
        }
        return;
    }
    // A turn with reasoning goes back as the items it came as, in their order: a call without
    // the reasoning that led to it loses the model its thread.
    if let (Role::Assistant, Some(items)) = (
        message.role,
        message.provider.as_ref().and_then(|p| p.data.as_array()),
    ) {
        out.extend(items.iter().cloned());
        return;
    }
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    if !message.content.is_empty() || message.tool_calls.is_empty() {
        out.push(json!({"role": role, "content": message.content}));
    }
    for call in &message.tool_calls {
        out.push(json!({
            "type": "function_call",
            "call_id": call.id,
            "name": call.name,
            "arguments": call.input.to_string(),
        }));
    }
}

#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    arguments: String,
}

/// Reads the stream: `response.output_text.delta` is text, a `function_call` item is a call whose
/// arguments arrive as deltas, and `response.completed` / `response.incomplete` end the reply.
#[derive(Default)]
pub struct ResponsesDecoder {
    finish: Option<bool>,
    /// Calls by their place in the reply's output.
    calls: BTreeMap<u64, PendingCall>,
    /// The finished output items, by their place.
    items: BTreeMap<u64, Value>,
}

impl ResponsesDecoder {
    fn call_at(&mut self, value: &Value) -> &mut PendingCall {
        let index = value
            .get("output_index")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        self.calls.entry(index).or_default()
    }

    /// The name, id and (whole) arguments a `function_call` item carries.
    fn take_item(&mut self, value: &Value) {
        let Some(item) = value.get("item") else {
            return;
        };
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            return;
        }
        let call = self.call_at(value);
        if let Some(id) = item.get("call_id").and_then(Value::as_str) {
            call.id = id.to_owned();
        }
        if let Some(name) = item.get("name").and_then(Value::as_str) {
            call.name = name.to_owned();
        }
        // The finished item holds the whole arguments: they replace the deltas.
        if let Some(arguments) = item.get("arguments").and_then(Value::as_str)
            && !arguments.is_empty()
        {
            call.arguments = arguments.to_owned();
        }
    }
}

impl Decoder for ResponsesDecoder {
    fn feed(&mut self, event: &Event) -> Result<Step, LlmError> {
        let data = event.data.trim();
        if data == "[DONE]" {
            self.finish.get_or_insert(false);
            return Ok(Step::End);
        }
        let value: Value = serde_json::from_str(data)
            .map_err(|_| LlmError::Protocol("unreadable stream chunk".to_owned()))?;
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "response.output_text.delta" => Ok(match value.get("delta").and_then(Value::as_str) {
                Some(text) if !text.is_empty() => Step::Text(text.to_owned()),
                _ => Step::Skip,
            }),
            "response.output_item.added" | "response.output_item.done" => {
                self.take_item(&value);
                if kind == "response.output_item.done"
                    && let Some(item) = value.get("item")
                {
                    let index = value
                        .get("output_index")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    self.items.insert(index, item.clone());
                }
                Ok(Step::Skip)
            }
            "response.function_call_arguments.delta" => {
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    self.call_at(&value).arguments.push_str(delta);
                }
                Ok(Step::Skip)
            }
            "response.completed" => {
                self.finish = Some(false);
                Ok(Step::End)
            }
            "response.incomplete" => {
                let reason = value
                    .pointer("/response/incomplete_details/reason")
                    .and_then(Value::as_str);
                // Cut at the limit; a filter or anything else is not a reply to build on.
                if reason == Some("content_filter") {
                    return Err(LlmError::Refused("content_filter".to_owned()));
                }
                if reason.is_some_and(|reason| reason != "max_output_tokens") {
                    return Err(LlmError::Protocol(format!(
                        "The reply was stopped: {}.",
                        reason.unwrap_or_default().replace('_', " ")
                    )));
                }
                self.finish = Some(true);
                Ok(Step::End)
            }
            "response.failed" => {
                let message = value
                    .pointer("/response/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("The request failed.");
                Err(LlmError::http(200, message))
            }
            "error" => {
                let message = value
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("The request failed.");
                Err(LlmError::http(200, message))
            }
            _ => Ok(Step::Skip),
        }
    }

    fn finished(&self) -> Option<bool> {
        self.finish
    }

    fn take_calls(&mut self) -> Vec<ToolCall> {
        std::mem::take(&mut self.calls)
            .into_values()
            .enumerate()
            .map(|(position, call)| {
                let id = if call.id.is_empty() {
                    format!("call_{position}")
                } else {
                    call.id
                };
                super::make_call(id, call.name, &call.arguments)
            })
            .collect()
    }

    fn take_data(&mut self) -> Option<Value> {
        let mut items: Vec<Value> = std::mem::take(&mut self.items).into_values().collect();
        let kind = |item: &Value| item.get("type").and_then(Value::as_str).map(str::to_owned);
        let mut reasoned = false;
        for item in &mut items {
            match kind(item).as_deref() {
                // With nothing stored on their side, reasoning can go back only encrypted.
                Some("reasoning") => {
                    item.get("encrypted_content").and_then(Value::as_str)?;
                    reasoned = true;
                }
                Some("function_call") => {
                    let arguments = item.get("arguments").and_then(Value::as_str);
                    if super::parse_arguments(arguments.unwrap_or("")).is_err() {
                        item["arguments"] = Value::String("{}".to_owned());
                    }
                }
                _ => {}
            }
        }
        // A cut reply's calls are not run, so its items are not a turn that can be sent back.
        (reasoned && self.finish == Some(false)).then_some(Value::Array(items))
    }
}

#[cfg(test)]
mod tests;
