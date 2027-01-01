//! The Settings window: what it shows of the rest of the app, and what it asks the app to do.

use super::AppAction;
use super::DegenViewApp;
use super::alert::AlertRegistration;
use super::commands::ActionQueue;
use super::mcp::{DojiWindow, McpQuestions};
use super::now_ms;
use super::window::raise_viewport;
use crate::host::alert::AlertHost;
use crate::host::mcp::McpHost;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::host::settings::{
    McpView, SettingsHost, SettingsHostAction, SettingsPage, SettingsServices, SettingsSnapshot,
    WebhookUses,
};
use crate::i18n::tr;
use crate::model::alert::{AlertRuntimeCommand, AlertRuntimeCommandPayload, PriceAlert};
use crate::model::webhook::EndpointId;
use crate::service::alert::background_service::BackgroundAlertService;
use crate::store::SharedStore;
use crate::ui::settings::window;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};

pub(super) use crate::host::settings::viewport_id as settings_viewport_id;

/// Opens Settings, on `page` if one is asked for. A window that is already open is raised, since
/// it may be hidden behind the tab windows.
pub(super) fn open_settings(
    host: &Mutex<SettingsHost>,
    ctx: &egui::Context,
    page: Option<SettingsPage>,
) {
    let mut host = lock(host);
    let was_open = host.is_open();
    match page {
        Some(page) => host.open_page(page),
        None => host.set_open(true),
    }
    if was_open {
        raise_viewport(ctx, settings_viewport_id());
    }
}

/// What the Settings window's callback reads and changes; made for it each frame.
///
/// The locks are taken in this order and no other: this window's host, the store, then one of the
/// alert host and the script alerts. The MCP host saves through the store itself, so it is only
/// taken alone. A frame copies what it shows of the other hosts first, each under its own lock
/// alone; draws holding the Settings host and its key forms; and carries out what was asked with
/// those let go too.
pub(super) struct SettingsWindowEnv {
    pub(super) host: Arc<Mutex<SettingsHost>>,
    pub(super) store: SharedStore,
    pub(super) services: SettingsServices,
    pub(super) alert_host: Arc<Mutex<AlertHost>>,
    pub(super) registration: AlertRegistration,
    pub(super) pine_host: Arc<Mutex<PineSubscriptionHost>>,
    pub(super) mcp_host: Arc<Mutex<McpHost>>,
    pub(super) mcp_questions: McpQuestions,
    pub(super) doji: DojiWindow,
    pub(super) app_actions: ActionQueue,
}

impl SettingsWindowEnv {
    /// One frame of the window.
    fn show(&self, ui: &mut egui::Ui) {
        if ui.input(|input| input.viewport().close_requested()) {
            lock(&self.host).set_open(false);
            // The viewport id is reused when Settings opens again.
            self.services
                .updates
                .close_review_in(settings_viewport_id());
            return;
        }
        let ctx = ui.ctx().clone();
        let snapshot = self.snapshot(now_ms());
        let actions = lock(&self.host).show(
            &ctx,
            &self.store,
            &self.services,
            &snapshot,
            |state, forms, input| window::show(ui, state, forms, input),
        );
        // A question from an MCP client is answered where the user is looking.
        if ctx.input(|input| input.viewport().focused == Some(true)) {
            self.mcp_questions.show(&ctx, false);
        }
        for action in actions {
            self.apply(action, &ctx, snapshot.now_ms);
        }
    }

    /// What the window shows that other parts of the app own. No lock is taken inside another.
    fn snapshot(&self, now_ms: i64) -> SettingsSnapshot {
        let doji = self.doji.engine();
        let scripts = lock(&self.store).pine_subscriptions_cached();
        let (notifications, health, webhook_uses) = {
            let alerts = lock(&self.alert_host);
            (
                alerts.settings().clone(),
                alerts.health().clone(),
                WebhookUses::count(&alerts.snapshot().alerts, &scripts),
            )
        };
        let mcp = McpView::of(&lock(&self.mcp_host));
        SettingsSnapshot {
            notifications,
            health,
            webhook_uses,
            mcp,
            doji,
            now_ms,
        }
    }

