//! Doji, the built-in assistant, as the app runs it: one chat at a time, app-wide, whichever tab or
//! window is in front. This owns the conversation, its saved history, the request on its own
//! thread and what the window shows; the window (`ui`) only draws it and reports clicks.
//!
//! A request runs `degenview_doji::agent::run` over two ports built here: the model (an API key the
//! user saved in Settings ▸ AI, through `service::doji`) and the tools (the in-process MCP session,
//! `mcp::doji_tools`). The thread gets a copy of the conversation and hands it back when it ends,
//! even when it was stopped, so no tool call is left without its answer.

mod view;

pub use view::{Item, Notice, StepState, ToolStep, View};

use crate::clock::now_ms;
use crate::model::doji::WindowPrefs;
use crate::service::doji::model::ApiModel;
use crate::service::keychain::ai_keys::{self, AiKeyStore};
use crate::service::llm::prefs::{AiMissing, AiPrefs};
use crate::service::llm::{HttpProvider, ProviderKind};
use crate::store::SharedStore;
use degenview_doji::agent::{self, Ended, Model, ModelError, Progress, ToolHost};
use degenview_doji::chat::{Conversation, Message, Mode};
use degenview_doji::history::History;
use degenview_doji::prompt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};

/// The tools of a chat, as the host needs them: the loop's `ToolHost`, and a way to change what
/// they may do.
pub trait AssistantTools: ToolHost + Send + Sync {
    fn set_mode(&self, mode: Mode);
}

impl AssistantTools for crate::mcp::doji_tools::DojiTools {
    fn set_mode(&self, mode: Mode) {
        crate::mcp::doji_tools::DojiTools::set_mode(self, mode);
    }
}

/// Opens the tools when the first request needs them (a session is a thread and a registered
/// identity, not worth having before then).
pub type OpenTools = Box<dyn Fn(Mode) -> Result<Arc<dyn AssistantTools>, String> + Send + Sync>;
/// Builds the model for a request from what is saved now (provider, model, key).
pub type OpenModel = Box<dyn Fn() -> Result<Box<dyn Model + Send>, Problem> + Send + Sync>;

/// What stops a request being made now, without reading a key (reading may prompt the Keychain).
pub type CheckSetup = Box<dyn Fn() -> Option<Problem> + Send + Sync>;

/// What stops a request being made, the first thing the user must fix.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Problem {
    /// The provider needs an API key and none is saved.
    Key(ProviderKind),
    /// The compatible provider has no server address.
    Server,
    /// No model is named.
    Model,
    /// Anything else, in our own words.
    Other(String),
}

/// The wake the request threads call when there is something new to show.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

enum Event {
    Progress(Progress),
    Done(Result<Ended, ModelError>, Conversation),
}

struct Run {
    events: Receiver<Event>,
    cancel: Arc<AtomicBool>,
    stopping: bool,
}

pub struct DojiHost {
    store: SharedStore,
    open_tools: OpenTools,
    open_model: OpenModel,
    check_setup: CheckSetup,
    wake: Wake,
    tools: Option<Arc<dyn AssistantTools>>,
    mode: Mode,
    disclosed: bool,
    window: WindowPrefs,
    /// What is typed in the box, kept while the window is closed or the tab changes.
    draft: String,
    /// The history list is shown instead of the chat.
    history_open: bool,
    history: History,
    chat_id: String,
    conversation: Conversation,
    view: View,
    run: Option<Run>,
}

/// Distinguishes chats made in the same millisecond.
static CHATS: AtomicU64 = AtomicU64::new(0);

fn new_chat_id() -> String {
    format!("{:x}-{}", now_ms(), CHATS.fetch_add(1, Ordering::Relaxed))
}

impl DojiHost {
    pub fn new(
        store: SharedStore,
        open_tools: OpenTools,
        open_model: OpenModel,
        check_setup: CheckSetup,
        wake: Wake,
    ) -> Self {
        let (prefs, window, history) = store
            .lock()
            .map(|store| {
                (
                    store.doji_prefs(),
                    store.doji_window(),
                    store.doji_history(),
                )
            })
            .unwrap_or_default();
        Self {
            store,
            open_tools,
            open_model,
            check_setup,
            wake,
            tools: None,
            mode: prefs.mode,
            disclosed: prefs.disclosed,
            window,
            draft: String::new(),
            history_open: false,
            history,
            chat_id: new_chat_id(),
            conversation: Conversation::default(),
            view: View::default(),
            run: None,
        }
    }

