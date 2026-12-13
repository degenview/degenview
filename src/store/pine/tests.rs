use super::*;
use crate::model::alert::pine::PineAlertState;

pub(in crate::store) fn subscription(id: u64) -> PineAlertSubscription {
    PineAlertSubscription {
        id,
        workspace_id: Some(1),
        chart_id: 1,
        instance_id: None,
        script_id: None,
        script_name: "My Script".into(),
        source: String::new(),
        inputs: Default::default(),
        symbol_key: "binance:BTCUSDT".into(),
        timeframe: "1h".into(),
        source_hash: "abc".into(),
        note: String::new(),
        state: PineAlertState::Active,
        created_at_ms: 1_000,
        webhook_endpoint_ids: Vec::new(),
        snapshot: None,
    }
}

#[test]
fn subscriptions_round_trip_in_order() {
    let store = Store::open_in_memory().expect("open");
    store
        .replace_pine_subscriptions(&[subscription(7), subscription(9)])
        .expect("write");
    let loaded = store.pine_subscriptions();
    assert_eq!(loaded.len(), 2);
    assert_eq!(
        (loaded[0].id, loaded[0].script_name.as_str()),
        (7, "My Script")
    );
    assert_eq!(loaded[1].id, 9);
}

#[test]
fn pine_event_claims_dedupe_stable_keys_but_not_frequency_all() {
    let store = Store::open_in_memory().expect("open");
    let first = store
        .claim_pine_alert_event(7, Some("7|3|1000|once"), 2_000)
        .expect("first claim");
    assert!(
        store
            .claim_pine_alert_event(7, Some("7|3|1000|once"), 2_001)
            .is_none()
    );
    let all_a = store
        .claim_pine_alert_event(7, None, 2_002)
        .expect("first freq_all event");
    let all_b = store
        .claim_pine_alert_event(7, None, 2_003)
        .expect("second freq_all event");
    assert_ne!(first, all_a);
    assert_ne!(all_a, all_b);
}

fn confirmed_alert(id: u64) -> PineAlertSubscription {
    PineAlertSubscription {
        source: "indicator('Test')\nalertcondition(close > open, 'Up')".into(),
        snapshot: Some(crate::model::alert::pine::PineAlertSnapshot {
            name: "My independent alert".into(),
            selector: PineAlertSelector::Condition(15),
            ..Default::default()
        }),
        ..subscription(id)
    }
}

fn trigger(subscription: &PineAlertSubscription, now_ms: i64) -> PineAlertHistoryEvent {
    use crate::model::alert::pine::PineAlertSignalKind;
    use crate::pine::builtins::alert::frequency::AlertFrequency;

    PineAlertHistoryEvent::from_signal(
        subscription,
        &AlertEvent {
            id: 1,
            site: 9,
            signal_site: 15,
            kind: PineAlertSignalKind::Condition,
            context: None,
            bar: 2,
            time: 1_000,
            message: "Up!".into(),
            frequency: AlertFrequency::All,
            is_realtime: true,
            close_time: 0,
            is_confirmed: true,
        },
        now_ms,
    )
}

/// An upgrade while a once-per-bar alert had already fired on the forming candle: the claim an
/// earlier build wrote (`alert|site|bar|frequency`) still holds that candle under the key that
/// carries the execution identity.
#[test]
fn a_claim_recorded_before_the_identity_was_in_the_key_still_holds_its_bar() {
    let store = Store::open_in_memory().expect("open");
    store.insert_pine_alert(&confirmed_alert(1)).unwrap();
    let stored = store.pine_alert(1).unwrap().unwrap();
    assert!(
        store
            .claim_pine_alert_event(1, Some("1|9|1000|once_per_bar"), 1_500)
            .is_some()
    );
    let key = claim_key(1, "identity", 9, 1_000, "once_per_bar");
    assert_eq!(
        store
            .record_pine_alert_event(&stored, Some(&key), &trigger(&stored, 2_000))
            .unwrap(),
        None,
        "the candle was claimed before the upgrade"
    );
    let next_bar = claim_key(1, "identity", 9, 2_000, "once_per_bar");
    assert!(
        store
            .record_pine_alert_event(&stored, Some(&next_bar), &trigger(&stored, 2_001))
            .unwrap()
            .is_some(),
        "the next candle is not"
    );
}