    /// Carries out what the Settings host left to the app.
    fn apply(&self, action: SettingsHostAction, ctx: &egui::Context, now_ms: i64) {
        match action {
            SettingsHostAction::Mcp(action) => {
                lock(&self.mcp_host).queue(action);
                ctx.request_repaint();
            }
            SettingsHostAction::UpdateNotifications(settings) => {
                let _ = lock(&self.store).enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::UpdateSettings(settings),
                    now_ms,
                ));
            }
            SettingsHostAction::QuitForUpdate => {
                // Through the same question as ⌘Q: edited scripts are asked about before the app
                // goes.
                self.app_actions.push(AppAction::Quit);
                ctx.request_repaint();
            }
            SettingsHostAction::OpenSetupAssistant => {
                self.app_actions.push(AppAction::OpenSetupAssistant);
                ctx.request_repaint();
            }
            SettingsHostAction::Restart => {
                self.app_actions.push(AppAction::Restart);
                ctx.request_repaint();
            }
            SettingsHostAction::ApplyGraphics(prefs) => {
                self.app_actions.push(AppAction::ApplyGraphics(prefs));
                // The surface is applied in the root's `logic`, which Settings' own repaint does
                // not run.
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            SettingsHostAction::OpenLoginItems => BackgroundAlertService::open_login_items(),
            SettingsHostAction::OpenNotificationSettings => {
                crate::platform::open_notification_settings();
            }
            SettingsHostAction::RetryRegistration => self.registration.retry(now_ms),
            SettingsHostAction::EndpointDeleted(id) => {
                forget_endpoint(id, &self.alert_host, &self.pine_host, &self.store, now_ms);
            }
        }
    }
}

/// Alerts, price and script, stop pointing at a webhook that no longer exists.
fn forget_endpoint(
    id: EndpointId,
    alert_host: &Mutex<AlertHost>,
    pine_host: &Mutex<PineSubscriptionHost>,
    store: &SharedStore,
    now_ms: i64,
) {
    let naming: Vec<PriceAlert> = lock(alert_host)
        .snapshot()
        .alerts
        .iter()
        .filter(|alert| alert.webhook_endpoint_ids.contains(&id))
        .cloned()
        .collect();
    let store = lock(store);
    for mut alert in naming {
        alert
            .webhook_endpoint_ids
            .retain(|endpoint| *endpoint != id);
        let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
            AlertRuntimeCommandPayload::Save {
                alert: Box::new(alert),
                baseline: None,
            },
            now_ms,
        ));
    }
    let scripts = store.pine_subscriptions_cached();
    if !scripts
        .iter()
        .any(|script| script.webhook_endpoint_ids.contains(&id))
    {
        return;
    }
    for mut script in store.pine_subscriptions() {
        if script.webhook_endpoint_ids.contains(&id)
            && let Some(revision) = script.snapshot.as_ref().map(|snapshot| snapshot.revision)
        {
            script
                .webhook_endpoint_ids
                .retain(|endpoint| *endpoint != id);
            let _ = store.update_pine_alert(&script, revision);
        }
    }
    lock(pine_host).reload(&store);
}

impl DegenViewApp {
    /// Shows the Settings window while it is open.
    pub(super) fn sync_settings_viewport(&self, ctx: &egui::Context) {
        if !lock(&self.settings_host).is_open() {
            return;
        }
        let env = SettingsWindowEnv {
            host: Arc::clone(&self.settings_host),
            store: Arc::clone(&self.store),
            services: SettingsServices {
                updates: self.updates.clone(),
                sync: self.sync.clone(),
                trading_hub: Arc::clone(&self.charts.trading_hub),
            },
            alert_host: Arc::clone(self.alerts.host()),
            registration: self.alerts.registration().clone(),
            pine_host: Arc::clone(&self.pine_host),
            mcp_host: Arc::clone(self.mcp.host()),
            mcp_questions: self.mcp.questions().clone(),
            doji: self.mcp.doji().clone(),
            app_actions: self.actions.clone(),
        };
        let builder = crate::ui::window::chrome::branded(
            egui::ViewportBuilder::default()
                .with_title(tr!("Settings"))
                .with_inner_size(window::WINDOW_SIZE)
                .with_min_inner_size(window::MIN_SIZE),
        );
        ctx.show_viewport_deferred(settings_viewport_id(), builder, move |ui, _class| {
            env.show(ui);
        });
    }