    /// The host the app runs: an API key from Settings ▸ AI for the model and the in-process MCP
    /// session for the tools.
    pub fn for_app(
        store: SharedStore,
        shared: Arc<crate::mcp::state::McpShared>,
        bridge: crate::mcp::bridge::BridgeClient,
        approvals: Arc<dyn crate::mcp::inapp::Approvals>,
        wake: Wake,
    ) -> Self {
        let model_store = store.clone();
        let check_store = store.clone();
        Self::new(
            store,
            Box::new(move |mode| {
                let mode = match mode {
                    Mode::Ask => crate::model::mcp::InAppMode::Ask,
                    Mode::Act => crate::model::mcp::InAppMode::Act,
                };
                let session = crate::mcp::inapp::Session::open(
                    shared.clone(),
                    bridge.clone(),
                    mode,
                    Some(approvals.clone()),
                )
                .map_err(|error| format!("{error:?}"))?;
                let tools: Arc<dyn AssistantTools> =
                    Arc::new(crate::mcp::doji_tools::DojiTools::new(
                        session,
                        match mode {
                            crate::model::mcp::InAppMode::Ask => Mode::Ask,
                            crate::model::mcp::InAppMode::Act => Mode::Act,
                        },
                    ));
                Ok(tools)
            }),
            Box::new(move || api_model(&model_store)),
            Box::new(move || api_problem(&check_store)),
            wake,
        )
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn disclosed(&self) -> bool {
        self.disclosed
    }

    pub fn window(&self) -> WindowPrefs {
        self.window
    }

    pub fn is_open(&self) -> bool {
        self.window.open
    }

    pub fn set_open(&mut self, open: bool) {
        if self.window.open != open {
            self.window.open = open;
            self.save_window();
        }
    }

    pub fn toggle(&mut self) {
        self.set_open(!self.window.open);
    }

    /// Where the window was left. Saved once, not on every frame of a drag: call it when the
    /// pointer is let go.
    pub fn set_placement(&mut self, window: WindowPrefs) {
        let window = WindowPrefs {
            open: self.window.open,
            ..window
        };
        if window != self.window {
            self.window = window;
            self.save_window();
        }
    }

    fn save_window(&self) {
        if let Ok(store) = self.store.lock() {
            let _ = store.set_doji_window(&self.window);
        }
    }

    pub fn draft(&mut self) -> &mut String {
        &mut self.draft
    }

    /// Sends what is typed in the box.
    pub fn send_draft(&mut self) {
        if self.run.is_some() {
            return;
        }
        let text = std::mem::take(&mut self.draft);
        if self.problem().is_some() || !self.disclosed {
            // Nothing goes out; the text stays for when the problem is fixed.
            self.draft = text;
            return;
        }
        self.send(&text);
    }

    pub fn history_open(&self) -> bool {
        self.history_open
    }

    pub fn set_history_open(&mut self, open: bool) {
        self.history_open = open;
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    pub fn chat_id(&self) -> &str {
        &self.chat_id
    }

    pub fn is_running(&self) -> bool {
        self.run.is_some()
    }

    /// A stop was asked for and the request has not ended yet.
    pub fn is_stopping(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.stopping)
    }

    /// Whether a request could be made now, and if not why not.
    pub fn problem(&self) -> Option<Problem> {
        (self.check_setup)()
    }

    /// Ask (look only) or Act (also change). Takes effect for the next tool the model is offered and
    /// calls, even in a request already running.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if let Some(tools) = &self.tools {
            tools.set_mode(mode);
        }
        self.save_prefs();
    }

    /// The user has read what a question to Doji sends and to whom.
    pub fn set_disclosed(&mut self) {
        self.disclosed = true;
        self.save_prefs();
    }

    fn save_prefs(&self) {
        if let Ok(store) = self.store.lock() {
            let _ = store.set_doji_prefs(&crate::model::doji::DojiPrefs {
                mode: self.mode,
                disclosed: self.disclosed,
            });
        }
    }

    /// Sends `text` as the next message of this chat. Does nothing while a request runs or when
    /// there is nothing to send.
    pub fn send(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || self.run.is_some() {
            return;
        }
        let model = match (self.open_model)() {
            Ok(model) => model,
            Err(problem) => {
                self.view
                    .items
                    .push(Item::Notice(Notice::Setup(problem.text())));
                return;
            }
        };
        if self.tools.is_none() {
            match (self.open_tools)(self.mode) {
                Ok(tools) => self.tools = Some(tools),
                Err(reason) => {
                    self.view.items.push(Item::Notice(Notice::Failed(reason)));
                    return;
                }
            }
        }
        let Some(tools) = self.tools.clone() else {
            return;
        };
        tools.set_mode(self.mode);
        // A chat that ended mid-call (a crash, a stopped run) is made whole before it goes on.
        let mut conversation = self.conversation.repaired();
        conversation.push(Message::user(text));
        self.view.items.push(Item::User(text.to_owned()));
        self.view.streaming.clear();
        self.conversation = conversation.clone();
        self.persist();

        let (sender, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let wake = self.wake.clone();
        let system = system_prompt(self.mode);
        let spawned = std::thread::Builder::new()
            .name("doji".to_owned())
            .spawn(move || {
                let progress = sender.clone();
                let ping = wake.clone();
                let result = agent::run(
                    &*model,
                    tools.as_ref(),
                    &system,
                    &mut conversation,
                    &flag,
                    &mut |piece| {
                        let _ = progress.send(Event::Progress(piece));
                        ping();
                    },
                );
                let _ = sender.send(Event::Done(result, conversation));
                wake();
            });
        if spawned.is_err() {
            self.view.items.push(Item::Notice(Notice::Failed(
                "Could not start the request.".to_owned(),
            )));
            return;
        }
        self.run = Some(Run {
            events,
            cancel,
            stopping: false,
        });
    }

    /// Asks the request to stop. It ends when the model or the tool in hand next yields; its
    /// transcript is kept.
    pub fn stop(&mut self) {
        if let Some(run) = &mut self.run {
            run.cancel.store(true, Ordering::Relaxed);
            run.stopping = true;
        }
    }

    /// Once a frame: takes in what the request has reported.
    pub fn poll(&mut self) {
        let Some(run) = &self.run else {
            return;
        };
        let mut finished = None;
        while let Ok(event) = run.events.try_recv() {
            match event {
                Event::Progress(progress) => self.view.apply(progress),
                Event::Done(result, conversation) => {
                    finished = Some((result, conversation));
                    break;
                }
            }
        }
        let Some((result, conversation)) = finished else {
            return;
        };
        self.run = None;
        self.conversation = conversation;
        match result {
            Ok(ended) => self.view.finish(&ended),
            Err(ModelError::Cancelled) => self.view.end_with(Notice::Stopped),
            Err(ModelError::Failed(message)) => self.view.end_with(Notice::Failed(message)),
        }
        self.persist();
    }

    /// A new, empty chat. The one before stays in the history.
    pub fn new_chat(&mut self) {
        if self.run.is_some() {
            return;
        }
        self.chat_id = new_chat_id();
        self.conversation = Conversation::default();
        self.view = View::default();
    }

    /// Opens a saved chat.
    pub fn open_chat(&mut self, id: &str) {
        if self.run.is_some() {
            return;
        }
        let Some(chat) = self.history.get(id) else {
            return;
        };
        self.conversation = chat.conversation.clone();
        self.view = View::of(&self.conversation);
        self.chat_id = chat.id.clone();
    }

    pub fn delete_chat(&mut self, id: &str) {
        if self.run.is_some() && id == self.chat_id {
            return;
        }
        self.history.remove(id);
        self.save_history();
        if id == self.chat_id {
            self.new_chat();
        }
    }

    pub fn clear_history(&mut self) {
        if self.run.is_some() {
            return;
        }
        self.history.clear();
        self.save_history();
        self.new_chat();
    }

    /// Keeps the chat as it is now, which survives a restart.
    fn persist(&mut self) {
        self.history
            .put(&self.chat_id, &self.conversation, now_ms());
        self.save_history();
    }

    fn save_history(&self) {
        if let Ok(store) = self.store.lock() {
            let _ = store.set_doji_history(&self.history);
        }
    }
}

