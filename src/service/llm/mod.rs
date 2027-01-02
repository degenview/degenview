//! Chat completion against the providers a user can bring an API key for: OpenAI, Anthropic, and
//! any host that speaks OpenAI's wire format (OpenRouter, Ollama, LM Studio, ...). The key is the
//! user's own, read from `keychain::ai_keys`; nothing here logs a request, and every error message
//! is scrubbed of the key before it leaves.
//!
//! Outside `src/mcp/` there is no async runtime, so a reply streams on a worker thread: the
//! caller hands `stream_chat` a callback that forwards each piece of text over a channel. The wire
//! formats are pure (`openai`, `anthropic`) and tested against recorded frames; `HttpProvider` is
//! the only part that touches the network.

pub mod anthropic;
pub mod models;
pub mod openai;
pub mod prefs;
pub mod report;
pub mod responses;
#[cfg(test)]
pub mod sample;
pub mod sse;

use crate::i18n::tr;
use crate::service::net::agent::FollowingAgent;
use crate::service::net::proxy::is_local;
pub use degenview_doji::chat::ProviderData;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sse::{Event, Flow};
use std::io::BufReader;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

// MARK: Types

/// The providers the assistant can talk to.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ProviderKind {
    #[default]
    OpenAi,
    Anthropic,
    /// Any host that copies OpenAI's chat completions API, at a base URL the user gives.
    Compatible,
    /// Hosted services that copy OpenAI's chat completions API, with their address and a suggested
    /// model built in: only the key is needed.
    DeepSeek,
    Gemini,
    Xai,
    Mistral,
    Groq,
    OpenRouter,
    OpenCode,
    AiApiNetwork,
}

impl ProviderKind {
    pub const ALL: [Self; 11] = [
        Self::OpenAi,
        Self::Anthropic,
        Self::Gemini,
        Self::DeepSeek,
        Self::Xai,
        Self::Mistral,
        Self::Groq,
        Self::OpenRouter,
        Self::OpenCode,
        Self::AiApiNetwork,
        Self::Compatible,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Compatible => tr!("OpenAI-compatible"),
            Self::DeepSeek => "DeepSeek",
            Self::Gemini => "Google Gemini",
            Self::Xai => "xAI Grok",
            Self::Mistral => "Mistral",
            Self::Groq => "Groq",
            Self::OpenRouter => "OpenRouter",
            Self::OpenCode => "OpenCode",
            Self::AiApiNetwork => "AI API (aiapi.network)",
        }
    }

    /// The Keychain account and the settings key for this provider.
    pub fn key(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Compatible => "compatible",
            Self::DeepSeek => "deepseek",
            Self::Gemini => "gemini",
            Self::Xai => "xai",
            Self::Mistral => "mistral",
            Self::Groq => "groq",
            Self::OpenRouter => "openrouter",
            Self::OpenCode => "opencode",
            Self::AiApiNetwork => "aiapi-network",
        }
    }

    /// Where a developer gives the key when nothing is saved in the app.
    pub fn env_var(self) -> &'static str {
        match self {
            Self::OpenAi => "DEGENVIEW_OPENAI_KEY",
            Self::Anthropic => "DEGENVIEW_ANTHROPIC_KEY",
            Self::Compatible => "DEGENVIEW_LLM_KEY",
            Self::DeepSeek => "DEGENVIEW_DEEPSEEK_KEY",
            Self::Gemini => "DEGENVIEW_GEMINI_KEY",
            Self::Xai => "DEGENVIEW_XAI_KEY",
            Self::Mistral => "DEGENVIEW_MISTRAL_KEY",
            Self::Groq => "DEGENVIEW_GROQ_KEY",
            Self::OpenRouter => "DEGENVIEW_OPENROUTER_KEY",
            Self::OpenCode => "DEGENVIEW_OPENCODE_KEY",
            Self::AiApiNetwork => "DEGENVIEW_AIAPI_NETWORK_KEY",
        }
    }

    /// Whether `env_var` holds a key. Read once per process: the app never changes its own
    /// environment, and the Settings page and the assistant ask every frame.
    pub fn env_key_present(self) -> bool {
        static PRESENT: std::sync::OnceLock<[bool; ProviderKind::ALL.len()]> =
            std::sync::OnceLock::new();
        let present = PRESENT.get_or_init(|| {
            Self::ALL.map(|kind| {
                std::env::var(kind.env_var()).is_ok_and(|value| !value.trim().is_empty())
            })
        });
        let index = Self::ALL
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or_default();
        present[index]
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Compatible => "",
            Self::DeepSeek => "https://api.deepseek.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            Self::Xai => "https://api.x.ai/v1",
            Self::Mistral => "https://api.mistral.ai/v1",
            Self::Groq => "https://api.groq.com/openai/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::OpenCode => "https://opencode.ai/inference/go/openai/v1",
            Self::AiApiNetwork => "https://api.aiapi.network/v1",
        }
    }

    /// A starting model name. Names change often, so the field stays editable.
    pub fn default_model(self) -> &'static str {
        match self {
            Self::OpenAi => "gpt-6.2-sol",
            Self::Anthropic => "claude-sonnet-5-5",
            Self::Compatible => "",
            Self::DeepSeek => "deepseek-flash",
            Self::Gemini => "gemini-3.8-flash",
            Self::Xai => "grok-4.7",
            Self::Mistral => "mistral-large-latest",
            Self::Groq => "openai/gpt-oss-120b",
            Self::OpenRouter => "openrouter/auto",
            Self::OpenCode => "deepseek-v4.1-flash",
            Self::AiApiNetwork => "glm-5.3-flash",
        }
    }

    /// A local server needs no key, so the compatible provider may go without one.
    pub fn needs_key(self) -> bool {
        self != Self::Compatible
    }

    /// Whether a model of this provider reads pictures sent with a tool result.
    pub fn reads_pictures(self) -> bool {
        matches!(
            self,
            Self::OpenAi | Self::Anthropic | Self::Gemini | Self::Xai
        )
    }

    /// Whether the provider takes what it sent with a turn (`ProviderData`, here `data`) only
    /// during the tool loop it was made in. Claude's signed thinking is bound to everything sent
    /// before it, which changes between questions (the mode's tools, dropped pictures); a router
    /// may hand a chat to Claude, and a server of the user's own may refuse old reasoning.
    /// OpenCode's gateway serves models of many makers: reasoning that is only text goes back for
    /// the whole chat, as DeepSeek's and Kimi's require, and anything that may be signed does not.
    fn replays_this_turn_only(self, data: &Value) -> bool {
        match self {
            Self::Anthropic | Self::OpenRouter | Self::AiApiNetwork | Self::Compatible => true,
            Self::OpenCode => !openai::is_plain_reasoning(data),
            _ => false,
        }
    }

    /// Where a person makes a key for this provider.
    pub fn key_page(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://platform.openai.com/api-keys"),
            Self::Anthropic => Some("https://console.anthropic.com/settings/keys"),
            Self::Compatible => None,
            Self::DeepSeek => Some("https://platform.deepseek.com/api_keys"),
            Self::Gemini => Some("https://aistudio.google.com/apikey"),
            Self::Xai => Some("https://console.x.ai"),
            Self::Mistral => Some("https://console.mistral.ai/api-keys"),
            Self::Groq => Some("https://console.groq.com/keys"),
            Self::OpenRouter => Some("https://openrouter.ai/keys"),
            Self::OpenCode => Some("https://opencode.ai/console"),
            Self::AiApiNetwork => Some("https://aiapi.network/keys"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    User,
    Assistant,
}

/// A function the model may call: its name, what it does, and the JSON Schema of its arguments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// A JSON Schema object describing the arguments.
    pub schema: Value,
}

