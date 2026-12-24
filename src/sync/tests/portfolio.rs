//! Portfolios and their transactions across two Macs, through the real core and apply layer.

use super::core::{Mac, mac};
use crate::model::portfolio::{
    Portfolio, PortfolioAsset, PortfolioCurrency, PortfolioLedgerSnapshot, PortfolioSource,
    PortfolioTransaction, PortfolioTransactionType,
};
use crate::store::Store;
use crate::store::sync::Load;
use crate::sync::engine::core::{RemoteBatch, RemoteRecord};
use crate::sync::record::policy::EntityKind;
use crate::sync::record::{RecordName, SCHEMA_VERSION, SyncRecord};
use crate::sync::transport::TransportEvent;
use crate::sync::transport::mock::MockCloud;
use degenview_market_core::DataSource;
use std::collections::HashMap;
use std::sync::atomic::Ordering;

fn pair() -> (MockCloud, Mac, Mac) {
    let cloud = MockCloud::new();
    let mut a = mac(&cloud, "Mac A", "acct", Some("acct"));
    let mut b = mac(&cloud, "Mac B", "acct", Some("acct"));
    a.apply = true;
    b.apply = true;
    a.core.start();
    b.core.start();
    (cloud, a, b)
}

fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..6 {
        a.core.request_sync();
        a.run();
        b.core.request_sync();
        b.run();
    }
}

fn tx(
    id: u64,
    portfolio: u64,
    kind: PortfolioTransactionType,
    quantity: f64,
    timestamp: i64,
) -> PortfolioTransaction {
    PortfolioTransaction {
        id,
        portfolio_id: portfolio,
        asset: PortfolioAsset {
            key: "binance:BTCUSDT".into(),
            symbol: "BTC".into(),
            name: "Bitcoin".into(),
            source: DataSource::Binance,
            quote_currency: PortfolioCurrency::Usd,
            metadata: HashMap::new(),
        },
        kind,
        quantity,
        price: Some(100.0),
        price_currency: PortfolioCurrency::Usd,
        fee: 0.0,
        fee_currency: PortfolioCurrency::Usd,
        timestamp,
        notes: String::new(),
        source: PortfolioSource::Manual,
        external_transaction_id: None,
        created_at: timestamp,
        updated_at: timestamp,
    }
}

const BUY: PortfolioTransactionType = PortfolioTransactionType::Buy;
const SELL: PortfolioTransactionType = PortfolioTransactionType::Sell;

fn save(mac: &Mac, portfolios: &[(u64, &str)], transactions: Vec<PortfolioTransaction>) {
    let snapshot = PortfolioLedgerSnapshot {
        portfolios: portfolios
            .iter()
            .map(|(id, name)| Portfolio::new(*id, *name, 1_000))
            .collect(),
        transactions,
        ..Default::default()
    };
    mac.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&snapshot)
        .unwrap();
}

fn ledger(mac: &Mac) -> PortfolioLedgerSnapshot {
    mac.store.lock().unwrap().portfolio_ledger().unwrap()
}

fn names(snapshot: &PortfolioLedgerSnapshot) -> Vec<String> {
    let mut names: Vec<_> = snapshot.portfolios.iter().map(|p| p.name.clone()).collect();
    names.sort();
    names
}

fn local_id(mac: &Mac, name: &str) -> u64 {
    ledger(mac)
        .portfolios
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("no portfolio {name}"))
        .id
}

fn ids(mac: &Mac) -> crate::sync::record::ids::IdSpace {
    mac.store.lock().unwrap().id_space()
}

const NANO: u64 = 1_700_000_000_000_000_000;

#[test]
fn a_portfolio_and_its_ledger_appear_on_the_other_mac_without_echoing_back() {
    let (_cloud, mut a, mut b) = pair();
    save(
        &a,
        &[(1, "Main")],
        vec![
            tx(NANO, 1, BUY, 2.0, 1_000),
            tx(NANO + 1, 1, SELL, 1.0, 2_000),
        ],
    );
    settle(&mut a, &mut b);
    let on_b = ledger(&b);
    assert_eq!(names(&on_b), ["Main"]);
    let shared = ids(&a).to_global(1);
    assert_eq!(on_b.portfolios[0].id, shared, "B holds A's shared id");
    assert_eq!(on_b.transactions.len(), 2);
    assert!(on_b.transactions.iter().all(|t| t.portfolio_id == shared));
    assert_eq!(a.outbox().len() + b.outbox().len(), 0, "no echo");
    // A's own data is untouched.
    assert_eq!(ledger(&a).portfolios[0].id, 1);
}

