//! The assistant built into the app calling the app's own tools.
//!
//! It calls exactly the tools an MCP client calls, through exactly the same checks: the handlers in
//! `mcp::tools`, the permission test and the activity log in `call_tool`, the confirmation step
//! and the round trip to the app thread. What differs is how it arrives. There is no socket and
//! no token: a session is a pipe inside this process, and the caller's identity is made here
//! ([`McpShared::open_in_app_session`]) and put on each request by [`InAppServer`], so nothing a
//! client sends can claim it. Over HTTP the identity is only ever read from the connection the
//! bearer check let in, and a request there cannot carry this one (`Caller` takes it only from the
//! [`InAppCaller`] extension, which no transport sets).
//!
//! What a session may do is [`McpSettings::in_app`](crate::model::mcp::McpSettings::in_app), not a
//! stored credential, and `Ask` sessions are held to the tools that only look.
//!
//! The pipe, its two rmcp endpoints and the calls in flight live on a thread of their own with a
//! current-thread runtime, like the MCP server's. The assistant's own thread asks it through
//! blocking calls ([`Session::tools`], [`Session::call`]) and never sees the runtime.

// Nothing outside the tests opens a session yet: the assistant that does is the next change.
#![cfg_attr(not(test), allow(dead_code))]

use crate::mcp::bridge::BridgeClient;
use crate::mcp::state::{ClientIdentity, McpShared};
use crate::mcp::tools::DegenViewMcp;
use crate::model::mcp::InAppMode;
use degenview_market_core::lock::lock;
use rmcp::RoleServer;
use rmcp::ServerHandler;
use rmcp::ServiceExt;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerConfig,
};
use rmcp::service::RequestContext;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// How long a blocking call waits between looks at its cancel flag.
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// How long a call waits for the user to answer a question before it gives up and tells the model.
/// A question lives 120 seconds (`confirm::PENDING_TTL`); this covers it and the answer's delay.
const APPROVAL_WAIT: Duration = Duration::from_secs(130);
/// How many questions one call may wait through: the user's yes is for what was described, and a
/// target that moved is asked about again, but not for ever.
const MAX_QUESTIONS: usize = 3;
/// The pipe's buffer. A tool's answer can be a picture, which is sent in one piece.
const PIPE_BYTES: usize = 1 << 20;

/// Who the request came from, as the pipe's server end puts it on each request. Only this module
/// makes one.
#[derive(Clone, Debug)]
pub(super) struct InAppCaller(pub(super) ClientIdentity);

/// A [`DegenViewMcp`] that answers one session of the built-in assistant.
#[derive(Clone)]
struct InAppServer {
    inner: DegenViewMcp,
    identity: ClientIdentity,
}

impl InAppServer {
    fn as_caller(&self, context: &mut RequestContext<RoleServer>) {
        context
            .extensions
            .insert(InAppCaller(self.identity.clone()));
    }
}

impl ServerHandler for InAppServer {
    fn get_info(&self) -> ServerConfig {
        self.inner.get_info()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        mut context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.as_caller(&mut context);
        self.inner.call_tool(request, context).await
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        mut context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        self.as_caller(&mut context);
        self.inner.list_tools(request, context).await
    }
}

/// A tool as the assistant sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    /// The JSON Schema of its arguments.
    pub input_schema: Value,
    /// Whether it only looks (the tool's own `read_only_hint`).
    pub read_only: bool,
    /// Whether this session may call it now. The list holds every tool; the call is what is
    /// authorized, fresh each time.
    pub granted: bool,
}

/// A picture a tool returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub mime_type: String,
    /// Base64, as the tool sent it.
    pub data: String,
}

/// What a tool call came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// What the tool said, as text (the structured result, when it has one).
    pub text: String,
    pub images: Vec<Image>,
    /// The tool answered with an error: its text says which, and the model should read it.
    pub is_error: bool,
    /// The question the user has to answer first (`CONFIRMATION_REQUIRED`), when that is what the
    /// tool said. [`Session::call`] waits for it and repeats the call, so a caller seldom sees it.
    pub waiting_on: Option<u64>,
}

/// How the app tells whether a question is still waiting for the user. The questions are the app's
/// ([`ConfirmationHost`](crate::host::mcp::confirmation::ConfirmationHost)); this is only the
/// window a session looks through, so it never needs the host itself.
pub trait Approvals: Send + Sync {
    /// Whether the user has not yet answered question `id` (and it has not expired).
    fn is_open(&self, id: u64) -> bool;

    /// Whether question `id` was answered, yes or no, rather than running out.
    fn answered(&self, id: u64) -> bool;

    /// Takes question `id` back: nobody is waiting for its answer any more.
    fn withdraw(&self, id: u64);
}

