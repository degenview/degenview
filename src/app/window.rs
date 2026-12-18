use super::AppAction;
use super::DegenViewApp;
use super::alert::SharedFxRates;
use super::mcp::McpQuestions;
use super::now_ms;
use super::open_system_settings;
use super::session::SessionSaveError;
use super::tabs::SharedTabs;
use super::tabs::TabContent;
use super::tabs::show_tab;
use crate::host::alert::AlertHost;
use crate::host::paper::PaperHost;
use crate::host::portfolio::PortfolioHost;
use crate::host::portfolio::card::PortfolioCardEnv;
use crate::host::settings::{SettingsHost, SettingsHostAction};
use crate::host::setup::{Outcome, SetupAssistant};
use crate::host::snapshot::SnapshotHost;
use crate::host::tab::window::TabWindowHost;
use crate::host::update::{Phase, UpdateHost, UpdateView};
use crate::i18n::tr;
use crate::model::alert::{AlertRuntimeCommand, AlertRuntimeCommandPayload};
use crate::model::tab::saved_window::WindowState;
use crate::model::tab::windows::WindowId;
use crate::native_bridge;
use crate::service::alert::background_service::BackgroundAlertService;
use crate::service::watchlist_quotes::WatchlistQuoteBook;
use crate::ui::alert::banner::SharedAlertBanner;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::mcp::McpSettingsInput;
use crate::ui::settings::window;
use crate::ui::shortcut;
use crate::ui::theme;
use crate::ui::window::tab_bar::{self, TabBar, TabView, WindowChoice};
use crate::ui::window::update_sheet;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};

/// The Settings window's viewport (the same id `sync_settings_viewport` opens it under).
pub(super) fn settings_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-settings")
}

/// Brings an already-open Settings or Alerts window in front of the tab windows. Asking to open
/// a window that exists but sits behind the main one would otherwise do nothing visible.
pub(super) fn raise_viewport(ctx: &egui::Context, viewport: egui::ViewportId) {
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
    ctx.request_repaint_of(viewport);
}

/// Titles the window, but only when the title changed. Every viewport command asks egui for
/// another frame, so sending the same title each frame kept the app repainting at the display's
/// rate for as long as a window was open.
pub(super) fn set_window_title(ctx: &egui::Context, title: String) {
    let remembered = egui::Id::unique(("window_title", ctx.viewport_id()));
    let unchanged = ctx.data(|data| data.get_temp::<String>(remembered).as_ref() == Some(&title));
    if !unchanged {
        ctx.data_mut(|data| data.insert_temp(remembered, title.clone()));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
    }
}

/// What every window callback needs; cloned into each deferred viewport.
#[derive(Clone)]
pub(super) struct WindowEnv {
    pub(super) tabs: SharedTabs,
    pub(super) portfolio_host: Arc<Mutex<PortfolioHost>>,
    pub(super) card_env: PortfolioCardEnv,
    pub(super) paper_host: Arc<Mutex<PaperHost>>,
    pub(super) trading_hub: Arc<crate::host::trading::TradingHub>,
    pub(super) alert_host: Arc<Mutex<AlertHost>>,
    pub(super) alert_fx: SharedFxRates,
    pub(super) app_actions: Arc<Mutex<Vec<AppAction>>>,
    pub(super) session_save_error: SessionSaveError,
    pub(super) updates: UpdateHost,
    pub(super) setup: SetupAssistant,
    pub(super) snapshots: SnapshotHost,
    pub(super) liquidations: crate::host::liquidation::LiquidationHost,
    pub(super) fundamentals: Option<crate::host::fundamentals::FundamentalsHost>,
    pub(super) taker_flow: crate::host::taker_flow::TakerFlowHost,
    pub(super) depth: crate::host::depth::DepthHost,
    pub(super) mcp_questions: McpQuestions,
    /// The alert banner: every window paints it, wherever the user is looking.
    pub(super) alert_banner: SharedAlertBanner,
    /// The shared quotes the tab strip reads its prices from.
    pub(super) quote_book: WatchlistQuoteBook,
}

