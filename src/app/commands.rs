use super::AppAction;
use super::DegenViewApp;
use super::now_ms;
use super::tabs::TabContent;
use crate::host::tab::window::TabRequest;
use crate::host::tradingview::Start;
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::alert::{AlertRuntimeCommand, AlertRuntimeCommandPayload};
use crate::model::pine::command::NewScript;
use crate::model::tab::windows::{WindowClose, WindowId};
use crate::native_bridge::{self, NativeCommand};
use crate::pine_studio::ExitReason;
use crate::pine_studio::editor::EditAction;
use crate::ui::settings::window::SettingsSection;
use crate::ui::window::tab_bar;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};

/// What the windows ask of the app, carried out on the root window's next frame in the order it was
/// asked. Cheap to clone; every window's callback holds one. Its lock is a leaf: nothing else is
/// taken while it is held, so it can be pushed to from under any other.
#[derive(Clone, Default)]
pub(super) struct ActionQueue(Arc<Mutex<Vec<AppAction>>>);

impl ActionQueue {
    pub(super) fn push(&self, action: AppAction) {
        lock(&self.0).push(action);
    }

    pub(super) fn extend(&self, actions: impl IntoIterator<Item = AppAction>) {
        // Collected first: making an action must not run under the lock.
        let actions: Vec<_> = actions.into_iter().collect();
        lock(&self.0).extend(actions);
    }

    fn take(&self) -> Vec<AppAction> {
        std::mem::take(&mut *lock(&self.0))
    }
}

impl DegenViewApp {
    /// Carries out what was asked since the last frame: the native menu's commands, then what the
    /// windows queued, then what the tab strips asked. Tabs that closed on the way are dropped last.
    pub(super) fn process_commands(&mut self, ctx: &egui::Context) {
        self.publish_menu_state();
        for command in native_bridge::take_commands() {
            self.run_menu_command(command, ctx);
        }
        for action in self.actions.take() {
            self.run_action(action, ctx);
        }
        for request in self.tabs.windows().take_requests() {
            self.run_tab_request(request, ctx);
        }
        self.tabs.drop_closed(ctx);
    }

    /// Tells the native menu bar the language and what its Edit and File menus may do now.
    fn publish_menu_state(&self) {
        native_bridge::follow_language();
        native_bridge::set_edit_menu(
            self.with_focused_pine_studio(|pine| pine.edit_menu())
                .unwrap_or_default(),
        );
        native_bridge::set_new_script_enabled(
            self.with_focused_pine_studio(|pine| pine.can_create_script())
                .unwrap_or(false),
        );
    }

    fn run_menu_command(&mut self, command: NativeCommand, ctx: &egui::Context) {
        let open = |url| ctx.open_url(egui::OpenUrl::new_tab(url));
        match command {
            NativeCommand::NewScript => {
                self.with_focused_pine_studio(|pine| pine.new_script());
                ctx.request_repaint();
            }
            NativeCommand::EditCut => self.edit_script(EditAction::Cut, ctx),
            NativeCommand::EditCopy => self.edit_script(EditAction::Copy, ctx),
            NativeCommand::EditPaste => self.edit_script(EditAction::Paste, ctx),
            NativeCommand::GoToDefinition => self.edit_script(EditAction::GoToDefinition, ctx),
            NativeCommand::RenameSymbol => self.edit_script(EditAction::Rename, ctx),
            NativeCommand::NewTab => {
                let window = self.tabs.windows().focused_window();
                self.add_tab(window);
            }
            NativeCommand::CloseTab => {
                if let Some(tab) = self.tabs.windows().focused_tab() {
                    self.tabs.request_close(ctx, tab);
                }
            }
            NativeCommand::MoveTabToNewWindow => self.tabs.windows().detach_active(),
            NativeCommand::MergeAllWindows => self.tabs.windows().merge_all(),
            NativeCommand::SelectNextTab => {
                self.tabs.windows().cycle(true);
            }
            NativeCommand::SelectPreviousTab => {
                self.tabs.windows().cycle(false);
            }
            NativeCommand::OpenSettings => self.open_settings(ctx, None),
            NativeCommand::CheckForUpdates => {
                self.open_settings(ctx, Some(SettingsSection::About.into()));
                self.updates.check_now(ctx);
            }
            NativeCommand::OpenPineStudio => self.open_pine(ctx),
            NativeCommand::OpenPortfolio => self.open_portfolio(ctx),
            NativeCommand::ToggleDoji => {
                let front = self.tabs.content(self.tabs.focused_tab());
                self.mcp.doji().toggle(front.as_deref());
                ctx.request_repaint();
            }
            NativeCommand::ImportTradingView => self.import_tradingview(Start::Welcome, ctx),
            NativeCommand::OpenSetupAssistant => self.open_setup_assistant(ctx),
            NativeCommand::OpenDocs => open(tab_bar::DOCS_URL),
            NativeCommand::OpenGitHub => open(tab_bar::GITHUB_URL),
            NativeCommand::OpenCoffee => open(tab_bar::COFFEE_URL),
            NativeCommand::Quit => self.request_quit(ctx),
            NativeCommand::SaveCurrentLayout => self.save_focused_tab(ctx),
        }
    }

    fn edit_script(&self, action: EditAction, ctx: &egui::Context) {
        self.with_focused_pine_studio(|pine| pine.edit_command(action));
        ctx.request_repaint();
    }