/// A call the model made. The arguments are already parsed; one that was not valid JSON (or not an
/// object) leaves `input` empty and says why in `malformed`, so the caller can tell the model
/// instead of failing the whole request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
    pub malformed: Option<String>,
}

/// A picture a tool returned, as base64 (a chart snapshot).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolImage {
    pub media_type: String,
    pub data: String,
}

/// What a call came to, sent back so the model can go on.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ToolResult {
    /// The id of the call this answers.
    pub id: String,
    pub content: String,
    pub is_error: bool,
    /// Pictures the tool returned, which the model sees beside the text.
    pub images: Vec<ToolImage>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
    /// The calls an assistant message made (after its text).
    pub tool_calls: Vec<ToolCall>,
    /// The answers a user message carries to the calls before it (before its text).
    pub tool_results: Vec<ToolResult>,
    /// What the provider sent with an assistant turn beside its words and calls, to be sent back.
    pub provider: Option<ProviderData>,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_results: Vec::new(),
            provider: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            ..Self::user(content)
        }
    }

    /// The same message with what the provider sent beside it.
    pub fn with_provider(mut self, provider: Option<ProviderData>) -> Self {
        self.provider = provider;
        self
    }

    /// An assistant message that called tools, with whatever it said before calling them.
    pub fn assistant_calling(content: impl Into<String>, calls: Vec<ToolCall>) -> Self {
        Self {
            tool_calls: calls,
            ..Self::assistant(content)
        }
    }

    /// The answers to every call of the assistant message before it.
    pub fn tool_results(results: Vec<ToolResult>) -> Self {
        Self {
            tool_results: results,
            ..Self::user(String::new())
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub messages: Vec<ChatMessage>,
    pub max_tokens: u32,
    /// Empty: a plain chat, and the request is the one sent before tools existed.
    pub tools: Vec<ToolSpec>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Done {
    /// The reply stopped at the token limit, so a script in it may be cut off.
    pub truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum LlmError {
    #[error("Cancelled")]
    Cancelled,
    /// 401 / 403: the key is wrong, expired, or not allowed to use the model.
    #[error("The provider rejected the API key: {message}")]
    Auth {
        message: String,
        request_id: Option<String>,
    },
    #[error("Rate limited: {message}")]
    RateLimited {
        message: String,
        request_id: Option<String>,
    },
    /// A 200 carrying an error is shown as the provider worded it, without the status.
    #[error("{}", http_text(*status, message))]
    Http {
        status: u16,
        message: String,
        /// The provider's id for the request, from its response header.
        request_id: Option<String>,
    },
    #[error("Network error: {0}")]
    Network(String),
    /// The model or the provider's filter declined the request. What it had written is not a
    /// reply to build on, and the same request would be declined again. Holds the provider's
    /// reason, which may be empty.
    #[error("The request was declined: {0}")]
    Refused(String),
    /// The server answered, but not in the format expected.
    #[error("{0}")]
    Protocol(String),
    /// Nothing was sent: the settings are incomplete.
    #[error("{0}")]
    Config(String),
}

fn http_text(status: u16, message: &str) -> String {
    if status == 200 {
        message.to_owned()
    } else {
        format!("HTTP {status}: {message}")
    }
}

impl LlmError {
    pub fn auth(message: impl Into<String>) -> Self {
        Self::Auth {
            message: message.into(),
            request_id: None,
        }
    }

    pub fn rate_limited(message: impl Into<String>) -> Self {
        Self::RateLimited {
            message: message.into(),
            request_id: None,
        }
    }

    pub fn http(status: u16, message: impl Into<String>) -> Self {
        Self::Http {
            status,
            message: message.into(),
            request_id: None,
        }
    }

    /// The same error carrying the provider's id for the request.
    pub fn with_request_id(self, id: Option<String>) -> Self {
        match self {
            Self::Auth { message, .. } => Self::Auth {
                message,
                request_id: id,
            },
            Self::RateLimited { message, .. } => Self::RateLimited {
                message,
                request_id: id,
            },
            Self::Http {
                status, message, ..
            } => Self::Http {
                status,
                message,
                request_id: id,
            },
            other => other,
        }
    }
}

/// Why a turn ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// The model finished what it had to say.
    End,
    /// The model called tools and waits for their results.
    ToolUse,
    /// The reply hit the token limit, so text (and any call) may be cut off. A cut-off call is
    /// dropped, never returned.
    MaxTokens,
}

/// One whole reply: what the model said, and the calls it made.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnReply {
    pub text: String,
    pub calls: Vec<ToolCall>,
    pub stop: Stop,
}

/// A provider that streams a reply. `on_text` gets each piece as it arrives; `cancel` is checked
/// between pieces.
pub trait LlmProvider: Send + Sync {
    fn stream_chat(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Done, LlmError>;

    /// One turn of a conversation that may call tools. A provider with no tool support answers as
    /// `stream_chat` does and never calls one.
    fn stream_turn(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<TurnReply, LlmError> {
        let mut text = String::new();
        let done = self.stream_chat(request, cancel, &mut |piece| {
            text.push_str(piece);
            on_text(piece);
        })?;
        Ok(TurnReply {
            text,
            calls: Vec::new(),
            stop: if done.truncated {
                Stop::MaxTokens
            } else {
                Stop::End
            },
        })
    }

    /// [`LlmProvider::stream_turn`] with what the provider wants back with the turn. A provider
    /// with nothing of the kind leaves this as it is.
    fn stream_turn_keeping(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(TurnReply, Option<ProviderData>), LlmError> {
        Ok((self.stream_turn(request, cancel, on_text)?, None))
    }

    /// The model ids the key can use. Doubles as a cheap "does this key work" check, since it
    /// spends no tokens.
    fn list_models(&self) -> Result<Vec<String>, LlmError>;
}

// MARK: Wire formats

/// A request ready to send. Holds the key in a header, so it is deliberately not `Debug`.
pub struct WireRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Empty for a GET.
    pub body: Vec<u8>,
}

pub(crate) enum Step {
    Text(String),
    /// The provider's closing frame.
    End,
    Skip,
}

/// Turns a provider's stream frames into text and tool calls.
pub(crate) trait Decoder {
    fn feed(&mut self, event: &Event) -> Result<Step, LlmError>;
    /// `Some(truncated)` once the provider said the reply is complete.
    fn finished(&self) -> Option<bool>;
    /// The calls streamed so far, in the order the model made them. Taken once, at the end.
    fn take_calls(&mut self) -> Vec<ToolCall> {
        Vec::new()
    }
    /// What the provider wants back with this turn. Taken once, after the calls.
    fn take_data(&mut self) -> Option<Value> {
        None
    }
}

/// Arguments as the model streamed them, parsed. Nothing at all is an empty object (a tool with no
/// arguments arrives that way); text that is not a JSON object is reported, not guessed at.
pub(crate) fn parse_arguments(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err("The arguments were not a JSON object.".to_owned()),
        Err(error) => Err(format!("The arguments were not valid JSON: {error}.")),
    }
}

pub(crate) fn make_call(id: String, name: String, arguments: &str) -> ToolCall {
    match parse_arguments(arguments) {
        Ok(input) => ToolCall {
            id,
            name,
            input,
            malformed: None,
        },
        Err(reason) => ToolCall {
            id,
            name,
            input: Value::Object(serde_json::Map::new()),
            malformed: Some(reason),
        },
    }
}

/// Reads a stream to its end. Returns whether any text came and whether the reply was cut off.
fn drive<R: std::io::BufRead>(
    reader: R,
    decoder: &mut impl Decoder,
    cancel: &AtomicBool,
    on_text: &mut dyn FnMut(&str),
) -> Result<(bool, bool), LlmError> {
    let mut any_text = false;
    sse::read_events(reader, cancel, |event| match decoder.feed(&event)? {
        Step::Text(text) => {
            any_text = true;
            on_text(&text);
            Ok(Flow::Continue)
        }
        Step::End => Ok(Flow::Stop),
        Step::Skip => Ok(Flow::Continue),
    })?;
    let Some(truncated) = decoder.finished() else {
        return Err(LlmError::Protocol(
            "The reply ended before the model finished it.".to_owned(),
        ));
    };
    Ok((any_text, truncated))
}

/// Drives a decoder over a stream; shared by every provider. A reply made only of tool calls is
/// a reply too.
pub(crate) fn run_turn<R: std::io::BufRead>(
    reader: R,
    mut decoder: impl Decoder,
    cancel: &AtomicBool,
    on_text: &mut dyn FnMut(&str),
) -> Result<(TurnReply, Option<Value>), LlmError> {
    let mut text = String::new();
    let (_, truncated) = drive(reader, &mut decoder, cancel, &mut |piece| {
        text.push_str(piece);
        on_text(piece);
    })?;
    // A call cut off by the token limit has arguments that cannot be trusted.
    let calls = if truncated {
        Vec::new()
    } else {
        decoder.take_calls()
    };
    if text.is_empty() && calls.is_empty() {
        return Err(LlmError::Protocol("The model returned no text.".to_owned()));
    }
    let stop = if truncated {
        Stop::MaxTokens
    } else if calls.is_empty() {
        Stop::End
    } else {
        Stop::ToolUse
    };
    let data = decoder.take_data();
    Ok((TurnReply { text, calls, stop }, data))
}

// MARK: Base URL

/// A base URL the key may be sent to: HTTPS, or plain HTTP to this machine (a local model server).
/// Anything else would put the key on the network in the clear, or hand it to the wrong host.
/// Plain HTTP is taken only for a host that never goes through a proxy (`is_local`: this
/// computer and its local network), so the key is never sent unencrypted beyond that network.
pub fn validate_base_url(text: &str) -> Result<String, String> {
    let text = text.trim();
    let (scheme, rest) = text
        .split_once("://")
        .ok_or("Enter a full URL such as https://openrouter.ai/api/v1.")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace) {
        return Err("The URL needs a host and no user name.".to_owned());
    }
    // Judged by the host the request will connect to, so read with the HTTP client's own parser.
    let uri = text
        .parse::<ureq::http::Uri>()
        .map_err(|_| "Enter a full URL such as https://openrouter.ai/api/v1.")?;
    match scheme {
        "https" => {}
        "http" if uri.host().is_some_and(is_local) => {}
        "http" => return Err(crate::platform::ai_plain_http_refused().to_owned()),
        _ => return Err("The URL must start with https://.".to_owned()),
    }
    Ok(text.trim_end_matches('/').to_owned())
}

// MARK: HTTP provider

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A reasoning model can think a long while before the first byte.
const FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(180);
const BODY_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const MAX_STREAM_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ERROR_BYTES: u64 = 64 * 1024;

pub struct HttpProvider {
    kind: ProviderKind,
    base_url: String,
    api_key: Option<String>,
    /// The OpenCode Go gateway needs `x-opencode-session` on every request, the same one for a
    /// whole conversation: it routes and caches by it. Set by [`HttpProvider::in_conversation`];
    /// until then it is this instance's own.
    opencode_session: Option<String>,
    /// Follows the proxy setting; asked for the agent per request, on the request's worker.
    agent: FollowingAgent,
}

/// The OpenCode session id of a conversation. Hashed, so the header holds nothing of the app's own
/// ids and is always a legal value.
fn conversation_session(conversation: &str) -> String {
    use sha2::{Digest, Sha256};
    let hex: String = Sha256::digest(conversation.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("ses_degenview_{hex}")
}

/// A session id for requests of no conversation (the model list), in the same `ses_…` form.
fn opencode_session() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    format!(
        "ses_degenview_{stamp:x}_{:x}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

impl HttpProvider {
    /// `base_url` is ignored for OpenAI and Anthropic unless given (a proxy), and required for
    /// the compatible provider.
    pub fn new(
        kind: ProviderKind,
        base_url: &str,
        api_key: Option<String>,
    ) -> Result<Self, LlmError> {
        let base = if base_url.trim().is_empty() {
            kind.default_base_url()
        } else {
            base_url
        };
        if base.is_empty() {
            return Err(LlmError::Config(
                "Enter the base URL of the server in Settings ▸ AI.".to_owned(),
            ));
        }
        let base_url = validate_base_url(base).map_err(LlmError::Config)?;
        let api_key = api_key
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty());
        if kind.needs_key() && api_key.is_none() {
            return Err(LlmError::Config(format!(
                "Add your {} API key in Settings ▸ AI.",
                kind.title()
            )));
        }
        // No redirects: a redirect could carry the key to another host. The proxy is not looked up
        // here (a view builds this on the frame, and the system's proxy is read by a blocking
        // call): `send` asks the agent for it on the worker that makes the request.
        let agent = FollowingAgent::new(|config| {
            config
                .timeout_connect(Some(CONNECT_TIMEOUT))
                .timeout_recv_response(Some(FIRST_BYTE_TIMEOUT))
                .timeout_recv_body(Some(BODY_TIMEOUT))
                .max_redirects(0)
                .max_redirects_will_error(false)
                .http_status_as_error(false)
        });
        Ok(Self {
            kind,
            base_url,
            api_key,
            opencode_session: (kind == ProviderKind::OpenCode).then(opencode_session),
            agent,
        })
    }

    /// Names the conversation this provider's requests belong to, by an id that stays the same
    /// from one message to the next. Only OpenCode Go is told of it.
    pub fn in_conversation(mut self, id: &str) -> Self {
        if let Some(session) = &mut self.opencode_session {
            *session = conversation_session(id);
        }
        self
    }

    /// The headers OpenCode Go asks a client to send: its own user agent and the session id.
    fn add_opencode_headers(&self, headers: &mut Vec<(String, String)>) {
        if let Some(session) = &self.opencode_session {
            headers.push((
                "user-agent".to_owned(),
                format!("DegenView/{}", env!("CARGO_PKG_VERSION")),
            ));
            headers.push(("x-opencode-session".to_owned(), session.clone()));
        }
    }

    /// Who a turn's provider data came from, and so the only one it goes back to.
    fn source(&self, model: &str) -> String {
        format!("{} {} {model}", self.kind.key(), self.base_url)
    }

    /// The request with the provider data of other sources taken out.
    fn own(&self, request: &ChatRequest) -> ChatRequest {
        let source = self.source(&request.model);
        let mut request = request.clone();
        for message in &mut request.messages {
            message.provider.take_if(|data| data.source != source);
        }
        request
    }

    /// `request` is what [`HttpProvider::own`] made.
    fn chat_request(&self, request: &ChatRequest) -> WireRequest {
        let key = self.api_key.as_deref();
        let mut wire = match self.kind {
            // OpenAI's reasoning models take function tools only on the Responses API.
            ProviderKind::OpenAi => responses::build(&self.base_url, key, request),
            ProviderKind::Anthropic => {
                anthropic::build(&self.base_url, key.unwrap_or_default(), request)
            }
            _ => openai::build(self.kind, &self.base_url, key, request),
        };
        self.add_opencode_headers(&mut wire.headers);
        wire
    }

    fn models_request(&self) -> WireRequest {
        let key = self.api_key.as_deref();
        let mut wire = match self.kind {
            ProviderKind::Anthropic => {
                anthropic::models_request(&self.base_url, key.unwrap_or_default())
            }
            _ => openai::models_request(&self.base_url, key),
        };
        self.add_opencode_headers(&mut wire.headers);
        wire
    }

    /// Sends the request; a non-2xx answer becomes the error, a 2xx one the open body.
    fn send(&self, wire: &WireRequest) -> Result<ureq::Body, LlmError> {
        let agent = self.agent.get_for(&wire.url);
        let response = if wire.body.is_empty() {
            let mut builder = agent.get(&wire.url);
            for (name, value) in &wire.headers {
                builder = builder.header(name, value);
            }
            builder.call()
        } else {
            let mut builder = agent.post(&wire.url);
            for (name, value) in &wire.headers {
                builder = builder.header(name, value);
            }
            builder.send(&wire.body[..])
        }
        .map_err(|error| LlmError::Network(self.scrub(&error.to_string())))?;
        let status = response.status().as_u16();
        let request_id = request_id(response.headers());
        let (_, mut body) = response.into_parts();
        if (200..300).contains(&status) {
            return Ok(body);
        }
        let text = body
            .with_config()
            .limit(MAX_ERROR_BYTES)
            .lossy_utf8(true)
            .read_to_string()
            .unwrap_or_default();
        Err(self.scrub_error(error_for_status(status, &text).with_request_id(request_id)))
    }

    fn scrub(&self, text: &str) -> String {
        match &self.api_key {
            Some(key) => text.replace(key.as_str(), "[key]"),
            None => text.to_owned(),
        }
    }

    fn scrub_error(&self, error: LlmError) -> LlmError {
        match error {
            LlmError::Auth {
                message,
                request_id,
            } => LlmError::Auth {
                message: self.scrub(&message),
                request_id,
            },
            LlmError::RateLimited {
                message,
                request_id,
            } => LlmError::RateLimited {
                message: self.scrub(&message),
                request_id,
            },
            LlmError::Http {
                status,
                message,
                request_id,
            } => LlmError::Http {
                status,
                message: self.scrub(&message),
                request_id,
            },
            LlmError::Network(m) => LlmError::Network(self.scrub(&m)),
            LlmError::Refused(m) => LlmError::Refused(self.scrub(&m)),
            LlmError::Protocol(m) => LlmError::Protocol(self.scrub(&m)),
            other => other,
        }
    }
}

impl LlmProvider for HttpProvider {
    fn stream_chat(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Done, LlmError> {
        let reply = self.stream_turn(request, cancel, on_text)?;
        Ok(Done {
            truncated: reply.stop == Stop::MaxTokens,
        })
    }

    fn stream_turn(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<TurnReply, LlmError> {
        Ok(self.stream_turn_keeping(request, cancel, on_text)?.0)
    }

    fn stream_turn_keeping(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(TurnReply, Option<ProviderData>), LlmError> {
        if request.model.trim().is_empty() {
            return Err(LlmError::Config(
                "Choose a model in Settings ▸ AI.".to_owned(),
            ));
        }
        let request = &self.own(request);
        let wire = self.chat_request(request);
        let mut body = self.send(&wire)?;
        let reader = BufReader::new(body.with_config().limit(MAX_STREAM_BYTES).reader());
        let result = match self.kind {
            ProviderKind::Anthropic => run_turn(
                reader,
                anthropic::AnthropicDecoder::default(),
                cancel,
                on_text,
            ),
            ProviderKind::OpenAi => run_turn(
                reader,
                responses::ResponsesDecoder::default(),
                cancel,
                on_text,
            ),
            _ => run_turn(reader, openai::OpenAiDecoder::default(), cancel, on_text),
        };
        let (reply, data) = result.map_err(|error| self.scrub_error(error))?;
        let data = match self.kind {
            ProviderKind::Anthropic | ProviderKind::OpenAi => data,
            kind => openai::kept(kind, request, data),
        };
        let data = data.map(|data| ProviderData {
            source: self.source(&request.model),
            this_turn_only: self.kind.replays_this_turn_only(&data),
            data,
        });
        Ok((reply, data))
    }

    fn list_models(&self) -> Result<Vec<String>, LlmError> {
        let wire = self.models_request();
        let mut body = self.send(&wire)?;
        let text = body
            .with_config()
            .limit(4 * 1024 * 1024)
            .lossy_utf8(true)
            .read_to_string()
            .map_err(|error| LlmError::Network(self.scrub(&error.to_string())))?;
        let ids = parse_models(&text)?;
        Ok(match self.kind {
            ProviderKind::OpenCode => chat_models(&text, ids, "chat"),
            ProviderKind::AiApiNetwork => chat_models(&text, ids, "text"),
            _ => ids,
        })
    }
}

/// `{"data": [{"id": "..."}]}` in both OpenAI's and Anthropic's lists.
pub(crate) fn parse_models(text: &str) -> Result<Vec<String>, LlmError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| LlmError::Protocol("The server's model list was not JSON.".to_owned()))?;
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| LlmError::Protocol("The server's model list had no data.".to_owned()))?;
    let mut ids: Vec<String> = data
        .iter()
        .filter_map(|model| model.get("id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    ids.sort();
    Ok(ids)
}

/// OpenCode's and AI API's lists also hold models which cannot chat (embeddings, images, ...): each
/// entry names its `type`, and `chat` is the one the provider gives its chat models. Not a rule of
/// the shared list format, where Anthropic's `type` is always `model`.
fn chat_models(text: &str, ids: Vec<String>, chat: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(text).unwrap_or_default();
    let other: std::collections::HashSet<&str> = value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|model| {
            model
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind != chat)
        })
        .filter_map(|model| model.get("id").and_then(Value::as_str))
        .collect();
    ids.into_iter()
        .filter(|id| !other.contains(id.as_str()))
        .collect()
}

/// Maps a failed HTTP answer to an error, using the provider's own message when the body has one
/// (`{"error": {"message": ...}}` in both formats).
pub(crate) fn error_for_status(status: u16, body: &str) -> LlmError {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| {
            let snippet: String = body.trim().chars().take(200).collect();
            if snippet.is_empty() {
                "no details".to_owned()
            } else {
                snippet
            }
        });
    match status {
        401 | 403 => LlmError::auth(message),
        429 => LlmError::rate_limited(message),
        _ => LlmError::http(status, message),
    }
}

/// The id a provider gives the request: OpenAI and most hosts that copy it send `x-request-id`,
/// Anthropic `request-id`. A header is outside input, so only a short run of the characters ids are
/// made of is kept.
fn request_id(headers: &ureq::http::HeaderMap) -> Option<String> {
    ["x-request-id", "request-id"].into_iter().find_map(|name| {
        let value = headers.get(name)?.to_str().ok()?.trim();
        let valid = !value.is_empty()
            && value.len() <= 128
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
        valid.then(|| value.to_owned())
    })
}

/// A scripted provider for tests: each call to `stream_chat` or `stream_turn` takes the next
/// canned reply.
#[cfg(test)]
pub mod mock {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// One scripted turn: the pieces of text it streams, then the calls it makes.
    #[derive(Clone, Debug, Default)]
    pub struct Scripted {
        pub pieces: Vec<String>,
        pub calls: Vec<ToolCall>,
        pub truncated: bool,
        pub data: Option<ProviderData>,
    }

    impl Scripted {
        pub fn say(text: &str) -> Self {
            Self {
                pieces: vec![text.to_owned()],
                ..Self::default()
            }
        }

        /// A turn that calls one tool, with `input` as its arguments.
        pub fn call(id: &str, name: &str, input: Value) -> Self {
            Self::default().then_call(id, name, input)
        }

        pub fn then_call(mut self, id: &str, name: &str, input: Value) -> Self {
            self.calls.push(ToolCall {
                id: id.to_owned(),
                name: name.to_owned(),
                input,
                malformed: None,
            });
            self
        }
    }

    pub struct MockProvider {
        replies: Mutex<VecDeque<Result<Scripted, LlmError>>>,
        /// Every request seen, for assertions about what was sent.
        pub requests: Mutex<Vec<ChatRequest>>,
        pub models: Result<Vec<String>, LlmError>,
    }

    impl MockProvider {
        pub fn replying(replies: Vec<Result<Vec<String>, LlmError>>) -> Self {
            Self::turns(
                replies
                    .into_iter()
                    .map(|reply| {
                        reply.map(|pieces| Scripted {
                            pieces,
                            ..Scripted::default()
                        })
                    })
                    .collect(),
            )
        }

        pub fn turns(turns: Vec<Result<Scripted, LlmError>>) -> Self {
            Self {
                replies: Mutex::new(turns.into()),
                requests: Mutex::new(Vec::new()),
                models: Ok(vec!["mock-1".to_owned()]),
            }
        }

        pub fn text(pieces: &[&str]) -> Result<Vec<String>, LlmError> {
            Ok(pieces.iter().map(|piece| (*piece).to_owned()).collect())
        }
    }

    impl LlmProvider for MockProvider {
        fn stream_chat(
            &self,
            request: &ChatRequest,
            cancel: &AtomicBool,
            on_text: &mut dyn FnMut(&str),
        ) -> Result<Done, LlmError> {
            let reply = self.stream_turn(request, cancel, on_text)?;
            Ok(Done {
                truncated: reply.stop == Stop::MaxTokens,
            })
        }

        fn stream_turn(
            &self,
            request: &ChatRequest,
            cancel: &AtomicBool,
            on_text: &mut dyn FnMut(&str),
        ) -> Result<TurnReply, LlmError> {
            Ok(self.stream_turn_keeping(request, cancel, on_text)?.0)
        }

        fn stream_turn_keeping(
            &self,
            request: &ChatRequest,
            cancel: &AtomicBool,
            on_text: &mut dyn FnMut(&str),
        ) -> Result<(TurnReply, Option<ProviderData>), LlmError> {
            self.requests.lock().unwrap().push(request.clone());
            let turn = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err(LlmError::Protocol("no scripted reply".to_owned())))?;
            let mut text = String::new();
            for piece in turn.pieces {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(LlmError::Cancelled);
                }
                on_text(&piece);
                text.push_str(&piece);
            }
            let stop = if turn.truncated {
                Stop::MaxTokens
            } else if turn.calls.is_empty() {
                Stop::End
            } else {
                Stop::ToolUse
            };
            let reply = TurnReply {
                text,
                calls: turn.calls,
                stop,
            };
            Ok((reply, turn.data))
        }

        fn list_models(&self) -> Result<Vec<String>, LlmError> {
            self.models.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn base_urls_must_be_https_or_on_the_local_network() {
        assert_eq!(
            validate_base_url(" https://openrouter.ai/api/v1/ ").as_deref(),
            Ok("https://openrouter.ai/api/v1")
        );
        assert!(validate_base_url("http://localhost:11434/v1").is_ok());
        assert!(validate_base_url("http://127.0.0.1:1234/v1").is_ok());
        assert!(validate_base_url("http://[::1]:8080").is_ok());
        for local in [
            "http://192.168.1.6:8080/v1",
            "http://10.0.0.5/v1",
            "http://172.16.0.2:1234/v1",
            "http://169.254.3.4/v1",
            "http://[fd12:3456::1]:8080/v1",
            "http://gpu.local:8000/v1",
        ] {
            assert!(validate_base_url(local).is_ok(), "{local}");
        }
        for public in [
            "http://example.com/v1",
            "http://8.8.8.8/v1",
            "http://172.32.0.1/v1",
            "http://192.168.example.com/v1",
            "http://10.0.0.1%.example.com/v1",
            "http://example.com\\.local/v1",
        ] {
            assert!(validate_base_url(public).is_err(), "{public}");
        }
        assert!(validate_base_url("ftp://example.com").is_err());
        assert!(validate_base_url("example.com/v1").is_err());
        assert!(validate_base_url("https://").is_err());
    }

    #[test]
    fn a_user_name_cannot_disguise_the_host() {
        assert!(validate_base_url("http://localhost@evil.example/v1").is_err());
        assert!(validate_base_url("https://user:pw@example.com").is_err());
        assert!(validate_base_url("http://localhost.evil.example/v1").is_err());
    }

    #[test]
    fn a_provider_needs_its_key_but_a_local_server_does_not() {
        let missing = HttpProvider::new(ProviderKind::OpenAi, "", None);
        assert!(matches!(missing, Err(LlmError::Config(_))));
        let blank = HttpProvider::new(ProviderKind::Anthropic, "", Some("  ".to_owned()));
        assert!(matches!(blank, Err(LlmError::Config(_))));
        assert!(HttpProvider::new(ProviderKind::OpenAi, "", Some("k".to_owned())).is_ok());
        assert!(
            HttpProvider::new(ProviderKind::Compatible, "http://localhost:11434/v1", None).is_ok()
        );
        let no_url = HttpProvider::new(ProviderKind::Compatible, "", None);
        assert!(matches!(no_url, Err(LlmError::Config(_))));
    }

    #[test]
    fn errors_use_the_providers_message_and_never_the_key() {
        let body = r#"{"error":{"message":"Incorrect API key provided: sk-secret"}}"#;
        let provider =
            HttpProvider::new(ProviderKind::OpenAi, "", Some("sk-secret".to_owned())).unwrap();
        let error = provider.scrub_error(error_for_status(401, body));
        assert_eq!(error, LlmError::auth("Incorrect API key provided: [key]"));
        assert!(!error.to_string().contains("sk-secret"));
    }

    #[test]
    fn statuses_map_to_error_kinds() {
        assert!(matches!(error_for_status(401, "{}"), LlmError::Auth { .. }));
        assert!(matches!(error_for_status(403, ""), LlmError::Auth { .. }));
        assert!(matches!(
            error_for_status(429, ""),
            LlmError::RateLimited { .. }
        ));
        assert_eq!(
            error_for_status(500, "<html>oops</html>"),
            LlmError::http(500, "<html>oops</html>")
        );
        assert_eq!(
            error_for_status(502, "  "),
            LlmError::http(502, "no details")
        );
    }

    #[test]
    fn model_lists_are_sorted_ids() {
        let ids = parse_models(r#"{"data":[{"id":"b"},{"id":"a"},{"nope":1}]}"#).unwrap();
        assert_eq!(ids, vec!["a", "b"]);
        assert!(parse_models("[]").is_err());
        assert!(parse_models("nope").is_err());
    }

    fn stream_openai(input: &str) -> (Result<TurnReply, LlmError>, String) {
        let cancel = AtomicBool::new(false);
        let mut text = String::new();
        let result = run_turn(
            input.as_bytes(),
            openai::OpenAiDecoder::default(),
            &cancel,
            &mut |piece| text.push_str(piece),
        );
        (result.map(|turn| turn.0), text)
    }

    #[test]
    fn a_whole_openai_stream_assembles_the_reply() {
        let (result, text) = stream_openai(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        );
        let reply = result.unwrap();
        assert_eq!((reply.text.as_str(), reply.stop), ("Hello", Stop::End));
        assert_eq!(text, "Hello");
    }

    #[test]
    fn a_stream_that_just_stops_is_an_error_not_a_reply() {
        let (result, text) =
            stream_openai("data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n");
        assert!(matches!(result, Err(LlmError::Protocol(_))));
        assert_eq!(text, "Hel");
    }

    #[test]
    fn a_whole_anthropic_stream_assembles_the_reply() {
        let input = "event: message_start\ndata: {\"type\":\"message_start\"}\n\n\
             event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n\
             event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n\n\
             event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let cancel = AtomicBool::new(false);
        let mut text = String::new();
        let result = run_turn(
            input.as_bytes(),
            anthropic::AnthropicDecoder::default(),
            &cancel,
            &mut |piece| text.push_str(piece),
        );
        assert_eq!(result.unwrap().0.stop, Stop::MaxTokens);
        assert_eq!(text, "Hi");
    }

    #[test]
    fn cancel_stops_a_stream_between_frames() {
        let cancel = AtomicBool::new(false);
        let mut pieces = 0;
        let input = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n\
                     data: {\"choices\":[{\"delta\":{\"content\":\"b\"}}]}\n\n";
        let result = run_turn(
            input.as_bytes(),
            openai::OpenAiDecoder::default(),
            &cancel,
            &mut |_| {
                pieces += 1;
                cancel.store(true, Ordering::Relaxed);
            },
        );
        assert_eq!(result, Err(LlmError::Cancelled));
        assert_eq!(pieces, 1);
    }

    fn turn_openai(input: &str) -> Result<TurnReply, LlmError> {
        run_turn(
            input.as_bytes(),
            openai::OpenAiDecoder::default(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .map(|turn| turn.0)
    }

    const ONLY_A_CALL: &str = "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"compile\",\"arguments\":\"\"}}]}}]}\n\n\
         data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n\
         data: [DONE]\n\n";

    #[test]
    fn a_turn_that_is_only_a_tool_call_is_a_reply() {
        let reply = turn_openai(ONLY_A_CALL).unwrap();
        assert_eq!(reply.text, "");
        assert_eq!(reply.stop, Stop::ToolUse);
        assert_eq!(reply.calls.len(), 1);
        assert_eq!(reply.calls[0].name, "compile");
    }

    #[test]
    fn a_turn_with_text_and_a_call_has_both() {
        let reply = turn_openai(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Checking.\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"compile\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .unwrap();
        assert_eq!(reply.text, "Checking.");
        assert_eq!(reply.stop, Stop::ToolUse);
        assert_eq!(reply.calls.len(), 1);
    }

    #[test]
    fn a_plain_reply_has_no_calls_and_stops_at_its_end() {
        let reply = turn_openai(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .unwrap();
        assert_eq!((reply.text.as_str(), reply.stop), ("Hi", Stop::End));
        assert!(reply.calls.is_empty());
    }

    #[test]
    fn a_call_cut_off_by_the_token_limit_is_dropped() {
        let reply = turn_openai(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Let me\",\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"edit\",\"arguments\":\"{\\\"old\\\": \\\"a\"}}]},\"finish_reason\":\"length\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .unwrap();
        assert_eq!(reply.stop, Stop::MaxTokens);
        assert!(reply.calls.is_empty());
    }

    #[test]
    fn a_turn_with_neither_text_nor_calls_is_an_error() {
        assert!(matches!(
            turn_openai("data: [DONE]\n\n"),
            Err(LlmError::Protocol(_))
        ));
    }

    #[test]
    fn a_whole_anthropic_tool_turn_assembles() {
        let input = "event: message_start\ndata: {\"type\":\"message_start\"}\n\n\
             event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"compile\",\"input\":{}}}\n\n\
             event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\"}}\n\n\
             event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
             event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n\
             event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
        let reply = run_turn(
            input.as_bytes(),
            anthropic::AnthropicDecoder::default(),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap()
        .0;
        assert_eq!(reply.stop, Stop::ToolUse);
        assert_eq!(reply.calls[0].id, "t1");
        assert_eq!(reply.calls[0].input, serde_json::json!({}));
    }

    #[test]
    fn a_real_request_sends_the_tools_and_returns_the_call() {
        let (base, server) = serve_once("200 OK", "text/event-stream", ONLY_A_CALL);
        let provider = HttpProvider::new(ProviderKind::Compatible, &base, None).unwrap();
        let mut request = hello_request();
        request.tools = vec![ToolSpec {
            name: "compile".to_owned(),
            description: "Compiles the script.".to_owned(),
            schema: serde_json::json!({"type": "object", "properties": {}}),
        }];
        let reply = provider
            .stream_turn(&request, &AtomicBool::new(false), &mut |_| {})
            .unwrap();
        assert_eq!(reply.stop, Stop::ToolUse);
        assert_eq!(reply.calls[0].name, "compile");
        let sent = server.join().unwrap();
        assert!(sent.contains("\"tools\":[{"));
        assert!(sent.contains("\"name\":\"compile\""));
    }

    #[test]
    fn a_provider_that_only_chats_answers_a_turn_with_text() {
        let provider = mock::MockProvider::replying(vec![mock::MockProvider::text(&["a", "b"])]);
        let reply = provider
            .stream_turn(&hello_request(), &AtomicBool::new(false), &mut |_| {})
            .unwrap();
        assert_eq!(reply.text, "ab");
        assert_eq!(reply.stop, Stop::End);
    }

    /// Serves one canned HTTP answer on a loopback port and returns the request it received.
    fn serve_once(
        status: &str,
        content_type: &str,
        body: &str,
    ) -> (String, std::thread::JoinHandle<String>) {
        serve_once_with(status, content_type, "", body)
    }

    /// `serve_once` with extra response header lines (each ending in `\r\n`).
    fn serve_once_with(
        status: &str,
        content_type: &str,
        headers: &str,
        body: &str,
    ) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!(
            "http://127.0.0.1:{}/v1",
            listener.local_addr().unwrap().port()
        );
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\n{headers}connection: close\r\n\r\n{body}"
        );
        let handle = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let read = socket.read(&mut chunk).unwrap();
                received.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&received).to_string();
                if let Some((head, rest)) = text.split_once("\r\n\r\n") {
                    let wanted = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if rest.len() >= wanted {
                        break;
                    }
                }
                if read == 0 {
                    break;
                }
            }
            socket.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&received).to_string()
        });
        (base, handle)
    }

    fn hello_request() -> ChatRequest {
        ChatRequest {
            model: "local-model".to_owned(),
            system: "sys".to_owned(),
            messages: vec![ChatMessage::user("hi")],
            max_tokens: 64,
            tools: Vec::new(),
        }
    }

    #[test]
    fn a_real_request_carries_the_key_and_streams_the_reply_back() {
        let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n\
                   data: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n\
                   data: [DONE]\n\n";
        let (base, server) = serve_once("200 OK", "text/event-stream", sse);
        let provider =
            HttpProvider::new(ProviderKind::Compatible, &base, Some("sk-local".to_owned()))
                .unwrap();
        let mut text = String::new();
        let done = provider
            .stream_chat(&hello_request(), &AtomicBool::new(false), &mut |piece| {
                text.push_str(piece)
            })
            .unwrap();
        assert_eq!(text, "Hello");
        assert!(!done.truncated);
        let sent = server.join().unwrap().to_ascii_lowercase();
        assert!(sent.starts_with("post /v1/chat/completions "));
        assert!(sent.contains("authorization: bearer sk-local"));
        assert!(sent.contains("\"stream\":true"));
        assert!(sent.contains("\"model\":\"local-model\""));
    }

    #[test]
    fn a_rejected_key_comes_back_as_an_auth_error_without_the_key() {
        let body = r#"{"error":{"message":"bad key sk-local"}}"#;
        let (base, server) = serve_once("401 Unauthorized", "application/json", body);
        let provider =
            HttpProvider::new(ProviderKind::Compatible, &base, Some("sk-local".to_owned()))
                .unwrap();
        let error = provider
            .stream_chat(&hello_request(), &AtomicBool::new(false), &mut |_| {})
            .unwrap_err();
        server.join().unwrap();
        assert_eq!(error, LlmError::auth("bad key [key]"));
    }

    #[test]
    fn a_failure_carries_the_request_id_from_the_response_header() {
        for (header, status, want) in [
            (
                "x-request-id: req_abc-123",
                "500 Internal Server Error",
                Some("req_abc-123"),
            ),
            (
                "request-id: req_anthropic_9",
                "429 Too Many Requests",
                Some("req_anthropic_9"),
            ),
            ("x-other: nothing", "500 Internal Server Error", None),
            // A header that is not an id is not kept.
            (
                "x-request-id: has spaces and <markup>",
                "500 Internal Server Error",
                None,
            ),
        ] {
            let body = r#"{"error":{"message":"whatever the provider says"}}"#;
            let (base, server) =
                serve_once_with(status, "application/json", &format!("{header}\r\n"), body);
            let provider = HttpProvider::new(ProviderKind::Compatible, &base, None).unwrap();
            let error = provider.list_models().unwrap_err();
            server.join().unwrap();
            let report = error.report();
            assert_eq!(report.request_id.as_deref(), want, "{header}");
            assert_eq!(report.detail, "whatever the provider says");
        }
    }

    #[test]
    fn listing_models_is_a_get_that_spends_nothing() {
        let (base, server) = serve_once(
            "200 OK",
            "application/json",
            r#"{"data":[{"id":"m2"},{"id":"m1"}]}"#,
        );
        let provider = HttpProvider::new(ProviderKind::Compatible, &base, None).unwrap();
        assert_eq!(provider.list_models().unwrap(), vec!["m1", "m2"]);
        let sent = server.join().unwrap().to_ascii_lowercase();
        assert!(sent.starts_with("get /v1/models "));
        assert!(!sent.contains("authorization"));
    }

    #[test]
    fn a_redirect_is_an_error_not_a_second_hop_with_the_key() {
        let (base, server) = serve_once("302 Found", "text/plain", "");
        let provider =
            HttpProvider::new(ProviderKind::Compatible, &base, Some("sk-local".to_owned()))
                .unwrap();
        let error = provider
            .stream_chat(&hello_request(), &AtomicBool::new(false), &mut |_| {})
            .unwrap_err();
        server.join().unwrap();
        assert!(matches!(error, LlmError::Http { status: 302, .. }));
    }

    #[test]
    fn provider_keys_are_unique() {
        let keys: std::collections::HashSet<_> =
            ProviderKind::ALL.iter().map(|kind| kind.key()).collect();
        assert_eq!(keys.len(), ProviderKind::ALL.len());
        // Each provider has its own variable, its own address (a safe one) and a suggested model,
        // except the compatible one, whose address and model the user gives.
        let vars: std::collections::HashSet<_> = ProviderKind::ALL
            .iter()
            .map(|kind| kind.env_var())
            .collect();
        assert_eq!(vars.len(), ProviderKind::ALL.len());
        for kind in ProviderKind::ALL {
            if kind == ProviderKind::Compatible {
                assert!(kind.default_base_url().is_empty() && kind.default_model().is_empty());
                continue;
            }
            assert!(
                validate_base_url(kind.default_base_url()).is_ok(),
                "{kind:?}"
            );
            assert!(kind.default_base_url().starts_with("https://"), "{kind:?}");
            assert!(!kind.default_model().is_empty(), "{kind:?}");
            assert!(
                kind.key_page()
                    .is_some_and(|url| url.starts_with("https://"))
            );
            assert!(
                HttpProvider::new(kind, "", Some("k".to_owned())).is_ok(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn the_suggested_models_are_ones_the_providers_still_serve() {
        let suggested = [
            (ProviderKind::OpenAi, "gpt-6.2-sol"),
            (ProviderKind::Anthropic, "claude-sonnet-5-5"),
            (ProviderKind::DeepSeek, "deepseek-flash"),
            (ProviderKind::Gemini, "gemini-3.8-flash"),
            (ProviderKind::Xai, "grok-4.7"),
            (ProviderKind::OpenCode, "deepseek-v4.1-flash"),
            (ProviderKind::AiApiNetwork, "glm-5.3-flash"),
        ];
        for (kind, model) in suggested {
            assert_eq!(kind.default_model(), model, "{kind:?}");
        }
    }

    #[test]
    fn anthropics_model_list_is_asked_for_in_one_page() {
        let provider =
            HttpProvider::new(ProviderKind::Anthropic, "", Some("k".to_owned())).unwrap();
        assert_eq!(
            provider.models_request().url,
            "https://api.anthropic.com/v1/models?limit=1000"
        );
    }

    #[test]
    fn opencode_uses_its_go_gateway_with_session_and_user_agent() {
        assert_eq!(ProviderKind::OpenCode.key(), "opencode");
        assert_eq!(ProviderKind::OpenCode.env_var(), "DEGENVIEW_OPENCODE_KEY");
        let provider =
            HttpProvider::new(ProviderKind::OpenCode, "", Some("oc-key".to_owned())).unwrap();
        fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
            headers
                .iter()
                .find(|(header, _)| header == name)
                .map(|(_, value)| value.as_str())
        }
        let wire = provider.chat_request(&hello_request());
        assert_eq!(
            wire.url,
            "https://opencode.ai/inference/go/openai/v1/chat/completions"
        );
        assert_eq!(
            header(&wire.headers, "authorization"),
            Some("Bearer oc-key")
        );
        let session = header(&wire.headers, "x-opencode-session").expect("session header");
        assert!(session.starts_with("ses_degenview_"), "{session}");
        let agent = header(&wire.headers, "user-agent").expect("user agent");
        assert!(agent.starts_with("DegenView/"), "{agent}");
        let models = provider.models_request();
        assert_eq!(
            models.url,
            "https://opencode.ai/inference/go/openai/v1/models"
        );
        assert_eq!(header(&models.headers, "x-opencode-session"), Some(session));
        assert_eq!(header(&models.headers, "user-agent"), Some(agent));
        // One provider instance keeps one session for all its requests; a new instance of no
        // named conversation gets a new one.
        assert_eq!(
            header(
                &provider.chat_request(&hello_request()).headers,
                "x-opencode-session"
            ),
            Some(session)
        );
        let another =
            HttpProvider::new(ProviderKind::OpenCode, "", Some("oc-key".to_owned())).unwrap();
        assert_ne!(
            header(
                &another.chat_request(&hello_request()).headers,
                "x-opencode-session"
            ),
            Some(session)
        );
        // Every message builds its own provider: the conversation's id is what they share.
        let of = |conversation: &str| {
            let provider = HttpProvider::new(ProviderKind::OpenCode, "", Some("oc-key".to_owned()))
                .unwrap()
                .in_conversation(conversation);
            let wire = provider.chat_request(&hello_request());
            header(&wire.headers, "x-opencode-session").map(str::to_owned)
        };
        assert_eq!(of("chat-1"), of("chat-1"));
        assert_ne!(of("chat-1"), of("chat-2"));
    }

    #[test]
    fn opencode_replays_plain_reasoning_for_the_whole_chat() {
        let this_turn = |data| ProviderKind::OpenCode.replays_this_turn_only(&data);
        assert!(!this_turn(serde_json::json!({"reasoning_content": "r"})));
        // What may be signed is bound to what preceded it.
        assert!(this_turn(serde_json::json!({
            "reasoning_content": "r",
            "reasoning_details": [{"type": "reasoning.encrypted", "data": "x"}],
        })));
    }

    #[test]
    fn opencodes_model_list_leaves_out_what_cannot_chat() {
        let list = r#"{"data":[{"id":"talk","type":"chat"},{"id":"embed","type":"embedding"},
            {"id":"judge","type":"decision"},{"id":"plain"}]}"#;
        let ids = parse_models(list).unwrap();
        assert_eq!(chat_models(list, ids, "chat"), vec!["plain", "talk"]);
    }

    #[test]
    fn ai_api_uses_its_own_address_and_key() {
        let provider =
            HttpProvider::new(ProviderKind::AiApiNetwork, "", Some("aa-key".to_owned())).unwrap();
        let chat = provider.chat_request(&hello_request());
        assert_eq!(chat.url, "https://api.aiapi.network/v1/chat/completions");
        let models = provider.models_request();
        assert_eq!(models.url, "https://api.aiapi.network/v1/models");
        for wire in [chat, models] {
            let authorization: Vec<&str> = wire
                .headers
                .iter()
                .filter(|(name, _)| name == "authorization")
                .map(|(_, value)| value.as_str())
                .collect();
            assert_eq!(authorization, ["Bearer aa-key"], "{}", wire.url);
        }
    }

    #[test]
    fn ai_apis_model_list_leaves_out_what_cannot_chat() {
        let list = r#"{"data":[{"id":"talk","type":"text"},{"id":"embed","type":"embedding"},
            {"id":"paint","type":"image"},{"id":"plain"},{"id":"untyped","type":null}]}"#;
        let ids = parse_models(list).unwrap();
        assert_eq!(
            chat_models(list, ids, "text"),
            vec!["plain", "talk", "untyped"]
        );
    }

    #[test]
    fn other_providers_get_no_opencode_headers() {
        for kind in ProviderKind::ALL {
            if kind == ProviderKind::OpenCode {
                continue;
            }
            let base = if kind == ProviderKind::Compatible {
                "http://localhost:11434/v1"
            } else {
                ""
            };
            let provider = HttpProvider::new(kind, base, Some("k".to_owned())).unwrap();
            for wire in [
                provider.chat_request(&hello_request()),
                provider.models_request(),
            ] {
                for name in ["x-opencode-session", "user-agent"] {
                    assert!(
                        !wire
                            .headers
                            .iter()
                            .any(|(header, _)| header.eq_ignore_ascii_case(name)),
                        "{kind:?} sent {name}"
                    );
                }
            }
        }
    }

    #[test]
    fn provider_data_goes_back_only_to_who_sent_it() {
        let provider = HttpProvider::new(ProviderKind::DeepSeek, "", Some("k".to_owned())).unwrap();
        let data = |source: String| {
            Some(ProviderData {
                source,
                this_turn_only: false,
                data: serde_json::json!({"reasoning_content": "thought"}),
            })
        };
        let mut request = hello_request();
        request.messages = vec![
            ChatMessage::assistant("a").with_provider(data(provider.source("local-model"))),
            ChatMessage::assistant("b").with_provider(data(provider.source("another-model"))),
        ];
        let sent = provider.own(&request);
        assert!(sent.messages[0].provider.is_some());
        assert_eq!(sent.messages[1].provider, None);
        let elsewhere = HttpProvider::new(ProviderKind::Gemini, "", Some("k".to_owned())).unwrap();
        assert!(
            elsewhere
                .own(&request)
                .messages
                .iter()
                .all(|m| m.provider.is_none())
        );
    }

    #[test]
    fn a_turn_comes_back_with_the_data_its_provider_wants_again() {
        let sse = "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hm\",\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n\
                   data: [DONE]\n\n";
        let (base, server) = serve_once("200 OK", "text/event-stream", sse);
        let provider = HttpProvider::new(ProviderKind::Compatible, &base, None).unwrap();
        let request = hello_request();
        let (reply, data) = provider
            .stream_turn_keeping(&request, &AtomicBool::new(false), &mut |_| {})
            .unwrap();
        server.join().unwrap();
        assert_eq!(reply.text, "Hi");
        let data = data.unwrap();
        assert_eq!(data.source, provider.source("local-model"));
        assert!(data.this_turn_only);
        assert_eq!(data.data, serde_json::json!({"reasoning_content": "hm"}));
    }
}
