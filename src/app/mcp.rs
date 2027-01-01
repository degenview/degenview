use super::DegenViewApp;
use super::tabs::{TabContent, TabState};
use super::window::{doji_viewport_id, settings_viewport_id};
use crate::host::mcp;
use crate::host::mcp::alert::AlertAccess;
use crate::host::mcp::confirmation::{self, ConfirmationHost};
use crate::host::mcp::paper::OrderMemory;
use crate::host::mcp::snapshot::SnapshotJobs;
use crate::host::mcp::{McpHost, McpTabs};
use crate::i18n::tr;
use crate::mcp::bridge::{McpCommand, McpError, McpReply, Request};
use crate::mcp::state::McpShared;
use crate::model::mcp::Permission;
use crate::pine_studio::PineStudio;
use crate::service::alert::macos_notifications;
use crate::store::SharedStore;
use crate::workspace::ChartWorkspace;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The questions MCP clients' high-impact requests raise, waiting for the user. Cheap to clone;
/// the window callbacks each hold one to draw the open question.
#[derive(Clone)]
pub(super) struct McpQuestions(Arc<Mutex<ConfirmationHost>>);

impl McpQuestions {
    /// The question an MCP client's request raises, if one is open. Drawn by the focused window
    /// only, so one question shows however many windows are open; the answer goes to the host.
    pub(super) fn show(&self, ctx: &egui::Context, in_app_asked_elsewhere: bool) {
        let now = Instant::now();
        let mut pending = self.pending(now);
        // Doji's questions are asked in its own window while that is open.
        pending.retain(|view| !(in_app_asked_elsewhere && view.in_app));
        let answer = crate::ui::mcp::confirmation::show(ctx, &pending);
        let Some(answer) = answer else {
            return;
        };
        self.answer(answer);
    }

    /// Every open question, oldest first.
    fn pending(&self, now: Instant) -> Vec<crate::mcp::confirm::PendingView> {
        self.0
            .lock()
            .map(|host| host.pending(now))
            .unwrap_or_default()
    }

    /// The user's answer to a question.
    fn answer(&self, answer: crate::ui::mcp::confirmation::Answer) {
        let now = Instant::now();
        if let Ok(mut host) = self.0.lock() {
            match answer {
                crate::ui::mcp::confirmation::Answer::Allow(id) => host.approve(now, id),
                crate::ui::mcp::confirmation::Answer::Deny(id) => host.deny(now, id),
            }
        }
    }
}

/// What the window of the built-in assistant is made of: the assistant, what the window itself
/// remembers, and the questions its tools raise. Cheap to clone; every window's callback holds one.
#[derive(Clone)]
pub(super) struct DojiWindow {
    host: Arc<Mutex<crate::host::doji::DojiHost>>,
    state: Arc<Mutex<crate::ui::doji::State>>,
    questions: McpQuestions,
}

/// What drawing the assistant's window found.
#[derive(Default)]
pub(super) struct DojiShown {
    /// The window is open, so it asks its own questions.
    pub open: bool,
    /// The user asked to set up the AI provider.
    pub open_settings: bool,
}

/// The room under the tab bar and the toolbar that the window floats in.
const DOJI_TOP_INSET: f32 = 96.0;

impl DojiWindow {
    /// What Settings ▸ AI shows of the assistant's source.
    pub(super) fn engine(&self) -> Option<crate::ui::settings::ai::DojiEngine> {
        let host = self.host.lock().ok()?;
        Some(crate::ui::settings::ai::DojiEngine {
            status: host.claude_status()?,
            busy: host.is_running(),
        })
    }

    /// Takes up a place picked in Doji's menu, before an app window draws the card or the sidebar.
    pub(super) fn take_up_dock(&self) {
        if let (Ok(mut host), Ok(mut state)) = (self.host.lock(), self.state.lock()) {
            crate::ui::doji::take_up_dock(&mut host, &mut state);
        }
    }