#[test]
fn two_macs_that_both_have_a_portfolio_one_keep_two_portfolios() {
    let (_cloud, mut a, mut b) = pair();
    save(&a, &[(1, "From A")], vec![tx(NANO, 1, BUY, 1.0, 1_000)]);
    save(&b, &[(1, "From B")], vec![tx(NANO + 5, 1, BUY, 3.0, 1_000)]);
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let snapshot = ledger(mac);
        assert_eq!(names(&snapshot), ["From A", "From B"]);
        assert_eq!(snapshot.transactions.len(), 2);
        // Each transaction belongs to the right portfolio on both Macs.
        for transaction in &snapshot.transactions {
            let portfolio = snapshot
                .portfolios
                .iter()
                .find(|p| p.id == transaction.portfolio_id)
                .expect("transaction has a portfolio");
            let expected = if transaction.quantity == 1.0 {
                "From A"
            } else {
                "From B"
            };
            assert_eq!(portfolio.name, expected);
        }
    }
    assert_eq!(local_id(&a, "From A"), 1);
    assert_eq!(local_id(&b, "From B"), 1);
    assert_eq!(a.outbox().len() + b.outbox().len(), 0);
}

#[test]
fn an_edit_on_the_other_mac_returns_to_the_original_small_id() {
    let (_cloud, mut a, mut b) = pair();
    save(&a, &[(1, "Main")], vec![tx(NANO, 1, BUY, 1.0, 1_000)]);
    settle(&mut a, &mut b);
    let mut on_b = ledger(&b);
    on_b.portfolios[0].name = "Renamed".into();
    on_b.transactions[0].quantity = 4.0;
    b.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_b)
        .unwrap();
    settle(&mut a, &mut b);
    let on_a = ledger(&a);
    assert_eq!(names(&on_a), ["Renamed"]);
    assert_eq!(on_a.portfolios[0].id, 1, "A still knows it as portfolio 1");
    assert_eq!(on_a.transactions[0].portfolio_id, 1);
    assert_eq!(on_a.transactions[0].quantity, 4.0);
    assert_eq!(a.outbox().len() + b.outbox().len(), 0);
}

#[test]
fn transactions_added_on_both_macs_are_both_kept() {
    let (_cloud, mut a, mut b) = pair();
    save(&a, &[(1, "Main")], vec![tx(NANO, 1, BUY, 5.0, 1_000)]);
    settle(&mut a, &mut b);
    let shared = ids(&a).to_global(1);
    let mut on_a = ledger(&a);
    on_a.transactions.push(tx(NANO + 10, 1, SELL, 1.0, 2_000));
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_a)
        .unwrap();
    let mut on_b = ledger(&b);
    on_b.transactions
        .push(tx(NANO + 20, shared, SELL, 2.0, 3_000));
    b.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_b)
        .unwrap();
    settle(&mut a, &mut b);
    assert_eq!(ledger(&a).transactions.len(), 3);
    assert_eq!(ledger(&b).transactions.len(), 3);
}

#[test]
fn deleting_a_portfolio_removes_it_and_its_transactions_on_the_other_mac() {
    let (_cloud, mut a, mut b) = pair();
    save(
        &a,
        &[(1, "Keep"), (2, "Drop")],
        vec![
            tx(NANO, 1, BUY, 1.0, 1_000),
            tx(NANO + 1, 2, BUY, 1.0, 1_000),
            tx(NANO + 2, 2, BUY, 2.0, 1_500),
        ],
    );
    settle(&mut a, &mut b);
    assert_eq!(ledger(&b).transactions.len(), 3);
    let mut on_a = ledger(&a);
    on_a.portfolios.retain(|p| p.id != 2);
    on_a.transactions.retain(|t| t.portfolio_id != 2);
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_a)
        .unwrap();
    settle(&mut a, &mut b);
    let on_b = ledger(&b);
    assert_eq!(names(&on_b), ["Keep"]);
    assert_eq!(on_b.transactions.len(), 1);
    assert_eq!(a.outbox().len() + b.outbox().len(), 0);
}