/// Apply a tab strip's events the way every surface must: titles and the link/title styles belong
/// to the tabs and the app, not to the window host, and an update-mark click opens the update sheet.
/// Both the desktop windows and the phone's single strip call this so the two cannot drift.
pub(super) fn apply_tab_bar_events(
    window_id: WindowId,
    ctx: &egui::Context,
    env: &WindowEnv,
    mut events: Vec<tab_bar::TabBarEvent>,
) {
    events.retain(|event| match event {
        tab_bar::TabBarEvent::SetCustomTitle { tab, title } => {
            env.tabs.set_custom_title(*tab, title.clone());
            false
        }
        tab_bar::TabBarEvent::SetLink { tab, color } => {
            env.tabs.set_link(*tab, *color);
            false
        }
        tab_bar::TabBarEvent::SetLinkToggles { color, toggles } => {
            // A failed write leaves the choice in force until the app quits.
            let _ = env.tabs.links().set_toggles(None, *color, *toggles);
            false
        }
        tab_bar::TabBarEvent::SetTitleStyle(style) => {
            // A failed write leaves the choice in force until the app quits.
            let _ = env.tabs.titles().set(None, *style);
            false
        }
        _ => true,
    });
    if events.contains(&tab_bar::TabBarEvent::UpdateClicked) {
        env.updates.activate(ctx);
    }
    env.tabs.windows().apply(window_id, events);
}

