//! Durable signal claims precede delivery. Never hold a SQLite guard while waiting on the OS.
use crate::model::alert::notification::{notifications_enabled, script_alert_content};
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::webhook::WebhookDeliverySource;
use crate::pine::runtime::state::AlertEvent;
use crate::service::alert::macos_notifications::Notifier;
use crate::service::keychain::webhook_secrets::KeychainWebhookSecretStore;
use crate::service::webhook::delivery::{self, Mode, UreqTransport};
use crate::store::SharedStore;
use degenview_market_core::lock::lock;
use std::sync::{Arc, Mutex, mpsc};

/// Webhook requests in flight at once, and queued behind them. A feed of `All` signals into a slow
/// endpoint blocks the dispatching thread instead of starting a thread per request.
const WEBHOOK_WORKERS: usize = 4;
const WEBHOOK_QUEUE: usize = 64;

type WebhookJob = Box<dyn FnOnce() + Send>;

pub(super) struct PineDelivery {
    transport: Arc<UreqTransport>,
    secrets: Arc<KeychainWebhookSecretStore>,
    jobs: mpsc::SyncSender<WebhookJob>,
}

impl Default for PineDelivery {
    fn default() -> Self {
        let (jobs, queue) = mpsc::sync_channel::<WebhookJob>(WEBHOOK_QUEUE);
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..WEBHOOK_WORKERS {
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || {
                // The sender's drop ends every worker.
                loop {
                    // The guard ends with this statement so the others can take the next job.
                    let next = lock(&queue).recv();
                    match next {
                        Ok(job) => job(),
                        Err(_) => break,
                    }
                }
            });
        }
        Self {
            transport: Arc::default(),
            secrets: Arc::default(),
            jobs,
        }
    }
}

impl PineDelivery {
    /// Delivers fired Pine alerts: webhooks (source = Pine) to each subscription's endpoints, then
    /// the macOS notification. Webhook delivery runs on a worker thread, like the price path.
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
            let Some(snapshot) = &subscription.snapshot else {
                continue;
            };
            let mut event =
                crate::store::pine::PineAlertHistoryEvent::from_signal(subscription, alert, now_ms);
            let desktop =
                notifier.available() && snapshot.desktop && notifications_enabled(&settings);
            if !desktop {
                event.desktop_delivery = crate::model::alert::AlertDeliveryState::Suppressed;
            }
            let recorded = lock(handle).record_pine_alert_event(
                subscription.id,
                snapshot.revision,
                dedupe_key.as_deref(),
                &event,
            );
            let event_id = match recorded {
                Ok(Some(event_id)) => event_id,
                // Stale revision, paused, expired or already claimed: nothing to deliver.
                Ok(None) => continue,
                Err(error) => {
                    eprintln!(
                        "Pine alerts: signal for alert {} not recorded, so not delivered: {error}",
                        subscription.id
                    );
                    continue;
                }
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
                let handle = Arc::clone(handle);
                let endpoint = endpoint.clone();
                let _ = self.jobs.send(Box::new(move || {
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
                }));
            }
            if desktop {
                let mut content = script_alert_content(
                    event_id,
                    subscription.id,
                    if snapshot.name.is_empty() {
                        &subscription.script_name
                    } else {
                        &snapshot.name
                    },
                    &alert.message,
                    &settings,
                );
                content.sound &= snapshot.sound;
                let success = notifier.deliver(&content).is_ok();
                let _ = lock(handle).finish_pine_notification(event_id, success);
            }
        }
    }
}

fn pine_alert_dedupe_key(
    subscription: &PineAlertSubscription,
    alert: &AlertEvent,
) -> Option<String> {
    use crate::model::alert::pine::{PineAlertFrequency, PineAlertSelector};
    use crate::pine::builtins::alert::frequency::AlertFrequency;
    let snapshot = subscription.snapshot.as_ref()?;
    match snapshot.selector {
        PineAlertSelector::Condition(_)
            if matches!(
                snapshot.frequency,
                PineAlertFrequency::All | PineAlertFrequency::OnlyOnce
            ) =>
        {
            return None;
        }
        PineAlertSelector::AnyAlertCall | PineAlertSelector::LegacyAll
            if alert.frequency == AlertFrequency::All =>
        {
            return None;
        }
        PineAlertSelector::LegacyAll => {
            return Some(format!(
                "{}|{}|{}|{}",
                subscription.id,
                alert.site,
                alert.time,
                alert.frequency.pine_name()
            ));
        }
        _ => {}
    }
    // A rename or webhook edit must not consume another once-per-bar slot. Conversely a
    // different condition, market, input or program starts a separate execution history.
    let inputs = subscription
        .inputs
        .iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    let identity = serde_json::to_string(&(
        &subscription.source_hash,
        &subscription.symbol_key,
        &subscription.timeframe,
        inputs,
        snapshot.selector,
        snapshot.frequency,
        snapshot.construction,
        &snapshot.libraries,
    ))
    .expect("serializable Pine configuration");
    Some(format!(
        "{}|{}|{}|{}|{}",
        subscription.id,
        crate::store::scripts::hash_source(&identity),
        alert.site,
        alert.time,
        alert.frequency.pine_name()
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
            source_hash: crate::store::scripts::hash_source(source),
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
}