#[test]
fn applying_a_change_drops_the_valuation_history_after_it() {
    let (_cloud, mut a, mut b) = pair();
    save(&a, &[(1, "Main")], vec![tx(NANO, 1, BUY, 1.0, 1_000)]);
    settle(&mut a, &mut b);
    let shared = ids(&a).to_global(1);
    // B has valued the portfolio.
    let mut on_b = ledger(&b);
    // Valuing the portfolio clears what the first apply marked stale.
    on_b.invalidated_after.clear();
    on_b.historical_snapshots = vec![
        crate::model::portfolio::PortfolioSnapshot {
            portfolio_id: shared,
            timestamp: 1_500,
            value: 1.0,
            net_contributions: 1.0,
            realized_pnl: 0.0,
            unrealized_pnl: 0.0,
            is_complete: true,
        },
        crate::model::portfolio::PortfolioSnapshot {
            portfolio_id: shared,
            timestamp: 5_000,
            value: 2.0,
            net_contributions: 1.0,
            realized_pnl: 0.0,
            unrealized_pnl: 0.0,
            is_complete: true,
        },
    ];
    b.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_b)
        .unwrap();
    // A adds a transaction at time 4_000.
    let mut on_a = ledger(&a);
    on_a.transactions.push(tx(NANO + 1, 1, BUY, 1.0, 4_000));
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_a)
        .unwrap();
    settle(&mut a, &mut b);
    let on_b = ledger(&b);
    assert_eq!(on_b.transactions.len(), 2);
    let kept: Vec<_> = on_b
        .historical_snapshots
        .iter()
        .map(|s| s.timestamp)
        .collect();
    assert_eq!(kept, [1_500], "the snapshot after the change is gone");
    assert_eq!(on_b.invalidated_after.get(&shared), Some(&4_000));
}

#[test]
fn a_transaction_moved_between_portfolios_drops_the_history_of_both() {
    let (_cloud, mut a, mut b) = pair();
    save(
        &a,
        &[(1, "Main"), (2, "Other")],
        vec![tx(NANO, 1, BUY, 1.0, 1_000)],
    );
    settle(&mut a, &mut b);
    let (main, other) = (local_id(&b, "Main"), local_id(&b, "Other"));
    // B has valued both.
    let mut on_b = ledger(&b);
    on_b.invalidated_after.clear();
    b.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_b)
        .unwrap();
    // A moves the purchase to the other portfolio.
    let mut on_a = ledger(&a);
    on_a.transactions[0].portfolio_id = local_id(&a, "Other");
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_a)
        .unwrap();
    settle(&mut a, &mut b);
    let on_b = ledger(&b);
    assert_eq!(on_b.transactions[0].portfolio_id, other);
    assert_eq!(on_b.invalidated_after.get(&other), Some(&1_000));
    assert_eq!(
        on_b.invalidated_after.get(&main),
        Some(&1_000),
        "the portfolio it left no longer matches its stored history"
    );
}

// MARK: Held ledgers

fn cloud_record(store: &Store, kind: EntityKind, sync_id: &str, revision: u64) -> RemoteRecord {
    let Load::Found(entity) = store.load_projected(kind, sync_id).unwrap() else {
        panic!("{sync_id} is not stored");
    };
    RemoteRecord {
        record: SyncRecord {
            name: RecordName::new(kind, sync_id).unwrap(),
            schema_version: SCHEMA_VERSION,
            revision,
            origin_device: "other-mac".into(),
            modified_ms: 5,
            server_modified_ms: None,
            payload: entity.payload.clone(),
        },
        value: serde_json::from_slice(&entity.payload).unwrap(),
        system_fields: vec![1],
    }
}

fn apply(store: &Store, records: Vec<RemoteRecord>, deletions: Vec<RecordName>) {
    apply_at(store, 100, records, deletions);
}

fn apply_at(store: &Store, now_ms: i64, records: Vec<RemoteRecord>, deletions: Vec<RecordName>) {
    let state = store.sync_state().unwrap().unwrap();
    let ctx = crate::sync::engine::apply::ApplyCtx {
        device_id: state.device_id,
        device_name: state.device_name,
        now_ms,
        date: "2026-10-20".into(),
    };
    let batch = RemoteBatch {
        id: 1,
        records,
        deletions,
    };
    crate::sync::engine::apply::apply_batch(
        store,
        &mut crate::sync::record::scripts::NoScripts,
        &batch,
        &ctx,
    )
    .unwrap();
}

fn syncing_store() -> Store {
    let store = Store::open_in_memory().unwrap();
    let mut state = store.ensure_sync_state("Mac", "hw").unwrap();
    state.enabled = true;
    store.save_sync_state(&state).unwrap();
    store
}

/// A source Mac's store with a portfolio, a purchase and a sale of it.
fn source() -> (Store, String, String, String) {
    let source = syncing_store();
    let snapshot = PortfolioLedgerSnapshot {
        portfolios: vec![Portfolio::new(1, "Main", 1_000)],
        transactions: vec![
            tx(NANO, 1, BUY, 2.0, 1_000),
            tx(NANO + 1, 1, SELL, 2.0, 2_000),
        ],
        ..Default::default()
    };
    source.save_portfolio_ledger(&snapshot).unwrap();
    let ids = source.id_space();
    (
        source,
        ids.to_global(1).to_string(),
        NANO.to_string(),
        (NANO + 1).to_string(),
    )
}