    /// Opens Settings, on `page` if one is asked for: from the macOS menu, the strip's button and
    /// Ctrl+, elsewhere, or the part of the app that leads to that page.
    pub(super) fn open_settings(&self, ctx: &egui::Context, page: Option<SettingsPage>) {
        open_settings(&self.settings_host, ctx, page);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::pine::{PineAlertSnapshot, PineAlertState, PineAlertSubscription};
    use crate::model::alert::{AlertAsset, AlertCondition};
    use crate::store::Store;
    use degenview_market_core::{DataSource, InstrumentId};

    fn price_alert(id: u64, endpoints: &[EndpointId]) -> PriceAlert {
        let market = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let mut alert = PriceAlert::new(
            AlertAsset::new(market, "BTCUSDT", "Bitcoin"),
            AlertCondition::CrossesAbove { target: 100.0 },
            1_000,
        );
        alert.id = id;
        alert.webhook_endpoint_ids = endpoints.to_vec();
        alert
    }

    fn script_alert(id: u64, endpoints: &[EndpointId]) -> PineAlertSubscription {
        PineAlertSubscription {
            id,
            workspace_id: None,
            chart_id: 1,
            instance_id: None,
            script_id: None,
            script_name: "Script".into(),
            source: "//@version=6\nindicator(\"T\")".into(),
            inputs: Default::default(),
            symbol_key: "binance:BTCUSDT".into(),
            timeframe: "1h".into(),
            source_hash: String::new(),
            note: String::new(),
            state: PineAlertState::Paused,
            created_at_ms: 1_000,
            webhook_endpoint_ids: endpoints.to_vec(),
            snapshot: Some(PineAlertSnapshot::default()),
        }
    }

    #[test]
    fn alerts_stop_naming_a_deleted_webhook_and_keep_their_others() {
        let store = Store::open_in_memory().unwrap();
        for alert in [price_alert(11, &[7, 8]), price_alert(12, &[8])] {
            let saved = AlertRuntimeCommandPayload::Save {
                alert: Box::new(alert),
                baseline: None,
            };
            store
                .enqueue_alert_command(&AlertRuntimeCommand::new(saved, 1_000))
                .unwrap();
        }
        store.insert_pine_alert(&script_alert(21, &[8, 7])).unwrap();
        store.insert_pine_alert(&script_alert(22, &[8])).unwrap();
        let mut alerts = AlertHost::load(&store, 1_000);
        alerts.drain_commands(&store, 1_000);
        let scripts = Mutex::new(PineSubscriptionHost::load(&store));

        let uses = WebhookUses::count(
            &alerts.snapshot().alerts,
            &store.pine_subscriptions_cached(),
        );
        assert_eq!((uses.of(7), uses.of(8), uses.of(9)), (2, 4, 0));

        let alerts = Mutex::new(alerts);
        let store: SharedStore = Arc::new(Mutex::new(store));
        forget_endpoint(7, &alerts, &scripts, &store, 2_000);

        let mut alerts = lock(&alerts);
        alerts.drain_commands(&lock(&store), 2_000);
        let named: Vec<_> = alerts
            .snapshot()
            .alerts
            .iter()
            .map(|alert| (alert.id, alert.webhook_endpoint_ids.clone()))
            .collect();
        assert_eq!(named, [(11, vec![8]), (12, vec![8])]);
        let scripts = lock(&scripts);
        let mut named: Vec<_> = scripts
            .subscriptions()
            .iter()
            .map(|script| (script.id, script.webhook_endpoint_ids.clone()))
            .collect();
        named.sort();
        assert_eq!(named, [(21, vec![8]), (22, vec![8])]);
    }
}
