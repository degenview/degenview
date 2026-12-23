//! Crash recovery. Each test stops the app at one of the points where a half-finished sync is
//! most dangerous, starts a fresh core on the same database (all that survives a crash), and
//! checks nothing was lost, duplicated or sent twice.

use super::apply::{outbox_len, put, rows, watchlist};
use super::core::{Mac, mac};
use crate::sync::engine::apply::{ApplyCtx, apply_batch};
use crate::sync::engine::core::{Phase, SyncCore};
use crate::sync::record::scripts::NoScripts;
use crate::sync::transport::mock::{MockCloud, MockTransport};

fn pair() -> (MockCloud, Mac, Mac) {
    let cloud = MockCloud::new();
    let mut a = mac(&cloud, "Mac A", "acct", Some("acct"));
    let mut b = mac(&cloud, "Mac B", "acct", Some("acct"));
    a.apply = true;
    b.apply = true;
    (cloud, a, b)
}

/// The app was killed and relaunched: a new core on the same database, a new connection.
fn restart(mac: &mut Mac, cloud: &MockCloud, name: &str) {
    let now = mac.now.clone();
    let mut core = SyncCore::new(
        mac.store.clone(),
        MockTransport::new(cloud, name, "acct"),
        Box::new(move || now.load(std::sync::atomic::Ordering::Relaxed)),
    );
    core.set_script_cache(mac.script_cache.clone());
    mac.core = core;
    mac.core.start();
    mac.run();
}

fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..5 {
        a.core.request_sync();
        a.run();
        b.core.request_sync();
        b.run();
    }
}

#[test]
fn a_change_made_just_before_a_crash_uploads_after_restart() {
    let (cloud, mut a, _b) = pair();
    // Saved and queued in one transaction, then the app dies before any upload.
    put(&a, &[watchlist(10, "Just drawn", &[(1, "AAA")], false)]);
    assert_eq!(outbox_len(&a), 1);
    restart(&mut a, &cloud, "Mac A");
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(outbox_len(&a), 0);
    assert_eq!(a.phase(), Phase::UpToDate);
}

#[test]
fn a_crash_after_the_cloud_accepted_but_before_the_acknowledgement_does_not_duplicate() {
    let (cloud, mut a, mut b) = pair();
    put(&a, &[watchlist(10, "Once", &[(1, "AAA")], false)]);
    a.core.start();
    // Deliver the account event only: this stages and sends. The cloud accepts the record.
    let events = a.core.transport_mut().take_events();
    for event in events {
        a.deliver(event);
    }
    assert_eq!(cloud.save_attempts(), 1);
    // The acknowledgement is in the transport queue, but the process dies before reading it.
    assert_eq!(outbox_len(&a), 1);
    restart(&mut a, &cloud, "Mac A");
    b.core.start();
    assert_eq!(cloud.names(), ["watchlist.10"], "one logical record");
    assert_eq!(outbox_len(&a), 0);
    assert_eq!(a.phase(), Phase::UpToDate);
    settle(&mut a, &mut b);
    assert_eq!(
        rows(&b, "watchlist").len(),
        1,
        "and one list on the other Mac"
    );
}

#[test]
fn a_crash_during_a_batch_upload_resumes_without_losing_or_repeating_records() {
    let (cloud, mut a, mut b) = pair();
    let rows_to_make: Vec<_> = (1..=6).map(|id| (id, "x")).collect();
    let lists: Vec<_> = rows_to_make
        .iter()
        .map(|(id, name)| watchlist(*id + 100, name, &[], false))
        .collect();
    put(&a, &lists);
    a.core.start();
    let events = a.core.transport_mut().take_events();
    for event in events {
        a.deliver(event);
    }
    restart(&mut a, &cloud, "Mac A");
    b.core.start();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names().len(), 6);
    assert_eq!(rows(&b, "watchlist").len(), 6);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_failed_apply_rolls_back_and_the_changes_arrive_again_after_restart() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.run();
    b.run();
    put(&a, &[watchlist(10, "From A", &[(1, "AAA")], false)]);
    a.core.request_sync();
    a.run();

    // B fetches, but its disk fails while applying, and the app dies.
    b.hold_applies = true;
    b.core.request_sync();
    b.run();
    let batch = b.batches.last().cloned().expect("B received the change");
    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "CREATE TRIGGER fail_apply BEFORE INSERT ON watchlist BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    let state = b.store.lock().unwrap().sync_state().unwrap().unwrap();
    let ctx = ApplyCtx {
        device_id: state.device_id.clone(),
        device_name: state.device_name,
        now_ms: 1,
        date: "2026-10-20".into(),
    };
    {
        let store = b.store.lock().unwrap();
        assert!(apply_batch(&store, &mut NoScripts, &batch, &ctx).is_err());
    }
    assert!(rows(&b, "watchlist").is_empty(), "nothing half-applied");
    let checkpoint = b
        .store
        .lock()
        .unwrap()
        .sync_state()
        .unwrap()
        .unwrap()
        .engine_state;

    // Relaunch with the disk healthy. The checkpoint never moved past the failed batch.
    b.store
        .lock()
        .unwrap()
        .execute_raw("DROP TRIGGER fail_apply")
        .unwrap();
    b.hold_applies = false;
    restart(&mut b, &cloud, "Mac B");
    assert_eq!(
        b.store
            .lock()
            .unwrap()
            .sync_state()
            .unwrap()
            .unwrap()
            .engine_state
            .is_some(),
        checkpoint.is_some()
    );
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 1);
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn a_crash_after_applying_but_before_saving_the_checkpoint_reapplies_harmlessly() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.run();
    b.run();
    put(&a, &[watchlist(10, "From A", &[(1, "AAA")], false)]);
    a.core.request_sync();
    a.run();

    // B applies the change, then dies before the core records that it did.
    b.hold_applies = true;
    b.core.request_sync();
    b.run();
    let batch = b.batches.last().cloned().unwrap();
    b.apply_to_store(&batch);
    let after_first = rows(&b, "watchlist");
    assert_eq!(after_first.len(), 1);

    b.hold_applies = false;
    restart(&mut b, &cloud, "Mac B");
    settle(&mut a, &mut b);
    assert_eq!(
        rows(&b, "watchlist"),
        after_first,
        "applying twice changed nothing"
    );
    assert_eq!(outbox_len(&b), 0, "and nothing was echoed back");
    assert_eq!(cloud.save_attempts(), 1);
}