fn held_reasons(store: &Store) -> Vec<(String, String)> {
    store
        .inbox()
        .unwrap()
        .into_iter()
        .map(|e| (e.record_name, e.reason))
        .collect()
}

#[test]
fn a_sale_that_arrives_before_its_purchase_is_held_then_applied() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    let portfolio_record = cloud_record(&source, EntityKind::Portfolio, &portfolio, 1);
    let sell_record = cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1);
    let buy_record = cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1);

    apply(&receiver, vec![portfolio_record, sell_record], vec![]);
    let held = held_reasons(&receiver);
    assert_eq!(
        held,
        [(format!("portfoliotx.{sell}"), "ledger_invalid".to_string())]
    );
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 0);
    assert_eq!(receiver.conflicts().unwrap().len(), 1);
    // Holding a record must not upload anything.
    assert!(receiver.outbox().unwrap().is_empty());

    apply(&receiver, vec![buy_record], vec![]);
    assert!(held_reasons(&receiver).is_empty(), "the sale was released");
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 2);
    assert!(receiver.outbox().unwrap().is_empty());
}

/// Another Mac deleted the portfolio with the purchase it knew of, not the sale. iCloud still
/// holds the sale, so it is no late copy while it waits here, first for the portfolio and then for
/// the purchase.
#[test]
fn a_sale_left_in_icloud_waits_for_its_portfolio_and_then_its_purchase() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    let saved_at = |kind, id: &str, server_ms| {
        let mut record = cloud_record(&source, kind, id, 1);
        record.record.server_modified_ms = Some(server_ms);
        record
    };
    let all = [
        (EntityKind::Portfolio, &portfolio),
        (EntityKind::PortfolioTransaction, &buy),
        (EntityKind::PortfolioTransaction, &sell),
    ];
    let first = all.map(|(kind, id)| saved_at(kind, id, 10)).to_vec();
    // Long after the upload, which would otherwise keep the portfolio.
    let later = 1_000_000;
    apply(&receiver, first, vec![]);
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 2);

    let deleted = all[..2]
        .iter()
        .map(|(kind, id)| RecordName::new(*kind, id.as_str()).unwrap())
        .collect();
    apply_at(&receiver, later, vec![], deleted);
    assert!(receiver.portfolio_ledger().unwrap().portfolios.is_empty());
    let waits = |reason: &str| [(format!("portfoliotx.{sell}"), reason.to_string())];
    assert_eq!(held_reasons(&receiver), waits("orphan"));

    let back = vec![saved_at(EntityKind::Portfolio, &portfolio, 20)];
    apply_at(&receiver, later, back, vec![]);
    assert_eq!(held_reasons(&receiver), waits("ledger_invalid"));
    let back = vec![saved_at(EntityKind::PortfolioTransaction, &buy, 21)];
    apply_at(&receiver, later, back, vec![]);
    assert!(held_reasons(&receiver).is_empty());
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 2);
}

#[test]
fn the_order_inside_one_batch_does_not_matter() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    let records = vec![
        cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
        cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
    ];
    apply(&receiver, records, vec![]);
    assert!(held_reasons(&receiver).is_empty());
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 2);
}

#[test]
fn a_transaction_that_arrives_before_its_portfolio_waits_for_it() {
    let (source, portfolio, buy, _) = source();
    let receiver = syncing_store();
    apply(
        &receiver,
        vec![cloud_record(
            &source,
            EntityKind::PortfolioTransaction,
            &buy,
            1,
        )],
        vec![],
    );
    assert_eq!(
        held_reasons(&receiver),
        [(format!("portfoliotx.{buy}"), "orphan".to_string())]
    );
    apply(
        &receiver,
        vec![cloud_record(&source, EntityKind::Portfolio, &portfolio, 1)],
        vec![],
    );
    assert!(held_reasons(&receiver).is_empty());
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 1);
}

#[test]
fn a_remote_delete_of_a_purchase_that_a_sale_needs_is_not_applied() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        ],
        vec![],
    );
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 2);
    apply(
        &receiver,
        vec![],
        vec![RecordName::new(EntityKind::PortfolioTransaction, buy.clone()).unwrap()],
    );
    let after = receiver.portfolio_ledger().unwrap();
    assert_eq!(after.transactions.len(), 2, "the ledger stays possible");
    // The purchase goes back to iCloud instead of silently diverging.
    let queued: Vec<_> = receiver
        .outbox()
        .unwrap()
        .into_iter()
        .map(|row| row.sync_id)
        .collect();
    assert_eq!(queued, [buy]);
}