    /// Draws the window if it is open, and passes the user's answer to a question on to the host.
    /// The floating card shows over a chart tab only.
    pub(super) fn show(&self, ctx: &egui::Context, chart_tab: bool) -> DojiShown {
        let (Ok(mut host), Ok(mut state)) = (self.host.lock(), self.state.lock()) else {
            return DojiShown::default();
        };
        if !chart_tab && host.dock() == crate::model::doji::Dock::Floating {
            return DojiShown::default();
        }
        let mut area = ctx.content_rect();
        area.min.y = (area.min.y + DOJI_TOP_INSET).min(area.max.y);
        let pending = self.questions.pending(Instant::now());
        let out = crate::ui::doji::show(ctx, &mut host, &mut state, area, &pending);
        let open = host.shows_chat();
        drop(host);
        self.finish(out, open)
    }

    /// Draws the sidebar, if the assistant sits there, in the panel the window made for it.
    pub(super) fn show_sidebar(&self, ui: &mut egui::Ui) -> DojiShown {
        let (Ok(mut host), Ok(mut state)) = (self.host.lock(), self.state.lock()) else {
            return DojiShown::default();
        };
        let pending = self.questions.pending(Instant::now());
        let out = crate::ui::doji::show_sidebar(ui, &mut host, &mut state, &pending);
        let open = host.shows_chat();
        drop(host);
        self.finish(out, open)
    }

    /// Draws the assistant's own window.
    pub(super) fn show_window(&self, ui: &mut egui::Ui) -> DojiShown {
        let (Ok(mut host), Ok(mut state)) = (self.host.lock(), self.state.lock()) else {
            return DojiShown::default();
        };
        let pending = self.questions.pending(Instant::now());
        let out = crate::ui::doji::show_window(ui, &mut host, &mut state, &pending);
        let open = host.shows_chat();
        drop(host);
        self.finish(out, open)
    }

    fn finish(&self, out: crate::ui::doji::Output, open: bool) -> DojiShown {
        if let Some(answer) = out.answer {
            self.questions.answer(answer);
        }
        DojiShown {
            open,
            open_settings: out.open_settings,
        }
    }

    /// Whether the assistant sits in a window of its own, and is open.
    pub(super) fn wants_window(&self) -> bool {
        self.host
            .lock()
            .is_ok_and(|host| host.is_open() && host.dock() == crate::model::doji::Dock::Window)
    }

    /// Closes the assistant (its window's close button).
    pub(super) fn close(&self) {
        if let Ok(mut host) = self.host.lock() {
            host.set_open(false);
        }
    }

    /// The assistant itself, for the toolbar's button.
    pub(super) fn host(&self) -> &Arc<Mutex<crate::host::doji::DojiHost>> {
        &self.host
    }

    /// The shortcut and View ▸ Doji, with `tab` in front. Where the floating card is not shown,
    /// Pine Studio's own Doji panel is what opens.
    pub(super) fn toggle(&self, tab: Option<&Mutex<TabContent>>) {
        let Ok(mut host) = self.host.lock() else {
            return;
        };
        if host.dock() == crate::model::doji::Dock::Floating
            && let Some(Ok(mut content)) = tab.map(Mutex::lock)
        {
            match &mut *content {
                TabContent::Chart(_) => {}
                TabContent::Pine(studio) => return studio.toggle_ai_panel(),
                TabContent::Portfolio(_) => return,
            }
        }
        host.toggle();
    }
}

/// The app's side of the MCP server: the server's host, the questions its clients raise, and what
/// the app remembers between requests (placed orders, pictures being made).
pub(super) struct McpState {
    /// The MCP server's lifecycle, credentials and request queue.
    host: Arc<Mutex<McpHost>>,
    questions: McpQuestions,
    /// Orders placed over MCP by `request_id`, so a retried call places nothing twice.
    orders: Mutex<OrderMemory>,
    /// Chart pictures being made for MCP clients.
    snapshots: Mutex<SnapshotJobs>,
    /// Doji, the built-in assistant: it reaches the tools through the same checks as the clients.
    doji: DojiWindow,
}

