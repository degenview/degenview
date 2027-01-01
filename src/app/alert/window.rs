//! The Alerts window and its price and Pine alert editors.

use super::fx::SharedFxRates;
use super::registration::AlertRegistration;
use crate::app::AppAction;
use crate::app::commands::ActionQueue;
use crate::app::settings_window::open_settings;
use crate::app::window::{keep_live, raise_viewport};
use crate::clock::now_ms;
use crate::host::alert::AlertHost;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::host::settings::{SettingsHost, SettingsPage};
use crate::i18n::tr;
use crate::model::alert::pine::{PineAlertState, PineAlertSubscription};
use crate::model::alert::{
    AlertId, AlertRuntimeCommand, AlertRuntimeCommandPayload, AlertState, PriceAlert, PriceUnit,
};
use crate::model::watchlist::quote::Freshness;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::{SharedStore, Store};
use crate::ui::alert::center::{
    self, AlertCenterAction, AlertCenterInput, AlertCenterState, QuoteSummary,
};
use crate::ui::alert::editor::{self, PriceAlertEditorOutcome, PriceAlertEditorState};
use crate::ui::alert::pine_editor::{
    self, PineAlertEditorOutcome, PineAlertEditorState, PineAlertMarket,
};
use crate::ui::alert::script_list::ScriptAlertRow;
use crate::ui::settings::market_data::Service;
use crate::ui::settings::window::SettingsSection;
use degenview_market_core::{DataSource, lock::lock};
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The Alerts window's viewport.
pub(in crate::app) fn alerts_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-alerts")
}

/// The script alert editor's window.
pub(in crate::app) fn script_editor_viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-script-alert-editor")
}

/// What the Alerts window keeps across frames.
#[derive(Default)]
struct AlertsWindowState {
    /// Where the editor's window opened: centred on the Alerts window, and kept from then on so
    /// it does not follow it around.
    editor_position: Option<egui::Pos2>,
    /// Whether the Alerts window had the focus the frame before.
    was_focused: bool,
    /// The centre's tab, search and dialogs.
    center: AlertCenterState,
    /// The price-alert editor its Edit opened.
    editor: Option<PriceAlertEditorState>,
    script_editor: Option<ScriptEditor>,
    action_error: Option<String>,
}

struct ScriptEditor {
    state: PineAlertEditorState,
    resume_on_save: bool,
    /// Compare the old definition before replacing a legacy row. New alerts have no original.
    original: Option<PineAlertSubscription>,
}

/// Whether the Alerts window is open, and what it keeps across frames. Cheap to clone; its
/// viewport callback holds one. The app thread and the callback both run on the main thread, one
/// after the other, so the state's one lock is never contended.
#[derive(Clone, Default)]
pub(super) struct AlertsWindow {
    open: Arc<AtomicBool>,
    state: Arc<Mutex<AlertsWindowState>>,
}