/// One window: the tab strip, then the tab showing.
fn show_window(
    ui: &mut egui::Ui,
    env: &WindowEnv,
    window_id: WindowId,
    chart_info: Option<crate::pine_studio::ChartInfo>,
) {
    let ctx = ui.ctx().clone();
    crate::graphics::observe_frame(&ctx);
    if ui.input(|input| input.viewport().close_requested()) {
        // The app closes the window's tabs (a script with edits asks first) and drops the
        // window itself; until then it stays up.
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        env.updates.close_review_in(ctx.viewport_id());
        env.tabs.windows().request_close_window(window_id);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        return;
    }
    let Some(window) = env.tabs.windows().window(window_id) else {
        return;
    };
    crate::ui::window::chrome::paint_rounded_corners(&ctx);
    native_bridge::center_traffic_lights(tab_bar::HEIGHT);
    native_bridge::round_window_corners();
    let focused = ui.input(|input| input.viewport().focused == Some(true));
    if focused {
        env.tabs.windows().note_focused(window_id);
        // A tab change reaches the root's frame, which publishes the Edit menu's state.
        if env.tabs.note_focused_tab(window.active) {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    // A tab being dragged is driven from the window that received the press.
    env.tabs.windows().drive_drag(&ctx, window_id);
    let host_drag = env.tabs.windows().drag_view(window_id);
    let drag = tab_bar::DragView {
        dragging: host_drag.dragging,
        incoming: host_drag.incoming.and_then(|(tab, slot, left)| {
            Some(tab_bar::Incoming {
                tab: env.tabs.view(tab)?,
                slot,
                left,
            })
        }),
    };
    let views: Vec<TabView> = window
        .tabs
        .iter()
        .filter_map(|id| env.tabs.view(*id))
        .collect();
    let others: Vec<WindowChoice> = env
        .tabs
        .windows()
        .snapshot()
        .into_iter()
        .filter(|(other, _)| other.id != window_id)
        .filter_map(|(other, _)| {
            Some(WindowChoice {
                id: other.id,
                title: env.tabs.view(other.active)?.title,
            })
        })
        .collect();
    let update = env.updates.view_for(&ctx);
    let output = tab_bar::panel()
        .show(ui, |ui| {
            TabBar {
                window: window_id,
                tabs: &views,
                active: window.active,
                drag,
                other_windows: &others,
                quotes: &env.quote_book,
                style: env.tabs.titles().style(),
                update: Some(&update),
            }
            .show(ui)
        })
        .inner;
    let (outer, inner, state) = ui.input(|input| {
        let viewport = input.viewport();
        let state = if viewport.minimized == Some(true) {
            WindowState::Minimized
        } else if viewport.fullscreen == Some(true) {
            WindowState::Fullscreen
        } else if viewport.maximized == Some(true) {
            WindowState::Maximized
        } else {
            WindowState::Normal
        };
        (viewport.outer_rect, viewport.inner_rect, state)
    });
    env.tabs.windows().publish_view(
        window_id,
        outer.map(|outer| outer.min),
        inner.map_or_else(|| ui.ctx().content_rect().size(), |inner| inner.size()),
        state,
    );
    env.tabs.windows().publish_geometry(
        window_id,
        outer,
        inner,
        output.strip,
        output.scroll,
        state,
    );

    apply_tab_bar_events(window_id, &ctx, &env, output.events);
    update_sheet::show_review(&ctx, &env.updates, &update);
    env.alert_banner.show(&ctx, super::now_ms());
    // Shortcuts and the app menu add tab events here; the strip's own events were already applied
    // above. These are carried out after the block, once the input borrow is released.
    let mut events: Vec<tab_bar::TabBarEvent> = Vec::new();
    if focused {
        // First, so what the app has to say (a restart, a failed save, a question from a client)
        // is drawn above it.
        if env.setup.show(&ctx) == Some(Outcome::ImportTradingView)
            && let Ok(mut pending) = env.app_actions.lock()
        {
            pending.push(AppAction::ChooseTradingViewImport);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        show_restart_prompt(&ctx, env, &update);
        show_session_save_error(&ctx, &env.session_save_error);
        env.mcp_questions.show(&ctx);
        let cycle = ui.input_mut(|input| {
            // macOS reaches these two through File ▸ New Tab / Close Tab.
            if !shortcut::is_mac() && shortcut::NEW_TAB.consume(input) {
                events.push(tab_bar::TabBarEvent::New);
            }
            if !shortcut::is_mac() && shortcut::CLOSE_TAB.consume(input) {
                events.push(tab_bar::TabBarEvent::Close(window.active));
            }
            // And Settings through the app menu's Settings…
            if !shortcut::is_mac() && shortcut::OPEN_SETTINGS.consume(input) {
                events.push(tab_bar::TabBarEvent::OpenSettings);
            }
            if shortcut::NEXT_TAB.consume(input) {
                Some(true)
            } else if shortcut::PREVIOUS_TAB.consume(input) {
                Some(false)
            } else {
                None
            }
        });
        if let Some(forward) = cycle {
            env.tabs.windows().cycle_window(window_id, forward);
        }
    }
    if !events.is_empty() {
        env.tabs.windows().apply(window_id, events);
        // New and Close are the app's to carry out.
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    let Some(window) = env.tabs.windows().window(window_id) else {
        return;
    };
    let Some(content) = env.tabs.content(window.active) else {
        return;
    };
    if let Some(view) = env.tabs.view(window.active) {
        set_window_title(&ctx, view.title);
    }
    ui.push_id(window.active, |ui| {
        show_tab(ui, env, window.active, &content, chart_info);
    });
}

/// Says the open tabs could not be saved, with the raw error to copy into a bug report. Only the
/// focused window asks; any dismissal hides it until a different failure comes. Saving goes on.
fn show_session_save_error(ctx: &egui::Context, error: &SessionSaveError) {
    let Some(message) = error.visible_message() else {
        return;
    };
    let spec = kit::Notice {
        icon: Icon::Triangle,
        tint: kit::ORANGE,
        title: tr!("Couldn\u{2019}t Save Open Tabs"),
        message: tr!(
            "DegenView couldn\u{2019}t save which tabs are open, so they may not reopen after a restart. It keeps trying in the background."
        ),
    };
    let dismissed = kit::notice_with(ctx, egui::Id::unique("session-save-error"), &spec, |ui| {
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(kit::text(
                &message,
                kit::size::CAPTION + 0.5,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap()
            .selectable(true),
        );
    });
    if dismissed {
        error.dismiss();
    }
}

/// Asks to restart once an update is installed and ready. Only the focused window asks, so one
/// question shows however many windows are open; "Later" leaves the tab bar's Restart mark.
fn show_restart_prompt(ctx: &egui::Context, env: &WindowEnv, update: &UpdateView) {
    let Phase::Ready { version } = &update.phase else {
        return;
    };
    if !env.updates.restart_prompt_pending() {
        return;
    }
    let message = tr!(
        "DegenView {version} is ready. DegenView will close and reopen.",
        version = version
    );
    let outcome = kit::alert(
        ctx,
        egui::Id::unique("update-restart-prompt"),
        &kit::Alert {
            icon: Icon::Cycle,
            tint: kit::ORANGE,
            title: tr!("Restart to finish updating?"),
            message: &message,
            accept: tr!("Restart Now"),
            dismiss: tr!("Later"),
            cautious: false,
        },
    );
    match outcome {
        // A failed swap turns the tab bar's mark red with the reason; nothing quits.
        Some(kit::ConfirmOutcome::Confirmed) if env.updates.restart().is_ok() => {
            // Through the same question as ⌘Q: edited scripts are asked about before the app goes.
            if let Ok(mut pending) = env.app_actions.lock() {
                pending.push(AppAction::Quit);
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        Some(kit::ConfirmOutcome::Confirmed) => {}
        Some(kit::ConfirmOutcome::Cancelled) => env.updates.dismiss_restart_prompt(),
        None => {}
    }
}

impl DegenViewApp {
    pub(super) fn sync_viewports(&self, ctx: &egui::Context) {
        // What a script alert would watch: the focused chart's market.
        let chart_info = self
            .focused_pine_target()
            .map(|target| crate::pine_studio::ChartInfo {
                on: target.on,
                construction: target.construction,
                title: target
                    .instrument
                    .source
                    .display_symbol(&target.instrument.symbol),
                source_name: target
                    .instrument
                    .source
                    .name_beside(&target.instrument.symbol)
                    .to_owned(),
                timeframe: target.timeframe.interval().to_owned(),
                symbol_key: target.symbol_key,
                instances: target.instances,
            });
        // The same environment a desktop window is given, built once so the phone layout cannot
        // drift from it: `mobile::window_env` is the one construction both layouts call.
        let env = self.window_env();
        for (window, placement) in self.tabs.windows().snapshot() {
            let (title, is_scripts) = env
                .tabs
                .content(window.active)
                .and_then(|content| {
                    let content = content.lock().ok()?;
                    Some((content.title(), matches!(&*content, TabContent::Pine(_))))
                })
                .unwrap_or_default();
            // The Pine Studio shrinks to what its panes' minimums allow.
            let min = if is_scripts {
                [620.0, 420.0]
            } else {
                [960.0, 620.0]
            };
            let builder = crate::ui::window::chrome::apply(
                placement.apply(
                    egui::ViewportBuilder::default()
                        .with_title(title)
                        .with_min_inner_size(min),
                ),
            );
            let env = env.clone();
            let chart_info = chart_info.clone();
            let window_id = window.id;
            ctx.show_viewport_deferred(
                TabWindowHost::viewport_id(window_id),
                builder,
                move |ui, _class| {
                    show_window(ui, &env, window_id, chart_info.clone());
                    // Over everything the window drew.
                    crate::ui::window::chrome::handle_resize_edges(ui.ctx());
                },
            );
        }
        // With a Pine Studio open, ⌘Q is answered by the app (see `request_quit`).
        native_bridge::intercept_quit(self.tabs.slots().iter().any(|tab| {
            tab.content
                .lock()
                .is_ok_and(|content| matches!(&*content, TabContent::Pine(_)))
        }));
    }

    pub(super) fn sync_settings_viewport(&self, ctx: &egui::Context) {
        if !self
            .settings_host
            .lock()
            .map(|host| host.is_open())
            .unwrap_or(false)
        {
            return;
        }
        let SettingsHandles {
            host,
            mcp_host,
            alert_host,
            pine_host,
            store,
            registration,
            app_actions,
            updates,
            sync,
            mcp_questions,
            trading_hub,
        } = self.settings_handles();
        let builder = crate::ui::window::chrome::branded(
            egui::ViewportBuilder::default()
                .with_title(tr!("Settings"))
                .with_inner_size(window::WINDOW_SIZE)
                .with_min_inner_size(window::MIN_SIZE),
        );
        ctx.show_viewport_deferred(settings_viewport_id(), builder, move |ui, _class| {
            if ui.input(|input| input.viewport().close_requested()) {
                if let Ok(mut host) = host.lock() {
                    host.set_open(false);
                }
                // The viewport id is reused when Settings opens again.
                updates.close_review_in(settings_viewport_id());
                return;
            }
            if let Ok(mut host) = host.lock() {
                let store = lock(&store);
                let (notifications, health, alerts) = {
                    let alert = lock(&alert_host);
                    (
                        alert.settings().clone(),
                        alert.health().clone(),
                        alert.snapshot().alerts.clone(),
                    )
                };
                let subscriptions = store.pine_subscriptions_cached();
                // How many price and script alerts post to an endpoint, for the delete
                // confirmation.
                let reference_count = |id| {
                    alerts
                        .iter()
                        .filter(|alert| alert.webhook_endpoint_ids.contains(&id))
                        .count()
                        + subscriptions
                            .iter()
                            .filter(|subscription| subscription.webhook_endpoint_ids.contains(&id))
                            .count()
                };
                let now = now_ms();
                // The MCP host is only read here (no store access), so holding the store
                // lock above cannot deadlock; its changes are queued and applied per frame.
                let mcp = {
                    let mcp = lock(&mcp_host);
                    (
                        mcp.status(),
                        mcp.settings().clone(),
                        mcp.clients(),
                        mcp.global_permissions(),
                        mcp.fresh_token().cloned(),
                        mcp.load_error().map(str::to_owned),
                        mcp.notice().map(str::to_owned),
                        mcp.can_reset(),
                        mcp.activity(),
                        mcp.activity_unreadable(),
                        mcp.tls_fingerprint().map(str::to_owned),
                    )
                };
                let mcp_input = McpSettingsInput {
                    status: &mcp.0,
                    settings: &mcp.1,
                    clients: &mcp.2,
                    global: &mcp.3,
                    fresh_token: mcp
                        .4
                        .as_ref()
                        .map(|fresh| (fresh.client_name.as_str(), fresh.token.as_str())),
                    load_error: mcp.5.as_deref(),
                    can_reset: mcp.7,
                    notice: mcp.6.as_deref(),
                    activity: &mcp.8,
                    activity_unreadable: mcp.9,
                    tls_fingerprint: mcp.10.as_deref(),
                    now_ms: now,
                    utc_offset_secs: crate::service::system::timezone::local_utc_offset_secs(now),
                };
                let ctx = ui.ctx().clone();
                let actions = host.show(
                    &ctx,
                    |state, forms, input, form_inputs| {
                        window::show(ui, state, forms, input, form_inputs)
                    },
                    &store,
                    &notifications,
                    &health,
                    mcp_input,
                    &updates,
                    &sync,
                    &trading_hub,
                    now,
                    &reference_count,
                );
                // A question from an MCP client is answered where the user is looking.
                if ui.input(|input| input.viewport().focused == Some(true)) {
                    mcp_questions.show(ui.ctx());
                }
                // The same list the phone's Settings sheet is given, so the two cannot
                // drift: `apply_settings_host_actions` handles every variant for both.
                let env = SettingsActionEnv {
                    mcp_host: &mcp_host,
                    pine_host: &pine_host,
                    store: &store,
                    registration: &registration,
                    app_actions: &app_actions,
                    alerts: &alerts,
                    subscriptions: &subscriptions,
                };
                apply_settings_host_actions(&env, actions, ui.ctx(), now);
            }
        });
    }

    /// The handles the Settings page and its actions need, cloned out of the app once so the page
    /// can be drawn where the caller is: a window of its own on the desktop, a page on the phone.
    pub(super) fn settings_handles(&self) -> SettingsHandles {
        SettingsHandles {
            host: Arc::clone(&self.settings_host),
            mcp_host: Arc::clone(self.mcp.host()),
            alert_host: Arc::clone(self.alerts.host()),
            pine_host: Arc::clone(&self.pine_host),
            store: Arc::clone(&self.store),
            registration: self.alerts.registration().clone(),
            app_actions: Arc::clone(&self.actions),
            updates: self.updates.clone(),
            sync: self.sync.clone(),
            mcp_questions: self.mcp.questions().clone(),
            trading_hub: Arc::clone(&self.trading_hub),
        }
    }

    /// Shows the Settings window: from the macOS menu, or the strip's button and Ctrl+, elsewhere.
    pub(super) fn open_settings(&self, ctx: &egui::Context) {
        self.open_settings_page(ctx, |host| host.set_open(true));
    }

    /// Opens the Setup Assistant over the window the person last worked in, which comes forward:
    /// from Settings ▸ About it would otherwise open behind the Settings window. The assistant is
    /// drawn in a tab window, so with none open (macOS keeps running after the last one closes)
    /// a new tab opens one for it.
    pub(super) fn open_setup_assistant(&mut self, ctx: &egui::Context) {
        self.setup.open(ctx);
        if self.tabs.windows().focused_window().is_none() {
            self.add_tab(None);
            ctx.request_repaint();
        }
        if let Some(window) = self.tabs.windows().focused_window() {
            raise_viewport(ctx, TabWindowHost::viewport_id(window));
        }
    }

    /// Opens Settings through `open` (which may pick a page). A window that is already open is
    /// raised, since it may be hidden behind the tab windows. The phone has no such window: there
    /// the page comes forward instead, which `ui_phone` does from the same flag.
    pub(super) fn open_settings_page(
        &self,
        ctx: &egui::Context,
        open: impl FnOnce(&mut SettingsHost),
    ) {
        if let Ok(mut host) = self.settings_host.lock() {
            let was_open = host.is_open();
            open(&mut host);
            if was_open && !self.is_phone() {
                raise_viewport(ctx, settings_viewport_id());
            }
        }
        if self.is_phone() {
            ctx.request_repaint();
        }
    }
}

/// The handles Settings needs, cloned out of the app once so the page can be drawn where the
/// caller is: a window of its own on the desktop, a page on the phone.
pub(super) struct SettingsHandles {
    pub(super) host: Arc<Mutex<SettingsHost>>,
    pub(super) mcp_host: Arc<Mutex<crate::host::mcp::McpHost>>,
    pub(super) alert_host: Arc<Mutex<AlertHost>>,
    pub(super) pine_host: Arc<Mutex<crate::host::pine::subscription::PineSubscriptionHost>>,
    pub(super) store: crate::store::SharedStore,
    pub(super) registration: crate::app::alert::AlertRegistration,
    pub(super) app_actions: Arc<Mutex<Vec<AppAction>>>,
    pub(super) updates: crate::host::update::UpdateHost,
    pub(super) sync: crate::host::sync::SyncHost,
    pub(super) mcp_questions: crate::app::mcp::McpQuestions,
    pub(super) trading_hub: Arc<crate::host::trading::TradingHub>,
}

/// What carrying out a Settings page's actions needs, borrowed for the one call.
pub(super) struct SettingsActionEnv<'a> {
    pub(super) mcp_host: &'a Arc<Mutex<crate::host::mcp::McpHost>>,
    pub(super) pine_host: &'a Arc<Mutex<crate::host::pine::subscription::PineSubscriptionHost>>,
    pub(super) store: &'a crate::store::Store,
    pub(super) registration: &'a crate::app::alert::AlertRegistration,
    pub(super) app_actions: &'a Arc<Mutex<Vec<AppAction>>>,
    pub(super) alerts: &'a [crate::model::alert::PriceAlert],
    pub(super) subscriptions: &'a [crate::model::alert::pine::PineAlertSubscription],
}

/// Carries out what the Settings page asked for. The page only reports; every effect happens here,
/// so the desktop window and the phone's page behave alike.
pub(super) fn apply_settings_host_actions(
    env: &SettingsActionEnv<'_>,
    actions: Vec<SettingsHostAction>,
    ctx: &egui::Context,
    now: i64,
) {
    for action in actions {
        match action {
            SettingsHostAction::Mcp(action) => {
                if let Ok(mut mcp) = env.mcp_host.lock() {
                    mcp.queue(action);
                }
                ctx.request_repaint();
            }
            SettingsHostAction::UpdateNotifications(settings) => {
                let _ = env.store.enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::UpdateSettings(settings),
                    now,
                ));
            }
            SettingsHostAction::QuitForUpdate => {
                // Through the same question as the quit command: edited scripts are asked about
                // before the app goes.
                if let Ok(mut pending) = env.app_actions.lock() {
                    pending.push(AppAction::Quit);
                }
                ctx.request_repaint();
            }
            SettingsHostAction::OpenSetupAssistant => {
                if let Ok(mut pending) = env.app_actions.lock() {
                    pending.push(AppAction::OpenSetupAssistant);
                }
                ctx.request_repaint();
            }
            SettingsHostAction::Restart => {
                if let Ok(mut pending) = env.app_actions.lock() {
                    pending.push(AppAction::Restart);
                }
                ctx.request_repaint();
            }
            SettingsHostAction::ApplyGraphics(prefs) => {
                if let Ok(mut pending) = env.app_actions.lock() {
                    pending.push(AppAction::ApplyGraphics(prefs));
                }
                // The surface is applied in the root's `logic`, which the page's own repaint does
                // not run.
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            SettingsHostAction::OpenLoginItems => {
                BackgroundAlertService::open_login_items();
            }
            SettingsHostAction::OpenNotificationSettings => {
                open_system_settings("com.apple.Notifications-Settings.extension");
            }
            SettingsHostAction::RetryRegistration => {
                env.registration.retry(now);
            }
            SettingsHostAction::EndpointDeleted(id) => {
                // Alerts stop pointing at a webhook that no longer exists.
                for alert in env
                    .alerts
                    .iter()
                    .filter(|alert| alert.webhook_endpoint_ids.contains(&id))
                {
                    let mut updated = alert.clone();
                    updated
                        .webhook_endpoint_ids
                        .retain(|endpoint| *endpoint != id);
                    let _ = env.store.enqueue_alert_command(&AlertRuntimeCommand::new(
                        AlertRuntimeCommandPayload::Save {
                            alert: Box::new(updated),
                            baseline: None,
                        },
                        now,
                    ));
                }
                if env
                    .subscriptions
                    .iter()
                    .any(|subscription| subscription.webhook_endpoint_ids.contains(&id))
                {
                    // Each row is rewritten against the revision the snapshot was read at, the
                    // same way upstream does: `replace_pine_subscriptions` is `#[cfg(test)]` and
                    // does not exist in a release build.
                    for mut subscription in env.store.pine_subscriptions() {
                        if subscription.webhook_endpoint_ids.contains(&id)
                            && let Some(revision) =
                                subscription.snapshot.as_ref().map(|s| s.revision)
                        {
                            subscription
                                .webhook_endpoint_ids
                                .retain(|endpoint| *endpoint != id);
                            let _ = env.store.update_pine_alert(&subscription, revision);
                        }
                    }
                    if let Ok(mut pine) = env.pine_host.lock() {
                        pine.reload(env.store);
                    }
                }
            }
        }
    }
}