impl McpState {
    /// Loads the server's settings and credentials (starting it if it is on) and gives it the
    /// watchlists' quote feed to read from. `wake` asks for a frame when a request arrives.
    pub(super) fn load(
        store: SharedStore,
        wake: Arc<dyn Fn() + Send + Sync>,
        quotes: crate::mcp::state::QuoteAccess,
    ) -> Self {
        let host = McpHost::load(store.clone(), wake.clone());
        let questions = McpQuestions(Arc::new(Mutex::new(ConfirmationHost::new(host.shared()))));
        let doji = crate::host::doji::DojiHost::for_app(
            store,
            host.shared(),
            host.bridge(),
            Arc::new(confirmation::HostApprovals(questions.0.clone())),
            wake,
        );
        // The server reads quotes from the feed the watchlists already run, on its own threads.
        host.shared().attach_quotes(quotes);
        Self {
            host: Arc::new(Mutex::new(host)),
            orders: Mutex::new(OrderMemory::default()),
            snapshots: Mutex::new(SnapshotJobs::default()),
            doji: DojiWindow {
                host: Arc::new(Mutex::new(doji)),
                state: Arc::default(),
                questions: questions.clone(),
            },
            questions,
        }
    }

    /// The built-in assistant, for the window that shows it.
    pub(super) fn doji(&self) -> &DojiWindow {
        &self.doji
    }

    /// Takes in what a request of the assistant has reported since the last frame.
    fn poll_doji(&self) {
        if let Ok(mut doji) = self.doji.host.lock() {
            doji.poll();
        }
    }

    /// Gives the server the app's company data, which starts after it (there is none without a
    /// cache folder).
    pub(super) fn attach_fundamentals(
        &self,
        fundamentals: &crate::host::fundamentals::FundamentalsHost,
    ) {
        if let Ok(host) = self.host.lock() {
            host.shared().attach_fundamentals(fundamentals.clone());
        }
    }

    /// The server's host, for the Settings window's MCP page.
    pub(super) fn host(&self) -> &Arc<Mutex<McpHost>> {
        &self.host
    }

    pub(super) fn questions(&self) -> &McpQuestions {
        &self.questions
    }

    /// Stops the server and writes the activity log's last rows (they are otherwise written about
    /// once a second, so a quit would lose the final moments).
    pub(super) fn shutdown(&self) {
        if let Ok(mut host) = self.host.lock() {
            host.shutdown();
        }
    }

    /// Applies queued MCP Settings changes and takes up to `max` of the requests the server queued.
    /// Pictures an agent never collected are dropped on time, not at its next snapshot call.
    fn begin_frame(&self, max: usize) -> Option<(Vec<Request>, Arc<McpShared>)> {
        let taken = {
            let mut host = self.host.lock().ok()?;
            host.tick();
            (host.take_requests(max), host.shared())
        };
        if let Ok(mut snapshots) = self.snapshots.lock() {
            snapshots.expire();
        }
        Some(taken)
    }

    /// Questions nobody answered run out; returns the ones raised since the last frame.
    fn take_fresh_questions(&self) -> Vec<crate::mcp::confirm::PendingView> {
        match self.questions.0.lock() {
            Ok(mut confirmations) => {
                confirmations.tick(Instant::now());
                confirmations.take_fresh()
            }
            Err(_) => Vec::new(),
        }
    }

    /// Lets `command` run only once the user approved this exact request (see `mcp::confirm`);
    /// until then the caller is told the question to put to the user.
    fn gate(
        &self,
        client_id: &str,
        client_name: &str,
        remote_origin: bool,
        command: &McpCommand,
        describe: impl FnOnce() -> Result<crate::mcp::confirm::Summary, McpError>,
    ) -> Result<(), McpError> {
        confirmation::gate_command(
            &self.questions.0,
            Instant::now(),
            client_id,
            client_name,
            remote_origin,
            command,
            describe,
        )
    }
}

