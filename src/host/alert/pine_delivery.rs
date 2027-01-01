//! Durable signal claims precede delivery. Never hold a SQLite guard while waiting on the OS, and
//! never let a slow webhook endpoint hold up alert evaluation.
use crate::model::alert::AlertDeliveryState;
use crate::model::alert::notification::{notifications_enabled, script_alert_content};
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::webhook::{WebhookDeliveryError, WebhookDeliveryResult, WebhookDeliverySource};
use crate::service::alert::macos_notifications::Notifier;
use crate::service::keychain::webhook_secrets::KeychainWebhookSecretStore;
use crate::service::webhook::delivery::{self, Mode, UreqTransport, WebhookTransport};
use crate::store::SharedStore;
use degenview_market_core::lock::lock;
use degenview_pine::runtime::state::AlertEvent;
use std::sync::{Arc, Mutex, mpsc};

/// Webhook requests in flight at once, and queued behind them. A request that finds the queue
/// full is dropped and recorded as such: the evaluation thread never waits for an endpoint.
const WEBHOOK_WORKERS: usize = 4;
const WEBHOOK_QUEUE: usize = 64;

/// How old an unfinished desktop notification an earlier owner left behind may be and still be
/// sent when the runtime changes hands: the same five minutes a close may lag and still alert.
const REDELIVERY_WINDOW_MS: i64 = 5 * 60 * 1_000;

type WebhookJob = Box<dyn FnOnce() + Send>;

pub(super) struct PineDelivery {
    transport: Arc<dyn WebhookTransport>,
    secrets: Arc<KeychainWebhookSecretStore>,
    jobs: mpsc::SyncSender<WebhookJob>,
}

impl Default for PineDelivery {
    fn default() -> Self {
        Self::with_pool(
            Arc::new(UreqTransport::default()),
            WEBHOOK_WORKERS,
            WEBHOOK_QUEUE,
        )
    }
}

impl PineDelivery {
    fn with_pool(transport: Arc<dyn WebhookTransport>, workers: usize, queue: usize) -> Self {
        let (jobs, receiver) = mpsc::sync_channel::<WebhookJob>(queue);
        let receiver = Arc::new(Mutex::new(receiver));
        for _ in 0..workers {
            let receiver = Arc::clone(&receiver);
            std::thread::spawn(move || {
                // The sender's drop ends every worker.
                loop {
                    // The guard ends with this statement so the others can take the next job.
                    let next = lock(&receiver).recv();
                    match next {
                        Ok(job) => job(),
                        Err(_) => break,
                    }
                }
            });
        }
        Self {
            transport,
            secrets: Arc::default(),
            jobs,
        }
    }