impl Problem {
    /// The problem in plain English, for a notice the window shows as it is. The window words the
    /// kinds it knows in the user's language.
    pub fn text(&self) -> String {
        match self {
            Self::Key(kind) => format!("Add your {} API key in Settings ▸ AI.", kind.title()),
            Self::Server => "Enter your server's address in Settings ▸ AI.".to_owned(),
            Self::Model => "Choose a model in Settings ▸ AI.".to_owned(),
            Self::Other(text) => text.clone(),
        }
    }
}

/// The instructions of a request: Doji's prompt, then what changes day to day.
fn system_prompt(mode: Mode) -> String {
    let today = jiff::Timestamp::from_millisecond(now_ms())
        .map(|at| at.strftime("%Y-%m-%d").to_string())
        .unwrap_or_default();
    let mut text = prompt::system_prompt(mode);
    if !today.is_empty() {
        text.push_str(&format!("\n\nToday is {today} (UTC)."));
    }
    text
}

fn key_available(kind: ProviderKind) -> bool {
    AiKeyStore::shared().is_configured(kind) || kind.env_key_present()
}

fn api_prefs(store: &SharedStore) -> Result<AiPrefs, Problem> {
    store
        .lock()
        .map(|store| AiPrefs::load(&store))
        .map_err(|_| Problem::Other("The settings are unavailable.".to_owned()))
}

fn missing(prefs: &AiPrefs) -> Option<Problem> {
    prefs.problem(&key_available).map(|missing| match missing {
        AiMissing::Key => Problem::Key(prefs.provider),
        AiMissing::Server => Problem::Server,
        AiMissing::Model => Problem::Model,
    })
}

/// What is missing from Settings ▸ AI, read without touching the key.
fn api_problem(store: &SharedStore) -> Option<Problem> {
    match api_prefs(store) {
        Ok(prefs) => missing(&prefs),
        Err(problem) => Some(problem),
    }
}

/// The model the user chose in Settings ▸ AI, or what is missing.
fn api_model(store: &SharedStore) -> Result<Box<dyn Model + Send>, Problem> {
    let prefs = api_prefs(store)?;
    if let Some(problem) = missing(&prefs) {
        return Err(problem);
    }
    let kind = prefs.provider;
    let provider = HttpProvider::new(kind, prefs.base_url(kind), ai_keys::key(kind))
        .map_err(|error| Problem::Other(error.report().copy_text()))?;
    Ok(Box::new(ApiModel::new(
        Box::new(provider),
        prefs.model(kind),
        kind,
    )))
}

#[cfg(test)]
mod tests;
