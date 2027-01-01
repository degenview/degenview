use super::AppAction;
use super::DegenViewApp;
use super::alert::SharedFxRates;
use super::chart_hosts::ChartHosts;
use super::commands::ActionQueue;
use super::mcp::McpQuestions;
use super::session::SessionSaveError;
use super::tabs::SharedTabs;
use super::tabs::TabContent;
use super::tabs::show_tab;
use crate::host::alert::AlertHost;
use crate::host::portfolio::PortfolioHost;
use crate::host::setup::{Outcome, SetupAssistant};
use crate::host::tab::window::TabWindowHost;
use crate::host::update::{Phase, UpdateHost, UpdateView};
use crate::i18n::tr;
use crate::model::tab::saved_window::WindowState;
use crate::model::tab::windows::{TabWindow, WindowId};
use crate::native_bridge;
use crate::pine_studio::ChartInfo;
use crate::service::watchlist_quotes::WatchlistQuoteBook;
use crate::ui::alert::banner::SharedAlertBanner;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::window::SettingsSection;
use crate::ui::shortcut;
use crate::ui::theme;
use crate::ui::window::tab_bar::{self, TabBar, TabBarEvent, TabBarOutput, TabView, WindowChoice};
use crate::ui::window::update_sheet;
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// What every tab window's callback needs. The windows drawn in a frame share one.
pub(super) struct WindowEnv {
    pub(super) tabs: SharedTabs,
    pub(super) charts: ChartHosts,
    pub(super) portfolio_host: Arc<Mutex<PortfolioHost>>,
    pub(super) alert_host: Arc<Mutex<AlertHost>>,
    pub(super) alert_fx: SharedFxRates,
    pub(super) app_actions: ActionQueue,
    pub(super) session_save_error: SessionSaveError,
    pub(super) updates: UpdateHost,
    pub(super) setup: SetupAssistant,
    pub(super) mcp_questions: McpQuestions,
    /// Doji, the built-in assistant, whose window floats over the focused window.
    pub(super) doji: super::mcp::DojiWindow,
    /// The alert banner: every window paints it, wherever the user is looking.
    pub(super) alert_banner: SharedAlertBanner,
    /// The shared quotes the tab strip reads its prices from.
    pub(super) quote_book: WatchlistQuoteBook,
    /// What a script alert would watch: the focused chart's market.
    pub(super) chart_info: Option<ChartInfo>,
}