#[test]
fn a_crash_between_two_edits_of_the_same_item_keeps_the_latest() {
    let (cloud, mut a, _b) = pair();
    put(&a, &[watchlist(10, "v1", &[], false)]);
    a.core.start();
    let events = a.core.transport_mut().take_events();
    for event in events {
        a.deliver(event);
    }
    put(&a, &[watchlist(10, "v2", &[], false)]);
    restart(&mut a, &cloud, "Mac A");
    let record = cloud.record("watchlist.10").unwrap();
    let value: serde_json::Value = serde_json::from_slice(&record.payload).unwrap();
    assert_eq!(value["name"], "v2");
    assert_eq!(outbox_len(&a), 0);
}

#[test]
fn a_crash_while_signed_out_keeps_the_queue_for_when_the_account_returns() {
    let (cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    a.core.transport_mut().sign_out();
    a.run();
    put(&a, &[watchlist(10, "Offline", &[], false)]);
    restart(&mut a, &cloud, "Mac A");
    assert_eq!(
        outbox_len(&a),
        0,
        "the new launch is signed in, so it uploads"
    );
    assert_eq!(cloud.names(), ["watchlist.10"]);
}

#[test]
fn duplicate_and_out_of_order_deliveries_do_not_duplicate_anything() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.run();
    b.run();
    put(&a, &[watchlist(10, "v1", &[(1, "AAA")], false)]);
    a.core.request_sync();
    a.run();
    b.core.request_sync();
    b.run();
    let first = b.batches.last().cloned().unwrap();
    put(&a, &[watchlist(10, "v2", &[(1, "AAA")], false)]);
    a.core.request_sync();
    a.run();
    b.core.request_sync();
    b.run();
    // The older delivery shows up again, and the newer one twice.
    b.apply_to_store(&first);
    let latest = b.batches.last().cloned().unwrap();
    b.apply_to_store(&latest);
    b.apply_to_store(&latest);
    assert_eq!(rows(&b, "watchlist").len(), 1);
    assert_eq!(rows(&b, "watchlist")[0]["name"], "v2");
    // The old delivery may be what iCloud holds by now, so the newer version is sent again. It
    // held it all along, and nothing changes.
    let held = cloud.record("watchlist.10").unwrap().payload;
    b.core.request_sync();
    b.run();
    assert_eq!(outbox_len(&b), 0);
    assert_eq!(cloud.record("watchlist.10").unwrap().payload, held);
    settle(&mut a, &mut b);
    assert_eq!(rows(&a, "watchlist")[0]["name"], "v2");
    assert_eq!(rows(&b, "watchlist")[0]["name"], "v2");
}

// MARK: Portfolios and paper trading

fn save_portfolio(mac: &Mac) {
    use crate::model::portfolio::{Portfolio, PortfolioLedgerSnapshot};
    let snapshot = PortfolioLedgerSnapshot {
        portfolios: vec![Portfolio::new(1, "Main", 1_000)],
        ..Default::default()
    };
    mac.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&snapshot)
        .unwrap();
}

#[test]
fn a_portfolio_saved_just_before_a_crash_uploads_after_restart() {
    let (cloud, mut a, mut b) = pair();
    save_portfolio(&a);
    assert_eq!(outbox_len(&a), 1);
    restart(&mut a, &cloud, "Mac A");
    let shared = a.store.lock().unwrap().id_space().to_global(1);
    assert_eq!(cloud.names(), [format!("portfolio.{shared}")]);
    assert_eq!(outbox_len(&a), 0);
    b.core.start();
    settle(&mut a, &mut b);
    let on_b = b.store.lock().unwrap().portfolio_ledger().unwrap();
    assert_eq!(on_b.portfolios.len(), 1);
    assert_eq!(on_b.portfolios[0].id, shared);
}

