//! Doji, the built-in assistant, as the app runs it: one chat at a time, app-wide, whichever tab or
//! window is in front. This owns the conversation, its saved history, the request on its own
//! thread and what the window shows; the window (`ui`) only draws it and reports clicks.
//!
//! A request runs `degenview_doji::agent::run` over two ports built here: the model (an API key the
//! user saved in Settings ▸ AI, through `service::doji`) and the tools (the in-process MCP session,
//! `mcp::doji_tools`). The thread gets a copy of the conversation and hands it back when it ends,
//! even when it was stopped, so no tool call is left without its answer.

mod claude;
mod view;

pub use claude::{Driver as ClaudeDriver, Link as ClaudeLink, StartRequest as ClaudeStart};
pub use view::{Item, Notice, StepState, ToolStep, View};

use crate::clock::now_ms;
use crate::model::doji::{Dock, Source, WindowPrefs};
use crate::service::doji::claude::Status as ClaudeStatus;
use crate::service::doji::model::ApiModel;
use crate::service::keychain::ai_keys::{self, AiKeyStore};
use crate::service::llm::prefs::{AiMissing, AiPrefs};
use crate::service::llm::{HttpProvider, ProviderKind};
use crate::store::SharedStore;
use crate::store::frame_cache::ChangeCached;
use degenview_doji::agent::{self, Ended, Limit, MAX_STEPS, Model, ModelError, Progress, ToolHost};
use degenview_doji::chat::{
    AttachError, Attachment, Conversation, Message, Mode, ToolCall, ToolResult,
};
use degenview_doji::history::History;
use degenview_doji::prompt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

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
pub type OpenModel = Box<dyn Fn(&str) -> Result<Box<dyn Model + Send>, Problem> + Send + Sync>;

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
    /// Claude Code has not been looked for yet.
    ClaudeChecking,
    /// This build cannot run Claude Code (a sandbox).
    ClaudeUnavailable,
    /// No Claude Code was found.
    ClaudeMissing,
    /// Claude Code is older than Doji needs.
    ClaudeOld,
    /// Claude Code is installed but not signed in.
    ClaudeSignedOut,
    ClaudeOtherRoute,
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
    claude_disclosed: bool,
    /// Settings ▸ AI's choices, which say who answers; read again only after a write.
    ai_prefs: ChangeCached<AiPrefs>,
    /// How to reach Claude Code; none where it cannot be used.
    claude: Option<Arc<ClaudeLink>>,
    /// The running Claude Code of this chat, between messages.
    process: Arc<Mutex<Option<claude::Running>>>,
    window: WindowPrefs,
    /// What is typed in the box, kept while the window is closed or the tab changes.
    draft: String,
    /// Files chosen for the next message, and why the last one chosen was refused.
    attachments: Vec<Attachment>,
    attach_error: Option<AttachError>,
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
            claude_disclosed: prefs.claude_disclosed,
            ai_prefs: ChangeCached::default(),
            claude: None,
            process: Arc::default(),
            window,
            draft: String::new(),
            attachments: Vec::new(),
            attach_error: None,
            history_open: false,
            history,
            chat_id: new_chat_id(),
            conversation: Conversation::default(),
            view: View::default(),
            run: None,
        }
    }

    /// Lets this host answer through Claude Code too.
    pub fn with_claude(mut self, link: ClaudeLink) -> Self {
        self.claude = Some(Arc::new(link));
        self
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
            Box::new(move |chat| api_model(&model_store, chat)),
            Box::new(move || api_problem(&check_store)),
            wake,
        )
        .with_claude(ClaudeLink::for_app())
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The user has read where this source sends what they type.
    pub fn disclosed(&self) -> bool {
        match self.source() {
            Source::Api => self.disclosed,
            Source::ClaudeCode => self.claude_disclosed,
        }
    }

    fn ai_prefs(&self) -> Arc<AiPrefs> {
        match self.store.lock() {
            Ok(store) => self
                .ai_prefs
                .get(store.change_stamp(), || AiPrefs::load(&store)),
            Err(_) => Arc::default(),
        }
    }

    /// Writes one change to Settings ▸ AI's choices, on top of what is saved now.
    fn change_ai_prefs(&self, change: impl FnOnce(&mut AiPrefs)) {
        if let Ok(store) = self.store.lock() {
            let mut prefs = AiPrefs::load(&store);
            change(&mut prefs);
            let _ = prefs.save(&store);
        }
    }

    pub fn source(&self) -> Source {
        if self.ai_prefs().claude_code && self.has_claude() {
            Source::ClaudeCode
        } else {
            Source::Api
        }
    }

    /// Who answers, in words for the header: "Claude Code · sonnet", or the provider and model
    /// of Settings ▸ AI.
    pub fn engine_label(&self) -> String {
        let prefs = self.ai_prefs();
        let (title, model) = if self.source() == Source::ClaudeCode {
            ("Claude Code", prefs.claude_model.clone())
        } else {
            (prefs.provider.title(), prefs.model(prefs.provider))
        };
        if model.is_empty() {
            title.to_owned()
        } else {
            format!("{title} \u{00B7} {model}")
        }
    }

    /// Whether Claude Code can be chosen at all in this build.
    pub fn has_claude(&self) -> bool {
        self.claude_status().is_some()
    }

    /// What is known of Claude Code, where it can be run at all.
    pub fn claude_status(&self) -> Option<ClaudeStatus> {
        let status = (self.claude.as_ref()?.status)();
        (status != ClaudeStatus::Unavailable).then_some(status)
    }

    /// Where answers come from. A chat that is going on keeps its history; the other source starts
    /// from what was said.
    pub fn set_source(&mut self, source: Source) {
        if self.run.is_some() {
            return;
        }
        self.change_ai_prefs(|prefs| prefs.claude_code = source == Source::ClaudeCode);
    }

    pub fn claude_model(&self) -> String {
        self.ai_prefs().claude_model.clone()
    }

    pub fn set_claude_model(&mut self, model: &str) {
        if self.run.is_some() {
            return;
        }
        self.change_ai_prefs(|prefs| model.clone_into(&mut prefs.claude_model));
    }

    /// Ends the Claude Code process of this chat, if there is one.
    fn drop_process(&self) {
        if let Ok(mut running) = self.process.lock() {
            *running = None;
        }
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

    /// The toolbar button and the shortcut: shows the assistant, hides it, or brings a ball back
    /// to a card.
    pub fn toggle(&mut self) {
        if self.window.open && self.window.dock == Dock::Floating && self.window.minimized {
            self.set_minimized(false);
        } else {
            self.set_open(!self.window.open);
        }
    }

    /// Whether the chat is on screen to ask its own questions: open, and not shrunk to a ball.
    pub fn shows_chat(&self) -> bool {
        self.window.open && !(self.window.dock == Dock::Floating && self.window.minimized)
    }

    /// Where the window was left. Saved once, not on every frame of a drag: call it when the
    /// pointer is let go.
    pub fn set_placement(&mut self, window: WindowPrefs) {
        // Only where the card floats and how big it is comes in: the rest is the host's.
        let window = WindowPrefs {
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
            ..self.window
        };
        if window != self.window {
            self.window = window;
            self.save_window();
        }
    }

    /// Where the assistant sits: floating over the app, in a sidebar or in a window of its own.
    pub fn dock(&self) -> Dock {
        self.window.dock
    }

    pub fn set_dock(&mut self, dock: Dock) {
        if self.window.dock != dock {
            self.window.dock = dock;
            self.save_window();
        }
    }

    /// The floating card is shrunk to a ball.
    pub fn minimized(&self) -> bool {
        self.window.minimized
    }

    pub fn set_minimized(&mut self, minimized: bool) {
        if self.window.minimized != minimized {
            self.window.minimized = minimized;
            self.save_window();
        }
    }

    /// Where the ball was left, as shares of the free room (see `WindowPrefs`).
    pub fn set_ball(&mut self, x: f32, y: f32) {
        if self.window.ball != Some([x, y]) {
            self.window.ball = Some([x, y]);
            self.save_window();
        }
    }

    pub fn set_sidebar_width(&mut self, width: f32) {
        if (self.window.sidebar_width - width).abs() > 0.5 {
            self.window.sidebar_width = width;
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

    /// The files that will go with the next message.
    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }

    /// Why the last file chosen was not attached, until something else is done.
    pub fn attach_error(&self) -> Option<&AttachError> {
        self.attach_error.as_ref()
    }

    /// Attaches the file at `path`, read as text. Only what the user chose is read, with its size
    /// checked before a byte is: a large or binary file is refused, never loaded.
    pub fn attach_path(&mut self, path: &std::path::Path) {
        if self.run.is_some() {
            return;
        }
        self.attach_error = None;
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let result = (|| {
            let length = std::fs::metadata(path)
                .ok()
                .filter(|meta| meta.is_file())
                .map(|meta| meta.len())
                .ok_or_else(|| AttachError::NotText(name.clone()))?;
            if length > degenview_doji::chat::MAX_FILE_BYTES as u64 {
                return Err(AttachError::TooLarge {
                    name: name.clone(),
                    bytes: usize::try_from(length).unwrap_or(usize::MAX),
                });
            }
            let bytes = std::fs::read(path).map_err(|_| AttachError::NotText(name.clone()))?;
            let file = Attachment::from_bytes(&name, &bytes)?;
            file.fits_with(&self.attachments)?;
            Ok(file)
        })();
        match result {
            Ok(file) => self.attachments.push(file),
            Err(error) => self.attach_error = Some(error),
        }
    }

    pub fn remove_attachment(&mut self, index: usize) {
        if index < self.attachments.len() {
            self.attachments.remove(index);
        }
        self.attach_error = None;
    }

    /// Sends what is typed in the box.
    pub fn send_draft(&mut self) {
        if self.run.is_some() {
            return;
        }
        let text = std::mem::take(&mut self.draft);
        if self.problem().is_some() || !self.disclosed() || text.trim().is_empty() {
            // Nothing goes out; the text stays for when the problem is fixed.
            self.draft = text;
            return;
        }
        let files = std::mem::take(&mut self.attachments);
        self.attach_error = None;
        if !self.send_with(&text, files.clone()) {
            // It did not go out (a refused Keychain, tools that would not start): nothing the
            // user typed or attached is thrown away.
            self.draft = text;
            self.attachments = files;
        }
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
        match (self.source(), &self.claude) {
            (Source::ClaudeCode, Some(link)) => claude_problem(&(link.status)()),
            _ => (self.check_setup)(),
        }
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
        match self.source() {
            Source::Api => self.disclosed = true,
            Source::ClaudeCode => self.claude_disclosed = true,
        }
        self.save_prefs();
    }

    fn save_prefs(&self) {
        if let Ok(store) = self.store.lock() {
            let _ = store.set_doji_prefs(&crate::model::doji::DojiPrefs {
                mode: self.mode,
                disclosed: self.disclosed,
                claude_disclosed: self.claude_disclosed,
            });
        }
    }

    /// Sends `text` with no files; what the tests do.
    #[cfg(test)]
    pub fn send(&mut self, text: &str) {
        self.send_with(text, Vec::new());
    }

    /// Sends `text` as the next message of this chat, with `files` attached. Does nothing while a
    /// request runs or when there is nothing to send.
    pub fn send_with(&mut self, text: &str, files: Vec<Attachment>) -> bool {
        let text = text.trim();
        if text.is_empty() || self.run.is_some() {
            return false;
        }
        let typed = text.to_owned();
        let claude = match (self.source(), &self.claude) {
            (Source::ClaudeCode, Some(link)) => match (link.status)() {
                ClaudeStatus::Ready { path, .. } => Some((link.clone(), path)),
                _ => {
                    if let Some(problem) = self.problem() {
                        self.view
                            .items
                            .push(Item::Notice(Notice::Setup(problem.text())));
                    }
                    return false;
                }
            },
            _ => None,
        };
        let model = if claude.is_none() {
            match (self.open_model)(&self.chat_id) {
                Ok(model) => Some(model),
                Err(problem) => {
                    self.view
                        .items
                        .push(Item::Notice(Notice::Setup(problem.text())));
                    return false;
                }
            }
        } else {
            None
        };
        // A process that would not hear this exchange is out of date from now on.
        if model.is_some() {
            self.drop_process();
        }
        if self.tools.is_none() {
            match (self.open_tools)(self.mode) {
                Ok(tools) => self.tools = Some(tools),
                Err(reason) => {
                    self.view.items.push(Item::Notice(Notice::Failed(reason)));
                    return false;
                }
            }
        }
        let Some(tools) = self.tools.clone() else {
            return false;
        };
        tools.set_mode(self.mode);
        // A chat that ended mid-call (a crash, a stopped run) is made whole before it goes on.
        let mut conversation = self.conversation.repaired();
        // What a Claude Code process started now is told of the chat so far.
        let earlier = claude::context(&conversation);
        let message = Message::user_with_files(text, files);
        if !message.files().is_empty() {
            self.view.items.push(Item::Attached(
                message
                    .files()
                    .into_iter()
                    .map(|file| (file.name.clone(), file.text.len()))
                    .collect(),
            ));
        }
        // What a Claude Code process is sent is the text with its files.
        let text = message.text_with_files();
        conversation.push(message);
        self.view.items.push(Item::User(typed));
        self.view.streaming.clear();
        self.conversation = conversation.clone();
        self.persist();

        let (sender, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let wake = self.wake.clone();
        let mode = self.mode;
        let system = system_prompt(mode);
        let process = self.process.clone();
        let claude_model = self.claude_model();
        let text = text.to_owned();
        let spawned = std::thread::Builder::new()
            .name("doji".to_owned())
            .spawn(move || {
                let progress = sender.clone();
                let ping = wake.clone();
                let mut emit = |piece| {
                    let _ = progress.send(Event::Progress(piece));
                    ping();
                };
                let result = match (model, claude) {
                    (Some(model), _) => agent::run(
                        &*model,
                        tools.as_ref(),
                        &system,
                        &mut conversation,
                        &flag,
                        &mut emit,
                    ),
                    (None, Some((link, path))) => {
                        let mut log = ClaudeLog::default();
                        let result = claude_turn(
                            &process,
                            &link,
                            ClaudeTurn {
                                path,
                                tools,
                                system,
                                mode,
                                model: claude_model,
                                earlier,
                                text,
                            },
                            &flag,
                            &mut |progress| {
                                // Claude Code runs its own loop: ours counts its steps here.
                                if log.take(&progress) > MAX_STEPS {
                                    flag.store(true, Ordering::Relaxed);
                                }
                                emit(progress);
                            },
                        );
                        log.finish(&mut conversation, result)
                    }
                    (None, None) => Err(ModelError::Failed("No model is set up.".to_owned())),
                };
                let _ = sender.send(Event::Done(result, conversation));
                wake();
            });
        if spawned.is_err() {
            self.view.items.push(Item::Notice(Notice::Failed(
                "Could not start the request.".to_owned(),
            )));
            return true;
        }
        self.run = Some(Run {
            events,
            cancel,
            stopping: false,
        });
        true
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
        self.drop_process();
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
        self.drop_process();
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

/// What keeps Claude Code from answering, if anything does.
pub fn claude_problem(status: &ClaudeStatus) -> Option<Problem> {
    match status {
        ClaudeStatus::Ready { .. } => None,
        ClaudeStatus::Checking => Some(Problem::ClaudeChecking),
        ClaudeStatus::Unavailable => Some(Problem::ClaudeUnavailable),
        ClaudeStatus::Missing => Some(Problem::ClaudeMissing),
        ClaudeStatus::TooOld(_) => Some(Problem::ClaudeOld),
        ClaudeStatus::SignedOut => Some(Problem::ClaudeSignedOut),
        ClaudeStatus::OtherRoute => Some(Problem::ClaudeOtherRoute),
    }
}

impl Problem {
    /// Whether Settings is where it is fixed.
    pub fn is_in_settings(&self) -> bool {
        matches!(self, Self::Key(_) | Self::Server | Self::Model)
    }

    /// The problem in plain English, for a notice the window shows as it is. The window words the
    /// kinds it knows in the user's language.
    pub fn text(&self) -> String {
        match self {
            Self::Key(kind) => format!("Add your {} API key in Settings ▸ AI.", kind.title()),
            Self::Server => "Enter your server's address in Settings ▸ AI.".to_owned(),
            Self::Model => "Choose a model in Settings ▸ AI.".to_owned(),
            Self::ClaudeChecking => "Looking for Claude Code…".to_owned(),
            Self::ClaudeUnavailable => "Claude Code cannot be used from this build.".to_owned(),
            Self::ClaudeMissing => "Claude Code was not found on this Mac.".to_owned(),
            Self::ClaudeOld => "Update Claude Code to use it here.".to_owned(),
            Self::ClaudeSignedOut => "Sign in to Claude Code: run `claude auth login`.".to_owned(),
            Self::ClaudeOtherRoute => {
                "Claude Code is not set to use your Claude subscription.".to_owned()
            }
            Self::Other(text) => text.clone(),
        }
    }
}

/// What a turn through Claude Code did. Its tool calls are kept in the chat like our own loop's,
/// so a reopened chat shows them and a later request knows what was already changed.
#[derive(Default)]
struct ClaudeLog {
    messages: Vec<Message>,
    said: String,
    calls: Vec<ToolCall>,
    results: Vec<ToolResult>,
    steps: usize,
}

impl ClaudeLog {
    /// Takes in one report and returns how many tools have been called.
    fn take(&mut self, progress: &Progress) -> usize {
        match progress {
            Progress::Said(text) => {
                self.flush();
                self.said.clone_from(text);
            }
            Progress::ToolStarted { id, name, .. } => {
                self.steps += 1;
                self.calls.push(ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    // The stream does not carry the arguments when a call starts.
                    input: serde_json::json!({}),
                });
            }
            Progress::ToolDone {
                id, ok, content, ..
            } => self.results.push(ToolResult {
                id: id.clone(),
                content: content.clone(),
                images: Vec::new(),
                is_error: !ok,
            }),
            Progress::Text(_) => {}
        }
        self.steps
    }

    fn flush(&mut self) {
        if !self.said.trim().is_empty() || !self.calls.is_empty() {
            self.messages
                .push(Message::assistant(&self.said, &self.calls));
        }
        if !self.results.is_empty() {
            self.messages
                .push(Message::tool_results(std::mem::take(&mut self.results)));
        }
        self.said.clear();
        self.calls.clear();
    }

    /// Puts the turn into the chat, however it ended.
    fn finish(
        mut self,
        conversation: &mut Conversation,
        result: Result<Ended, ModelError>,
    ) -> Result<Ended, ModelError> {
        self.flush();
        let over = self.steps > MAX_STEPS;
        for message in self.messages {
            conversation.push(message);
        }
        match result {
            Ok(ended) => {
                if !ended.text.trim().is_empty() {
                    conversation.push(Message::assistant(&ended.text, &[]));
                }
                Ok(ended)
            }
            // Stopped by the step check-in, not by the user.
            Err(ModelError::Cancelled) if over => Ok(Ended {
                text: String::new(),
                truncated: false,
                limit: Some(Limit::Steps),
            }),
            Err(error) => Err(error),
        }
    }
}

/// What one turn through Claude Code needs.
struct ClaudeTurn {
    path: std::path::PathBuf,
    tools: Arc<dyn AssistantTools>,
    system: String,
    mode: Mode,
    model: String,
    /// What a process started for this turn is told of the chat so far.
    earlier: String,
    text: String,
}

/// One message of a chat through Claude Code: on the process this chat already has, or on a new
/// one when there is none (or it was started for another mode or model). A turn that fails ends the
/// process, so the next message starts a clean one.
fn claude_turn(
    process: &Mutex<Option<claude::Running>>,
    link: &ClaudeLink,
    turn: ClaudeTurn,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(Progress),
) -> Result<Ended, ModelError> {
    let Ok(mut slot) = process.lock() else {
        return Err(ModelError::Failed("Claude Code is busy.".to_owned()));
    };
    if slot
        .as_ref()
        .is_some_and(|running| running.mode != turn.mode || running.model != turn.model)
    {
        *slot = None;
    }
    let mut message = turn.text;
    if slot.is_none() {
        let driver = (link.start)(ClaudeStart {
            path: turn.path,
            tools: turn.tools,
            system_prompt: turn.system,
            model: turn.model.clone(),
        })
        .map_err(ModelError::Failed)?;
        message = format!("{}{message}", turn.earlier);
        *slot = Some(claude::Running {
            driver,
            mode: turn.mode,
            model: turn.model,
        });
    }
    let Some(running) = slot.as_mut() else {
        return Err(ModelError::Failed("Claude Code did not start.".to_owned()));
    };
    let result = running.driver.turn(&message, cancel, emit);
    if result.is_err() {
        *slot = None;
    }
    result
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
fn api_model(store: &SharedStore, chat: &str) -> Result<Box<dyn Model + Send>, Problem> {
    let prefs = api_prefs(store)?;
    if let Some(problem) = missing(&prefs) {
        return Err(problem);
    }
    let kind = prefs.provider;
    let provider = HttpProvider::new(kind, prefs.base_url(kind), ai_keys::key(kind))
        .map_err(|error| Problem::Other(error.report().copy_text()))?
        .in_conversation(chat);
    Ok(Box::new(ApiModel::new(
        Box::new(provider),
        prefs.model(kind),
        kind,
    )))
}

#[cfg(test)]
mod tests;