#[test]
fn an_edit_beats_a_remote_portfolio_delete_and_keeps_its_transactions() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        ],
        vec![],
    );
    // The receiver renames the portfolio, then another Mac's delete arrives.
    let mut ledger = receiver.portfolio_ledger().unwrap();
    ledger.portfolios[0].name = "Renamed here".into();
    receiver.save_portfolio_ledger(&ledger).unwrap();
    apply(
        &receiver,
        vec![],
        vec![
            RecordName::new(EntityKind::Portfolio, portfolio.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, buy.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, sell.clone()).unwrap(),
        ],
    );
    let after = receiver.portfolio_ledger().unwrap();
    assert_eq!(after.portfolios.len(), 1);
    assert_eq!(after.transactions.len(), 2, "its ledger is kept with it");
}

#[test]
fn the_notice_for_a_held_sale_goes_away_once_its_purchase_arrives() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    // The sale arrives in an earlier batch than the purchase it needs.
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        ],
        vec![],
    );
    assert_eq!(
        receiver.portfolio_ledger().unwrap().transactions.len(),
        0,
        "held, not applied"
    );
    assert_eq!(receiver.conflicts().unwrap().len(), 1, "with a notice");
    apply(
        &receiver,
        vec![cloud_record(
            &source,
            EntityKind::PortfolioTransaction,
            &buy,
            1,
        )],
        vec![],
    );
    assert_eq!(
        receiver.portfolio_ledger().unwrap().transactions.len(),
        2,
        "both are in once the purchase is here"
    );
    assert!(
        receiver.conflicts().unwrap().is_empty(),
        "nothing is waiting any more, so no notice"
    );
}

#[test]
fn a_transaction_added_here_keeps_a_portfolio_another_mac_deleted() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        ],
        vec![],
    );
    // The receiver adds a purchase that has not reached iCloud yet; meanwhile another Mac, which
    // never saw it, deleted the portfolio.
    let mut ledger = receiver.portfolio_ledger().unwrap();
    let local = ledger.portfolios[0].id;
    ledger
        .transactions
        .push(tx(NANO + 2, local, BUY, 5.0, 3_000));
    receiver.save_portfolio_ledger(&ledger).unwrap();
    apply(
        &receiver,
        vec![],
        vec![
            RecordName::new(EntityKind::Portfolio, portfolio.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, buy.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, sell.clone()).unwrap(),
        ],
    );
    let after = receiver.portfolio_ledger().unwrap();
    assert_eq!(after.portfolios.len(), 1, "the portfolio stays");
    assert_eq!(
        after.transactions.len(),
        3,
        "with the purchase made here and the ledger it needs"
    );
    // It goes back to iCloud for the Mac that deleted it.
    let queued: Vec<_> = receiver
        .outbox()
        .unwrap()
        .into_iter()
        .map(|row| row.kind)
        .collect();
    assert!(queued.contains(&EntityKind::Portfolio), "{queued:?}");
}

/// The receiver adds a purchase, iCloud accepts it at `uploaded_at`, and another Mac's delete of the
/// portfolio is applied at `now`. Returns the receiver's portfolio and transaction counts.
fn delete_after_upload(uploaded_at: i64, now: i64) -> (usize, usize) {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        ],
        vec![],
    );
    let mut ledger = receiver.portfolio_ledger().unwrap();
    let local = ledger.portfolios[0].id;
    ledger
        .transactions
        .push(tx(NANO + 2, local, BUY, 5.0, 3_000));
    receiver.save_portfolio_ledger(&ledger).unwrap();
    // iCloud accepts the new purchase before the delete is seen here.
    let row = receiver
        .outbox()
        .unwrap()
        .into_iter()
        .find(|row| row.kind == EntityKind::PortfolioTransaction)
        .expect("the purchase is queued");
    receiver
        .ack_saved(
            row.seq,
            row.kind,
            &row.sync_id,
            "sent",
            crate::store::sync::CloudVersion {
                system_fields: &[1],
                server_modified_ms: None,
            },
            uploaded_at,
        )
        .unwrap();
    apply_at(
        &receiver,
        now,
        vec![],
        vec![
            RecordName::new(EntityKind::Portfolio, portfolio.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, buy.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, sell.clone()).unwrap(),
        ],
    );
    let after = receiver.portfolio_ledger().unwrap();
    (after.portfolios.len(), after.transactions.len())
}