/// One window: the tab strip, then the tab showing.
fn show_window(ui: &mut egui::Ui, env: &WindowEnv, window_id: WindowId) {
    let ctx = ui.ctx().clone();
    crate::graphics::observe_frame(&ctx);
    if ui.input(|input| input.viewport().close_requested()) {
        request_close(&ctx, env, window_id);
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
    let doji_open = show_floating_doji(&ctx, env, &window);
    // A tab change reaches the root's frame, which publishes the Edit menu's state.
    if focused && env.tabs.note_focused_tab(window.active) {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    // A tab being dragged is driven from the window that received the press.
    env.tabs.windows().drive_drag(&ctx, window_id);
    let update = env.updates.view_for(&ctx);
    let strip = show_tab_strip(ui, env, &window, &update);
    publish_geometry(ui, env, window_id, &strip);

    let mut events = apply_tab_bar_events(env, strip.events);
    if events.contains(&TabBarEvent::UpdateClicked) {
        env.updates.activate(&ctx);
    }
    update_sheet::show_review(&ctx, &env.updates, &update);
    env.alert_banner.show(&ctx, super::now_ms());
    if focused {
        show_prompts(&ctx, env, &update, doji_open);
        events.extend(take_shortcuts(ui, env, &window));
    }
    if !events.is_empty() {
        env.tabs.windows().apply(window_id, events);
        // New and Close are the app's to carry out.
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    show_active_tab(ui, env, window_id);
}

/// The app closes the window's tabs (a script with edits asks first) and drops the window itself;
/// until then it stays up.
fn request_close(ctx: &egui::Context, env: &WindowEnv, window_id: WindowId) {
    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    env.updates.close_review_in(ctx.viewport_id());
    env.tabs.windows().request_close_window(window_id);
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

/// Draws the assistant's floating card, if it is this window's, and says whether it is open.
///
/// The card belongs to the window of the app that was in front last, and stays in it while another
/// program has the focus: it is not drawn by every window, but not by a window only while that
/// window is focused either.
fn show_floating_doji(ctx: &egui::Context, env: &WindowEnv, window: &TabWindow) -> bool {
    env.doji.take_up_dock();
    if env.tabs.windows().focused_window() != Some(window.id) {
        return false;
    }
    let chart_tab = env.tabs.content(window.active).is_some_and(|content| {
        content
            .lock()
            .is_ok_and(|content| matches!(&*content, TabContent::Chart(_)))
    });
    let doji = env.doji.show(ctx, chart_tab);
    if doji.open_settings {
        env.app_actions
            .push(AppAction::OpenSettings(SettingsSection::Ai.into()));
    }
    doji.open
}

fn show_tab_strip(
    ui: &mut egui::Ui,
    env: &WindowEnv,
    window: &TabWindow,
    update: &UpdateView,
) -> TabBarOutput {
    let host_drag = env.tabs.windows().drag_view(window.id);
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
        .filter(|(other, _)| other.id != window.id)
        .filter_map(|(other, _)| {
            Some(WindowChoice {
                id: other.id,
                title: env.tabs.view(other.active)?.title,
            })
        })
        .collect();
    tab_bar::panel()
        .show(ui, |ui| {
            TabBar {
                window: window.id,
                tabs: &views,
                active: window.active,
                drag,
                other_windows: &others,
                quotes: &env.quote_book,
                style: env.tabs.titles().style(),
                update: Some(update),
            }
            .show(ui)
        })
        .inner
}

/// Tells the window host where the window and its strip are: what a dragged tab is dropped on, and
/// the frame the next launch opens in.
fn publish_geometry(ui: &egui::Ui, env: &WindowEnv, window_id: WindowId, strip: &TabBarOutput) {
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
    env.tabs
        .windows()
        .publish_geometry(window_id, outer, inner, strip.strip, strip.scroll, state);
}

/// Applies the strip's events that are about a tab's title or colour, which belong to the tabs, or
/// about the title style, which is the app's. Returns the rest: the window host's.
fn apply_tab_bar_events(env: &WindowEnv, mut events: Vec<TabBarEvent>) -> Vec<TabBarEvent> {
    events.retain(|event| match event {
        TabBarEvent::SetCustomTitle { tab, title } => {
            env.tabs.set_custom_title(*tab, title.clone());
            false
        }
        TabBarEvent::SetLink { tab, color } => {
            env.tabs.set_link(*tab, *color);
            false
        }
        TabBarEvent::SetLinkToggles { color, toggles } => {
            // A failed write leaves the choice in force until the app quits.
            let _ = env.tabs.links().set_toggles(None, *color, *toggles);
            false
        }
        TabBarEvent::SetTitleStyle(style) => {
            // A failed write leaves the choice in force until the app quits.
            let _ = env.tabs.titles().set(None, *style);
            false
        }
        _ => true,
    });
    events
}

/// What the app has to say or ask, which only the focused window shows. The Setup Assistant goes
/// first, so what follows (a restart, a failed save, a question from a client) is drawn above it.
fn show_prompts(ctx: &egui::Context, env: &WindowEnv, update: &UpdateView, doji_open: bool) {
    if env.setup.show(ctx) == Some(Outcome::ImportTradingView) {
        env.app_actions.push(AppAction::ChooseTradingViewImport);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
    show_restart_prompt(ctx, env, update);
    show_session_save_error(ctx, &env.session_save_error);
    env.mcp_questions.show(ctx, doji_open);
}

/// Takes the focused window's keyboard shortcuts. Returns those that do what the tab strip does.
fn take_shortcuts(ui: &egui::Ui, env: &WindowEnv, window: &TabWindow) -> Vec<TabBarEvent> {
    let mut events = Vec::new();
    let mut toggle_doji = false;
    let cycle = ui.input_mut(|input| {
        // macOS reaches these two through File ▸ New Tab / Close Tab.
        if !shortcut::is_mac() && shortcut::NEW_TAB.consume(input) {
            events.push(TabBarEvent::New);
        }
        if !shortcut::is_mac() && shortcut::CLOSE_TAB.consume(input) {
            events.push(TabBarEvent::Close(window.active));
        }
        // And Settings through the app menu's Settings…
        if !shortcut::is_mac() && shortcut::OPEN_SETTINGS.consume(input) {
            events.push(TabBarEvent::OpenSettings);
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
        env.tabs.windows().cycle_window(window.id, forward);
    }
    if toggle_doji {
        env.doji.toggle(env.tabs.content(window.active).as_deref());
    }
    events
}

/// The tab showing, read again: an event of this frame may have brought another to the front.
fn show_active_tab(ui: &mut egui::Ui, env: &WindowEnv, window_id: WindowId) {
    let Some(window) = env.tabs.windows().window(window_id) else {
        return;
    };
    let Some(content) = env.tabs.content(window.active) else {
        return;
    };
    if let Some(view) = env.tabs.view(window.active) {
        set_window_title(ui.ctx(), view.title);
    }
    // Beside the watchlist, below the tab bar: the assistant, when it is docked as a sidebar.
    if env.doji.show_sidebar(ui).open_settings {
        env.app_actions
            .push(AppAction::OpenSettings(SettingsSection::Ai.into()));
    }
    ui.push_id(window.active, |ui| {
        show_tab(ui, env, window.active, &content, env.chart_info.clone());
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
            env.app_actions.push(AppAction::Quit);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        Some(kit::ConfirmOutcome::Confirmed) => {}
        Some(kit::ConfirmOutcome::Cancelled) => env.updates.dismiss_restart_prompt(),
        None => {}
    }
}

impl DegenViewApp {
    fn window_env(&self) -> WindowEnv {
        WindowEnv {
            tabs: self.tabs.shared().clone(),
            charts: self.charts.clone(),
            portfolio_host: Arc::clone(&self.portfolio),
            alert_host: Arc::clone(self.alerts.host()),
            alert_fx: self.alerts.fx_shared().clone(),
            app_actions: self.actions.clone(),
            session_save_error: self.session.error().clone(),
            updates: self.updates.clone(),
            setup: self.setup.clone(),
            mcp_questions: self.mcp.questions().clone(),
            doji: self.mcp.doji().clone(),
            alert_banner: self.alerts.banner().clone(),
            quote_book: self.quote_book.clone(),
            chart_info: self.focused_pine_target().map(|target| {
                let market = &target.instrument;
                ChartInfo {
                    title: market.source.display_symbol(&market.symbol),
                    source_name: market.source.name_beside(&market.symbol).to_owned(),
                    on: target.on,
                    construction: target.construction,
                    timeframe: target.timeframe.interval().to_owned(),
                    symbol_key: target.symbol_key,
                    instances: target.instances,
                }
            }),
        }
    }

    pub(super) fn sync_viewports(&self, ctx: &egui::Context) {
        let env = Arc::new(self.window_env());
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
            let env = Arc::clone(&env);
            let window_id = window.id;
            ctx.show_viewport_deferred(
                TabWindowHost::viewport_id(window_id),
                builder,
                move |ui, _class| {
                    show_window(ui, &env, window_id);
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
        let app_actions = self.actions.clone();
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
            if doji.show_window(ui).open_settings {
                app_actions.push(AppAction::OpenSettings(SettingsSection::Ai.into()));
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            }
        });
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
}