    /// Delivers fired Pine alerts: webhooks (source = Pine) to each subscription's endpoints, then
    /// the desktop notification. Webhook requests run on the pool, like the price path.
    pub fn dispatch_pine(
        &self,
        fired: &[(PineAlertSubscription, AlertEvent)],
        handle: &SharedStore,
        notifier: &dyn Notifier,
        now_ms: i64,
    ) {
        if fired.is_empty() {
            return;
        }
        let (endpoints, settings) = {
            let store = lock(handle);
            let settings = match store.pine_notification_settings() {
                Ok(settings) => settings,
                Err(error) => {
                    // Unreadable preferences must not be replaced by defaults: the user may have
                    // switched notifications off. The batch is reported, not silently lost.
                    eprintln!(
                        "Pine alerts: {} signal(s) not delivered, notification settings unreadable: {error}",
                        fired.len()
                    );
                    return;
                }
            };
            (store.webhook_endpoints(), settings)
        };
        for (subscription, alert) in fired {
            if !alert.is_realtime {
                continue;
            }
            let dedupe_key = pine_alert_dedupe_key(subscription, alert);
            let mut event =
                crate::store::pine::PineAlertHistoryEvent::from_signal(subscription, alert, now_ms);
            // Whether this Mac can notify at all; the store narrows it by the stored alert's own
            // switch, as it does the webhook list: both are read from the row at claim time.
            event.desktop_delivery = if notifier.available() && notifications_enabled(&settings) {
                AlertDeliveryState::Pending
            } else {
                AlertDeliveryState::Suppressed
            };
            let recorded =
                lock(handle).record_pine_alert_event(subscription, dedupe_key.as_deref(), &event);
            let recorded = match recorded {
                Ok(Some(recorded)) => recorded,
                // Another execution, paused, expired or already claimed: nothing to deliver.
                Ok(None) => continue,
                Err(error) => {
                    eprintln!(
                        "Pine alerts: signal for alert {} not recorded, so not delivered: {error}",
                        subscription.id
                    );
                    continue;
                }
            };
            let event_id = recorded.id;
            for endpoint_id in &recorded.webhook_endpoint_ids {
                let Some(endpoint) = endpoints
                    .iter()
                    .find(|endpoint| endpoint.id == *endpoint_id)
                else {
                    continue;
                };
                if !endpoint.is_enabled {
                    continue;
                }
                let Some(delivery_id) = lock(handle).claim_webhook_delivery(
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
                let store = Arc::clone(handle);
                let target = endpoint.clone();
                let job: WebhookJob = Box::new(move || {
                    let result = delivery::deliver(
                        transport.as_ref(),
                        secrets.as_ref(),
                        &message,
                        &target,
                        Mode::Production,
                    );
                    if let Ok(store) = store.lock() {
                        store.finish_webhook_delivery(delivery_id, &result);
                    }
                });
                if self.jobs.try_send(job).is_err() {
                    // The claim is settled here, so it neither stays pending nor is sent later.
                    lock(handle).finish_webhook_delivery(
                        delivery_id,
                        &WebhookDeliveryResult {
                            endpoint_id: endpoint.id,
                            timestamp_ms: now_ms,
                            duration_secs: 0.0,
                            status_code: None,
                            error: Some(WebhookDeliveryError::QueueFull),
                        },
                    );
                }
            }
            if recorded.desktop {
                let mut content = script_alert_content(
                    event_id,
                    subscription.id,
                    &event.name,
                    &alert.message,
                    &settings,
                );
                content.sound &= recorded.sound;
                let success = notifier.deliver(&content).is_ok();
                let _ = lock(handle).finish_pine_notification(event_id, success);
            }
        }
    }

    /// Settles the deliveries an earlier owner of the runtime recorded but did not finish, before
    /// this owner evaluates anything. A recent desktop notification is sent now; older ones and
    /// every unfinished webhook are marked failed (see `take_interrupted_pine_deliveries`).
    pub fn recover_interrupted(&self, handle: &SharedStore, notifier: &dyn Notifier, now_ms: i64) {
        let owed = {
            let store = lock(handle);
            let owed = match store.take_interrupted_pine_deliveries(now_ms - REDELIVERY_WINDOW_MS) {
                Ok(owed) => owed,
                Err(error) => {
                    eprintln!("Pine alerts: unfinished deliveries not settled: {error}");
                    return;
                }
            };
            if owed.is_empty() {
                return;
            }
            let settings = match store.pine_notification_settings() {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!(
                        "Pine alerts: {} interrupted notification(s) not resent, notification settings unreadable: {error}",
                        owed.len()
                    );
                    return;
                }
            };
            owed.into_iter()
                .map(|event| {
                    let sound = store
                        .pine_alert(event.alert_id)
                        .ok()
                        .flatten()
                        .and_then(|alert| alert.snapshot)
                        .is_none_or(|snapshot| snapshot.sound);
                    let mut content = script_alert_content(
                        event.id,
                        event.alert_id,
                        &event.name,
                        &event.message,
                        &settings,
                    );
                    content.sound &= sound;
                    (
                        event.id,
                        notifications_enabled(&settings).then_some(content),
                    )
                })
                .collect::<Vec<_>>()
        };
        for (event_id, content) in owed {
            let outcome = match content {
                Some(content) if notifier.available() => {
                    if notifier.deliver(&content).is_ok() {
                        AlertDeliveryState::Delivered
                    } else {
                        AlertDeliveryState::Failed
                    }
                }
                _ => AlertDeliveryState::Suppressed,
            };
            let _ = lock(handle).redelivered_pine_notification(event_id, outcome);
        }
    }
}

