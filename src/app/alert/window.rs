//! The Alerts window and its price and Pine alert editors.

use super::fx::SharedFxRates;
use super::registration::AlertRegistration;
use crate::app::AppAction;
use crate::app::window::{keep_live, raise_viewport, settings_viewport_id};
use crate::clock::now_ms;
use crate::host::alert::AlertHost;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::host::settings::SettingsHost;
use crate::i18n::tr;
use crate::model::alert::pine::{PineAlertState, PineAlertSubscription};
use crate::model::alert::{AlertRuntimeCommand, AlertRuntimeCommandPayload, AlertState, PriceUnit};
use crate::model::watchlist::quote::Freshness;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::ui::alert::center::{
    self, AlertCenterAction, AlertCenterInput, AlertCenterState, QuoteSummary,
};
use crate::ui::alert::editor::{self, PriceAlertEditorOutcome, PriceAlertEditorState};
use crate::ui::alert::pine_editor::{
    self, PineAlertEditorOutcome, PineAlertEditorState, PineAlertMarket,
};
use crate::ui::alert::script_list::ScriptAlertRow;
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
    pub(super) app_actions: Arc<Mutex<Vec<AppAction>>>,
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
/// Only the UI thread takes the window state. Release the store before invoking an editor, which
/// can read the store while it draws the symbol picker.
pub(super) fn show(ui: &mut egui::Ui, env: &AlertsWindowEnv) {
    if ui.input(|input| input.viewport().close_requested()) {
        env.window.open.store(false, Ordering::Release);
        if let Ok(store) = env.store.lock()
            && let Ok(mut host) = env.alert_host.lock()
        {
            host.set_alerts_window_active(false, &store, now_ms());
        }
        return;
    }
    // Alerts load, fire and fail, and their prices move, on threads that know no window.
    keep_live(ui.ctx());
    let store = lock(&env.store);
    if let Ok(mut host) = env.alert_host.lock() {
        let focused = ui.input(|input| input.viewport().focused.unwrap_or(false));
        host.set_alerts_window_active(focused, &store, now_ms());
    }
    let mut window = lock(&env.window.state);
    let window = &mut *window;
    // With the editor open this window waits for it, as it did when the editor was a sheet over
    // it: coming back to this window brings the editor to the front again.
    let editor_open = window.script_editor.is_some();
    let focused = ui.input(|input| input.viewport().focused.unwrap_or(false));
    if editor_open && focused && !window.was_focused {
        raise_viewport(ui.ctx(), script_editor_viewport_id());
    }
    window.was_focused = focused;
    let script_alerts: Vec<ScriptAlertRow> = {
        let pine = lock(&env.pine_host);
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
    };
    let script_history = store.pine_alert_history_cached();
    let muted = store.muted_alerts_cached();
    let sync_enabled = store.sync_enabled();
    let actions = if let Ok(host) = env.alert_host.lock() {
        let snapshot = host.snapshot();
        let input = AlertCenterInput {
            load_error: host.load_error(),
            action_error: window.action_error.as_deref(),
            script_history: &script_history,
            alerts: &snapshot.alerts,
            history: &snapshot.history,
            health: &snapshot.health,
            service_state: env.registration.service_state(),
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
            sync_enabled,
            now_ms: now_ms(),
            utc_offset: crate::model::timezone::effective_offset_secs,
        };
        ui.add_enabled_ui(!editor_open, |ui| {
            center::show(ui, &mut window.center, &input)
        })
        .inner
    } else {
        Vec::new()
    };
    drop(store);
    for action in actions {
        match action {
            AlertCenterAction::Delete(id) => {
                let _ = lock(&env.store).enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::Delete(id),
                    now_ms(),
                ));
            }
            AlertCenterAction::ClearHistory => {
                let store = lock(&env.store);
                let result: rusqlite::Result<()> = store.in_transaction(|| {
                    store.clear_pine_alert_history()?;
                    store.enqueue_alert_command(&AlertRuntimeCommand::new(
                        AlertRuntimeCommandPayload::ClearHistory,
                        now_ms(),
                    ))
                });
                if let Err(error) = result {
                    window.action_error = Some(error.to_string());
                }
            }
            AlertCenterAction::SetEvaluateHere(id, watch) => {
                let store = lock(&env.store);
                let key = id.to_string();
                let origin = store
                    .alert_local(&key)
                    .ok()
                    .flatten()
                    .map_or_else(|| "local".to_owned(), |(_, origin)| origin);
                let _ = store.set_alert_local(&key, watch, &origin);
            }
            AlertCenterAction::Toggle(id) => {
                let store = lock(&env.store);
                if let Ok(host) = env.alert_host.lock() {
                    let state = host
                        .snapshot()
                        .alerts
                        .iter()
                        .find(|alert| alert.id == id)
                        .map(|alert| match alert.state {
                            AlertState::Active => AlertState::Paused,
                            _ => AlertState::Active,
                        });
                    if let Some(state) = state {
                        let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
                            AlertRuntimeCommandPayload::SetState {
                                id,
                                state,
                                baseline: None,
                            },
                            now_ms(),
                        ));
                    }
                }
            }
            AlertCenterAction::CreateScript => {
                window.script_editor = Some(ScriptEditor {
                    state: PineAlertEditorState::from_library(
                        env.store.clone(),
                        env.market.clone(),
                    ),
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
                if let Ok(mut host) = env.settings_host.lock() {
                    if host.is_open() {
                        raise_viewport(ui.ctx(), settings_viewport_id());
                    }
                    host.set_open(true);
                }
            }
            AlertCenterAction::Edit(id) => {
                if let Ok(host) = env.alert_host.lock()
                    && let Some(alert) = host.snapshot().alerts.iter().find(|alert| alert.id == id)
                {
                    let editor =
                        PriceAlertEditorState::new(alert.asset.clone(), Some(alert.clone()));
                    window.editor = Some(editor);
                }
            }
            AlertCenterAction::Duplicate(id) => {
                // A copy of the rule, saved at once as a new, active alert.
                let original = env.alert_host.lock().ok().and_then(|host| {
                    host.snapshot()
                        .alerts
                        .iter()
                        .find(|alert| alert.id == id)
                        .cloned()
                });
                if let Some(original) = original {
                    let now = now_ms();
                    let copy = original.duplicate(now);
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
                    let _ = lock(&env.store).enqueue_alert_command(&AlertRuntimeCommand::new(
                        AlertRuntimeCommandPayload::Save {
                            alert: Box::new(copy),
                            baseline,
                        },
                        now,
                    ));
                }
            }
        }
    }
    // Price-alert editor window.
    let slot = &mut window.editor;
    let mut finished = false;
    if let Some(state) = slot.as_mut() {
        let rates = env.fx.with(Clone::clone).unwrap_or_default();
        env.quote_coordinator.set_demand(
            editor::ALERTS_WINDOW_QUOTE_OWNER,
            vec![state.draft.asset().instrument.clone()],
            true,
        );
        state.feed_from_book(&env.quote_book, &rates);
        let endpoints = lock(&env.store).webhook_endpoints_cached();
        let now = now_ms();
        match editor::show(ui.ctx(), state, &endpoints, now) {
            Some(PriceAlertEditorOutcome::Save(alert)) => {
                let baseline = state.draft.current_price();
                env.registration
                    .commit(&lock(&env.store), alert, baseline, now);
                finished = true;
            }
            Some(PriceAlertEditorOutcome::Cancel) => finished = true,
            Some(PriceAlertEditorOutcome::OpenWebhookSettings) => {
                if let Ok(mut host) = env.settings_host.lock() {
                    host.open_webhooks();
                }
            }
            None => {}
        }
    }
    if finished {
        *slot = None;
    }
    if slot.is_none() {
        env.quote_coordinator
            .release(editor::ALERTS_WINDOW_QUOTE_OWNER);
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
            lock(&env.app_actions).push(AppAction::OpenPineAlertChart {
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
    let (endpoints, alerts) = {
        let store = lock(&env.store);
        (
            store.webhook_endpoints_cached(),
            store.pine_subscriptions_cached(),
        )
    };
    match pine_editor::show_window(ui, &mut editor.state, &endpoints, &alerts) {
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
            open_script_settings(ui.ctx(), env, None);
        }
        Some(PineAlertEditorOutcome::OpenMarketSettings(source)) => {
            open_script_settings(ui.ctx(), env, Some(source));
        }
        None => {}
    }
}

fn open_script_settings(ctx: &egui::Context, env: &AlertsWindowEnv, source: Option<DataSource>) {
    let mut host = lock(&env.settings_host);
    if host.is_open() {
        raise_viewport(ctx, settings_viewport_id());
    }
    match source {
        None => host.open_webhooks(),
        Some(DataSource::Alpaca) => host.open_alpaca(),
        Some(DataSource::Oanda) => host.open_oanda(),
        Some(DataSource::Tiingo) => host.open_tiingo(),
        Some(DataSource::Bitpanda) => host.open_bitpanda(),
        Some(DataSource::TwelveData) => host.open_twelvedata(),
        Some(_) => host.set_open(true),
    }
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
