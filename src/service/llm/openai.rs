//! OpenAI's chat completions wire format, which most other hosts (OpenRouter, Ollama, LM Studio,
//! Groq, ...) copy: what `Compatible` hosts are spoken to in. OpenAI itself is spoken to in the
//! Responses API (`responses`). Request building and stream decoding are pure; `HttpProvider` does
//! the I/O.

use super::sse::Event;
use super::{
    ChatMessage, ChatRequest, Decoder, LlmError, ProviderKind, Role, Step, ToolCall, WireRequest,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The fields of a turn's provider data, under the names they are kept by.
const REASONING_TEXT: &str = "reasoning_content";
const REASONING_DETAILS: &str = "reasoning_details";
/// Mistral's thinking chunks, which lead the content they came in.
const THINKING: &str = "thinking";
/// Each call's `extra_content` (Gemini's thought signature), by the call's id.
const TOOL_EXTRA: &str = "tool_extra";

/// What of a decoded turn's data the provider wants back. Groq and xAI want none.
pub(super) fn kept(
    kind: ProviderKind,
    request: &ChatRequest,
    data: Option<Value>,
) -> Option<Value> {
    let wanted: &[&str] = match kind {
        ProviderKind::DeepSeek | ProviderKind::Bf16 => &[REASONING_TEXT],
        ProviderKind::Gemini => &[TOOL_EXTRA],
        ProviderKind::Mistral => &[THINKING],
        ProviderKind::OpenRouter => &[REASONING_DETAILS],
        ProviderKind::OpenCode | ProviderKind::Compatible => {
            &[REASONING_TEXT, REASONING_DETAILS, THINKING, TOOL_EXTRA]
        }
        ProviderKind::OpenAi | ProviderKind::Anthropic | ProviderKind::Groq | ProviderKind::Xai => {
            &[]
        }
    };
    let mut fields = match data {
        Some(Value::Object(fields)) => fields,
        _ => Map::new(),
    };
    fields.retain(|name, _| wanted.contains(&name.as_str()));
    // A turn DeepSeek thought about for no time is still its own, and must not read as one from
    // somewhere else (see `thinks`).
    if kind == ProviderKind::DeepSeek && thinks(request) {
        fields
            .entry(REASONING_TEXT)
            .or_insert_with(|| Value::String(String::new()));
    }
    (!fields.is_empty()).then_some(Value::Object(fields))
}

/// Whether DeepSeek may think in this request. With tools it refuses a history in which any
/// assistant message lacks its reasoning, and a turn another model wrote has none to send, so
/// thinking is then switched off.
fn thinks(request: &ChatRequest) -> bool {
    request.tools.is_empty()
        || request
            .messages
            .iter()
            .filter(|message| message.role == Role::Assistant)
            .all(|message| field(message, REASONING_TEXT).is_some())
}

/// Whether a turn's provider data is reasoning text and nothing else: no signature binds it to
/// what was sent before it.
pub(super) fn is_plain_reasoning(data: &Value) -> bool {
    data.as_object()
        .is_some_and(|fields| fields.keys().all(|name| name == REASONING_TEXT))
}

/// A field of the provider data a message carries.
fn field<'a>(message: &'a ChatMessage, name: &str) -> Option<&'a Value> {
    message.provider.as_ref()?.data.get(name)
}

pub fn build(
    kind: ProviderKind,
    base_url: &str,
    api_key: Option<&str>,
    request: &ChatRequest,
) -> WireRequest {
    let mut messages = vec![json!({"role": "system", "content": request.system})];
    for message in &request.messages {
        push_message(&mut messages, message);
    }
    // DeepSeek refuses a history with tools in which an assistant message lacks its reasoning
    // (another model's turn, a history that kept only words). Behind OpenCode's gateway it is sent
    // an empty one, as OpenCode's own client does.
    if kind == ProviderKind::OpenCode && request.model.contains("deepseek") {
        for message in messages.iter_mut().filter(|m| m["role"] == "assistant") {
            if let Some(fields) = message.as_object_mut() {
                fields
                    .entry(REASONING_TEXT)
                    .or_insert_with(|| Value::String(String::new()));
            }
        }
    }
    let mut body = json!({
        "model": request.model,
        "messages": messages,
        "stream": true,
        "max_tokens": request.max_tokens,
    });
    if kind == ProviderKind::DeepSeek && !thinks(request) {
        body["thinking"] = json!({"type": "disabled"});
    }
    // MiniMax M3 puts its thinking into the reply's words, between `<think>` tags, unless asked to
    // send it in fields of its own.
    if kind == ProviderKind::OpenCode && request.model.starts_with("minimax") {
        body["reasoning_split"] = json!(true);
    }
    if !request.tools.is_empty() {
        body["tools"] = request
            .tools
            .iter()
            .map(|tool| {
                json!({"type": "function", "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.schema,
                }})
            })
            .collect();
    }
    WireRequest {
        url: format!("{}/chat/completions", base_url.trim_end_matches('/')),
        headers: auth_headers(api_key),
        body: body.to_string().into_bytes(),
    }
}

