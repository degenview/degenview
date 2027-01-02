use super::AppAction;
use super::DegenViewApp;
use super::alert::SharedFxRates;
use super::mcp::McpQuestions;
use super::now_ms;
use super::session::{SessionSaveError, SkippedTabs};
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
use crate::i18n::{tr, tr_n};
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
use std::time::Duration;

pub(super) use crate::host::settings::viewport_id as settings_viewport_id;

/// The viewport of the assistant's own window.
pub(super) fn doji_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-doji")
}

/// Brings an already-open Settings or Alerts window in front of the tab windows. Asking to open
/// a window that exists but sits behind the main one would otherwise do nothing visible.
pub(super) fn raise_viewport(ctx: &egui::Context, viewport: egui::ViewportId) {
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
    ctx.request_repaint_of(viewport);
}

/// How often a window that shows live data draws, as a workspace does.
const LIVE_FRAME_EVERY: Duration = Duration::from_millis(250);

/// Asks for the next frame of a window whose content changes without the user: quotes, and what a
/// worker thread reports. The app's own tick wakes only the root window, so a window that does not
/// ask would show what was true when the pointer last moved over it. A window nobody sees is not
/// drawn, and so stops asking.
pub(super) fn keep_live(ctx: &egui::Context) {
    ctx.request_repaint_after(LIVE_FRAME_EVERY);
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
    pub(super) skipped_tabs: SkippedTabs,
    pub(super) updates: UpdateHost,
    pub(super) setup: SetupAssistant,
    pub(super) snapshots: SnapshotHost,
    pub(super) liquidations: crate::host::liquidation::LiquidationHost,
    pub(super) fundamentals: Option<crate::host::fundamentals::FundamentalsHost>,
    pub(super) calendar: crate::host::calendar::CalendarHost,
    pub(super) news: crate::host::news::NewsHost,
    pub(super) taker_flow: crate::host::taker_flow::TakerFlowHost,
    pub(super) depth: crate::host::depth::DepthHost,
    pub(super) mcp_questions: McpQuestions,
    /// Doji, the built-in assistant, whose window floats over the focused window.
    pub(super) doji: super::mcp::DojiWindow,
    /// The alert banner: every window paints it, wherever the user is looking.
    pub(super) alert_banner: SharedAlertBanner,
    /// The shared quotes the tab strip reads its prices from.
    pub(super) quote_book: WatchlistQuoteBook,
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
    }
    env.doji.take_up_dock();
    // The floating card belongs to the window of the app that was in front last, and stays in it
    // while another program has the focus: it is not drawn by every window, but not by a window
    // only while that window is focused either.
    let doji_open = if env.tabs.windows().focused_window() == Some(window_id) {
        let chart_tab = env.tabs.content(window.active).is_some_and(|content| {
            content
                .lock()
                .is_ok_and(|content| matches!(&*content, TabContent::Chart(_)))
        });
        let doji = env.doji.show(&ctx, chart_tab);
        if doji.open_settings
            && let Ok(mut pending) = env.app_actions.lock()
        {
            pending.push(AppAction::OpenAiSettings);
        }
        doji.open
    } else {
        false
    };
    if focused {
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

    let mut events = output.events;
    // Titles belong to the tabs and the style to the app, not to the window host.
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
        env.updates.activate(&ctx);
    }
    update_sheet::show_review(&ctx, &env.updates, &update);
    env.alert_banner.show(&ctx, super::now_ms());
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
        show_skipped_tabs(&ctx, &env.skipped_tabs);
        env.mcp_questions.show(&ctx, doji_open);
        let mut toggle_doji = false;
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
            // The assistant's window over whichever tab is in front; macOS has View ▸ Doji.
            if !shortcut::is_mac() && shortcut::TOGGLE_DOJI.consume(input) {
                toggle_doji = true;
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
        if toggle_doji {
            env.doji.toggle(env.tabs.content(window.active).as_deref());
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
    // Beside the watchlist, below the tab bar: the assistant, when it is docked as a sidebar.
    let sidebar = env.doji.show_sidebar(ui);
    if sidebar.open_settings
        && let Ok(mut pending) = env.app_actions.lock()
    {
        pending.push(AppAction::OpenAiSettings);
    }
    ui.push_id(window.active, |ui| {
        show_tab(ui, env, window.active, &content, chart_info);
    });
}

/// Says the open tabs could not be saved, with the raw error to copy into a bug report. Only the
/// focused window asks; any dismissal hides it until a different failure comes. Saving goes on,
/// unless the saved tabs could not be read at launch.
fn show_session_save_error(ctx: &egui::Context, error: &SessionSaveError) {
    let Some(message) = error.visible_message() else {
        return;
    };
    let spec = kit::Notice {
        icon: Icon::Triangle,
        tint: kit::ORANGE,
        title: tr!("Couldn\u{2019}t Save Open Tabs"),
        message: if error.given_up() {
            tr!(
                "DegenView couldn\u{2019}t read your saved tabs when it started, so it isn\u{2019}t saving the open ones: that would replace the tabs it hasn\u{2019}t seen. Restart DegenView to try again."
            )
        } else {
            tr!(
                "DegenView couldn\u{2019}t save which tabs are open, so they may not reopen after a restart. It keeps trying in the background."
            )
        },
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

/// Says that saved tabs were passed over at launch, and that they are not lost. Only the focused
/// window says it, and not again at the next launch.
fn show_skipped_tabs(ctx: &egui::Context, skipped: &SkippedTabs) {
    let Some(count) = skipped.to_show() else {
        return;
    };
    let message = tr_n!(
        count,
        "DegenView couldn\u{2019}t read {count} saved tab and skipped it. What was saved is kept unchanged, in its place among your tabs.",
        "DegenView couldn\u{2019}t read {count} saved tabs and skipped them. What was saved is kept unchanged, in its place among your tabs."
    );
    let spec = kit::Notice {
        icon: Icon::Triangle,
        tint: kit::ORANGE,
        title: tr!("Some Tabs Weren\u{2019}t Opened"),
        message: &message,
    };
    if kit::notice(ctx, egui::Id::unique("skipped-tabs"), &spec) {
        skipped.dismiss();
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
        let env = WindowEnv {
            tabs: self.tabs.shared().clone(),
            portfolio_host: Arc::clone(&self.portfolio),
            card_env: self.card_env.clone(),
            paper_host: Arc::clone(&self.paper),
            trading_hub: Arc::clone(&self.trading_hub),
            alert_host: Arc::clone(self.alerts.host()),
            alert_fx: self.alerts.fx_shared().clone(),
            app_actions: Arc::clone(&self.actions),
            session_save_error: self.session.error().clone(),
            skipped_tabs: self.session.skipped().clone(),
            updates: self.updates.clone(),
            setup: self.setup.clone(),
            snapshots: self.snapshots.clone(),
            liquidations: self.liquidations.clone(),
            fundamentals: self.fundamentals.clone(),
            calendar: self.calendar.clone(),
            news: self.news.clone(),
            taker_flow: self.taker_flow.clone(),
            depth: self.depth.clone(),
            mcp_questions: self.mcp.questions().clone(),
            doji: self.mcp.doji().clone(),
            alert_banner: self.alerts.banner().clone(),
            quote_book: self.quote_book.clone(),
        };
        for (window, placement) in self.tabs.windows().snapshot() {
            let (title, is_scripts) = env
                .tabs
                .content(window.active)
                .and_then(|content| {
                    let content = content.lock().ok()?;
                    Some((content.title(), matches!(&*content, TabContent::Pine(_))))
                })
                .unwrap_or_default();
            // The Pine Studio shrinks to what its panes' minimums allow, and no further than
            // its market picker fits.
            let min = if is_scripts {
                [620.0, crate::ui::chart::symbol_picker::MIN_HOST_SIZE[1]]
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

    /// The assistant's own window, while it is open and set to sit in one. Closing it with its
    /// title bar closes the assistant.
    pub(super) fn sync_doji_viewport(&self, ctx: &egui::Context) {
        let doji = self.mcp.doji().clone();
        if !doji.wants_window() {
            return;
        }
        let app_actions = Arc::clone(&self.actions);
        let builder = crate::ui::window::chrome::branded(
            egui::ViewportBuilder::default()
                .with_title(tr!("Doji"))
                .with_inner_size([420.0, 640.0])
                .with_min_inner_size(crate::ui::doji::MIN_WINDOW),
        );
        ctx.show_viewport_deferred(doji_viewport_id(), builder, move |ui, _class| {
            if ui.input(|input| input.viewport().close_requested()) {
                doji.close();
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
                return;
            }
            let shown = doji.show_window(ui);
            if shown.open_settings
                && let Ok(mut pending) = app_actions.lock()
            {
                pending.push(AppAction::OpenAiSettings);
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            }
        });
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
        let host = Arc::clone(&self.settings_host);
        let mcp_host = Arc::clone(self.mcp.host());
        let alert_host = Arc::clone(self.alerts.host());
        let pine_host = Arc::clone(&self.pine_host);
        let store = Arc::clone(&self.store);
        let registration = self.alerts.registration().clone();
        let app_actions = Arc::clone(&self.actions);
        let updates = self.updates.clone();
        let sync = self.sync.clone();
        let mcp_questions = self.mcp.questions().clone();
        let doji = self.mcp.doji().clone();
        let trading_hub = Arc::clone(&self.trading_hub);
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
            // Read before the store is locked, and told of a switch after it is let go: the
            // assistant keeps its source in the store.
            let engine = doji.engine();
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
                    utc_offset: crate::model::timezone::effective_offset_secs,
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
                    engine,
                    &updates,
                    &sync,
                    &trading_hub,
                    now,
                    &reference_count,
                );
                // A question from an MCP client is answered where the user is looking.
                if ui.input(|input| input.viewport().focused == Some(true)) {
                    mcp_questions.show(ui.ctx(), false);
                }
                for action in actions {
                    match action {
                        SettingsHostAction::Mcp(action) => {
                            if let Ok(mut mcp) = mcp_host.lock() {
                                mcp.queue(action);
                            }
                            ui.ctx().request_repaint();
                        }
                        SettingsHostAction::UpdateNotifications(settings) => {
                            let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
                                AlertRuntimeCommandPayload::UpdateSettings(settings),
                                now,
                            ));
                        }
                        SettingsHostAction::QuitForUpdate => {
                            // Through the same question as ⌘Q: edited scripts are asked
                            // about before the app goes.
                            if let Ok(mut pending) = app_actions.lock() {
                                pending.push(AppAction::Quit);
                            }
                            ui.ctx().request_repaint();
                        }
                        SettingsHostAction::OpenSetupAssistant => {
                            if let Ok(mut pending) = app_actions.lock() {
                                pending.push(AppAction::OpenSetupAssistant);
                            }
                            ui.ctx().request_repaint();
                        }
                        SettingsHostAction::Restart => {
                            if let Ok(mut pending) = app_actions.lock() {
                                pending.push(AppAction::Restart);
                            }
                            ui.ctx().request_repaint();
                        }
                        SettingsHostAction::ApplyGraphics(prefs) => {
                            if let Ok(mut pending) = app_actions.lock() {
                                pending.push(AppAction::ApplyGraphics(prefs));
                            }
                            // The surface is applied in the root's `logic`, which Settings'
                            // own repaint does not run.
                            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
                        }
                        SettingsHostAction::OpenLoginItems => {
                            BackgroundAlertService::open_login_items();
                        }
                        SettingsHostAction::OpenNotificationSettings => {
                            crate::platform::open_notification_settings();
                        }
                        SettingsHostAction::RetryRegistration => {
                            registration.retry(now);
                        }
                        SettingsHostAction::EndpointDeleted(id) => {
                            // Alerts stop pointing at a webhook that no longer exists.
                            for alert in alerts
                                .iter()
                                .filter(|alert| alert.webhook_endpoint_ids.contains(&id))
                            {
                                let mut updated = alert.clone();
                                updated
                                    .webhook_endpoint_ids
                                    .retain(|endpoint| *endpoint != id);
                                let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
                                    AlertRuntimeCommandPayload::Save {
                                        alert: Box::new(updated),
                                        baseline: None,
                                    },
                                    now,
                                ));
                            }
                            if subscriptions
                                .iter()
                                .any(|subscription| subscription.webhook_endpoint_ids.contains(&id))
                            {
                                for mut subscription in store.pine_subscriptions() {
                                    if subscription.webhook_endpoint_ids.contains(&id)
                                        && let Some(revision) =
                                            subscription.snapshot.as_ref().map(|s| s.revision)
                                    {
                                        subscription
                                            .webhook_endpoint_ids
                                            .retain(|endpoint| *endpoint != id);
                                        let _ = store.update_pine_alert(&subscription, revision);
                                    }
                                }
                                if let Ok(mut pine) = pine_host.lock() {
                                    pine.reload(&store);
                                }
                            }
                        }
                    }
                }
            }
        });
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
    /// raised, since it may be hidden behind the tab windows.
    pub(super) fn open_settings_page(
        &self,
        ctx: &egui::Context,
        open: impl FnOnce(&mut SettingsHost),
    ) {
        if let Ok(mut host) = self.settings_host.lock() {
            let was_open = host.is_open();
            open(&mut host);
            if was_open {
                raise_viewport(ctx, settings_viewport_id());
            }
        }
    }
}
