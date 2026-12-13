//! Shared alert runtime host: loads the persisted snapshot, drains the GUI -> runtime command
//! queue, and exposes the evaluated snapshot. The exclusive runtime owner may be either the GUI
//! fallback or the embedded login-item agent.

pub mod runtime;

use crate::model::alert::engine::AlertEngine;
use crate::model::alert::feed::UnseenAlerts;
use crate::model::alert::message::render_for_event;
use crate::model::alert::notification::{
    alert_plays_its_own_sound, begin_attempt, delivered, failed, notifications_enabled,
    pending_deliveries, price_alert_content, script_alert_content, suppressed,
};
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::alert::{
    AlertNotificationSettings, AlertPersistenceSnapshot, AlertRuntimeHealth, AlertTriggerEvent,
    FxRates, MarketQuote, PriceAlert, PriceUnit,
};
use crate::model::watchlist::quote::maximum_price_age_secs;
use crate::model::webhook::WebhookDeliverySource;
use crate::model::webhook::policy::price_event_is_sendable;
use crate::pine::runtime::state::AlertEvent;
use crate::service::alert::macos_notifications::Notifier;
use crate::service::keychain::webhook_secrets::KeychainWebhookSecretStore;
use crate::service::sound::Sounder;
use crate::service::watchlist_quotes::WatchlistQuoteBook;
use crate::service::webhook::delivery::{self, Mode, UreqTransport};
use crate::store::{SharedStore, Store};
use std::collections::HashSet;
use std::sync::Arc;

pub struct AlertHost {
    engine: AlertEngine,
    unseen: UnseenAlerts,
    dirty: bool,
    pending_ack_ids: Vec<u64>,
    load_error: Option<String>,
    transport: Arc<UreqTransport>,
    secrets: Arc<KeychainWebhookSecretStore>,
}

impl AlertHost {
    /// Loads the snapshot (or starts from defaults when nothing was ever saved) and seeds the
    /// unseen-count from the stored last-seen timestamp.
    pub fn load(store: &Store, now_ms: i64) -> Self {
        let loaded = store.load_alert_snapshot();
        let load_error = loaded.as_ref().err().map(ToString::to_string);
        let engine = AlertEngine::new(loaded.ok().flatten());
        let (unseen, to_save) = UnseenAlerts::new(store.last_seen_at(), now_ms);
        if let Some(ms) = to_save {
            let _ = store.set_last_seen_at(ms);
        }
        Self {
            engine,
            unseen,
            dirty: false,
            pending_ack_ids: Vec::new(),
            load_error,
            transport: Arc::new(UreqTransport::default()),
            secrets: Arc::new(KeychainWebhookSecretStore::default()),
        }
    }

    pub fn snapshot(&self) -> &AlertPersistenceSnapshot {
        self.engine.snapshot()
    }

    /// An alert of the same market, condition, currency and frequency, if one exists.
    pub fn find_identical(
        &self,
        candidate: &crate::model::alert::PriceAlert,
    ) -> Option<&crate::model::alert::PriceAlert> {
        self.engine.find_identical(candidate)
    }

    /// Why command `id` was refused, if it was.
    pub fn rejection(&self, id: u64) -> Option<crate::model::alert::AlertRejectReason> {
        self.engine.rejection(id)
    }

    pub fn settings(&self) -> &AlertNotificationSettings {
        &self.engine.snapshot().settings
    }

    pub fn health(&self) -> &AlertRuntimeHealth {
        &self.engine.snapshot().health
    }