impl DegenViewApp {
    /// Applies queued MCP Settings changes and runs the tool requests the server queued. Every
    /// request is checked again just before it runs (see `mcp::bridge::Request::run`).
    pub(super) fn tick_mcp(&mut self, ctx: &egui::Context) {
        /// Requests run per frame; the rest wait for the next one.
        const REQUESTS_PER_FRAME: usize = 8;
        self.mcp.poll_doji();
        let Some((requests, shared)) = self.mcp.begin_frame(REQUESTS_PER_FRAME) else {
            return;
        };
        if requests.len() == REQUESTS_PER_FRAME {
            ctx.request_repaint();
        }
        for request in requests {
            let client_id = request.client_id.clone();
            request.run(&shared, |command, origin| {
                self.run_gated(ctx, &shared, &client_id, origin.remote, command)
            });
        }
        // Questions nobody answered run out, and a new one is announced where the user can see it.
        let fresh = self.mcp.take_fresh_questions();
        if !fresh.is_empty() {
            self.announce_questions(ctx, &fresh);
        }
    }

    /// Runs `command`, but a high-impact one only once the user has approved this exact request
    /// (see `mcp::confirm`). Until then the caller is told the question to put to the user.
    fn run_gated(
        &self,
        ctx: &egui::Context,
        shared: &McpShared,
        client_id: &str,
        remote_origin: bool,
        command: McpCommand,
    ) -> Result<McpReply, McpError> {
        // Before the question: a call that may not run is not put to the user.
        let own_data = shared.allows(client_id, Permission::DataSourcesRead);
        if !own_data {
            let own_alert = |id| {
                self.alerts.host().lock().is_ok_and(|host| {
                    mcp::alert::find_alert(&host, id).is_ok_and(|alert| {
                        let instrument = &alert.asset.instrument;
                        instrument.source.reads_own_data(&instrument.symbol)
                    })
                })
            };
            mcp::own_data::check(&command, &self.tabs, &self.mcp.snapshots, own_alert)?;
        }
        if crate::mcp::confirm::needs_approval(shared, client_id, remote_origin, &command) {
            let name = shared.client_name(client_id);
            self.mcp
                .gate(client_id, &name, remote_origin, &command, || {
                    self.confirmation_summary(shared, &command)
                })?;
        }
        let reply = self.run_mcp_command(ctx, shared, command)?;
        Ok(if own_data {
            reply
        } else {
            mcp::own_data::redact(reply)
        })
    }

    /// What `command` would do, in words, from what the app knows about its target: its domain
    /// describes it. A target that does not exist is refused with the error the command itself
    /// would give, unasked. A gated command with no description is refused rather than run unasked.
    fn confirmation_summary(
        &self,
        shared: &McpShared,
        command: &McpCommand,
    ) -> Result<crate::mcp::confirm::Summary, McpError> {
        match command {
            McpCommand::Chart(command) => mcp::chart::describe(command, &self.tabs),
            McpCommand::Alert(command) => mcp::alert::describe(command, &self.alert_access()),
            McpCommand::Pine(command) => {
                mcp::pine::describe(command, &self.tabs, &self.store, shared)
            }
            McpCommand::Paper(command) => mcp::paper::describe(command, &self.paper),
            McpCommand::Portfolio(command) => mcp::portfolio::describe(command),
            McpCommand::Watchlist(command) => mcp::watchlist::describe(command, &self.watchlist),
            McpCommand::Replay(command) => mcp::replay::describe(command),
            McpCommand::Snapshot(command) => mcp::snapshot::describe(command),
            McpCommand::Data(command) => mcp::data::describe(command, shared.data().as_ref()),
        }
    }

    /// A new question is up: wake every window so the focused one draws it, and tell the user
    /// outside the app too, if they have notifications on.
    fn announce_questions(&self, ctx: &egui::Context, fresh: &[crate::mcp::confirm::PendingView]) {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        ctx.request_repaint_of(settings_viewport_id());
        ctx.request_repaint_of(doji_viewport_id());
        self.tabs.repaint_windows(ctx);
        let enabled = self.alerts.host().lock().is_ok_and(|host| {
            crate::model::alert::notification::notifications_enabled(host.settings())
        });
        if !enabled {
            return;
        }
        for view in fresh {
            macos_notifications::notify_async(
                Arc::clone(&self.notifier),
                crate::model::alert::notification::NotificationContent {
                    title: tr!("“{client}” is asking permission", client = view.client_name),
                    body: view.summary.line(),
                    identifier: format!("mcp-confirmation-{}", view.id),
                    sound: false,
                    user_info: Vec::new(),
                },
                |_, _| {},
            );
        }
    }