#[test]
fn a_purchase_uploaded_a_moment_ago_also_keeps_the_portfolio_another_mac_deleted() {
    // Uploaded 10 s before the delete is applied: the other Mac cannot have seen it.
    assert_eq!(delete_after_upload(90_000, 100_000), (1, 3));
}

#[test]
fn a_purchase_uploaded_long_ago_does_not_keep_the_portfolio() {
    // Uploaded two minutes earlier: the other Mac had time to see it and deleted anyway.
    assert_eq!(delete_after_upload(1_000, 121_000), (0, 0));
}

#[test]
fn a_remote_portfolio_delete_still_takes_transactions_that_icloud_already_has() {
    let (source, portfolio, buy, sell) = source();
    let receiver = syncing_store();
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1),
        ],
        vec![],
    );
    apply(
        &receiver,
        vec![],
        vec![
            RecordName::new(EntityKind::Portfolio, portfolio.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, buy.clone()).unwrap(),
            RecordName::new(EntityKind::PortfolioTransaction, sell.clone()).unwrap(),
        ],
    );
    let after = receiver.portfolio_ledger().unwrap();
    assert!(after.portfolios.is_empty());
    assert!(after.transactions.is_empty());
}

#[test]
fn the_portfolios_switch_holds_records_until_it_is_back_on() {
    let (source, portfolio, buy, _) = source();
    let receiver = syncing_store();
    receiver
        .set_category_enabled(crate::sync::record::policy::Category::Portfolios, false)
        .unwrap();
    apply(
        &receiver,
        vec![
            cloud_record(&source, EntityKind::Portfolio, &portfolio, 1),
            cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1),
        ],
        vec![],
    );
    assert!(receiver.portfolio_ledger().unwrap().portfolios.is_empty());
    assert_eq!(held_reasons(&receiver).len(), 2);
    receiver
        .set_category_enabled(crate::sync::record::policy::Category::Portfolios, true)
        .unwrap();
    apply(&receiver, vec![], vec![]);
    assert_eq!(receiver.portfolio_ledger().unwrap().portfolios.len(), 1);
    assert_eq!(receiver.portfolio_ledger().unwrap().transactions.len(), 1);
}

// MARK: Cards follow the portfolio

#[test]
fn a_portfolio_card_in_a_watchlist_follows_the_portfolio_to_the_other_mac() {
    use crate::model::portfolio::card::{CardKind, PortfolioCard};
    use crate::model::watchlist::{Watchlist, WatchlistEntry, WatchlistInstrument};
    use degenview_market_core::InstrumentId;

    let (_cloud, mut a, mut b) = pair();
    // B already has its own portfolio 1, which a naive id would collide with.
    save(&b, &[(1, "B's own")], vec![]);
    save(&a, &[(1, "A's main")], vec![]);
    let card = PortfolioCard::new(CardKind::Allocation, Some(1));
    let list = Watchlist {
        id: 10,
        name: "Cards".into(),
        entries: vec![WatchlistEntry::Instrument(WatchlistInstrument {
            id: 1,
            instrument: InstrumentId::new(DataSource::CoinMarketCap, "portfolio:allocation:1"),
            name: "Allocation".into(),
            label: "Allocation".into(),
            display_name: None,
            image_url: None,
            card: Some(card),
            resolved_name: None,
        })],
        display: Default::default(),
        is_favorites: false,
        created_at_ms: 1,
        updated_at_ms: 2,
    };
    a.store
        .lock()
        .unwrap()
        .replace_documents(
            "watchlist",
            &[super::core::Raw(serde_json::to_value(list).unwrap())],
        )
        .unwrap();
    settle(&mut a, &mut b);
    let shared = ids(&a).to_global(1);
    let on_b = b.store.lock().unwrap().raw_rows("watchlist").unwrap();
    let entry = &on_b[0]["entries"][0]["Instrument"];
    assert_eq!(entry["card"]["portfolio_id"], shared);
    assert_eq!(
        entry["instrument"]["symbol"],
        format!("portfolio:allocation:{shared}")
    );
    // The card points at A's portfolio on B, not at B's own portfolio 1.
    assert_eq!(local_id(&b, "A's main"), shared);
    assert_eq!(local_id(&b, "B's own"), 1);
    // And back on A it is the small id again.
    let on_a = a.store.lock().unwrap().raw_rows("watchlist").unwrap();
    assert_eq!(
        on_a[0]["entries"][0]["Instrument"]["card"]["portfolio_id"],
        1
    );
    assert_eq!(a.outbox().len() + b.outbox().len(), 0);
}