#[test]
fn row_edits_serialize_and_cannot_overwrite_another_writer() {
    use crate::store::other_writer;

    let path = other_writer::database("pine-alert-edit");
    let store = Store::open(&path).unwrap();
    store.insert_pine_alert(&confirmed_alert(1)).unwrap();
    let mut stale = store.pine_alert(1).unwrap().unwrap();
    let mut newer = stale.clone();
    newer.note = "other writer".into();
    newer.snapshot.as_mut().unwrap().revision = 2;
    let payload = json(&newer).unwrap().replace('\'', "''");
    stale.note = "stale editor".into();
    let wrote = other_writer::while_another_writes(
        &path,
        &format!("UPDATE pine_alert_subscription SET payload = '{payload}' WHERE id = '1'"),
        || store.update_pine_alert(&stale, 1).unwrap(),
    );
    assert!(!wrote);
    assert!(!store.delete_pine_alert(1, Some(1)).unwrap());
    assert_eq!(store.pine_alert(1).unwrap(), Some(newer));
    store.insert_pine_alert(&confirmed_alert(2)).unwrap();
    assert_eq!(
        store
            .pine_subscriptions()
            .iter()
            .map(|alert| alert.id)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(store.delete_pine_alert(1, Some(2)).unwrap());
    assert_eq!(store.pine_subscriptions()[0].id, 2);
}

#[test]
fn an_unreadable_row_is_preserved_and_does_not_block_independent_edits() {
    let store = Store::open_in_memory().unwrap();
    store.connection.execute_batch(
        "INSERT INTO pine_alert_subscription (id, position, payload) VALUES ('1', 0, 'unreadable');",
    ).unwrap();
    assert!(store.pine_subscriptions_strict().is_err());
    assert!(store.delete_pine_alert(1, None).is_err());
    assert_eq!(
        store.pine_alert_payload(1).unwrap().as_deref(),
        Some("unreadable")
    );
    store.insert_pine_alert(&confirmed_alert(2)).unwrap();
    let mut changed = store.pine_alert(2).unwrap().unwrap();
    changed.note = "still editable".into();
    assert!(store.update_pine_alert(&changed, 1).unwrap());
    assert_eq!(store.pine_alert(2).unwrap().unwrap().note, "still editable");
}

#[test]
fn migration_preserves_raw_legacy_and_pause_state_and_requires_review_for_stopped_alerts() {
    let store = Store::open_in_memory().unwrap();
    let mut original = subscription(1);
    original.state = PineAlertState::Paused;
    let mut stopped = subscription(2);
    stopped.state = PineAlertState::ScriptDeleted;
    store
        .replace_pine_subscriptions(&[original.clone(), stopped.clone()])
        .unwrap();
    let mut original_json = serde_json::to_value(&original).unwrap();
    original_json.as_object_mut().unwrap().remove("snapshot");
    original_json["olderBuildField"] = serde_json::Value::Bool(true);
    let original_json = json(&original_json).unwrap();
    store
        .connection
        .execute(
            "UPDATE pine_alert_subscription SET payload = ?1 WHERE id = '1'",
            [&original_json],
        )
        .unwrap();
    let mut replacement = confirmed_alert(1);
    replacement.snapshot.as_mut().unwrap().selector = PineAlertSelector::LegacyAll;
    let mut stopped_replacement = replacement.clone();
    stopped_replacement.id = 2;
    assert!(
        !store
            .migrate_pine_alert(&stopped, &stopped_replacement)
            .unwrap()
    );
    assert!(store.pine_alert(2).unwrap().unwrap().snapshot.is_none());
    store
        .connection
        .execute_batch(
            "CREATE TRIGGER reject_pine_migration BEFORE UPDATE ON pine_alert_subscription
         BEGIN SELECT RAISE(ABORT, 'migration failed'); END;",
        )
        .unwrap();
    assert!(store.migrate_pine_alert(&original, &replacement).is_err());
    assert_eq!(
        store.pine_alert_payload(1).unwrap(),
        Some(original_json.clone())
    );
    assert_eq!(
        store
            .connection
            .query_row("SELECT COUNT(*) FROM pine_alert_legacy", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    store
        .connection
        .execute_batch("DROP TRIGGER reject_pine_migration")
        .unwrap();
    assert!(store.migrate_pine_alert(&original, &replacement).unwrap());
    assert!(!store.migrate_pine_alert(&original, &replacement).unwrap());
    let migrated = store.pine_alert(1).unwrap().unwrap();
    assert_eq!(migrated.state, PineAlertState::Paused);
    assert_eq!(migrated.snapshot.unwrap().revision, 1);
    assert!(
        store
            .review_pine_alert(&stopped, &stopped_replacement)
            .unwrap()
    );
    let preserved: String = store
        .connection
        .query_row(
            "SELECT payload FROM pine_alert_legacy WHERE id = '1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(preserved, original_json);
}

#[test]
fn a_failed_history_insert_rolls_back_the_dedupe_claim_and_only_once_transition() {
    let store = Store::open_in_memory().unwrap();
    let mut subscription = confirmed_alert(1);
    subscription.snapshot.as_mut().unwrap().frequency = PineAlertFrequency::OnlyOnce;
    store.insert_pine_alert(&subscription).unwrap();
    let subscription = store.pine_alert(1).unwrap().unwrap();
    let event = trigger(&subscription, 2_000);
    store
        .connection
        .execute_batch(
            "CREATE TRIGGER reject_pine_history BEFORE INSERT ON pine_alert_history
         BEGIN SELECT RAISE(ABORT, 'history write failed'); END;",
        )
        .unwrap();
    assert!(
        store
            .record_pine_alert_event(&subscription, Some("bar"), &event)
            .is_err()
    );
    assert_eq!(
        store.pine_alert(1).unwrap().unwrap().state,
        PineAlertState::Active
    );
    store
        .connection
        .execute_batch("DROP TRIGGER reject_pine_history")
        .unwrap();
    let id = store
        .record_pine_alert_event(&subscription, Some("bar"), &event)
        .unwrap()
        .unwrap()
        .id;
    assert_eq!(
        store
            .record_pine_alert_event(&subscription, None, &event)
            .unwrap(),
        None
    );
    assert!(!store.update_pine_alert(&subscription, 1).unwrap());
    let completed = store.pine_alert(1).unwrap().unwrap();
    assert_eq!(completed.state, PineAlertState::Triggered);
    assert_eq!(completed.snapshot.unwrap().revision, 2);
    assert_eq!(store.pine_alert_history().unwrap()[0].id, id);
}

#[test]
fn dedupe_survives_reopen_and_clear_while_every_update_is_recorded() {
    use crate::model::webhook::{WebhookDeliveryResult, WebhookDeliveryState};
    use crate::store::other_writer;

    let path = other_writer::database("pine-alert-history");
    let store = Store::open(&path).unwrap();
    let mut subscription = confirmed_alert(1);
    subscription.webhook_endpoint_ids = vec![8];
    store.insert_pine_alert(&subscription).unwrap();
    let current = store.pine_alert(1).unwrap().unwrap();
    let first = trigger(&current, 2_000);
    let id = store
        .record_pine_alert_event(&current, Some("bar"), &first)
        .unwrap()
        .unwrap()
        .id;
    store.finish_pine_notification(id, true).unwrap();
    let delivery_id = store
        .claim_webhook_delivery(8, WebhookDeliverySource::Pine, id, 2_000)
        .unwrap();
    store.finish_webhook_delivery(
        delivery_id,
        &WebhookDeliveryResult {
            endpoint_id: 8,
            timestamp_ms: 2_400,
            duration_secs: 0.4,
            status_code: Some(200),
            error: None,
        },
    );
    drop(store);

    let store = Store::open(&path).unwrap();
    let events = store.pine_alert_history().unwrap();
    assert_eq!(events[0].name, "My independent alert");
    assert_eq!(events[0].message, "Up!");
    assert_eq!(events[0].desktop_delivery, AlertDeliveryState::Delivered);
    assert_eq!(
        events[0].webhook_deliveries[0].state,
        WebhookDeliveryState::Delivered
    );
    store.clear_pine_alert_history().unwrap();
    assert_eq!(
        store
            .record_pine_alert_event(&current, Some("bar"), &first)
            .unwrap(),
        None
    );
    assert!(store.pine_alert_history().unwrap().is_empty());
    let second = store
        .record_pine_alert_event(&current, None, &first)
        .unwrap()
        .unwrap()
        .id;
    let third = store
        .record_pine_alert_event(&current, None, &first)
        .unwrap()
        .unwrap()
        .id;
    assert_ne!(second, third);
    assert_eq!(
        store
            .pine_alert_history()
            .unwrap()
            .iter()
            .map(|event| event.id)
            .collect::<Vec<_>>(),
        vec![third, second]
    );
}

#[test]
fn paused_expired_stale_and_historical_events_do_not_claim() {
    let store = Store::open_in_memory().unwrap();
    let mut subscription = confirmed_alert(1);
    subscription.snapshot.as_mut().unwrap().expires_at_ms = Some(2_000);
    store.insert_pine_alert(&subscription).unwrap();
    let current = store.pine_alert(1).unwrap().unwrap();
    let too_late = trigger(&current, 2_000);
    let mut historical = trigger(&current, 1_500);
    historical.realtime = false;
    let mut other_market = current.clone();
    other_market.timeframe = "4h".into();
    assert_eq!(
        store
            .record_pine_alert_event(&other_market, None, &trigger(&other_market, 1_500))
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .record_pine_alert_event(&current, None, &too_late)
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .record_pine_alert_event(&current, None, &historical)
            .unwrap(),
        None
    );
    let mut paused = current;
    paused.state = PineAlertState::Paused;
    assert!(store.update_pine_alert(&paused, 1).unwrap());
    let paused = store.pine_alert(1).unwrap().unwrap();
    assert_eq!(
        store
            .record_pine_alert_event(&paused, None, &trigger(&paused, 1_999))
            .unwrap(),
        None
    );
    assert_eq!(store.expire_pine_alerts(1_999).unwrap(), 0);
    assert_eq!(store.expire_pine_alerts(2_000).unwrap(), 1);
    assert_eq!(store.expire_pine_alerts(2_000).unwrap(), 0);
    let expired = store.pine_alert(1).unwrap().unwrap();
    assert_eq!(expired.state, PineAlertState::Expired);
    assert_eq!(expired.snapshot.unwrap().revision, 3);
}

#[test]
fn an_unmatched_legacy_alert_requires_explicit_review_even_if_the_chart_returns() {
    let store = Store::open_in_memory().unwrap();
    let original = subscription(1);
    store
        .replace_pine_subscriptions(std::slice::from_ref(&original))
        .unwrap();
    assert!(store.begin_pine_alert_migration(1).unwrap());
    assert!(!store.begin_pine_alert_migration(1).unwrap());
    assert_eq!(store.pine_alert(1).unwrap().unwrap(), original);
    assert!(
        store
            .review_pine_alert(&original, &confirmed_alert(1))
            .unwrap()
    );
}

#[test]
fn only_a_named_condition_keeps_a_chosen_frequency() {
    let store = Store::open_in_memory().expect("open");
    let mut row = confirmed_alert(5);
    let snapshot = row.snapshot.as_mut().unwrap();
    snapshot.selector = PineAlertSelector::AnyAlertCall;
    snapshot.frequency = PineAlertFrequency::OnlyOnce;
    store.insert_pine_alert(&row).unwrap();
    let stored = store.pine_alert(5).unwrap().unwrap().snapshot.unwrap();
    assert_eq!(stored.frequency, PineAlertFrequency::All);

    let mut row = confirmed_alert(6);
    let snapshot = row.snapshot.as_mut().unwrap();
    snapshot.selector = PineAlertSelector::Condition(3);
    snapshot.frequency = PineAlertFrequency::OnlyOnce;
    store.insert_pine_alert(&row).unwrap();
    let stored = store.pine_alert(6).unwrap().unwrap().snapshot.unwrap();
    assert_eq!(stored.frequency, PineAlertFrequency::OnlyOnce);
}

/// The runner's copy of a definition can be one edit behind the stored row for a pass. A trigger
/// it fires then still stands if the edit left the execution identity alone (a rename at a bar
/// close must not drop that close), and is recorded as the copy rendered it; an edit that changes
/// what runs, a pause or a deletion still refuse it.
#[test]
fn a_trigger_from_before_a_delivery_edit_stands_but_not_from_before_an_execution_edit() {
    let store = Store::open_in_memory().unwrap();
    let mut alert = confirmed_alert(1);
    alert.snapshot.as_mut().unwrap().frequency = PineAlertFrequency::OnlyOnce;
    store.insert_pine_alert(&alert).unwrap();
    let running = store.pine_alert(1).unwrap().unwrap();

    let mut renamed = running.clone();
    let snapshot = renamed.snapshot.as_mut().unwrap();
    snapshot.name = "Renamed".into();
    snapshot.message = Some("new {{close}}".into());
    renamed.webhook_endpoint_ids = vec![4];
    assert!(store.update_pine_alert(&renamed, 1).unwrap());
    let mut moved = store.pine_alert(1).unwrap().unwrap();
    moved.timeframe = "4h".into();
    let moved_copy = moved.clone();
    // An execution edit in between: the trigger of the old configuration is refused.
    assert!(store.update_pine_alert(&moved, 2).unwrap());
    assert_eq!(
        store
            .record_pine_alert_event(&running, None, &trigger(&running, 2_000))
            .unwrap(),
        None
    );
    // Back to the old configuration (revision 4): the stale copy's trigger stands again.
    let mut restored = store.pine_alert(1).unwrap().unwrap();
    restored.timeframe = running.timeframe.clone();
    assert!(store.update_pine_alert(&restored, 3).unwrap());
    let event = trigger(&running, 2_000);
    let id = store
        .record_pine_alert_event(&running, None, &event)
        .unwrap()
        .expect("a rename does not drop the trigger")
        .id;
    let history = store.pine_alert_history().unwrap();
    assert_eq!(history[0].id, id);
    assert_eq!(history[0].revision, 1);
    assert_eq!(history[0].name, "My independent alert");
    assert_eq!(history[0].message, "Up!");
    // The one-shot completes on top of the stored revision, keeping the edits.
    let completed = store.pine_alert(1).unwrap().unwrap();
    assert_eq!(completed.state, PineAlertState::Triggered);
    assert_eq!(completed.snapshot.as_ref().unwrap().revision, 5);
    assert_eq!(completed.snapshot.as_ref().unwrap().name, "Renamed");
    assert_eq!(completed.webhook_endpoint_ids, [4]);
    assert_eq!(
        store
            .record_pine_alert_event(&moved_copy, None, &trigger(&moved_copy, 2_001))
            .unwrap(),
        None
    );
    assert!(store.delete_pine_alert(1, Some(5)).unwrap());
    assert_eq!(
        store
            .record_pine_alert_event(&running, None, &trigger(&running, 2_002))
            .unwrap(),
        None
    );
}

/// What a crashed owner left unfinished: a recent pending notification is handed out once, an
/// old one only marked failed, and a pending Pine webhook attempt is marked interrupted, never
/// handed out again. A second caller (the other process) finds nothing.
#[test]
fn interrupted_deliveries_are_handed_out_once_and_never_left_pending() {
    use crate::model::webhook::{
        WebhookDeliveryError, WebhookDeliveryResult, WebhookDeliveryState,
    };
    let store = Store::open_in_memory().unwrap();
    let mut alert = confirmed_alert(1);
    alert.webhook_endpoint_ids = vec![8];
    store.insert_pine_alert(&alert).unwrap();
    let alert = store.pine_alert(1).unwrap().unwrap();
    let record = |now| {
        store
            .record_pine_alert_event(&alert, None, &trigger(&alert, now))
            .unwrap()
            .unwrap()
            .id
    };
    let old = record(1_000);
    let recent = record(9_000);
    let delivered = record(9_500);
    store.finish_pine_notification(delivered, true).unwrap();
    let pending_webhook = store
        .claim_webhook_delivery(8, WebhookDeliverySource::Pine, recent, 9_000)
        .unwrap();
    let finished_webhook = store
        .claim_webhook_delivery(8, WebhookDeliverySource::Pine, delivered, 9_500)
        .unwrap();
    let ok = WebhookDeliveryResult {
        endpoint_id: 8,
        timestamp_ms: 9_600,
        duration_secs: 0.1,
        status_code: Some(200),
        error: None,
    };
    store.finish_webhook_delivery(finished_webhook, &ok);
    let price_webhook = store
        .claim_webhook_delivery(8, WebhookDeliverySource::Price, 77, 9_000)
        .unwrap();

    let owed = store.take_interrupted_pine_deliveries(5_000).unwrap();
    assert_eq!(
        owed.iter().map(|event| event.id).collect::<Vec<_>>(),
        [recent]
    );
    assert!(
        store
            .take_interrupted_pine_deliveries(0)
            .unwrap()
            .is_empty()
    );
    store
        .redelivered_pine_notification(recent, AlertDeliveryState::Delivered)
        .unwrap();
    // Only a handed-out notification is settled this way.
    store
        .redelivered_pine_notification(delivered, AlertDeliveryState::Failed)
        .unwrap();

    let history = store.pine_alert_history().unwrap();
    let state = |id| {
        history
            .iter()
            .find(|event| event.id == id)
            .unwrap()
            .desktop_delivery
    };
    assert_eq!(state(old), AlertDeliveryState::Failed);
    assert_eq!(state(recent), AlertDeliveryState::Delivered);
    assert_eq!(state(delivered), AlertDeliveryState::Delivered);
    let webhooks = store.webhook_deliveries(&[recent, delivered, 77]);
    let attempt = |event: u64| webhooks[&event][0].clone();
    assert_eq!(attempt(recent).id, pending_webhook);
    assert_eq!(attempt(recent).state, WebhookDeliveryState::Failed);
    assert_eq!(
        attempt(recent).error,
        Some(WebhookDeliveryError::Interrupted)
    );
    assert_eq!(attempt(delivered).state, WebhookDeliveryState::Delivered);
    // The price runtime settles its own attempts.
    assert_eq!(attempt(77).id, price_webhook);
    assert_eq!(attempt(77).state, WebhookDeliveryState::Pending);
}