/// Why a session could not be used at all (a tool's own failure is an [`Outcome`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("{0}")]
    Unavailable(String),
    #[error("The request was cancelled")]
    Cancelled,
}

type Reply<T> = Sender<Result<T, SessionError>>;

enum Command {
    Tools(Reply<Vec<ToolInfo>>),
    Call {
        id: u64,
        name: String,
        arguments: Option<JsonObject>,
        reply: Reply<Outcome>,
    },
    Cancel(u64),
    Shutdown,
}

/// One open session of the built-in assistant. Dropping it closes the pipe and the session: its
/// identity stops having permissions at once, and what it had in flight is cancelled.
pub struct Session {
    identity: ClientIdentity,
    shared: Arc<McpShared>,
    approvals: Option<Arc<dyn Approvals>>,
    commands: UnboundedSender<Command>,
    next_call: Mutex<u64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// Opens a session in `mode`. Fails only if the thread or the pipe cannot be made.
    ///
    /// With `approvals`, a call that needs the user's yes waits for it (up to the question's life)
    /// and then repeats itself, which is what the user's answer is for; without, the model is told
    /// to ask the user and repeat the call, as any MCP client is.
    pub fn open(
        shared: Arc<McpShared>,
        bridge: BridgeClient,
        mode: InAppMode,
        approvals: Option<Arc<dyn Approvals>>,
    ) -> Result<Self, SessionError> {
        let identity = shared.open_in_app_session(mode);
        let (commands, inbox) = unbounded_channel();
        let (ready, started) = sync_channel::<Result<(), String>>(1);
        let server = InAppServer {
            inner: DegenViewMcp::new(bridge, shared.clone()),
            identity: identity.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("doji-tools".into())
            .spawn(move || run(server, inbox, ready))
            .map_err(|error| {
                shared.close_in_app_session(&identity.id);
                SessionError::Unavailable(error.to_string())
            })?;
        let opened = Self {
            identity: identity.clone(),
            shared: shared.clone(),
            approvals,
            commands,
            next_call: Mutex::new(0),
            thread: Some(thread),
        };
        match started.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(opened),
            Ok(Err(message)) => Err(SessionError::Unavailable(message)),
            Err(_) => Err(SessionError::Unavailable(
                "The tool session did not start".into(),
            )),
        }
    }

    pub fn id(&self) -> &str {
        &self.identity.id
    }

    /// Lets the session change things, or only look, from the next call on.
    pub fn set_mode(&self, mode: InAppMode) {
        self.shared.set_in_app_mode(&self.identity.id, mode);
    }

    /// Every tool, with whether this session may call it right now.
    pub fn tools(&self) -> Result<Vec<ToolInfo>, SessionError> {
        let (reply, answer) = channel();
        self.send(Command::Tools(reply))?;
        answer
            .recv()
            .map_err(|_| SessionError::Unavailable("The tool session ended".into()))?
    }

    /// Calls a tool and waits for its answer. Setting `cancel` ends the call: what was queued for
    /// the app is cancelled, and a question the user was asked is taken back.
    ///
    /// A call that needs the user's approval waits for the answer and repeats itself (see
    /// [`Session::open`]); it ends with the tool's own words if the user does not answer, says no,
    /// or the target keeps changing.
    pub fn call(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
        cancel: &AtomicBool,
    ) -> Result<Outcome, SessionError> {
        let mut outcome = self.call_once(name, arguments.clone(), cancel)?;
        for _ in 1..MAX_QUESTIONS {
            let (Some(question), Some(approvals)) = (outcome.waiting_on, &self.approvals) else {
                break;
            };
            let next = self
                .wait_for_answer(approvals.as_ref(), question, cancel)
                .and_then(|answered| {
                    answered
                        .then(|| self.call_once(name, arguments.clone(), cancel))
                        .transpose()
                });
            match next {
                Ok(Some(repeated)) => outcome = repeated,
                Ok(None) => break,
                Err(error) => {
                    approvals.withdraw(question);
                    return Err(error);
                }
            }
        }
        Ok(outcome)
    }