#[test]
fn a_portfolio_card_in_a_layout_follows_the_portfolio_to_the_other_mac() {
    use serde_json::json;
    let (_cloud, mut a, mut b) = pair();
    save(&b, &[(1, "B's own")], vec![]);
    save(&a, &[(1, "A's main")], vec![]);
    let indicators = serde_json::to_value(crate::model::IndicatorConfig::default()).unwrap();
    let source = serde_json::to_value(DataSource::CoinMarketCap).unwrap();
    let layout = json!({
        "id": 30, "name": "Dashboard", "timeframe": "Day", "created_at_ms": 1,
        "candle_count": 0,
        "charts": [{
            "id": 1, "symbol": "portfolio:allocation:1", "source": source, "log_scale": false,
            "y_zoom": 1.0, "indicators": indicators, "drawings": [],
            "card": {"kind": "allocation", "portfolio_id": 1, "range": "OneMonth"},
        }],
    });
    assert!(crate::store::sync::row_decodes(
        "saved_view",
        &layout.to_string()
    ));
    a.store
        .lock()
        .unwrap()
        .replace_documents("saved_view", &[super::core::Raw(layout)])
        .unwrap();
    settle(&mut a, &mut b);
    let shared = ids(&a).to_global(1);
    let on_b = b.store.lock().unwrap().raw_rows("saved_view").unwrap();
    assert_eq!(on_b[0]["charts"][0]["card"]["portfolio_id"], shared);
    assert_eq!(
        on_b[0]["charts"][0]["symbol"],
        format!("portfolio:allocation:{shared}")
    );
    let on_a = a.store.lock().unwrap().raw_rows("saved_view").unwrap();
    assert_eq!(on_a[0]["charts"][0]["card"]["portfolio_id"], 1);
    assert_eq!(on_a[0]["charts"][0]["symbol"], "portfolio:allocation:1");
    assert_eq!(a.outbox().len() + b.outbox().len(), 0);
}

#[test]
fn a_portfolio_renamed_elsewhere_comes_back_with_its_transactions_after_a_queued_delete() {
    let (cloud, mut a, mut b) = pair();
    save(&a, &[(1, "Main")], vec![tx(NANO, 1, BUY, 2.0, 1_000)]);
    settle(&mut a, &mut b);
    let mut snapshot = ledger(&a);
    snapshot.portfolios[0].name = "Renamed".into();
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&snapshot)
        .unwrap();
    a.run();
    save(&b, &[], vec![]);
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        assert_eq!(names(&ledger(mac)), ["Renamed"]);
        assert_eq!(ledger(mac).transactions.len(), 1);
        assert_eq!(mac.outbox().len(), 0);
    }
    assert_eq!(cloud.names().len(), 2, "{:?}", cloud.names());
    assert!(b.store.lock().unwrap().revived_portfolios().is_empty());
}

#[test]
fn quitting_before_a_revived_portfolio_is_fetched_again_does_not_lose_its_transactions() {
    let (cloud, mut a, mut b) = pair();
    save(&a, &[(1, "Main")], vec![tx(NANO, 1, BUY, 2.0, 1_000)]);
    settle(&mut a, &mut b);
    let mut snapshot = ledger(&a);
    snapshot.portfolios[0].name = "Renamed".into();
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&snapshot)
        .unwrap();
    a.run();
    save(&b, &[], vec![]);
    // B quits once the rename is applied, before that fetch reports its end.
    b.core.request_sync();
    for event in b.core.transport_mut().take_events() {
        if matches!(event, TransportEvent::Fetched { .. }) {
            b.deliver(event);
        }
    }
    // Launched, and quit again before the fetch from the start has answered; then launched.
    b.relaunch(&cloud, "Mac B");
    b.core.start();
    b.relaunch(&cloud, "Mac B");
    b.start();
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        assert_eq!(names(&ledger(mac)), ["Renamed"]);
        assert_eq!(ledger(mac).transactions.len(), 1);
        assert_eq!(mac.outbox().len(), 0);
    }
    assert_eq!(cloud.names().len(), 2, "{:?}", cloud.names());
}