    pub fn unseen(&self) -> &UnseenAlerts {
        &self.unseen
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn active_instruments(&self) -> Vec<degenview_market_core::InstrumentId> {
        self.engine
            .active_assets()
            .into_iter()
            .map(|asset| asset.instrument)
            .collect()
    }

    pub fn update_health(&mut self, health: AlertRuntimeHealth) {
        if self.engine.snapshot().health != health {
            self.engine.replace_health(health);
            self.dirty = true;
        }
    }

    /// Refreshes the UI's read model after the other process writes a newer snapshot. New trigger
    /// events are returned for banners and fed into the unseen counter exactly once.
    pub fn reload_from_store(&mut self, store: &Store, now_ms: i64) -> Vec<AlertTriggerEvent> {
        let loaded = match store.load_alert_snapshot() {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return Vec::new(),
            Err(error) => {
                self.load_error = Some(error.to_string());
                return Vec::new();
            }
        };
        if loaded.revision == self.engine.snapshot().revision {
            return Vec::new();
        }
        let known: HashSet<u64> = self
            .engine
            .snapshot()
            .history
            .iter()
            .map(|event| event.id)
            .collect();
        let events: Vec<_> = loaded
            .history
            .iter()
            .filter(|event| !known.contains(&event.id))
            .cloned()
            .collect();
        self.engine = AlertEngine::new(Some(loaded));
        self.engine.set_muted(store.muted_alerts());
        self.load_error = None;
        self.receive_events(&events, store, now_ms);
        events
    }

    pub fn receive_events(&mut self, events: &[AlertTriggerEvent], store: &Store, _now_ms: i64) {
        for event in events {
            if let Some(last_seen) =
                self.unseen
                    .receive(crate::model::alert::AlertDomainEvent::PriceAlertTriggered {
                        event_id: event.id,
                        at_ms: event.timestamp_ms,
                    })
            {
                let _ = store.set_last_seen_at(last_seen);
            }
        }
    }

    pub fn set_alerts_window_active(&mut self, active: bool, store: &Store, now_ms: i64) {
        if active == self.unseen.window_is_active() {
            return;
        }
        if active {
            let last_seen = self.unseen.window_did_become_active(now_ms);
            let _ = store.set_last_seen_at(last_seen);
        } else {
            self.unseen.window_did_resign();
        }
    }

    /// Applies every queued command exactly once (idempotent by command id) and marks the
    /// snapshot dirty.
    pub fn drain_commands(&mut self, store: &Store, now_ms: i64) {
        if self.load_error.is_some() {
            return;
        }
        // Synced alerts that this Mac has not switched on are defined here but never evaluated.
        if self.engine.set_muted(store.muted_alerts()) {
            self.dirty = true;
        }
        for command in store.pending_alert_commands() {
            if self.pending_ack_ids.contains(&command.id) {
                continue;
            }
            self.engine.apply(&command, now_ms);
            self.pending_ack_ids.push(command.id);
            self.dirty = true;
        }
    }

    /// Delivers each trigger to the alert's webhook endpoints: claim → deliver → finish. One
    /// trigger reaches one endpoint exactly once (the claim dedupes). The sendable gate and the
    /// disabled-endpoint skip mirror `PriceAlertWebhookDispatcher.swift`. Sends run on workers.
    pub fn dispatch_webhooks(
        &self,
        events: &[AlertTriggerEvent],
        store: &Store,
        handle: &SharedStore,
        now_ms: i64,
    ) {
        if events.is_empty() {
            return;
        }
        let endpoints = store.webhook_endpoints();
        if endpoints.is_empty() {
            return;
        }
        let delivery_enabled = self.engine.snapshot().settings.delivery_enabled;
        for event in events {
            if !price_event_is_sendable(event, delivery_enabled, now_ms) {
                continue;
            }
            let Some(alert) = self
                .engine
                .snapshot()
                .alerts
                .iter()
                .find(|alert| alert.id == event.alert_id)
            else {
                continue;
            };
            for endpoint_id in &alert.webhook_endpoint_ids {
                let Some(endpoint) = endpoints
                    .iter()
                    .find(|endpoint| endpoint.id == *endpoint_id)
                else {
                    continue;
                };
                if !endpoint.is_enabled {
                    continue;
                }
                let Some(delivery_id) = store.claim_webhook_delivery(
                    endpoint.id,
                    WebhookDeliverySource::Price,
                    event.id,
                    now_ms,
                ) else {
                    continue;
                };
                let message = render_for_event(alert.webhook_message.as_deref(), event, now_ms);
                // The claim is durable; the network attempt runs off the UI thread so a slow
                // endpoint never freezes the app.
                let transport = Arc::clone(&self.transport);
                let secrets = Arc::clone(&self.secrets);
                let handle = Arc::clone(handle);
                let endpoint = endpoint.clone();
                std::thread::spawn(move || {
                    let result = delivery::deliver(
                        transport.as_ref(),
                        secrets.as_ref(),
                        &message,
                        &endpoint,
                        Mode::Production,
                    );
                    if let Ok(store) = handle.lock() {
                        store.finish_webhook_delivery(delivery_id, &result);
                    }
                });
            }
        }
    }

    /// Builds a `MarketQuote` per active alert asset (and per alert unit) from the shared quote
    /// book and runs them through the engine. A source quote is in its market's quote; other units
    /// are converted with the FX rates. A unit that cannot be converted is skipped, never
    /// zero-filled.
    /// Uses an already fetched FX snapshot so the UI frame never waits on a rate request.
    pub fn evaluate_from_book_with_rates(
        &mut self,
        book: &WatchlistQuoteBook,
        rates: &FxRates,
        now_ms: i64,
    ) -> Vec<AlertTriggerEvent> {
        let mut events = Vec::new();
        for asset in self.engine.active_assets() {
            let source = asset.source();
            let key = asset.key();
            let Some(quote) = book.get_by_key(&key) else {
                continue;
            };
            let (Some(last), Some(source_timestamp_ms)) = (quote.last, quote.timestamp_ms) else {
                continue;
            };
            let units: Vec<PriceUnit> = self
                .engine
                .snapshot()
                .alerts
                .iter()
                .filter(|alert| alert.asset.key() == key && self.engine.evaluates(alert))
                .map(|alert| alert.unit)
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            for unit in units {
                let Some(price) = unit.rate(&asset, rates).map(|rate| last * rate) else {
                    continue;
                };
                let market = MarketQuote {
                    asset: asset.clone(),
                    price,
                    unit,
                    source_timestamp_ms,
                    received_at_ms: now_ms,
                    maximum_age_secs: maximum_price_age_secs((&asset.instrument.symbol, source))
                        as f64,
                    // A corrected value keeps its time, and still has to be looked at.
                    fingerprint: if source.restates_history(&asset.instrument.symbol) {
                        format!("{source_timestamp_ms}:{last}")
                    } else {
                        source_timestamp_ms.to_string()
                    },
                    candle: None,
                    own: quote.own.clone(),
                };
                events.extend(self.engine.process(&market, None, Some(unit)));
            }
        }
        if !events.is_empty() {
            self.dirty = true;
        }
        events
    }

    /// Delivers the in-app/macOS notification for every trigger that is owed one, then records the
    /// attempt (delivered / failed / retry) on the event. Synchronous so the delivery result is
    /// durably recorded before this runtime tick commits its snapshot.
    pub fn dispatch_notifications(&mut self, notifier: &dyn Notifier, now_ms: i64) {
        if !notifications_enabled(self.settings()) {
            let updates: Vec<_> = pending_deliveries(&self.engine.snapshot().history, now_ms)
                .into_iter()
                .map(|event| (event.id, suppressed(&event.delivery)))
                .collect();
            for (event_id, record) in updates {
                self.engine.mark_delivery(event_id, record);
                self.dirty = true;
            }
            return;
        }
        let updates = {
            let pending = pending_deliveries(&self.engine.snapshot().history, now_ms);
            let mut updates = Vec::new();
            for event in pending {
                let content =
                    price_alert_content(event, self.settings(), self.plays_its_own_sound(event));
                let attempted = begin_attempt(&event.delivery, now_ms);
                let record = match notifier.deliver(&content) {
                    Ok(()) => delivered(&attempted),
                    Err(error) => failed(&attempted, &error, now_ms),
                };
                updates.push((event.id, record));
            }
            updates
        };
        for (event_id, record) in updates {
            self.engine.mark_delivery(event_id, record);
            self.dirty = true;
        }
    }

    /// The alert behind a trigger, if this Mac still has it.
    fn alert_for(&self, event: &AlertTriggerEvent) -> Option<&PriceAlert> {
        self.engine
            .snapshot()
            .alerts
            .iter()
            .find(|alert| alert.id == event.alert_id)
    }

    /// Whether the alert behind `event` plays the sound it chose, under the master sound switch.
    fn plays_its_own_sound(&self, event: &AlertTriggerEvent) -> bool {
        self.alert_for(event)
            .is_some_and(|alert| alert_plays_its_own_sound(alert, self.settings()))
    }

    /// Plays the sound each alert that just fired asked for, so an alert sounds the same whether
    /// this app or the login-item agent evaluates it. An alert with its own sound off, one the
    /// master switch silences, and an event whose alert is gone all play nothing.
    pub fn play_alert_sounds(&self, events: &[AlertTriggerEvent], sounder: &dyn Sounder) {
        for event in events {
            if let Some(alert) = self.alert_for(event)
                && alert_plays_its_own_sound(alert, self.settings())
            {
                sounder.play_alert(alert.sound, alert.sound_repeat);
            }
        }
    }

    /// Delivers fired Pine alerts: webhooks (source = Pine) to each subscription's endpoints, then
    /// the macOS notification. Webhook delivery runs on a worker thread, like the price path.
    pub fn dispatch_pine(
        &self,
        fired: &[(PineAlertSubscription, AlertEvent)],
        store: &Store,
        handle: &SharedStore,
        notifier: &dyn Notifier,
        now_ms: i64,
    ) {
        if fired.is_empty() {
            return;
        }
        let endpoints = store.webhook_endpoints();
        let settings = self.engine.snapshot().settings.clone();
        for (subscription, alert) in fired {
            if !alert.is_realtime {
                continue;
            }
            let dedupe_key = pine_alert_dedupe_key(subscription, alert);
            let Some(event_id) =
                store.claim_pine_alert_event(subscription.id, dedupe_key.as_deref(), now_ms)
            else {
                continue;
            };
            for endpoint_id in &subscription.webhook_endpoint_ids {
                let Some(endpoint) = endpoints
                    .iter()
                    .find(|endpoint| endpoint.id == *endpoint_id)
                else {
                    continue;
                };
                if !endpoint.is_enabled {
                    continue;
                }
                let Some(delivery_id) = store.claim_webhook_delivery(
                    endpoint.id,
                    WebhookDeliverySource::Pine,
                    event_id,
                    now_ms,
                ) else {
                    continue;
                };
                let message = alert.message.clone();
                let transport = Arc::clone(&self.transport);
                let secrets = Arc::clone(&self.secrets);
                let handle = Arc::clone(handle);
                let endpoint = endpoint.clone();
                std::thread::spawn(move || {
                    let result = delivery::deliver(
                        transport.as_ref(),
                        secrets.as_ref(),
                        &message,
                        &endpoint,
                        Mode::Production,
                    );
                    if let Ok(store) = handle.lock() {
                        store.finish_webhook_delivery(delivery_id, &result);
                    }
                });
            }
            if notifications_enabled(&settings) {
                let content = script_alert_content(
                    event_id,
                    subscription.id,
                    &subscription.script_name,
                    &alert.message,
                    &settings,
                );
                let _ = notifier.deliver(&content);
            }
        }
    }

    pub fn save_if_dirty(&mut self, store: &Store) {
        if self.load_error.is_none()
            && self.dirty
            && store
                .save_alert_snapshot_and_acknowledge(self.engine.snapshot(), &self.pending_ack_ids)
                .is_ok()
        {
            self.pending_ack_ids.clear();
            self.dirty = false;
        }
    }
}

fn pine_alert_dedupe_key(
    subscription: &PineAlertSubscription,
    alert: &AlertEvent,
) -> Option<String> {
    (alert.frequency != crate::pine::builtins::alert::frequency::AlertFrequency::All).then(|| {
        format!(
            "{}|{}|{}|{}",
            subscription.id,
            alert.site,
            alert.time,
            alert.frequency.pine_name()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::{AlertRuntimeCommand, AlertRuntimeCommandPayload};
    use crate::model::watchlist::new_id;

    #[test]
    fn a_fresh_host_starts_empty_and_seeds_last_seen() {
        let store = Store::open_in_memory().expect("open");
        let now_ms = 1_000;
        let mut host = AlertHost::load(&store, now_ms);
        assert!(host.snapshot().alerts.is_empty());
        assert_eq!(store.last_seen_at(), Some(now_ms));
        host.save_if_dirty(&store);
        assert!(store.load_alert_snapshot().expect("load").is_none());
    }

    #[test]
    fn commands_drain_once_and_persist() {
        let store = Store::open_in_memory().expect("open");
        let command = AlertRuntimeCommand {
            id: new_id(),
            created_at_ms: 1_000,
            precondition: None,
            payload: AlertRuntimeCommandPayload::ClearHistory,
        };
        store.enqueue_alert_command(&command).expect("enqueue");

        let mut host = AlertHost::load(&store, 1_000);
        host.drain_commands(&store, 1_000);
        assert_eq!(store.pending_alert_commands().len(), 1);
        host.save_if_dirty(&store);
        assert!(store.pending_alert_commands().is_empty());
        // A revision is now written, so a reload finds a snapshot.
        assert!(store.load_alert_snapshot().expect("load").is_some());
    }

    #[test]
    fn a_failed_snapshot_save_retries_without_losing_the_command() {
        let path = std::env::temp_dir().join(format!("degenview-alert-save-{}.sqlite", new_id()));
        let store = Store::open(&path).expect("open");
        let command = AlertRuntimeCommand::new(AlertRuntimeCommandPayload::ClearHistory, 1_000);
        store.enqueue_alert_command(&command).expect("enqueue");
        let connection = rusqlite::Connection::open(&path).expect("second connection");
        connection
            .execute_batch(
                "CREATE TRIGGER reject_alert_revision BEFORE INSERT ON setting
             WHEN NEW.key = 'alert.revision' BEGIN SELECT RAISE(ABORT, 'save failed'); END;",
            )
            .expect("trigger");
        let mut host = AlertHost::load(&store, 1_000);
        host.drain_commands(&store, 1_000);
        host.save_if_dirty(&store);
        assert_eq!(store.pending_alert_commands().len(), 1);
        assert!(store.load_alert_snapshot().expect("load").is_none());
        connection
            .execute_batch("DROP TRIGGER reject_alert_revision")
            .expect("drop trigger");
        host.drain_commands(&store, 2_000);
        host.save_if_dirty(&store);
        assert!(store.pending_alert_commands().is_empty());
        assert!(store.load_alert_snapshot().expect("load").is_some());
        drop(store);
        drop(connection);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unreadable_history_blocks_commands_and_saves() {
        let path = std::env::temp_dir().join(format!("degenview-alert-load-{}.sqlite", new_id()));
        let store = Store::open(&path).expect("open");
        store
            .save_alert_snapshot_and_acknowledge(&AlertPersistenceSnapshot::default(), &[])
            .expect("seed snapshot");
        let connection = rusqlite::Connection::open(&path).expect("second connection");
        connection
            .execute(
                "INSERT INTO alert_event (alert_id, timestamp, payload) VALUES ('7', 1, 'bad')",
                [],
            )
            .expect("seed event");
        let command = AlertRuntimeCommand::new(AlertRuntimeCommandPayload::ClearHistory, 1_000);
        store.enqueue_alert_command(&command).expect("enqueue");
        let mut host = AlertHost::load(&store, 1_000);
        assert!(host.load_error().is_some());
        host.drain_commands(&store, 1_000);
        host.save_if_dirty(&store);
        assert_eq!(store.pending_alert_commands().len(), 1);
        assert!(store.load_alert_snapshot().is_err());
        drop(store);
        drop(connection);
        let _ = std::fs::remove_file(path);
    }

    /// Whether an alert at 20 on `symbol`, last seen at 18, fires on a price of 21 that is
    /// `age_secs` old when it is judged.
    fn fires_on(symbol: &str, age_secs: i64) -> bool {
        use crate::model::alert::{AlertAsset, AlertCondition, PriceAlert};
        use crate::model::watchlist::quote::WatchlistQuote;
        use degenview_market_core::{DataSource, InstrumentId};

        let now_ms = 10_000_000;
        let store = Store::open_in_memory().expect("open");
        let instrument = InstrumentId::new(DataSource::Yahoo, symbol);
        let key = instrument.key();
        let alert = PriceAlert::new(
            AlertAsset::new(instrument, symbol, symbol),
            AlertCondition::CrossesAbove { target: 20.0 },
            now_ms,
        );
        store
            .enqueue_alert_command(&AlertRuntimeCommand::new(
                AlertRuntimeCommandPayload::Save {
                    alert: Box::new(alert),
                    baseline: Some(18.0),
                },
                now_ms,
            ))
            .expect("enqueue");
        let mut host = AlertHost::load(&store, now_ms);
        host.drain_commands(&store, now_ms);
        let book = WatchlistQuoteBook::default();
        let quote = WatchlistQuote {
            last: Some(21.0),
            timestamp_ms: Some(now_ms - age_secs * 1_000),
            ..WatchlistQuote::default()
        };
        book.apply(std::collections::HashMap::from([(key, quote)]));
        !host
            .evaluate_from_book_with_rates(&book, &Default::default(), now_ms)
            .is_empty()
    }

    /// Yahoo publishes some indices a quarter hour late (quotes 901 to 912 seconds old,
    /// 2026-12-04): their alerts judge the price as it arrives. A current market's price that
    /// old is no price to fire on, and a delayed one older than its delay and a minute is not
    /// either.
    #[test]
    fn an_alert_on_a_delayed_market_judges_its_late_price() {
        assert!(fires_on("^VIX", 912));
        assert!(fires_on("^RUT", 905));
        assert!(!fires_on("^VIX", 961));
        assert!(!fires_on("^GSPC", 905));
        assert!(fires_on("^GSPC", 40));
        assert!(!fires_on("^GSPC", 46));
    }

    /// A formula's quote says nothing of when it traded: it is current when it arrives, so an
    /// alert judges it.
    #[test]
    fn an_alert_on_a_formula_fires_on_its_quote() {
        use crate::model::alert::{AlertAsset, AlertCondition, PriceAlert};
        use crate::model::watchlist::quote::WatchlistQuote;
        use degenview_market_core::market::quote::SourceQuote;
        use degenview_market_core::{DataSource, InstrumentId};

        let now_ms = 10_000_000;
        let store = Store::open_in_memory().expect("open");
        let symbol = "BINANCE:ETHUSDT/BINANCE:BTCUSDT";
        let instrument = InstrumentId::new(DataSource::Formula, symbol);
        let key = instrument.key();
        let alert = PriceAlert::new(
            AlertAsset::new(instrument, symbol, symbol),
            AlertCondition::CrossesAbove { target: 0.031 },
            now_ms,
        );
        store
            .enqueue_alert_command(&AlertRuntimeCommand::new(
                AlertRuntimeCommandPayload::Save {
                    alert: Box::new(alert),
                    baseline: Some(0.030),
                },
                now_ms,
            ))
            .expect("enqueue");
        let mut host = AlertHost::load(&store, now_ms);
        host.drain_commands(&store, now_ms);
        let answer = SourceQuote {
            price: 0.032,
            ..SourceQuote::default()
        };
        let quote = WatchlistQuote::from_source((symbol, DataSource::Formula), &answer, now_ms);
        let book = WatchlistQuoteBook::default();
        book.apply(std::collections::HashMap::from([(key, quote)]));
        let events = host.evaluate_from_book_with_rates(&book, &Default::default(), now_ms);
        assert_eq!(events.len(), 1);
    }

    /// Yahoo's futures are 10 minutes late, its currency pairs are not.
    #[test]
    fn an_alert_on_a_future_judges_its_late_price() {
        assert!(fires_on("GC=F", 605));
        assert!(!fires_on("GC=F", 661));
        assert!(fires_on("EURUSD=X", 40));
        assert!(!fires_on("EURUSD=X", 605));
    }

    mod sound_and_notification {
        use super::*;
        use crate::model::alert::notification::NotificationContent;
        use crate::model::alert::{
            AlertAsset, AlertCondition, AlertSound, AlertSoundRepeat, PriceAlert,
        };
        use crate::model::watchlist::quote::WatchlistQuote;
        use crate::service::sound::Sound;
        use degenview_market_core::{DataSource, InstrumentId};
        use std::collections::HashMap;
        use std::sync::Mutex;

        /// What the host asked the notifier and the sounder for, so the two can be compared.
        #[derive(Default)]
        struct Recording {
            chimes: Mutex<Vec<bool>>,
            played: Mutex<Vec<(AlertSound, AlertSoundRepeat)>>,
        }

        impl Recording {
            fn chimes(&self) -> Vec<bool> {
                self.chimes.lock().unwrap().clone()
            }

            fn played(&self) -> Vec<(AlertSound, AlertSoundRepeat)> {
                self.played.lock().unwrap().clone()
            }
        }

        impl Notifier for Recording {
            fn deliver(&self, content: &NotificationContent) -> Result<(), String> {
                self.chimes.lock().unwrap().push(content.sound);
                Ok(())
            }
        }

        impl Sounder for Recording {
            fn play(&self, _: Sound) {
                panic!("a price alert never plays a paper-fill sound");
            }

            fn play_alert(&self, sound: AlertSound, repeat: AlertSoundRepeat) {
                self.played.lock().unwrap().push((sound, repeat));
            }
        }

        /// An alert at 100 crossed by a price of 110, fired now, with the sound state and the
        /// master switches given.
        fn fire(
            sound_on: bool,
            settings: AlertNotificationSettings,
            now_ms: i64,
        ) -> (AlertHost, Vec<AlertTriggerEvent>) {
            let store = Store::open_in_memory().expect("open");
            let instrument = InstrumentId::new(DataSource::Binance, "BTCUSDT");
            let mut alert = PriceAlert::new(
                AlertAsset::new(instrument.clone(), "BTC", "Bitcoin"),
                AlertCondition::CrossesAbove { target: 100.0 },
                now_ms,
            );
            alert.sound_enabled = sound_on;
            alert.sound = AlertSound::Bell;
            alert.sound_repeat = AlertSoundRepeat::Twice;
            store
                .enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::Save {
                        alert: Box::new(alert),
                        baseline: Some(90.0),
                    },
                    now_ms,
                ))
                .expect("queue");
            store
                .enqueue_alert_command(&AlertRuntimeCommand::new(
                    AlertRuntimeCommandPayload::UpdateSettings(settings),
                    now_ms,
                ))
                .expect("queue");
            let mut host = AlertHost::load(&store, now_ms);
            host.drain_commands(&store, now_ms);
            let book = WatchlistQuoteBook::default();
            book.apply(HashMap::from([(
                instrument.key(),
                WatchlistQuote {
                    last: Some(110.0),
                    timestamp_ms: Some(now_ms),
                    ..WatchlistQuote::default()
                },
            )]));
            let events = host.evaluate_from_book_with_rates(&book, &Default::default(), now_ms);
            assert_eq!(events.len(), 1, "the alert fires");
            (host, events)
        }

        /// The three combinations a person can set: one sound, never two.
        #[test]
        fn the_alert_sound_and_the_notification_chime_are_never_heard_together() {
            // Sound on globally and on the alert: its own WAV plays and the notification is silent.
            let recorded = Recording::default();
            let (mut host, events) = fire(true, AlertNotificationSettings::default(), 1_000);
            host.dispatch_notifications(&recorded, 2_000);
            host.play_alert_sounds(&events, &recorded);
            assert_eq!(recorded.chimes(), vec![false]);
            assert_eq!(
                recorded.played(),
                vec![(AlertSound::Bell, AlertSoundRepeat::Twice)]
            );

            // The alert's own sound off: the notification keeps its chime.
            let recorded = Recording::default();
            let (mut host, events) = fire(false, AlertNotificationSettings::default(), 1_000);
            host.dispatch_notifications(&recorded, 2_000);
            host.play_alert_sounds(&events, &recorded);
            assert_eq!(recorded.chimes(), vec![true]);
            assert_eq!(recorded.played(), Vec::new());

            // The master switch off: neither the WAV nor the chime.
            let recorded = Recording::default();
            let settings = AlertNotificationSettings {
                sound_enabled: false,
                ..Default::default()
            };
            let (mut host, events) = fire(true, settings, 1_000);
            host.dispatch_notifications(&recorded, 2_000);
            host.play_alert_sounds(&events, &recorded);
            assert_eq!(recorded.chimes(), vec![false]);
            assert_eq!(
                recorded.played(),
                Vec::new(),
                "the master switch is the master"
            );
        }

        #[test]
        fn an_event_whose_alert_is_gone_plays_nothing() {
            let recorded = Recording::default();
            let (host, mut events) = fire(true, AlertNotificationSettings::default(), 1_000);
            events[0].alert_id = 999;
            host.play_alert_sounds(&events, &recorded);
            assert_eq!(recorded.played(), Vec::new());
        }
    }
}