    /// Waits until the user has answered `question`. `false` if it ran out instead, so the caller
    /// does not ask all over again.
    fn wait_for_answer(
        &self,
        approvals: &dyn Approvals,
        question: u64,
        cancel: &AtomicBool,
    ) -> Result<bool, SessionError> {
        let until = std::time::Instant::now() + APPROVAL_WAIT;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(SessionError::Cancelled);
            }
            if !approvals.is_open(question) {
                return Ok(approvals.answered(question));
            }
            if std::time::Instant::now() > until {
                return Ok(false);
            }
            std::thread::sleep(CANCEL_POLL);
        }
    }

    fn call_once(
        &self,
        name: &str,
        arguments: Option<JsonObject>,
        cancel: &AtomicBool,
    ) -> Result<Outcome, SessionError> {
        let id = {
            let mut next = lock(&self.next_call);
            *next += 1;
            *next
        };
        let (reply, answer) = channel();
        self.send(Command::Call {
            id,
            name: name.to_owned(),
            arguments,
            reply,
        })?;
        loop {
            if cancel.load(Ordering::Acquire) {
                let _ = self.commands.send(Command::Cancel(id));
                return Err(SessionError::Cancelled);
            }
            match answer.recv_timeout(CANCEL_POLL) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(SessionError::Unavailable("The tool session ended".into()));
                }
            }
        }
    }

    fn send(&self, command: Command) -> Result<(), SessionError> {
        self.commands
            .send(command)
            .map_err(|_| SessionError::Unavailable("The tool session ended".into()))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // First, so nothing the pipe still carries is allowed any more.
        self.shared.close_in_app_session(&self.identity.id);
        let _ = self.commands.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    server: InAppServer,
    mut inbox: tokio::sync::mpsc::UnboundedReceiver<Command>,
    ready: SyncSender<Result<(), String>>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(error.to_string()));
            return;
        }
    };
    runtime.block_on(async move {
        let (server_end, client_end) = tokio::io::duplex(PIPE_BYTES);
        let serving = tokio::spawn(async move {
            if let Ok(running) = server.serve(server_end).await {
                let _ = running.waiting().await;
            }
        });
        let client = match ().serve(client_end).await {
            Ok(client) => client,
            Err(error) => {
                let _ = ready.send(Err(error.to_string()));
                serving.abort();
                return;
            }
        };
        let _ = ready.send(Ok(()));
        let peer = client.peer().clone();
        let mut calls: HashMap<u64, tokio::task::AbortHandle> = HashMap::new();
        while let Some(command) = inbox.recv().await {
            calls.retain(|_, call| !call.is_finished());
            match command {
                Command::Tools(reply) => {
                    let peer = peer.clone();
                    tokio::spawn(async move {
                        let tools = peer
                            .list_all_tools()
                            .await
                            .map(|tools| tools.into_iter().map(tool_info).collect())
                            .map_err(|error| SessionError::Unavailable(error.to_string()));
                        let _ = reply.send(tools);
                    });
                }
                Command::Call {
                    id,
                    name,
                    arguments,
                    reply,
                } => {
                    let peer = peer.clone();
                    let task = tokio::spawn(async move {
                        let mut params = CallToolRequestParams::new(name);
                        params.arguments = arguments;
                        let outcome = peer
                            .call_tool(params)
                            .await
                            .map(outcome_of)
                            .map_err(|error| SessionError::Unavailable(error.to_string()));
                        let _ = reply.send(outcome);
                    });
                    calls.insert(id, task.abort_handle());
                }
                // Dropping the request's future is what tells the server: rmcp sends
                // `notifications/cancelled` for a `call_tool` that is dropped.
                Command::Cancel(id) => {
                    if let Some(call) = calls.remove(&id) {
                        call.abort();
                    }
                }
                Command::Shutdown => break,
            }
        }
        for call in calls.into_values() {
            call.abort();
        }
        let _ = client.cancel().await;
        serving.abort();
    });
    runtime.shutdown_background();
}

fn tool_info(tool: rmcp::model::Tool) -> ToolInfo {
    let granted = tool
        .meta
        .as_ref()
        .and_then(|meta| meta.0.get("degenview"))
        .and_then(|degenview| degenview.get("granted"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    ToolInfo {
        name: tool.name.to_string(),
        description: tool
            .description
            .map(|text| text.to_string())
            .unwrap_or_default(),
        input_schema: Value::Object((*tool.input_schema).clone()),
        read_only: tool
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.read_only_hint)
            .unwrap_or(false),
        granted,
    }
}

fn outcome_of(result: CallToolResult) -> Outcome {
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for content in &result.content {
        match content {
            ContentBlock::Text(text) => texts.push(text.text.clone()),
            ContentBlock::Image(image) => images.push(Image {
                mime_type: image.mime_type.clone(),
                data: image.data.clone(),
            }),
            _ => {}
        }
    }
    let text = if texts.is_empty() {
        result
            .structured_content
            .as_ref()
            .map(Value::to_string)
            .unwrap_or_default()
    } else {
        texts.join("\n")
    };
    let waiting_on = result
        .structured_content
        .as_ref()
        .filter(|content| {
            content.get("error").and_then(Value::as_str) == Some("CONFIRMATION_REQUIRED")
        })
        .and_then(|content| content.get("confirmation_id"))
        .and_then(Value::as_str)
        .and_then(|id| id.parse().ok());
    Outcome {
        text,
        images,
        is_error: result.is_error.unwrap_or(false),
        waiting_on,
    }
}