#[test]
fn applying_a_portfolio_batch_twice_changes_nothing_the_second_time() {
    let (_cloud, mut a, mut b) = pair();
    save_portfolio(&a);
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    assert_eq!(b.batches.len(), 1);
    let batch = b.batches[0].clone();
    let before = b.store.lock().unwrap().portfolio_ledger().unwrap();
    let state = b.store.lock().unwrap().sync_state().unwrap().unwrap();
    let ctx = ApplyCtx {
        device_id: state.device_id,
        device_name: state.device_name,
        now_ms: 1,
        date: "2026-10-20".into(),
    };
    let store = b.store.lock().unwrap();
    let report = apply_batch(&store, &mut NoScripts, &batch, &ctx).unwrap();
    assert_eq!(store.portfolio_ledger().unwrap(), before);
    assert!(
        store.outbox().unwrap().is_empty(),
        "a replay is not an edit"
    );
    assert_eq!(report.conflicts, 0);
}

#[test]
fn a_crash_after_the_cloud_accepted_a_paper_account_does_not_duplicate_it() {
    use crate::model::paper::{PaperAccountSettings, PaperCurrency};
    let (cloud, mut a, mut b) = pair();
    let mut host = crate::host::paper::PaperHost::load(a.store.clone());
    host.create_account(
        "Main",
        PaperCurrency::Usd,
        1_000.0,
        PaperAccountSettings::default(),
    )
    .unwrap();
    a.advance(6_000);
    a.core.start();
    let events = a.core.transport_mut().take_events();
    for event in events {
        a.deliver(event);
    }
    assert_eq!(cloud.save_attempts(), 1);
    restart(&mut a, &cloud, "Mac A");
    b.core.start();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names().len(), 1, "one logical record");
    assert_eq!(outbox_len(&a), 0);
    assert_eq!(
        b.store
            .lock()
            .unwrap()
            .paper_trading()
            .unwrap()
            .accounts
            .len(),
        1
    );
}

fn engine_state(mac: &Mac) -> Option<Vec<u8>> {
    mac.store
        .lock()
        .unwrap()
        .sync_state()
        .unwrap()
        .unwrap()
        .engine_state
}

fn last_error(mac: &Mac) -> Option<String> {
    mac.core.status().last_error
}

#[test]
fn a_checkpoint_that_cannot_be_saved_is_kept_and_saved_when_the_disk_recovers() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    let before = engine_state(&b);

    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "CREATE TRIGGER no_checkpoint BEFORE UPDATE OF engine_state ON sync_state
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    put(&a, &[watchlist(10, "New", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 1, "the data itself arrived");
    assert_eq!(engine_state(&b), before, "the checkpoint cannot have moved");
    let message = last_error(&b).expect("the failure is reported");
    assert!(message.contains("save the sync position"), "{message}");

    b.store
        .lock()
        .unwrap()
        .execute_raw("DROP TRIGGER no_checkpoint")
        .unwrap();
    settle(&mut a, &mut b);
    assert_ne!(engine_state(&b), before, "saved once the disk works again");
    assert_eq!(last_error(&b), None);
}

#[test]
fn fetched_data_that_cannot_be_set_aside_holds_the_checkpoint_until_it_arrives_again() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    let before = engine_state(&b);

    // A record this version cannot read is kept in the inbox, and the inbox cannot be written.
    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "CREATE TRIGGER no_inbox BEFORE INSERT ON sync_inbox
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    cloud.put_from_elsewhere(
        super::core::raw("hologram.3", &serde_json::json!({"x": 1}), 1, 1, "Z"),
        "Z",
    );
    put(&a, &[watchlist(10, "Other", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    assert_eq!(
        engine_state(&b),
        before,
        "moved past a record that was never kept"
    );
    assert!(last_error(&b).is_some_and(|m| m.contains("keep what iCloud sent")));

    // The next launch, with a working disk, gets the record again and keeps it.
    b.store
        .lock()
        .unwrap()
        .execute_raw("DROP TRIGGER no_inbox")
        .unwrap();
    restart(&mut b, &cloud, "Mac B");
    settle(&mut a, &mut b);
    assert!(
        b.store
            .lock()
            .unwrap()
            .inbox()
            .unwrap()
            .iter()
            .any(|r| r.record_name == "hologram.3")
    );
    assert_ne!(engine_state(&b), before);
}

#[test]
fn a_queue_that_cannot_be_read_is_an_error_not_an_empty_queue() {
    let (_cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    a.store
        .lock()
        .unwrap()
        .execute_raw("ALTER TABLE sync_outbox RENAME TO sync_outbox_away")
        .unwrap();
    a.core.tick();
    let message = last_error(&a).expect("reported");
    assert!(
        message.contains("read the changes waiting to upload"),
        "{message}"
    );
    assert_eq!(
        a.core.status().phase,
        Phase::Error(crate::sync::transport::ErrorKind::Storage)
    );

    a.store
        .lock()
        .unwrap()
        .execute_raw("ALTER TABLE sync_outbox_away RENAME TO sync_outbox")
        .unwrap();
    a.core.tick();
    assert_eq!(last_error(&a), None);
}