    /// File ▸ Save (⌘S) belongs to the focused tab: a chart saves its layout, the Pine Studio saves
    /// the script open in its editor.
    fn save_focused_tab(&self, ctx: &egui::Context) {
        let focused = self.tabs.focused_tab();
        for tab in self.tabs.slots() {
            let Ok(mut content) = tab.content.lock() else {
                continue;
            };
            match &mut *content {
                TabContent::Chart(workspace) if workspace.id() == focused => {
                    workspace.save_layout(ctx);
                    break;
                }
                TabContent::Pine(pine) if pine.id() == focused => {
                    pine.request_save();
                    ctx.request_repaint();
                    break;
                }
                _ => {}
            }
        }
    }

    fn run_action(&mut self, action: AppAction, ctx: &egui::Context) {
        match action {
            AppAction::Quit => self.request_quit(ctx),
            AppAction::Restart => {
                self.reopen_on_exit = true;
                self.request_quit(ctx);
            }
            // The next script window with edits asks in turn; none left, and it quits.
            AppAction::QuitDecided { proceed: true } => self.request_quit(ctx),
            AppAction::QuitDecided { proceed: false } => self.call_off_quit(),
            AppAction::OpenPortfolio => self.open_portfolio(ctx),
            AppAction::OpenPine => self.open_pine(ctx),
            AppAction::ScriptsImported => self.sync.note_scripts_changed(),
            AppAction::ChooseTradingViewImport => self.import_tradingview(Start::Choose, ctx),
            AppAction::OpenSetupAssistant => self.open_setup_assistant(ctx),
            AppAction::OpenPineSource(target) => self.open_pine_source(ctx, &target),
            AppAction::OpenSettings(page) => self.open_settings(ctx, Some(page)),
            // Unlike the other pages, without raising a Settings window that is already open.
            AppAction::OpenWebhookSettings => {
                lock(&self.settings_host).open_page(SettingsSection::Webhooks.into());
            }
            AppAction::ApplyGraphics(prefs) => {
                self.graphics_prefs = prefs;
                ctx.request_repaint();
            }
            AppAction::OpenAlerts => self.alerts.open_window(ctx),
            AppAction::OpenFinancials(instrument, place) => {
                self.financials.open(ctx, instrument, place);
            }
            AppAction::SavePriceAlert { alert, baseline } => {
                self.alerts
                    .registration()
                    .commit(&lock(&self.store), alert, baseline, now_ms());
            }
            AppAction::SetAlertState { id, state } => {
                self.command_alerts(AlertRuntimeCommandPayload::SetState {
                    id,
                    state,
                    baseline: None,
                });
            }
            AppAction::MoveAlert { alert, baseline } => {
                self.command_alerts(AlertRuntimeCommandPayload::Save { alert, baseline });
            }
            AppAction::DeleteAlert(id) => {
                self.command_alerts(AlertRuntimeCommandPayload::Delete(id));
            }
            AppAction::SavePineAlert(subscription) => self.save_pine_alert(&subscription, ctx),
            AppAction::OpenPineAlertChart {
                symbol_key,
                timeframe,
            } => self.open_alert_chart(&symbol_key, &timeframe, ctx),
            AppAction::OpenWatchlistInNewTab(item) => self.add_watchlist_tab(item, ctx),
            AppAction::AddPineScript {
                script_id,
                name,
                source,
            } => {
                let script = NewScript::new(script_id, &name, &source);
                // A script that asks for clicks has to be seen to be answered.
                if let Some(tab) = self.tabs.add_script(script) {
                    self.tabs.show(ctx, tab);
                }
            }
        }
    }

    /// Queues a change for whichever process runs the price alerts.
    fn command_alerts(&self, change: AlertRuntimeCommandPayload) {
        let _ =
            lock(&self.store).enqueue_alert_command(&AlertRuntimeCommand::new(change, now_ms()));
    }

    fn save_pine_alert(&self, subscription: &PineAlertSubscription, ctx: &egui::Context) {
        let store = lock(&self.store);
        match store.insert_pine_alert(subscription) {
            Ok(()) => self
                .alerts
                .registration()
                .enable_monitoring(&store, now_ms()),
            Err(error) => {
                drop(store);
                self.alerts.show_save_error(ctx, error);
            }
        }
    }

    fn run_tab_request(&mut self, request: TabRequest, ctx: &egui::Context) {
        match request {
            TabRequest::New(window) => {
                self.add_tab(Some(window));
            }
            TabRequest::Close(tab) => self.tabs.request_close(ctx, tab),
            TabRequest::OpenSettings => self.open_settings(ctx, None),
            TabRequest::CloseWindow(window) => self.close_window(window, ctx),
        }
    }

    fn close_window(&mut self, window: WindowId, ctx: &egui::Context) {
        match self.tabs.windows().close_window(window) {
            WindowClose::Quit => self.request_quit(ctx),
            WindowClose::CloseTabs => {
                for tab in self.tabs.windows().tabs_of(window) {
                    self.tabs.request_close(ctx, tab);
                }
            }
        }
    }

    pub(super) fn request_quit(&mut self, ctx: &egui::Context) {
        let asking =
            self.tabs
                .slots()
                .iter()
                .find_map(|tab| match &mut *tab.content.lock().ok()? {
                    TabContent::Pine(pine) => pine.begin_exit(ExitReason::Quit).then(|| pine.id()),
                    _ => None,
                });
        match asking {
            Some(id) => self.tabs.show(ctx, id),
            None => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close),
        }
    }

    /// Cancel or a failed save: the quit stays off and no window keeps asking.
    fn call_off_quit(&mut self) {
        // A restart was waiting on this quit; the app keeps running, so it must not start again
        // when it exits some other time.
        self.updates.disarm_relaunch();
        self.reopen_on_exit = false;
        for tab in self.tabs.slots() {
            if let Ok(mut content) = tab.content.lock()
                && let TabContent::Pine(pine) = &mut *content
            {
                pine.cancel_exit();
            }
        }
    }
}