    /// Hands `command` to its domain with the parts of the app it reaches.
    fn run_mcp_command(
        &self,
        ctx: &egui::Context,
        shared: &McpShared,
        command: McpCommand,
    ) -> Result<McpReply, McpError> {
        match command {
            McpCommand::Chart(command) => mcp::chart::run(command, &self.tabs, ctx),
            McpCommand::Alert(command) => mcp::alert::run(command, &self.alert_access(), ctx),
            McpCommand::Pine(command) => {
                mcp::pine::run(command, &self.tabs, &self.store, &self.pine_host, shared)
            }
            McpCommand::Paper(command) => mcp::paper::run(
                command,
                &self.paper,
                &self.mcp.orders,
                &self.quote_book,
                ctx,
            ),
            McpCommand::Data(command) => mcp::data::run(
                command,
                shared.data().as_ref(),
                |source, definition| {
                    crate::ingest::keep_series(&lock(&self.store), source, definition)
                },
                crate::clock::now_ms(),
            ),
            McpCommand::Portfolio(command) => mcp::portfolio::run(command, &self.portfolio),
            McpCommand::Watchlist(command) => mcp::watchlist::run(command, &self.watchlist, ctx),
            McpCommand::Replay(command) => mcp::replay::run(command, &self.tabs),
            McpCommand::Snapshot(command) => {
                mcp::snapshot::run(command, &self.mcp.snapshots, &self.tabs, ctx)
            }
        }
    }

    /// What the alert commands reach: the alert coordinator's host, prices and Save.
    fn alert_access(&self) -> AlertAccess<'_> {
        AlertAccess {
            host: self.alerts.host(),
            quotes: &self.quote_book,
            fx_rates: self.alerts.fx_rates(),
            store: &self.store,
            save: self.alerts.registration(),
        }
    }
}

impl McpTabs for TabState {
    fn with_workspace<R>(
        &self,
        workspace_id: u64,
        action: impl FnOnce(&mut ChartWorkspace) -> Result<R, McpError>,
    ) -> Result<R, McpError> {
        let not_found = || McpError::NotFound(format!("No workspace {workspace_id}"));
        for tab in self.slots() {
            let mut content = tab
                .content
                .lock()
                .map_err(|_| McpError::AppUnavailable("The workspace is unavailable".into()))?;
            match &mut *content {
                TabContent::Chart(workspace) if workspace.id() == workspace_id => {
                    return action(workspace);
                }
                TabContent::Portfolio(tab) if tab.id() == workspace_id => {
                    return Err(McpError::InvalidArgument(format!(
                        "{workspace_id} is a portfolio tab, not a chart workspace"
                    )));
                }
                TabContent::Pine(manager) if manager.id() == workspace_id => {
                    return Err(McpError::InvalidArgument(format!(
                        "{workspace_id} is the Pine Studio, not a chart workspace"
                    )));
                }
                _ => {}
            }
        }
        Err(not_found())
    }

    fn each_workspace(&self, mut visit: impl FnMut(&ChartWorkspace, bool)) {
        let focused = self.focused_tab();
        for tab in self.slots() {
            let Ok(content) = tab.content.lock() else {
                continue;
            };
            if let TabContent::Chart(workspace) = &*content {
                visit(workspace, workspace.id() == focused);
            }
        }
    }

    fn find_in_pine_studios<R>(
        &self,
        mut find: impl FnMut(&mut PineStudio) -> Option<R>,
    ) -> Option<R> {
        self.slots().iter().find_map(|tab| {
            let mut content = tab.content.lock().ok()?;
            match &mut *content {
                TabContent::Pine(studio) => find(studio),
                _ => None,
            }
        })
    }
}