/// The once-per-bar claim of a signal, or `None` for one that is delivered on every update. The
/// execution identity is part of the key: a rename or webhook edit must not consume another
/// once-per-bar slot, while a different condition, market, input or program starts a separate
/// execution history, for a migrated all-sites alert as for any other.
fn pine_alert_dedupe_key(
    subscription: &PineAlertSubscription,
    alert: &AlertEvent,
) -> Option<String> {
    use crate::model::alert::pine::{PineAlertFrequency, PineAlertSelector};
    use degenview_pine::builtins::alert::frequency::AlertFrequency;
    let snapshot = subscription.snapshot.as_ref()?;
    let every_update = match snapshot.selector {
        PineAlertSelector::Condition(_) => matches!(
            snapshot.frequency,
            PineAlertFrequency::All | PineAlertFrequency::OnlyOnce
        ),
        PineAlertSelector::AnyAlertCall | PineAlertSelector::LegacyAll => {
            alert.frequency == AlertFrequency::All
        }
    };
    if every_update {
        return None;
    }
    let identity = subscription.execution_identity()?;
    Some(crate::store::pine::claim_key(
        subscription.id,
        &crate::model::pine::script::hash_source(&identity),
        alert.site,
        alert.time,
        alert.frequency.pine_name(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::pine::subscription::PineSubscriptionHost;
    use crate::model::alert::notification::NotificationContent;
    use crate::model::alert::pine::{
        PineAlertFrequency, PineAlertSelector, PineAlertSnapshot, PineAlertState,
    };
    use crate::store::Store;
    use degenview_market_core::{Kline, Timeframe};
    use degenview_pine::builtins::alert::frequency::AlertFrequency;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recording(Mutex<Vec<String>>);

    impl Notifier for Recording {
        fn deliver(&self, content: &NotificationContent) -> Result<(), String> {
            lock(&self.0).push(content.body.clone());
            Ok(())
        }
    }

    #[test]
    fn chartless_alert_claims_survive_restart_rename_pause_and_delete() {
        let source = r#"//@version=6
indicator("Signals")
alertcondition(close > 0, "One", "wrong")
alertcondition(close > 0, "Two", "right")
alert("dynamic", alert.freq_all)"#;
        let db = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let mut row = PineAlertSubscription {
            id: 33,
            workspace_id: None,
            chart_id: 0,
            instance_id: None,
            script_id: None,
            script_name: "Signals".into(),
            source: source.into(),
            inputs: Default::default(),
            source_hash: crate::model::pine::script::hash_source(source),
            symbol_key: "binance:BTCUSDT".into(),
            timeframe: "1h".into(),
            note: String::new(),
            state: PineAlertState::Active,
            created_at_ms: 0,
            webhook_endpoint_ids: vec![],
            snapshot: Some(PineAlertSnapshot {
                selector: PineAlertSelector::Condition(source.rfind("alertcondition").unwrap()),
                frequency: PineAlertFrequency::OncePerBar,
                revision: 1,
                ..Default::default()
            }),
        };
        lock(&db).insert_pine_alert(&row).unwrap();
        let recorder = Recording::default();
        let delivery = PineDelivery::default();
        let mut candles: Vec<_> = (0..5)
            .map(|i| Kline {
                open_time: i * 3_600_000,
                close_time: (i + 1) * 3_600_000,
                open: 100.,
                high: 110.,
                low: 90.,
                close: 101.,
                volume: 1000.,
            })
            .collect();
        let now = 17_000_000;
        for revision in 1..=2 {
            let mut runner = PineSubscriptionHost::load(&lock(&db));
            let update = |runner: &mut PineSubscriptionHost, bars: &[Kline], time| {
                runner.run_with_test_bars("binance:BTCUSDT", Timeframe::HOUR_1, bars, time)
            };
            assert!(update(&mut runner, &candles, now).is_empty());
            candles[4].close += 1.;
            let signals = update(&mut runner, &candles, now + 1);
            assert_eq!(signals.len(), 1);
            assert_eq!(signals[0].1.message, "right");
            delivery.dispatch_pine(&signals, &db, &recorder, now + 1);
            assert_eq!(lock(&recorder.0).as_slice(), ["right"]);
            let snapshot = row.snapshot.as_mut().unwrap();
            snapshot.name = "Renamed".into();
            if revision == 2 {
                row.state = PineAlertState::Paused;
            }
            assert!(lock(&db).update_pine_alert(&row, revision).unwrap());
            delivery.dispatch_pine(&signals, &db, &recorder, now + 2);
            assert_eq!(lock(&recorder.0).len(), 1);
        }
        assert!(lock(&db).delete_pine_alert(33, Some(3)).unwrap());
        let db = lock(&db);
        assert_eq!(db.pine_alert_history().unwrap().len(), 1);
        let batch = db.pine_since(0, 0).unwrap();
        assert_eq!(batch.len(), 1);
        let (id, event) = &batch[0];
        assert_eq!(event.message, "right");
        assert!(db.pine_since(event.timestamp_ms, *id).unwrap().is_empty());
    }

    fn independent(id: u64, selector: PineAlertSelector) -> PineAlertSubscription {
        let source = "//@version=6\nindicator(\"S\")\nalert(\"any\", alert.freq_all)";
        PineAlertSubscription {
            id,
            workspace_id: None,
            chart_id: 0,
            instance_id: None,
            script_id: None,
            script_name: "S".into(),
            source: source.into(),
            inputs: Default::default(),
            source_hash: crate::model::pine::script::hash_source(source),
            symbol_key: "binance:BTCUSDT".into(),
            timeframe: "1h".into(),
            note: String::new(),
            state: PineAlertState::Active,
            created_at_ms: 0,
            webhook_endpoint_ids: vec![],
            snapshot: Some(PineAlertSnapshot {
                selector,
                ..Default::default()
            }),
        }
    }

    fn signal(time: i64, frequency: AlertFrequency) -> AlertEvent {
        AlertEvent {
            id: 1,
            site: 3,
            kind: degenview_alert_core::PineAlertSignalKind::AlertCall,
            signal_site: 40,
            context: None,
            bar: 4,
            time,
            message: "any".into(),
            frequency,
            is_realtime: true,
            close_time: 0,
            is_confirmed: false,
        }
    }

    /// Holds every request until opened, like an endpoint that does not answer.
    #[derive(Default)]
    struct Gate {
        open: Mutex<bool>,
        opened: std::sync::Condvar,
    }

    impl Gate {
        fn open(&self) {
            *lock(&self.open) = true;
            self.opened.notify_all();
        }
    }

    impl WebhookTransport for Gate {
        fn send(
            &self,
            _: &crate::service::webhook::delivery::TransportRequest,
        ) -> Result<u16, crate::service::webhook::delivery::TransportError> {
            let mut open = lock(&self.open);
            while !*open {
                open = self
                    .opened
                    .wait(open)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            Ok(200)
        }
    }

    /// An every-update alert pointed at an endpoint that does not answer fills the queue. The
    /// evaluation thread is not held up: what does not fit is dropped and recorded as such, and
    /// no claim is left pending once the queued requests finish.
    #[test]
    fn a_full_webhook_queue_drops_requests_instead_of_blocking_evaluation() {
        use crate::model::webhook::{WebhookDeliveryState, WebhookEndpoint};
        let db = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let endpoint = WebhookEndpoint::new("Silent", "https://example.com/hook", 0);
        lock(&db)
            .replace_webhook_endpoints(std::slice::from_ref(&endpoint))
            .unwrap();
        let mut alert = independent(5, PineAlertSelector::AnyAlertCall);
        alert.webhook_endpoint_ids = vec![endpoint.id];
        alert.snapshot.as_mut().unwrap().desktop = false;
        lock(&db).insert_pine_alert(&alert).unwrap();
        let alert = lock(&db).pine_alert(5).unwrap().unwrap();
        let gate = Arc::new(Gate::default());
        // One request in flight and one queued, at most, while the endpoint is silent.
        let delivery = PineDelivery::with_pool(gate.clone(), 1, 1);
        let fired: Vec<_> = (0..5)
            .map(|_| (alert.clone(), signal(4 * 3_600_000, AlertFrequency::All)))
            .collect();
        delivery.dispatch_pine(&fired, &db, &Recording::default(), 4 * 3_600_000 + 1);

        let attempts = || {
            let db = lock(&db);
            let ids: Vec<_> = db
                .pine_alert_history()
                .unwrap()
                .iter()
                .map(|event| event.id)
                .collect();
            assert_eq!(ids.len(), 5);
            db.webhook_deliveries(&ids)
                .into_values()
                .flatten()
                .collect::<Vec<_>>()
        };
        let dropped = attempts()
            .iter()
            .filter(|attempt| attempt.error == Some(WebhookDeliveryError::QueueFull))
            .count();
        assert!((3..5).contains(&dropped), "{dropped} dropped");
        gate.open();
        crate::service::work_queue::wait_until("queued webhooks finish", || {
            attempts()
                .iter()
                .all(|attempt| attempt.state != WebhookDeliveryState::Pending)
        });
        let attempts = attempts();
        assert_eq!(attempts.len(), 5);
        for attempt in attempts {
            if attempt.error == Some(WebhookDeliveryError::QueueFull) {
                assert_eq!(attempt.state, WebhookDeliveryState::Failed);
            } else {
                assert_eq!(attempt.state, WebhookDeliveryState::Delivered);
            }
        }
    }

    /// A delivery-only edit (a webhook removed, desktop notifications switched off) can land while
    /// the script evaluates. The runner's copy is one edit behind, but the trigger is still
    /// recorded, and it goes where the stored alert says now: not to the removed endpoint.
    #[test]
    fn a_trigger_follows_the_destinations_stored_when_it_is_claimed() {
        use crate::model::webhook::WebhookEndpoint;
        let db = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let endpoint = WebhookEndpoint::new("Removed", "https://example.com/hook", 0);
        lock(&db)
            .replace_webhook_endpoints(std::slice::from_ref(&endpoint))
            .unwrap();
        let mut alert = independent(8, PineAlertSelector::AnyAlertCall);
        alert.webhook_endpoint_ids = vec![endpoint.id];
        lock(&db).insert_pine_alert(&alert).unwrap();
        let running = lock(&db).pine_alert(8).unwrap().unwrap();
        let mut edited = running.clone();
        edited.webhook_endpoint_ids.clear();
        edited.snapshot.as_mut().unwrap().desktop = false;
        let revision = running.snapshot.as_ref().unwrap().revision;
        assert!(lock(&db).update_pine_alert(&edited, revision).unwrap());

        let recorder = Recording::default();
        let delivery = PineDelivery::default();
        delivery.dispatch_pine(
            &[(running, signal(4 * 3_600_000, AlertFrequency::All))],
            &db,
            &recorder,
            4 * 3_600_000 + 1,
        );
        assert!(lock(&recorder.0).is_empty(), "desktop was switched off");
        let history = lock(&db).pine_alert_history().unwrap();
        assert_eq!(history.len(), 1, "the trigger is not dropped");
        assert!(history[0].webhook_endpoint_ids.is_empty());
        assert_eq!(history[0].desktop_delivery, AlertDeliveryState::Suppressed);
        assert!(
            lock(&db).webhook_deliveries(&[history[0].id]).is_empty(),
            "nothing reaches the removed endpoint"
        );
    }

    /// The owner quit between recording a trigger and sending it. The next owner sends a recent
    /// notification once, even if both processes look, and only marks an old one failed.
    #[test]
    fn an_interrupted_notification_is_sent_once_by_the_next_owner_if_recent() {
        let db = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        let alert = independent(6, PineAlertSelector::AnyAlertCall);
        lock(&db).insert_pine_alert(&alert).unwrap();
        let alert = lock(&db).pine_alert(6).unwrap().unwrap();
        let now = 100 * 60_000;
        let record = |at: i64, message: &str| {
            let mut fired = signal(at, AlertFrequency::All);
            fired.message = message.into();
            let event = crate::store::pine::PineAlertHistoryEvent::from_signal(&alert, &fired, at);
            lock(&db)
                .record_pine_alert_event(&alert, None, &event)
                .unwrap()
                .unwrap()
                .id
        };
        let old = record(now - REDELIVERY_WINDOW_MS - 1, "old");
        let recent = record(now - 60_000, "recent");
        let recorder = Recording::default();
        let delivery = PineDelivery::default();
        delivery.recover_interrupted(&db, &recorder, now);
        delivery.recover_interrupted(&db, &recorder, now);
        assert_eq!(lock(&recorder.0).as_slice(), ["recent"]);
        let history = lock(&db).pine_alert_history().unwrap();
        let state = |id| {
            history
                .iter()
                .find(|event| event.id == id)
                .unwrap()
                .desktop_delivery
        };
        assert_eq!(state(recent), AlertDeliveryState::Delivered);
        assert_eq!(state(old), AlertDeliveryState::Failed);
    }

    /// A migrated all-sites alert claims its once-per-bar slots under its execution identity,
    /// like any other: after its market changes, a call in the same bar is not suppressed by the
    /// old configuration's claim, while a rename keeps the claim.
    #[test]
    fn a_legacy_all_sites_claim_belongs_to_its_configuration() {
        let db = Store::open_in_memory().unwrap();
        db.insert_pine_alert(&independent(7, PineAlertSelector::LegacyAll))
            .unwrap();
        let before = db.pine_alert(7).unwrap().unwrap();
        let once = signal(4 * 3_600_000, AlertFrequency::OncePerBar);
        let claim = |db: &Store, alert: &PineAlertSubscription, at| {
            let event = crate::store::pine::PineAlertHistoryEvent::from_signal(alert, &once, at);
            db.record_pine_alert_event(
                alert,
                pine_alert_dedupe_key(alert, &once).as_deref(),
                &event,
            )
            .unwrap()
        };
        assert!(claim(&db, &before, 1).is_some());
        let mut renamed = before.clone();
        renamed.snapshot.as_mut().unwrap().name = "Renamed".into();
        assert!(db.update_pine_alert(&renamed, 1).unwrap());
        let renamed = db.pine_alert(7).unwrap().unwrap();
        assert_eq!(
            pine_alert_dedupe_key(&renamed, &once),
            pine_alert_dedupe_key(&before, &once)
        );
        assert!(claim(&db, &renamed, 2).is_none());
        let mut moved = renamed.clone();
        moved.symbol_key = "binance:ETHUSDT".into();
        assert!(db.update_pine_alert(&moved, 2).unwrap());
        let moved = db.pine_alert(7).unwrap().unwrap();
        assert!(claim(&db, &moved, 3).is_some());
        assert!(claim(&db, &moved, 4).is_none());
    }
}