/// One message in this format. A message that carries tool results is one `tool` message per
/// result, which has no error flag, so a failure says so in its text; any text beside the results
/// follows as an ordinary user message.
fn push_message(out: &mut Vec<Value>, message: &ChatMessage) {
    if !message.tool_results.is_empty() {
        for result in &message.tool_results {
            let content = if result.is_error {
                format!("Error: {}", result.content)
            } else {
                result.content.clone()
            };
            out.push(json!({"role": "tool", "tool_call_id": result.id, "content": content}));
        }
        // A tool message holds text only in this format, so a picture follows as a user message.
        let images: Vec<Value> = message
            .tool_results
            .iter()
            .flat_map(|result| &result.images)
            .map(|image| {
                json!({"type": "image_url", "image_url": {
                    "url": format!("data:{};base64,{}", image.media_type, image.data),
                }})
            })
            .collect();
        if !images.is_empty() {
            let mut parts = vec![json!({
                "type": "text",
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
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let mut content = match field(message, THINKING).and_then(Value::as_array) {
        Some(thinking) => {
            let mut chunks = thinking.clone();
            if !message.content.is_empty() {
                chunks.push(json!({"type": "text", "text": message.content}));
            }
            Value::Array(chunks)
        }
        None => Value::String(message.content.clone()),
    };
    if !message.tool_calls.is_empty() && content == "" {
        content = Value::Null;
    }
    let mut sent = json!({"role": role, "content": content});
    if !message.tool_calls.is_empty() {
        let extra = field(message, TOOL_EXTRA);
        sent["tool_calls"] = message
            .tool_calls
            .iter()
            .map(|call| {
                let mut sent = json!({
                    "id": call.id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": call.input.to_string()},
                });
                if let Some(extra) = extra.and_then(|extra| extra.get(&call.id)) {
                    sent["extra_content"] = extra.clone();
                }
                sent
            })
            .collect();
    }
    // The structured form holds everything the plain one does.
    if let Some(details) = field(message, REASONING_DETAILS) {
        sent[REASONING_DETAILS] = details.clone();
    } else if let Some(reasoning) = field(message, REASONING_TEXT) {
        sent[REASONING_TEXT] = reasoning.clone();
    }
    out.push(sent);
}

pub fn models_request(base_url: &str, api_key: Option<&str>) -> WireRequest {
    WireRequest {
        url: format!("{}/models", base_url.trim_end_matches('/')),
        headers: auth_headers(api_key),
        body: Vec::new(),
    }
}

pub(super) fn auth_headers(api_key: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("content-type".to_owned(), "application/json".to_owned())];
    if let Some(key) = api_key.filter(|key| !key.is_empty()) {
        headers.push(("authorization".to_owned(), format!("Bearer {key}")));
    }
    headers
}

/// A call being assembled from the fragments of its stream.
#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    arguments: String,
    extra: Option<Value>,
}

#[derive(Default)]
pub struct OpenAiDecoder {
    finish: Option<bool>,
    calls: BTreeMap<u64, PendingCall>,
    reasoning: String,
    details: Vec<Value>,
    thinking: Vec<Value>,
    extra: Map<String, Value>,
}

impl OpenAiDecoder {
    /// Adds the fragments of one `tool_calls` entry. A host that sends each whole call in its own
    /// chunk, all at index 0, would otherwise glue them together: a different id at a place already
    /// taken by one starts the next call.
    fn take_fragment(&mut self, fragment: &Value) {
        let mut index = fragment.get("index").and_then(Value::as_u64).unwrap_or(0);
        let id = fragment.get("id").and_then(Value::as_str).unwrap_or("");
        if !id.is_empty()
            && self
                .calls
                .get(&index)
                .is_some_and(|call| !call.id.is_empty() && call.id != id)
        {
            index = self.calls.keys().next_back().map_or(0, |last| last + 1);
        }
        let call = self.calls.entry(index).or_default();
        if !id.is_empty() {
            call.id = id.to_owned();
        }
        if let Some(extra) = fragment.get("extra_content").filter(|e| !e.is_null()) {
            call.extra = Some(extra.clone());
        }
        if let Some(name) = fragment.pointer("/function/name").and_then(Value::as_str) {
            call.name.push_str(name);
        }
        if let Some(arguments) = fragment
            .pointer("/function/arguments")
            .and_then(Value::as_str)
        {
            call.arguments.push_str(arguments);
        }
    }
}

impl OpenAiDecoder {
    /// Takes in a delta's `content`, a string or (Mistral's reasoning models) a list of chunks,
    /// and returns the words of the reply in it. The thinking chunks are kept to be sent back.
    fn take_content(&mut self, content: &Value) -> String {
        match content {
            Value::String(text) => text.clone(),
            Value::Array(chunks) => {
                let mut text = String::new();
                for chunk in chunks {
                    match chunk.get("type").and_then(Value::as_str) {
                        Some("thinking") => take_thinking(&mut self.thinking, chunk),
                        _ => text.push_str(chunk.get("text").and_then(Value::as_str).unwrap_or("")),
                    }
                }
                text
            }
            _ => String::new(),
        }
    }
}

/// Adds a streamed piece of a thinking chunk to the chunk it continues.
fn take_thinking(thinking: &mut Vec<Value>, chunk: &Value) {
    let Some(last) = thinking.last_mut() else {
        thinking.push(chunk.clone());
        return;
    };
    let Some(object) = chunk.as_object() else {
        return;
    };
    for (name, value) in object {
        match value.as_array() {
            Some(pieces) if name == THINKING => {
                let Some(parts) = last[THINKING].as_array_mut() else {
                    last[THINKING] = value.clone();
                    continue;
                };
                for piece in pieces {
                    let text = piece.get("text").and_then(Value::as_str);
                    match (parts.last_mut(), text) {
                        (Some(part), Some(text)) if part["type"] == piece["type"] => {
                            append(part, "text", text);
                        }
                        _ => parts.push(piece.clone()),
                    }
                }
            }
            _ if !value.is_null() => last[name.as_str()] = value.clone(),
            _ => {}
        }
    }
}

/// Appends `more` to the string at `object[name]`.
fn append(object: &mut Value, name: &str, more: &str) {
    let mut whole = object
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    whole.push_str(more);
    object[name] = Value::String(whole);
}

/// Adds one streamed entry of OpenRouter's `reasoning_details`. An entry arrives in pieces that
/// share its type and index; sent back as pieces, it is not what the model wrote.
fn take_detail(details: &mut Vec<Value>, piece: &Value) {
    let same = |last: &Value| {
        piece.get("index").is_some()
            && last.get("type") == piece.get("type")
            && last.get("index") == piece.get("index")
    };
    let Some(last) = details.last_mut().filter(|last| same(last)) else {
        details.push(piece.clone());
        return;
    };
    let Some(object) = piece.as_object() else {
        return;
    };
    for (name, value) in object {
        match value.as_str() {
            Some(more) if matches!(name.as_str(), "text" | "summary" | "data") => {
                append(last, name, more);
            }
            _ if !value.is_null() => last[name.as_str()] = value.clone(),
            _ => {}
        }
    }
}

impl Decoder for OpenAiDecoder {
    fn feed(&mut self, event: &Event) -> Result<Step, LlmError> {
        let data = event.data.trim();
        if data == "[DONE]" {
            self.finish.get_or_insert(false);
            return Ok(Step::End);
        }
        let value: Value = serde_json::from_str(data)
            .map_err(|_| LlmError::Protocol("unreadable stream chunk".to_owned()))?;
        if let Some(message) = value.pointer("/error/message").and_then(Value::as_str) {
            return Err(LlmError::http(200, message));
        }
        // `choices` is empty on the trailing usage chunk some hosts send.
        let Some(choice) = value.pointer("/choices/0") else {
            return Ok(Step::Skip);
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            match reason {
                "content_filter" => return Err(LlmError::Refused(reason.to_owned())),
                // The reply was broken off on their side: what came of it is not a reply.
                "error" | "insufficient_system_resource" | "aborted" => {
                    let message = choice
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or(reason);
                    return Err(LlmError::http(200, message));
                }
                // Anything else a host calls a finished reply.
                _ => self.finish = Some(matches!(reason, "length" | "model_length")),
            }
        }
        if let Some(fragments) = choice
            .pointer("/delta/tool_calls")
            .and_then(Value::as_array)
        {
            for fragment in fragments {
                self.take_fragment(fragment);
            }
        }
        let Some(delta) = choice.get("delta") else {
            return Ok(Step::Skip);
        };
        if let Some(reasoning) = delta.get(REASONING_TEXT).and_then(Value::as_str) {
            self.reasoning.push_str(reasoning);
        }
        if let Some(details) = delta.get(REASONING_DETAILS).and_then(Value::as_array) {
            for piece in details {
                take_detail(&mut self.details, piece);
            }
        }
        let text = delta
            .get("content")
            .map_or_else(String::new, |content| self.take_content(content));
        Ok(if text.is_empty() {
            Step::Skip
        } else {
            Step::Text(text)
        })
    }

    fn finished(&self) -> Option<bool> {
        self.finish
    }

    fn take_calls(&mut self) -> Vec<ToolCall> {
        std::mem::take(&mut self.calls)
            .into_values()
            .enumerate()
            .map(|(position, call)| {
                // A host that sends no id still needs one to match the result to.
                let id = if call.id.is_empty() {
                    format!("call_{position}")
                } else {
                    call.id
                };
                if let Some(extra) = call.extra {
                    self.extra.insert(id.clone(), extra);
                }
                super::make_call(id, call.name, &call.arguments)
            })
            .collect()
    }

    fn take_data(&mut self) -> Option<Value> {
        let mut data = Map::new();
        if !self.reasoning.is_empty() {
            data.insert(
                REASONING_TEXT.to_owned(),
                std::mem::take(&mut self.reasoning).into(),
            );
        }
        if !self.details.is_empty() {
            data.insert(
                REASONING_DETAILS.to_owned(),
                std::mem::take(&mut self.details).into(),
            );
        }
        if !self.thinking.is_empty() {
            data.insert(
                THINKING.to_owned(),
                std::mem::take(&mut self.thinking).into(),
            );
        }
        if !self.extra.is_empty() {
            data.insert(
                TOOL_EXTRA.to_owned(),
                std::mem::take(&mut self.extra).into(),
            );
        }
        (!data.is_empty()).then_some(Value::Object(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::llm::{ChatMessage, ToolResult, ToolSpec};

    fn request() -> ChatRequest {
        ChatRequest {
            model: "m".to_owned(),
            system: "sys".to_owned(),
            messages: vec![ChatMessage::user("hi"), ChatMessage::assistant("yo")],
            max_tokens: 100,
            tools: Vec::new(),
        }
    }

    fn feed(decoder: &mut OpenAiDecoder, data: &str) -> Result<Step, LlmError> {
        decoder.feed(&Event {
            name: None,
            data: data.to_owned(),
        })
    }

    #[test]
    fn the_request_puts_the_system_prompt_first_and_streams() {
        let wire = build(
            ProviderKind::Compatible,
            "https://api.openai.com/v1/",
            Some("k"),
            &request(),
        );
        assert_eq!(wire.url, "https://api.openai.com/v1/chat/completions");
        assert!(
            wire.headers
                .contains(&("authorization".into(), "Bearer k".into()))
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["content"], "hi");
        assert_eq!(body["messages"][2]["role"], "assistant");
        assert_eq!(body["max_tokens"], 100);
        assert!(body.get("max_completion_tokens").is_none());
    }

    #[test]
    fn a_host_without_a_key_gets_no_authorization_header() {
        let wire = build(
            ProviderKind::Compatible,
            "http://localhost:11434/v1",
            None,
            &request(),
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        assert_eq!(body["max_tokens"], 100);
        assert!(wire.headers.iter().all(|(name, _)| name != "authorization"));
    }

    #[test]
    fn deltas_become_text_and_the_trailing_chunks_are_skipped() {
        let mut decoder = OpenAiDecoder::default();
        let chunk = r#"{"choices":[{"delta":{"content":"ab"},"finish_reason":null}]}"#;
        assert!(matches!(feed(&mut decoder, chunk), Ok(Step::Text(text)) if text == "ab"));
        let role = r#"{"choices":[{"delta":{"role":"assistant"}}]}"#;
        assert!(matches!(feed(&mut decoder, role), Ok(Step::Skip)));
        let usage = r#"{"choices":[],"usage":{"total_tokens":3}}"#;
        assert!(matches!(feed(&mut decoder, usage), Ok(Step::Skip)));
        assert_eq!(decoder.finished(), None);
    }

    #[test]
    fn finish_reason_length_means_truncated() {
        let mut decoder = OpenAiDecoder::default();
        feed(
            &mut decoder,
            r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#,
        )
        .unwrap();
        assert_eq!(decoder.finished(), Some(true));
        let mut decoder = OpenAiDecoder::default();
        feed(
            &mut decoder,
            r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
        )
        .unwrap();
        assert_eq!(decoder.finished(), Some(false));
    }

    #[test]
    fn done_ends_the_stream_even_without_a_finish_reason() {
        let mut decoder = OpenAiDecoder::default();
        assert!(matches!(feed(&mut decoder, "[DONE]"), Ok(Step::End)));
        assert_eq!(decoder.finished(), Some(false));
    }

    #[test]
    fn an_error_chunk_and_garbage_are_errors() {
        let mut decoder = OpenAiDecoder::default();
        let error = r#"{"error":{"message":"overloaded"}}"#;
        assert!(matches!(
            feed(&mut decoder, error),
            Err(LlmError::Http { message, .. }) if message == "overloaded"
        ));
        assert!(matches!(
            feed(&mut decoder, "<html>"),
            Err(LlmError::Protocol(_))
        ));
    }

    fn lookup_tool() -> ToolSpec {
        ToolSpec {
            name: "lookup".to_owned(),
            description: "Looks a name up.".to_owned(),
            schema: json!({"type": "object", "properties": {"name": {"type": "string"}}}),
        }
    }

    #[test]
    fn a_request_without_tools_has_no_tools_field() {
        let wire = build(
            ProviderKind::Compatible,
            "https://api.openai.com/v1",
            Some("k"),
            &request(),
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        assert!(body.get("tools").is_none());
    }

    #[test]
    fn tools_are_sent_as_functions() {
        let mut with_tools = request();
        with_tools.tools = vec![lookup_tool()];
        let wire = build(
            ProviderKind::Compatible,
            "https://api.openai.com/v1",
            Some("k"),
            &with_tools,
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["function"]["name"], "lookup");
        assert_eq!(
            body["tools"][0]["function"]["description"],
            "Looks a name up."
        );
        assert_eq!(
            body["tools"][0]["function"]["parameters"]["properties"]["name"]["type"],
            "string"
        );
    }

    #[test]
    fn calls_and_results_go_back_as_tool_messages() {
        let call = ToolCall {
            id: "call_1".to_owned(),
            name: "lookup".to_owned(),
            input: json!({"name": "x"}),
            malformed: None,
        };
        let mut with_history = request();
        with_history.messages = vec![
            ChatMessage::user("find x"),
            ChatMessage::assistant_calling("", vec![call]),
            ChatMessage::tool_results(vec![
                ToolResult {
                    id: "call_1".to_owned(),
                    content: "found".to_owned(),
                    is_error: false,
                    ..ToolResult::default()
                },
                ToolResult {
                    id: "call_2".to_owned(),
                    content: "no such name".to_owned(),
                    is_error: true,
                    ..ToolResult::default()
                },
            ]),
        ];
        let wire = build(
            ProviderKind::Compatible,
            "https://api.openai.com/v1",
            Some("k"),
            &with_history,
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        let messages = body["messages"].as_array().unwrap();
        // system, user, assistant, one tool message per result
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[2]["role"], "assistant");
        assert!(messages[2]["content"].is_null());
        assert_eq!(messages[2]["tool_calls"][0]["id"], "call_1");
        assert_eq!(messages[2]["tool_calls"][0]["function"]["name"], "lookup");
        // Arguments are a string of JSON in this format.
        assert_eq!(
            messages[2]["tool_calls"][0]["function"]["arguments"],
            r#"{"name":"x"}"#
        );
        assert_eq!(messages[3]["role"], "tool");
        assert_eq!(messages[3]["tool_call_id"], "call_1");
        assert_eq!(messages[3]["content"], "found");
        assert_eq!(messages[4]["content"], "Error: no such name");
    }

    #[test]
    fn a_picture_a_tool_returned_follows_the_tool_messages_as_a_user_message() {
        let mut with_picture = request();
        with_picture.messages = vec![
            ChatMessage::user("look"),
            ChatMessage::tool_results(vec![ToolResult {
                id: "call_1".to_owned(),
                content: "a chart".to_owned(),
                images: vec![crate::service::llm::ToolImage {
                    media_type: "image/png".to_owned(),
                    data: "QUJD".to_owned(),
                }],
                ..ToolResult::default()
            }]),
        ];
        let wire = build(
            ProviderKind::Compatible,
            "https://api.openai.com/v1",
            Some("k"),
            &with_picture,
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        let messages = body["messages"].as_array().unwrap();
        // system, user, the tool message, then the picture
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[2]["role"], "tool");
        assert_eq!(messages[2]["content"], "a chart");
        assert_eq!(messages[3]["role"], "user");
        assert_eq!(
            messages[3]["content"][1]["image_url"]["url"],
            "data:image/png;base64,QUJD"
        );
    }

    fn feed_all(decoder: &mut OpenAiDecoder, chunks: &[&str]) {
        for chunk in chunks {
            feed(decoder, chunk).unwrap();
        }
    }

    #[test]
    fn a_call_streamed_in_fragments_is_assembled() {
        let mut decoder = OpenAiDecoder::default();
        feed_all(
            &mut decoder,
            &[
                r#"{"choices":[{"delta":{"role":"assistant","content":null,"tool_calls":[{"index":0,"id":"call_a","type":"function","function":{"name":"lookup","arguments":""}}]}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"na"}}]}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"me\":\"x\"}"}}]}}]}"#,
                r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            ],
        );
        assert_eq!(decoder.finished(), Some(false));
        let calls = decoder.take_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_a");
        assert_eq!(calls[0].name, "lookup");
        assert_eq!(calls[0].input, json!({"name": "x"}));
        assert_eq!(calls[0].malformed, None);
    }

    #[test]
    fn two_calls_in_one_turn_keep_their_order() {
        let mut decoder = OpenAiDecoder::default();
        feed_all(
            &mut decoder,
            &[
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"first","arguments":"{}"}},{"index":1,"id":"b","function":{"name":"second","arguments":"{\"n\":1}"}}]}}]}"#,
                r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            ],
        );
        let calls = decoder.take_calls();
        assert_eq!(
            calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(calls[1].input, json!({"n": 1}));
    }

    #[test]
    fn a_host_that_sends_every_call_at_index_zero_does_not_merge_them() {
        let mut decoder = OpenAiDecoder::default();
        feed_all(
            &mut decoder,
            &[
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"first","arguments":"{}"}}]}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"b","function":{"name":"second","arguments":"{}"}}]}}]}"#,
            ],
        );
        let calls = decoder.take_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].id.as_str(), calls[1].id.as_str()), ("a", "b"));
    }

    #[test]
    fn a_tool_with_no_arguments_is_an_empty_object_and_a_missing_id_is_made_up() {
        let mut decoder = OpenAiDecoder::default();
        feed_all(
            &mut decoder,
            &[
                r#"{"choices":[{"delta":{"tool_calls":[{"function":{"name":"compile","arguments":""}}]}}]}"#,
            ],
        );
        let calls = decoder.take_calls();
        assert_eq!(calls[0].input, json!({}));
        assert_eq!(calls[0].malformed, None);
        assert_eq!(calls[0].id, "call_0");
    }

    #[test]
    fn arguments_that_are_not_json_are_reported_not_fatal() {
        let mut decoder = OpenAiDecoder::default();
        feed_all(
            &mut decoder,
            &[
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"lookup","arguments":"{\"name\": "}}]}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"b","function":{"name":"lookup","arguments":"[1]"}}]}}]}"#,
            ],
        );
        let calls = decoder.take_calls();
        assert!(
            calls[0]
                .malformed
                .as_deref()
                .unwrap()
                .contains("not valid JSON")
        );
        assert!(
            calls[1]
                .malformed
                .as_deref()
                .unwrap()
                .contains("not a JSON object")
        );
        assert_eq!(calls[0].input, json!({}));
    }

    fn decoded(chunks: &[&str]) -> (String, Vec<ToolCall>, Option<Value>) {
        let mut decoder = OpenAiDecoder::default();
        let mut text = String::new();
        for chunk in chunks {
            if let Step::Text(piece) = feed(&mut decoder, chunk).unwrap() {
                text.push_str(&piece);
            }
        }
        let calls = decoder.take_calls();
        (text, calls, decoder.take_data())
    }

    /// The assistant message a turn with `data` is sent back as.
    fn sent_back(kind: ProviderKind, message: ChatMessage, data: Value) -> Value {
        let mut request = request();
        request.tools = vec![lookup_tool()];
        request.messages = vec![
            message.with_provider(Some(crate::service::llm::ProviderData {
                source: "s".to_owned(),
                this_turn_only: false,
                data,
            })),
        ];
        let wire = build(kind, "https://example.com/v1", Some("k"), &request);
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        body["messages"][1].clone()
    }

    #[test]
    fn geminis_thought_signature_goes_back_on_its_call() {
        let (_, calls, data) = decoded(&[
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"lookup","arguments":"{}"},"extra_content":{"google":{"thought_signature":"SIG"}}},{"index":1,"id":"b","function":{"name":"lookup","arguments":"{}"}}]}}]}"#,
        ]);
        let data = kept(ProviderKind::Gemini, &request(), data).unwrap();
        let sent = sent_back(
            ProviderKind::Gemini,
            ChatMessage::assistant_calling("", calls),
            data,
        );
        assert_eq!(
            sent["tool_calls"][0]["extra_content"]["google"]["thought_signature"],
            "SIG"
        );
        assert!(sent["tool_calls"][1].get("extra_content").is_none());
    }

    #[test]
    fn deepseeks_reasoning_is_gathered_and_replayed() {
        let (text, _, data) = decoded(&[
            r#"{"choices":[{"delta":{"reasoning_content":"Let me ","content":null}}]}"#,
            r#"{"choices":[{"delta":{"reasoning_content":"see."}}]}"#,
            r#"{"choices":[{"delta":{"content":"Yes."},"finish_reason":"stop"}]}"#,
        ]);
        assert_eq!(text, "Yes.");
        let data = kept(ProviderKind::DeepSeek, &request(), data).unwrap();
        assert_eq!(data, json!({"reasoning_content": "Let me see."}));
        let sent = sent_back(ProviderKind::DeepSeek, ChatMessage::assistant("Yes."), data);
        assert_eq!(sent["reasoning_content"], "Let me see.");
    }

    #[test]
    fn deepseek_does_not_think_over_a_history_it_cannot_replay() {
        let body_of = |request: &ChatRequest| -> Value {
            let wire = build(ProviderKind::DeepSeek, "https://example.com", None, request);
            serde_json::from_slice(&wire.body).unwrap()
        };
        let mut with_tools = request();
        with_tools.tools = vec![lookup_tool()];
        // "yo" came from somewhere else.
        assert_eq!(
            body_of(&with_tools)["thinking"],
            json!({"type": "disabled"})
        );
        assert_eq!(kept(ProviderKind::DeepSeek, &with_tools, None), None);
        // Without tools its reasoning is not asked for.
        assert!(body_of(&request()).get("thinking").is_none());
        // Its own turn without any reasoning is still marked as its own.
        with_tools.messages = vec![ChatMessage::user("hi")];
        assert!(body_of(&with_tools).get("thinking").is_none());
        assert_eq!(
            kept(ProviderKind::DeepSeek, &with_tools, None),
            Some(json!({"reasoning_content": ""}))
        );
    }

    #[test]
    fn mistrals_chunked_content_is_read_and_its_thinking_replayed() {
        let (text, _, data) = decoded(&[
            r#"{"choices":[{"delta":{"content":[{"type":"thinking","thinking":[{"type":"text","text":"Two "}]}]}}]}"#,
            r#"{"choices":[{"delta":{"content":[{"type":"thinking","thinking":[{"type":"text","text":"charts."}],"signature":"S"},{"type":"text","text":"There "}]}}]}"#,
            r#"{"choices":[{"delta":{"content":"are two."},"finish_reason":"stop"}]}"#,
        ]);
        assert_eq!(text, "There are two.");
        let data = kept(ProviderKind::Mistral, &request(), data).unwrap();
        let thinking = json!({"type": "thinking", "signature": "S",
            "thinking": [{"type": "text", "text": "Two charts."}]});
        let sent = sent_back(ProviderKind::Mistral, ChatMessage::assistant(text), data);
        assert_eq!(
            sent["content"],
            json!([thinking, {"type": "text", "text": "There are two."}])
        );
    }

    #[test]
    fn openrouters_reasoning_details_are_joined_and_replayed() {
        let (_, calls, data) = decoded(&[
            r#"{"choices":[{"delta":{"reasoning":"a","reasoning_details":[{"type":"reasoning.text","index":0,"text":"Hm, ","format":"f"}]}}]}"#,
            r#"{"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.text","index":0,"text":"yes."}]}}]}"#,
            r#"{"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.text","index":0,"signature":"SIG"},{"type":"reasoning.encrypted","index":1,"data":"E"}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"lookup","arguments":"{}"}}]}}]}"#,
        ]);
        let data = kept(ProviderKind::OpenRouter, &request(), data).unwrap();
        let sent = sent_back(
            ProviderKind::OpenRouter,
            ChatMessage::assistant_calling("", calls),
            data,
        );
        assert_eq!(
            sent["reasoning_details"],
            json!([
                {"type": "reasoning.text", "index": 0, "text": "Hm, yes.", "format": "f",
                 "signature": "SIG"},
                {"type": "reasoning.encrypted", "index": 1, "data": "E"},
            ])
        );
        assert!(sent["content"].is_null());
    }

    #[test]
    fn deepseek_behind_opencode_gets_reasoning_on_every_assistant_turn() {
        let sent = |kind, model: &str| -> Value {
            let request = ChatRequest {
                model: model.to_owned(),
                tools: vec![lookup_tool()],
                ..request()
            };
            let wire = build(kind, "https://example.com", None, &request);
            let body: Value = serde_json::from_slice(&wire.body).unwrap();
            body["messages"].clone()
        };
        // "yo" has no reasoning to give: a history that kept only words.
        let messages = sent(ProviderKind::OpenCode, "deepseek-v4.1-flash");
        assert_eq!(messages[2]["reasoning_content"], "");
        assert!(messages[1].get("reasoning_content").is_none(), "{messages}");
        for (kind, model) in [
            (ProviderKind::OpenCode, "glm-5.3"),
            (ProviderKind::Compatible, "deepseek-v4.1-flash"),
        ] {
            let messages = sent(kind, model);
            assert!(messages[2].get("reasoning_content").is_none(), "{messages}");
        }
    }

    #[test]
    fn minimax_behind_opencode_is_asked_to_keep_its_thinking_out_of_the_reply() {
        let split = |kind, model: &str| {
            let request = ChatRequest {
                model: model.to_owned(),
                ..request()
            };
            let wire = build(kind, "https://example.com", None, &request);
            let body: Value = serde_json::from_slice(&wire.body).unwrap();
            body.get("reasoning_split").cloned()
        };
        assert_eq!(
            split(ProviderKind::OpenCode, "minimax-m3"),
            Some(json!(true))
        );
        // Nothing else is sent a field it may not know.
        assert_eq!(split(ProviderKind::OpenCode, "glm-5.3"), None);
        assert_eq!(split(ProviderKind::Compatible, "minimax-m3"), None);
    }

    #[test]
    fn opencode_and_compatible_keep_all_four_provider_fields() {
        let data = json!({
            "reasoning_content": "r",
            "reasoning_details": [{"type": "reasoning.text", "index": 0, "text": "d"}],
            "thinking": [{"type": "thinking", "thinking": [{"type": "text", "text": "t"}]}],
            "tool_extra": {"google": {"thought_signature": "SIG"}},
            "unknown": "dropped",
        });
        let expected = json!({
            "reasoning_content": "r",
            "reasoning_details": [{"type": "reasoning.text", "index": 0, "text": "d"}],
            "thinking": [{"type": "thinking", "thinking": [{"type": "text", "text": "t"}]}],
            "tool_extra": {"google": {"thought_signature": "SIG"}},
        });
        for kind in [ProviderKind::OpenCode, ProviderKind::Compatible] {
            assert_eq!(
                kept(kind, &request(), Some(data.clone())),
                Some(expected.clone()),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn bf16_keeps_and_replays_reasoning_content() {
        let data = json!({
            "reasoning_content": "step by step",
            "reasoning_details": [{"type": "reasoning.text", "index": 0, "text": "ignored"}],
            "unknown": "dropped",
        });
        let kept_data = kept(ProviderKind::Bf16, &request(), Some(data)).unwrap();
        assert_eq!(kept_data, json!({"reasoning_content": "step by step"}));
        let sent = sent_back(
            ProviderKind::Bf16,
            ChatMessage::assistant("Done."),
            kept_data,
        );
        assert_eq!(sent["reasoning_content"], "step by step");
        // Without a reasoning field on an earlier assistant turn, nothing extra is injected.
        let mut with_tools = request();
        with_tools.model = "deepseek/deepseek-v4.1-flash-uncensored".to_owned();
        with_tools.tools = vec![lookup_tool()];
        let wire = build(
            ProviderKind::Bf16,
            "https://api.bf16.ai/v1",
            None,
            &with_tools,
        );
        let body: Value = serde_json::from_slice(&wire.body).unwrap();
        assert!(body.get("thinking").is_none());
        assert!(body.get("reasoning_split").is_none());
        assert!(body["messages"][2].get("reasoning_content").is_none());
    }

    #[test]
    fn a_provider_that_wants_nothing_back_gets_nothing_kept() {
        let (_, _, data) = decoded(&[r#"{"choices":[{"delta":{"reasoning_content":"x"}}]}"#]);
        for kind in [ProviderKind::Xai, ProviderKind::Groq] {
            assert_eq!(kept(kind, &request(), data.clone()), None, "{kind:?}");
        }
    }

    #[test]
    fn a_reply_that_was_broken_off_or_filtered_is_not_a_success() {
        let finish = |reason: &str| {
            let chunk = format!(
                r#"{{"choices":[{{"delta":{{"content":"ha"}},"finish_reason":"{reason}"}}]}}"#
            );
            let mut decoder = OpenAiDecoder::default();
            let step = feed(&mut decoder, &chunk).map(|_| ());
            (step, decoder.finished())
        };
        for reason in ["error", "insufficient_system_resource", "aborted"] {
            let (step, _) = finish(reason);
            assert!(
                matches!(&step, Err(LlmError::Http { message, .. }) if message == reason),
                "{reason}: {step:?}"
            );
        }
        assert_eq!(
            finish("content_filter").0,
            Err(LlmError::Refused("content_filter".to_owned()))
        );
        assert_eq!(finish("model_length").1, Some(true));
        for reason in ["stop", "tool_calls", "eos"] {
            assert_eq!(finish(reason).1, Some(false), "{reason}");
        }
    }
}