impl AlertsWindow {
    /// Opens the window, or raises it when it is already open.
    pub(super) fn open(&self, ctx: &egui::Context) {
        if self.open.swap(true, Ordering::AcqRel) {
            raise_viewport(ctx, alerts_viewport_id());
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    /// The editor open in the window prices its alert in a currency other than the dollar.
    pub(super) fn editor_needs_fx_rates(&self) -> bool {
        self.state.lock().is_ok_and(|state| {
            state
                .editor
                .as_ref()
                .is_some_and(|editor| editor.draft.needs_fx_rates())
        })
    }

    pub(super) fn set_error(&self, error: String) {
        lock(&self.state).action_error = Some(error);
    }
}

/// What the Alerts window's callback reads and changes; cloned into it each frame.
///
/// The locks are taken in this order and no other: the window's state, the store, then one of the
/// alert host, the script alerts and the registration, never two of those together. The Settings host is taken with neither the
/// store nor another host held.
#[derive(Clone)]
pub(super) struct AlertsWindowEnv {
    pub(super) window: AlertsWindow,
    pub(super) alert_host: Arc<Mutex<AlertHost>>,
    pub(super) registration: AlertRegistration,
    pub(super) fx: SharedFxRates,
    pub(super) store: SharedStore,
    pub(super) quote_book: WatchlistQuoteBook,
    pub(super) quote_coordinator: WatchlistQuoteCoordinator,
    pub(super) settings_host: Arc<Mutex<SettingsHost>>,
    pub(super) pine_host: Arc<Mutex<PineSubscriptionHost>>,
    pub(super) app_actions: ActionQueue,
    pub(super) market: Option<PineAlertMarket>,
}

/// Shows the Alerts window (the caller checked it is open).
pub(super) fn sync_viewport(ctx: &egui::Context, env: AlertsWindowEnv) {
    let builder = crate::ui::window::chrome::branded(
        egui::ViewportBuilder::default()
            .with_title(tr!("Alerts"))
            .with_inner_size([880.0, 600.0])
            .with_min_inner_size([760.0, 480.0]),
    );
    let editor = script_editor_window(ctx, &env.window);
    let for_editor = env.clone();
    ctx.show_viewport_deferred(alerts_viewport_id(), builder, move |ui, _class| {
        show(ui, &env);
    });
    // The script alert editor is a window of its own over the Alerts window: its two columns
    // need more room than a small Alerts window has.
    if let Some(builder) = editor {
        ctx.show_viewport_deferred(script_editor_viewport_id(), builder, move |ui, _class| {
            show_script_editor_window(ui, &for_editor);
        });
    }
}

/// The builder of the editor's window while an editor is open, centred over the Alerts window
/// the first time.
fn script_editor_window(
    ctx: &egui::Context,
    window: &AlertsWindow,
) -> Option<egui::ViewportBuilder> {
    let mut state = lock(&window.state);
    let Some(editor) = &state.script_editor else {
        state.editor_position = None;
        return None;
    };
    let [width, height] = pine_editor::window_size(&editor.state);
    let title = pine_editor::window_title(&editor.state);
    if state.editor_position.is_none() {
        state.editor_position = ctx
            .input_for(alerts_viewport_id(), |input| input.viewport().outer_rect)
            .map(|alerts| alerts.center() - egui::vec2(width, height) / 2.0);
    }
    let mut builder = crate::ui::window::chrome::branded(
        egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([width, height])
            .with_min_inner_size(pine_editor::MIN_WINDOW),
    );
    if let Some(position) = state.editor_position {
        builder = builder.with_position(position);
    }
    Some(builder)
}

/// One frame of the script alert editor's window.
fn show_script_editor_window(ui: &mut egui::Ui, env: &AlertsWindowEnv) {
    let mut window = lock(&env.window.state);
    if ui.input(|input| input.viewport().close_requested()) {
        window.script_editor = None;
    } else {
        show_script_editor(ui, &mut window, env);
    }
    if window.script_editor.is_none() {
        // The app stops asking for this window on its next frame.
        ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// One frame of the Alerts window.
///
/// Only the UI thread takes the window state. The store is let go before an editor is drawn, which
/// can read the store itself while it draws the symbol picker.
pub(super) fn show(ui: &mut egui::Ui, env: &AlertsWindowEnv) {
    if ui.input(|input| input.viewport().close_requested()) {
        env.window.open.store(false, Ordering::Release);
        note_active(env, false);
        return;
    }
    // Alerts load, fire and fail, and their prices move, on threads that know no window.
    keep_live(ui.ctx());
    let focused = ui.input(|input| input.viewport().focused.unwrap_or(false));
    note_active(env, focused);
    let mut window = lock(&env.window.state);
    // With the editor open this window waits for it, as it did when the editor was a sheet over
    // it: coming back to this window brings the editor to the front again.
    if window.script_editor.is_some() && focused && !window.was_focused {
        raise_viewport(ui.ctx(), script_editor_viewport_id());
    }
    window.was_focused = focused;
    for action in show_center(ui, &mut window, env) {
        apply_center_action(action, ui.ctx(), &mut window, env);
    }
    show_price_editor(ui.ctx(), &mut window.editor, env);
}

/// Tells the alert host whether the person is looking at this window, where what fired is listed.
fn note_active(env: &AlertsWindowEnv, active: bool) {
    let store = lock(&env.store);
    lock(&env.alert_host).set_alerts_window_active(active, &store, now_ms());
}

/// Draws the lists and returns what was asked of them. Holds the store and then the alert host
/// while it draws: the rows read both.
fn show_center(
    ui: &mut egui::Ui,
    window: &mut AlertsWindowState,
    env: &AlertsWindowEnv,
) -> Vec<AlertCenterAction> {
    let store = lock(&env.store);
    let script_alerts = script_rows(&store, &lock(&env.pine_host));
    let script_history = store.pine_alert_history_cached();
    let muted = store.muted_alerts_cached();
    let service_state = env.registration.service_state();
    let host = lock(&env.alert_host);
    let snapshot = host.snapshot();
    let input = AlertCenterInput {
        load_error: host.load_error(),
        action_error: window.action_error.as_deref(),
        script_history: &script_history,
        alerts: &snapshot.alerts,
        history: &snapshot.history,
        health: &snapshot.health,
        service_state,
        quote: &|key| {
            let quote = env.quote_book.get_by_key(key)?;
            Some(QuoteSummary {
                price: quote.last?,
                unit: PriceUnit::Quote,
                fresh: quote.freshness == Freshness::Live,
            })
        },
        webhook_summary: &|event_id| store.webhook_delivery_summary(event_id),
        script_alerts: &script_alerts,
        muted: &muted,
        sync_enabled: store.sync_enabled(),
        now_ms: now_ms(),
        utc_offset: crate::model::timezone::effective_offset_secs,
    };
    let editor_open = window.script_editor.is_some();
    ui.add_enabled_ui(!editor_open, |ui| {
        center::show(ui, &mut window.center, &input)
    })
    .inner
}

fn script_rows(store: &Store, pine: &PineSubscriptionHost) -> Vec<ScriptAlertRow> {
    store
        .pine_subscriptions_cached()
        .iter()
        .map(|subscription| {
            ScriptAlertRow::from_subscription(
                subscription,
                pine.data_status(subscription.id).as_ref(),
                pine.failure(subscription.id).as_ref(),
            )
        })
        .collect()
}

fn apply_center_action(
    action: AlertCenterAction,
    ctx: &egui::Context,
    window: &mut AlertsWindowState,
    env: &AlertsWindowEnv,
) {
    match action {
        AlertCenterAction::Delete(id) => command(env, AlertRuntimeCommandPayload::Delete(id)),
        AlertCenterAction::ClearHistory => {
            if let Err(error) = clear_history(&lock(&env.store)) {
                window.action_error = Some(error.to_string());
            }
        }
        AlertCenterAction::SetEvaluateHere(id, watch) => {
            set_evaluate_here(&lock(&env.store), id, watch);
        }
        AlertCenterAction::Toggle(id) => toggle(id, env),
        AlertCenterAction::CreateScript => {
            window.script_editor = Some(ScriptEditor {
                state: PineAlertEditorState::from_library(env.store.clone(), env.market.clone()),
                original: None,
                resume_on_save: false,
            });
        }
        AlertCenterAction::EditScript(id)
        | AlertCenterAction::DuplicateScript(id)
        | AlertCenterAction::UpdateScript(id)
        | AlertCenterAction::ToggleScript(id, _)
        | AlertCenterAction::OpenScriptChart(id)
        | AlertCenterAction::DeleteScript(id, _) => {
            if let Err(error) = apply_script_action(action, id, window, env) {
                window.action_error = Some(error);
            }
        }
        AlertCenterAction::DismissError => window.action_error = None,
        // The Windows note names Windows Settings; DegenView's own page has no way there.
        AlertCenterAction::OpenNotificationSettings if cfg!(windows) => {
            crate::platform::open_notification_settings();
        }
        // On macOS the Notifications page shows the permission and leads to System Settings.
        AlertCenterAction::OpenNotificationSettings => {
            open_settings(&env.settings_host, ctx, None);
        }
        AlertCenterAction::Edit(id) => {
            if let Some(alert) = find_alert(id, env) {
                let editor = PriceAlertEditorState::new(alert.asset.clone(), Some(alert));
                window.editor = Some(editor);
            }
        }
        AlertCenterAction::Duplicate(id) => duplicate(id, env),
    }
}

/// Queues a change for whichever process runs the price alerts.
fn command(env: &AlertsWindowEnv, change: AlertRuntimeCommandPayload) {
    let _ = lock(&env.store).enqueue_alert_command(&AlertRuntimeCommand::new(change, now_ms()));
}

fn find_alert(id: AlertId, env: &AlertsWindowEnv) -> Option<PriceAlert> {
    lock(&env.alert_host)
        .snapshot()
        .alerts
        .iter()
        .find(|alert| alert.id == id)
        .cloned()
}

fn clear_history(store: &Store) -> rusqlite::Result<()> {
    store.in_transaction(|| {
        store.clear_pine_alert_history()?;
        store.enqueue_alert_command(&AlertRuntimeCommand::new(
            AlertRuntimeCommandPayload::ClearHistory,
            now_ms(),
        ))
    })
}

/// Whether this computer watches the alert, which is its own choice and not synced.
fn set_evaluate_here(store: &Store, id: AlertId, watch: bool) {
    let key = id.to_string();
    let origin = store
        .alert_local(&key)
        .ok()
        .flatten()
        .map_or_else(|| "local".to_owned(), |(_, origin)| origin);
    let _ = store.set_alert_local(&key, watch, &origin);
}

fn toggle(id: AlertId, env: &AlertsWindowEnv) {
    let Some(alert) = find_alert(id, env) else {
        return;
    };
    let state = match alert.state {
        AlertState::Active => AlertState::Paused,
        _ => AlertState::Active,
    };
    command(
        env,
        AlertRuntimeCommandPayload::SetState {
            id,
            state,
            baseline: None,
        },
    );
}

/// A copy of the rule, saved at once as a new, active alert.
fn duplicate(id: AlertId, env: &AlertsWindowEnv) {
    let Some(original) = find_alert(id, env) else {
        return;
    };
    let rate = env
        .fx
        .with(|rates| original.unit.rate(&original.asset, rates))
        .flatten();
    let baseline = env
        .quote_book
        .get_by_key(&original.asset.key())
        .and_then(|quote| quote.last)
        .zip(rate)
        .map(|(last, rate)| last * rate);
    command(
        env,
        AlertRuntimeCommandPayload::Save {
            alert: Box::new(original.duplicate(now_ms())),
            baseline,
        },
    );
}

/// The price-alert editor over the window, while one is open.
fn show_price_editor(
    ctx: &egui::Context,
    slot: &mut Option<PriceAlertEditorState>,
    env: &AlertsWindowEnv,
) {
    if let Some(state) = slot
        && show_open_price_editor(ctx, state, env)
    {
        *slot = None;
    }
    if slot.is_none() {
        env.quote_coordinator
            .release(editor::ALERTS_WINDOW_QUOTE_OWNER);
    }
}

/// Draws the editor and carries out its answer. True when it is done with.
fn show_open_price_editor(
    ctx: &egui::Context,
    state: &mut PriceAlertEditorState,
    env: &AlertsWindowEnv,
) -> bool {
    let rates = env.fx.with(Clone::clone).unwrap_or_default();
    env.quote_coordinator.set_demand(
        editor::ALERTS_WINDOW_QUOTE_OWNER,
        vec![state.draft.asset().instrument.clone()],
        true,
    );
    state.feed_from_book(&env.quote_book, &rates);
    let endpoints = lock(&env.store).webhook_endpoints_cached();
    let now = now_ms();
    match editor::show(ctx, state, &endpoints, now) {
        Some(PriceAlertEditorOutcome::Save(alert)) => {
            let baseline = state.draft.current_price();
            env.registration
                .commit(&lock(&env.store), alert, baseline, now);
            true
        }
        Some(PriceAlertEditorOutcome::Cancel) => true,
        Some(PriceAlertEditorOutcome::OpenWebhookSettings) => {
            // Without raising a Settings window that is already open.
            lock(&env.settings_host).open_page(SettingsSection::Webhooks.into());
            false
        }
        None => false,
    }
}

fn apply_script_action(
    action: AlertCenterAction,
    id: u64,
    window: &mut AlertsWindowState,
    env: &AlertsWindowEnv,
) -> Result<(), String> {
    let mut alert = lock(&env.store)
        .pine_alert(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(pine_conflict)?;
    let revision = alert.snapshot.as_ref().map(|snapshot| snapshot.revision);
    match action {
        AlertCenterAction::OpenScriptChart(_) => {
            env.app_actions.push(AppAction::OpenPineAlertChart {
                symbol_key: alert.symbol_key,
                timeframe: alert.timeframe,
            });
        }
        AlertCenterAction::DeleteScript(_, expected) => {
            pine_write(lock(&env.store).delete_pine_alert(id, expected))?;
        }
        AlertCenterAction::DuplicateScript(_) => {
            window.script_editor = Some(ScriptEditor {
                state: PineAlertEditorState::for_duplicate(env.store.clone(), &alert),
                original: None,
                resume_on_save: false,
            });
        }
        AlertCenterAction::ToggleScript(_, expected) if expected != revision => {
            return Err(pine_conflict());
        }
        AlertCenterAction::ToggleScript(_, Some(revision)) => {
            let now = now_ms();
            if !alert.is_active()
                && alert
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.expires_at_ms)
                    .is_some_and(|expires_at| expires_at <= now)
            {
                window.script_editor = Some(ScriptEditor {
                    state: PineAlertEditorState::for_edit(env.store.clone(), &alert),
                    original: Some(alert),
                    resume_on_save: true,
                });
            } else {
                alert.state = if alert.is_active() {
                    PineAlertState::Paused
                } else {
                    PineAlertState::Active
                };
                let store = lock(&env.store);
                pine_write(store.update_pine_alert(&alert, revision))?;
                if alert.is_active() {
                    env.registration.enable_monitoring(&store, now);
                }
            }
        }
        AlertCenterAction::EditScript(_)
        | AlertCenterAction::ToggleScript(_, None)
        | AlertCenterAction::UpdateScript(_) => {
            let mut state = PineAlertEditorState::for_edit(env.store.clone(), &alert);
            if matches!(action, AlertCenterAction::UpdateScript(_)) {
                state.use_latest_script();
            }
            window.script_editor = Some(ScriptEditor {
                state,
                original: Some(alert),
                resume_on_save: false,
            });
        }
        _ => unreachable!("only script actions reach this handler"),
    }
    Ok(())
}

fn show_script_editor(ui: &mut egui::Ui, window: &mut AlertsWindowState, env: &AlertsWindowEnv) {
    let Some(editor) = window.script_editor.as_mut() else {
        return;
    };
    let endpoints = lock(&env.store).webhook_endpoints_cached();
    match pine_editor::show_window(ui, &mut editor.state, &endpoints) {
        Some(PineAlertEditorOutcome::Save(mut alert)) => {
            let now = now_ms();
            if editor.resume_on_save {
                if alert
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.expires_at_ms)
                    .is_some_and(|expires_at| expires_at <= now)
                {
                    editor.state.set_save_error(
                        tr!("Choose a new expiration before resuming the alert.").to_owned(),
                    );
                    return;
                }
                alert.state = PineAlertState::Active;
            }
            let store = lock(&env.store);
            let result = match &editor.original {
                Some(original) => match &original.snapshot {
                    Some(snapshot) => {
                        pine_write(store.update_pine_alert(&alert, snapshot.revision))
                    }
                    None => {
                        if matches!(
                            alert.state,
                            PineAlertState::ScriptChanged | PineAlertState::ScriptDeleted
                        ) {
                            alert.state = PineAlertState::Paused;
                        }
                        pine_write(store.review_pine_alert(original, &alert))
                    }
                },
                None => store
                    .insert_pine_alert(&alert)
                    .map_err(|error| error.to_string()),
            };
            match result {
                Ok(()) => {
                    if alert.is_active()
                        && editor.original.as_ref().is_none_or(|original| {
                            original.snapshot.is_none() || !original.is_active()
                        })
                    {
                        env.registration.enable_monitoring(&store, now);
                    }
                    window.script_editor = None;
                    window.action_error = None;
                }
                Err(error) => editor.state.set_save_error(error),
            }
        }
        Some(PineAlertEditorOutcome::Cancel) => window.script_editor = None,
        Some(PineAlertEditorOutcome::OpenWebhookSettings) => {
            let page = SettingsSection::Webhooks.into();
            open_settings(&env.settings_host, ui.ctx(), Some(page));
        }
        Some(PineAlertEditorOutcome::OpenMarketSettings(source)) => {
            open_settings(&env.settings_host, ui.ctx(), market_settings(source));
        }
        None => {}
    }
}

/// The page where `source` is set up, for one that has such a page.
fn market_settings(source: DataSource) -> Option<SettingsPage> {
    let service = match source {
        DataSource::Alpaca => Service::Alpaca,
        DataSource::Oanda => Service::Oanda,
        DataSource::Tiingo => Service::Tiingo,
        DataSource::Bitpanda => Service::Bitpanda,
        DataSource::TwelveData => Service::TwelveData,
        _ => return None,
    };
    Some(service.into())
}

fn pine_write(result: rusqlite::Result<bool>) -> Result<(), String> {
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(pine_conflict()),
        Err(error) => Err(error.to_string()),
    }
}

fn pine_conflict() -> String {
    tr!("This alert changed or was removed. Reopen it and try again.").to_owned()
}