/// A transaction the deleting Mac had not placed in the portfolio stays in iCloud. A Mac that
/// dropped its own copy along with the portfolio is never sent that record again, so it has to
/// keep it for when the portfolio comes back.
#[test]
fn a_transaction_dropped_with_a_deleted_portfolio_returns_with_it() {
    let (cloud, mut a, mut b) = pair();
    save(&a, &[(1, "Main")], vec![]);
    settle(&mut a, &mut b);
    let mut c = mac(&cloud, "Mac C", "acct", Some("acct"));
    c.apply = true;
    c.core.start();
    c.run();
    let portfolio = local_id(&b, "Main");
    save(
        &b,
        &[(portfolio, "Main")],
        vec![tx(NANO, portfolio, BUY, 1.0, 1_000)],
    );
    settle(&mut a, &mut b);
    for mac in [&a, &b, &c] {
        mac.now.fetch_add(60_000, Ordering::Relaxed);
    }

    // Mac A renames it while Mac C, which has not seen the transaction, deletes it.
    let mut on_a = ledger(&a);
    on_a.portfolios[0].name = "Renamed".into();
    a.store
        .lock()
        .unwrap()
        .save_portfolio_ledger(&on_a)
        .unwrap();
    save(&c, &[], vec![]);
    c.core.request_sync();
    c.run();
    b.core.request_sync();
    b.run();
    assert!(ledger(&b).portfolios.is_empty());

    for _ in 0..2 {
        settle(&mut a, &mut b);
        c.core.request_sync();
        c.run();
    }
    for mac in [&a, &b, &c] {
        assert_eq!(names(&ledger(mac)), ["Renamed"]);
        assert_eq!(ledger(mac).transactions.len(), 1);
    }
}

/// A delete still unanswered when its portfolio comes back is given a new place in the queue. It
/// is still one of those the return takes back.
#[test]
fn a_transaction_delete_sent_again_is_still_taken_back_with_its_portfolio() {
    let (source, portfolio, buy, sell) = source();
    let renamed = syncing_store();
    let mut record = cloud_record(&source, EntityKind::Portfolio, &portfolio, 1);
    let original = record.clone();
    record.value["name"] = "Renamed".into();
    record.record.payload = serde_json::to_vec(&record.value).unwrap();
    record.record.revision = 2;
    let buy_record = cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1);
    let sell_record = cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1);
    apply(
        &renamed,
        vec![original, buy_record.clone(), sell_record.clone()],
        vec![],
    );
    renamed
        .save_portfolio_ledger(&PortfolioLedgerSnapshot::default())
        .unwrap();
    apply(&renamed, vec![record], vec![]);

    let unanswered: Vec<i64> = renamed
        .outbox()
        .unwrap()
        .iter()
        .filter(|row| row.kind == EntityKind::PortfolioTransaction)
        .map(|row| row.seq)
        .collect();
    assert_eq!(unanswered.len(), 2);
    renamed.renumber_outbox(&unanswered).unwrap();
    apply(&renamed, vec![buy_record, sell_record], vec![]);
    assert_eq!(renamed.portfolio_ledger().unwrap().transactions.len(), 2);
}

/// A portfolio brought back takes back the deletes of its transactions that were queued with it,
/// not one the user makes afterwards, while the fetch from the start is still owed.
#[test]
fn a_transaction_deleted_after_its_portfolio_came_back_stays_deleted() {
    let (source, portfolio, buy, sell) = source();
    let renamed = syncing_store();
    let mut record = cloud_record(&source, EntityKind::Portfolio, &portfolio, 1);
    let original = record.clone();
    record.value["name"] = "Renamed".into();
    record.record.payload = serde_json::to_vec(&record.value).unwrap();
    record.record.revision = 2;
    let buy_record = cloud_record(&source, EntityKind::PortfolioTransaction, &buy, 1);
    let sell_record = cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1);
    apply(
        &renamed,
        vec![original, buy_record.clone(), sell_record.clone()],
        vec![],
    );

    // The portfolio is deleted here, and comes back because another Mac renamed it.
    renamed
        .save_portfolio_ledger(&PortfolioLedgerSnapshot::default())
        .unwrap();
    apply(&renamed, vec![record], vec![]);
    apply(&renamed, vec![buy_record.clone(), sell_record], vec![]);
    let mut snapshot = renamed.portfolio_ledger().unwrap();
    assert_eq!(snapshot.transactions.len(), 2);

    // Now one purchase is removed again, and its unchanged record is fetched once more.
    snapshot.transactions.retain(|t| t.id == NANO);
    renamed.save_portfolio_ledger(&snapshot).unwrap();
    let again = cloud_record(&source, EntityKind::PortfolioTransaction, &sell, 1);
    apply(&renamed, vec![again], vec![]);
    let kind = EntityKind::PortfolioTransaction;
    assert!(renamed.delete_queued(kind, &sell).unwrap());
    assert_eq!(renamed.portfolio_ledger().unwrap().transactions.len(), 1);
}
