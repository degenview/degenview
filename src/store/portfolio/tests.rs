use super::*;
use crate::model::portfolio::gaps::{HistoryGap, UnpricedHistory};
use crate::model::portfolio::{
    PortfolioAsset, PortfolioCurrency, PortfolioSnapshot, PortfolioTransaction,
};
use degenview_market_core::DataSource;
use std::collections::HashMap;

fn portfolio(id: u64) -> Portfolio {
    Portfolio::new(id, "Main", 1_000)
}

fn transaction(id: u64, portfolio_id: u64) -> PortfolioTransaction {
    PortfolioTransaction {
        id,
        portfolio_id,
        asset: PortfolioAsset {
            key: "binance:BTCUSDT".into(),
            symbol: "BTC".into(),
            name: "Bitcoin".into(),
            source: DataSource::Binance,
            quote_currency: PortfolioCurrency::Usd,
            metadata: HashMap::new(),
        },
        kind: crate::model::portfolio::PortfolioTransactionType::Buy,
        quantity: 1.0,
        price: Some(50_000.0),
        price_currency: PortfolioCurrency::Usd,
        fee: 0.0,
        fee_currency: PortfolioCurrency::Usd,
        timestamp: 2_000,
        notes: String::new(),
        source: crate::model::portfolio::PortfolioSource::Manual,
        external_transaction_id: None,
        created_at: 2_000,
        updated_at: 2_000,
    }
}

#[test]
fn ledger_round_trips() {
    let store = Store::open_in_memory().expect("open");
    let snapshot = PortfolioLedgerSnapshot {
        portfolios: vec![portfolio(3)],
        transactions: vec![transaction(9, 3)],
        historical_snapshots: vec![PortfolioSnapshot {
            portfolio_id: 3,
            timestamp: 2_500,
            value: 50_000.0,
            net_contributions: 50_000.0,
            realized_pnl: 0.0,
            unrealized_pnl: 0.0,
            is_complete: true,
        }],
        selected_portfolio_id: Some(3),
        invalidated_after: HashMap::from([(3, 2_500)]),
        unpriced_history: HashMap::from([(
            3,
            UnpricedHistory {
                from: 2_000,
                gaps: [("binance:BTCUSDT".to_owned(), HistoryGap::Unreachable)].into(),
                retry_at: Some(9_000),
                attempts: 2,
                ..Default::default()
            },
        )]),
    };
    store.save_portfolio_ledger(&snapshot).expect("save");

    let loaded = store.portfolio_ledger().expect("load");
    assert_eq!(loaded.portfolios.len(), 1);
    assert_eq!(loaded.transactions.len(), 1);
    assert_eq!(loaded.historical_snapshots.len(), 1);
    assert_eq!(loaded.selected_portfolio_id, Some(3));
    assert_eq!(loaded.invalidated_after.get(&3), Some(&2_500));
    assert_eq!(loaded.unpriced_history, snapshot.unpriced_history);
}

// MARK: Sync tracking

use crate::model::ids::GLOBAL_BASE;
use crate::store::sync::Load;
use crate::sync::record::ids::IdSpace;
use crate::sync::record::policy::EntityKind;

fn syncing_store() -> Store {
    let store = Store::open_in_memory().expect("open");
    let mut state = store.ensure_sync_state("Mac", "hw").expect("state");
    state.enabled = true;
    store.save_sync_state(&state).expect("enable");
    store
}

fn queued(store: &Store) -> Vec<(String, String, String)> {
    let mut rows: Vec<_> = store
        .outbox()
        .expect("outbox")
        .into_iter()
        .map(|row| {
            (
                row.kind.prefix().to_string(),
                row.sync_id,
                format!("{:?}/{:?}", row.op, row.state),
            )
        })
        .collect();
    rows.sort();
    rows
}

/// Pretends the cloud accepted this outbox entry.
fn complete(store: &Store, row: &crate::store::sync::OutboxRow) {
    match row.op {
        crate::store::sync::OutboxOp::Upsert => {
            let Load::Found(entity) = store.load_projected(row.kind, &row.sync_id).unwrap() else {
                panic!("nothing to upload for {}", row.sync_id);
            };
            store
                .ack_saved(
                    row.seq,
                    row.kind,
                    &row.sync_id,
                    &entity.hash,
                    crate::store::sync::CloudVersion {
                        system_fields: &[1],
                        server_modified_ms: None,
                    },
                    0,
                )
                .unwrap();
        }
        crate::store::sync::OutboxOp::Delete => {
            store.ack_deleted(row.seq, row.kind, &row.sync_id).unwrap();
        }
    }
}

fn ledger(portfolios: &[u64], transactions: &[(u64, u64)]) -> PortfolioLedgerSnapshot {
    PortfolioLedgerSnapshot {
        portfolios: portfolios.iter().map(|id| portfolio(*id)).collect(),
        transactions: transactions
            .iter()
            .map(|(id, portfolio_id)| transaction(*id, *portfolio_id))
            .collect(),
        ..Default::default()
    }
}

#[test]
fn small_ids_sync_under_this_databases_tag() {
    let store = syncing_store();
    let ids = store.id_space();
    store
        .save_portfolio_ledger(&ledger(&[1], &[(2, 1)]))
        .expect("save");
    let global_portfolio = ids.to_global(1).to_string();
    assert!(ids.to_global(1) >= GLOBAL_BASE);
    assert_eq!(
        queued(&store),
        [
            (
                "portfolio".into(),
                global_portfolio.clone(),
                "Upsert/Pending".into()
            ),
            (
                "portfoliotx".into(),
                ids.to_global(2).to_string(),
                "Upsert/Pending".into()
            ),
        ]
    );
    let Load::Found(found) = store
        .load_projected(EntityKind::Portfolio, &global_portfolio)
        .expect("load")
    else {
        panic!("portfolio not found");
    };
    let payload: serde_json::Value = serde_json::from_slice(&found.payload).unwrap();
    assert_eq!(payload["id"], ids.to_global(1));
    assert_eq!(found.local_id, "1");
    // The row on disk keeps its small id.
    assert_eq!(store.portfolio_ledger().unwrap().portfolios[0].id, 1);
}

#[test]
fn two_databases_do_not_share_a_portfolio_one() {
    let (a, b) = (syncing_store(), syncing_store());
    assert_ne!(a.id_space(), b.id_space());
    a.save_portfolio_ledger(&ledger(&[1], &[])).unwrap();
    b.save_portfolio_ledger(&ledger(&[1], &[])).unwrap();
    assert_ne!(queued(&a), queued(&b));
}

#[test]
fn nanosecond_transaction_ids_sync_unchanged() {
    let store = syncing_store();
    let id = 1_700_000_000_000_000_000;
    store
        .save_portfolio_ledger(&ledger(&[1], &[(id, 1)]))
        .unwrap();
    assert!(
        queued(&store)
            .iter()
            .any(|row| row.0 == "portfoliotx" && row.1 == id.to_string())
    );
}

#[test]
fn saving_the_same_ledger_again_queues_nothing_new() {
    let store = syncing_store();
    store
        .save_portfolio_ledger(&ledger(&[1], &[(2, 1)]))
        .unwrap();
    let before = store.outbox().unwrap();
    store
        .save_portfolio_ledger(&ledger(&[1], &[(2, 1)]))
        .unwrap();
    assert_eq!(store.outbox().unwrap(), before);
}

#[test]
fn editing_and_deleting_one_transaction_queues_just_that_one() {
    let store = syncing_store();
    store
        .save_portfolio_ledger(&ledger(&[1], &[(2, 1), (3, 1)]))
        .unwrap();
    let ids = store.id_space();
    // Pretend the first upload completed.
    for row in store.outbox().unwrap() {
        complete(&store, &row);
    }
    let mut edited = ledger(&[1], &[(2, 1), (3, 1)]);
    edited.transactions[0].quantity = 5.0;
    store.save_portfolio_ledger(&edited).unwrap();
    assert_eq!(
        queued(&store),
        [(
            "portfoliotx".into(),
            ids.to_global(2).to_string(),
            "Upsert/Pending".into()
        )]
    );
    for row in store.outbox().unwrap() {
        complete(&store, &row);
    }
    store
        .save_portfolio_ledger(&ledger(&[1], &[(3, 1)]))
        .unwrap();
    assert_eq!(
        queued(&store),
        [(
            "portfoliotx".into(),
            ids.to_global(2).to_string(),
            "Delete/Pending".into()
        )]
    );
}

#[test]
fn deleting_a_portfolio_deletes_its_transactions_without_a_mass_delete_hold() {
    let store = syncing_store();
    let transactions: Vec<_> = (10..20).map(|id| (id, 1)).collect();
    store
        .save_portfolio_ledger(&ledger(&[1, 2], &transactions))
        .unwrap();
    for row in store.outbox().unwrap() {
        complete(&store, &row);
    }
    store.save_portfolio_ledger(&ledger(&[2], &[])).unwrap();
    let rows = queued(&store);
    assert_eq!(rows.len(), 11, "{rows:?}");
    assert!(rows.iter().all(|row| row.2 == "Delete/Pending"), "{rows:?}");
}

#[test]
fn reconcile_finds_ledgers_written_before_sync_was_on() {
    let store = Store::open_in_memory().unwrap();
    store
        .save_portfolio_ledger(&ledger(&[1], &[(2, 1)]))
        .unwrap();
    let mut state = store.ensure_sync_state("Mac", "hw").unwrap();
    state.enabled = true;
    store.save_sync_state(&state).unwrap();
    assert!(queued(&store).is_empty());
    let done = store.reconcile_stored().unwrap();
    assert_eq!(done.upserts, 2);
    let ids: IdSpace = store.id_space();
    assert_eq!(
        queued(&store)
            .iter()
            .map(|row| row.1.clone())
            .collect::<Vec<_>>(),
        [ids.to_global(1).to_string(), ids.to_global(2).to_string()]
    );
}

#[test]
fn the_portfolios_switch_stops_tracking() {
    let store = syncing_store();
    store
        .set_category_enabled(crate::sync::record::policy::Category::Portfolios, false)
        .unwrap();
    store
        .save_portfolio_ledger(&ledger(&[1], &[(2, 1)]))
        .unwrap();
    assert!(queued(&store).is_empty());
}

#[test]
fn an_empty_ledger_is_clean() {
    let store = Store::open_in_memory().expect("open");
    store
        .save_portfolio_ledger(&PortfolioLedgerSnapshot::default())
        .expect("save empty");
    let loaded = store.portfolio_ledger().expect("load");
    assert!(loaded.portfolios.is_empty());
    assert_eq!(loaded.selected_portfolio_id, None);
    assert!(loaded.invalidated_after.is_empty());
    assert!(loaded.unpriced_history.is_empty());
}

/// A store that holds these portfolios, with no transactions.
fn store_of_portfolios(ids: &[u64]) -> Store {
    let store = Store::open_in_memory().expect("open");
    store
        .save_portfolio_ledger(&PortfolioLedgerSnapshot {
            portfolios: ids.iter().map(|id| portfolio(*id)).collect(),
            ..Default::default()
        })
        .unwrap();
    store
}

fn unpriced(from: i64) -> UnpricedHistory {
    UnpricedHistory {
        from,
        gaps: [("binance:BTCUSDT".to_owned(), HistoryGap::NotListed)].into(),
        ..Default::default()
    }
}

#[test]
fn a_deleted_portfolios_unpriced_mark_goes_with_its_history() {
    let store = store_of_portfolios(&[1, 2]);
    store
        .set_unpriced_history(&HashMap::from([(1, unpriced(5)), (2, unpriced(6))]))
        .unwrap();
    store
        .forget_portfolio_history(&std::collections::BTreeSet::from([1]))
        .unwrap();
    let kept = store.portfolio_ledger().unwrap().unpriced_history;
    assert_eq!(kept, HashMap::from([(2, unpriced(6))]));
    store
        .forget_portfolio_history(&std::collections::BTreeSet::from([2]))
        .unwrap();
    assert!(
        store
            .setting_strict::<HashMap<u64, UnpricedHistory>>(KEY_UNPRICED_HISTORY)
            .unwrap()
            .is_none(),
        "no marks left: the key is removed, not stored empty"
    );
}

#[test]
fn recording_what_could_not_be_priced_touches_no_point() {
    let store = store_of_portfolios(&[1]);
    let point = PortfolioSnapshot {
        portfolio_id: 1,
        timestamp: 10,
        value: 5.0,
        net_contributions: 1.0,
        realized_pnl: 0.0,
        unrealized_pnl: 0.0,
        is_complete: true,
    };
    store
        .replace_portfolio_history(
            1,
            0,
            std::slice::from_ref(&point),
            &HashMap::from([(1, 3)]),
            &HashMap::new(),
        )
        .unwrap();
    store
        .set_unpriced_history(&HashMap::from([(1, unpriced(0))]))
        .unwrap();
    let loaded = store.portfolio_ledger().unwrap();
    assert_eq!(loaded.historical_snapshots, vec![point]);
    assert_eq!(loaded.invalidated_after, HashMap::from([(1, 3)]));
    assert_eq!(loaded.unpriced_history, HashMap::from([(1, unpriced(0))]));
}

#[test]
fn a_mark_an_older_version_wrote_still_loads() {
    let store = Store::open_in_memory().expect("open");
    store
        .connection
        .execute(
            "INSERT INTO setting (key, value) VALUES ('portfolio.unpricedHistory', ?1)",
            [r#"{"4":{"from":100,"assets":["binance:BTCUSDT"],"retry_at":900}}"#],
        )
        .unwrap();
    let loaded = store
        .portfolio_ledger()
        .expect("an old mark does not block the load");
    let mark = &loaded.unpriced_history[&4];
    assert!(mark.gaps.is_empty() && mark.is_due(900));
}

fn seed_marks(store: &Store, value: &str) {
    store
        .connection
        .execute(
            "INSERT OR REPLACE INTO setting (key, value) VALUES ('portfolio.unpricedHistory', ?1)",
            [value],
        )
        .unwrap();
}

#[test]
fn a_mark_with_a_reason_this_version_does_not_know_costs_only_its_portfolio() {
    let store = Store::open_in_memory().expect("open");
    store
        .save_portfolio_ledger(&PortfolioLedgerSnapshot {
            portfolios: vec![portfolio(3), portfolio(4)],
            transactions: vec![transaction(9, 3)],
            unpriced_history: HashMap::from([(3, unpriced(100)), (4, unpriced(200))]),
            ..Default::default()
        })
        .unwrap();
    // A newer build wrote a gap this one has no name for, for portfolio 3 only.
    let mut marks: serde_json::Value = store.setting_strict(KEY_UNPRICED_HISTORY).unwrap().unwrap();
    marks["3"]["gaps"]["binance:BTCUSDT"] = "a_reason_from_the_future".into();
    seed_marks(&store, &marks.to_string());

    let loaded = store
        .portfolio_ledger()
        .expect("a derived mark never blocks the load");
    assert_eq!(
        loaded.transactions.len(),
        1,
        "the person's data is all there"
    );
    assert_eq!(
        loaded.unpriced_history[&4],
        unpriced(200),
        "the other mark is as it was"
    );
    let unreadable = &loaded.unpriced_history[&3];
    assert_eq!(
        unreadable.from, 100,
        "it still says where the stretch began"
    );
    assert!(
        unreadable.gaps.is_empty() && unreadable.is_due(0),
        "and that it is to be rebuilt"
    );
}

fn point(portfolio_id: u64) -> PortfolioSnapshot {
    PortfolioSnapshot {
        portfolio_id,
        timestamp: 5_000,
        value: 1.0,
        net_contributions: 1.0,
        realized_pnl: 0.0,
        unrealized_pnl: 0.0,
        is_complete: true,
    }
}

/// Portfolios 5 and 6 hold a transaction from timestamp 1,000 and 2,000, and have stored points;
/// 7 has a transaction and no points.
fn store_with_history() -> Store {
    let store = Store::open_in_memory().expect("open");
    let mut early = transaction(1, 5);
    early.timestamp = 1_000;
    store
        .save_portfolio_ledger(&PortfolioLedgerSnapshot {
            portfolios: vec![portfolio(5), portfolio(6), portfolio(7)],
            transactions: vec![
                transaction(2, 5),
                early,
                transaction(3, 6),
                transaction(4, 7),
            ],
            historical_snapshots: vec![point(5), point(6)],
            ..Default::default()
        })
        .unwrap();
    store
}

#[test]
fn a_mark_that_cannot_be_read_at_all_is_rebuilt_from_its_portfolios_first_transaction() {
    let store = store_with_history();
    // 5's entry has no numeric "from", 7's is no object, 8 has no transactions and "x" is no
    // portfolio; 6 has no entry.
    seed_marks(
        &store,
        r#"{"x":{"from":1},"5":{"from":"later"},"7":"nothing","8":{"gaps":{}}}"#,
    );
    let marks = store
        .portfolio_ledger()
        .expect("never blocks the load")
        .unpriced_history;
    assert_eq!(
        marks,
        HashMap::from([
            (5, UnpricedHistory::to_rebuild_from(1_000)),
            (7, UnpricedHistory::to_rebuild_from(2_000)),
        ]),
        "the entry of a portfolio with transactions stands in, nothing else does"
    );
    assert!(marks[&5].is_due(0));
}

#[test]
fn a_setting_that_cannot_be_read_at_all_marks_every_portfolio_with_stored_points() {
    let store = store_with_history();
    for value in ["not json", "[1, 2]", "7"] {
        seed_marks(&store, value);
        let marks = store
            .portfolio_ledger()
            .expect("never blocks the load")
            .unpriced_history;
        assert_eq!(
            marks,
            HashMap::from([
                (5, UnpricedHistory::to_rebuild_from(1_000)),
                (6, UnpricedHistory::to_rebuild_from(2_000)),
            ]),
            "{value}"
        );
    }
    // Nothing stored is not unreadable: complete history has no mark.
    store.remove_setting(KEY_UNPRICED_HISTORY).unwrap();
    assert!(
        store
            .portfolio_ledger()
            .unwrap()
            .unpriced_history
            .is_empty()
    );
}

#[test]
fn a_portfolio_can_be_deleted_whose_mark_cannot_be_read() {
    let store = Store::open_in_memory().expect("open");
    store
        .save_portfolio_ledger(&PortfolioLedgerSnapshot {
            portfolios: vec![portfolio(3), portfolio(4)],
            unpriced_history: HashMap::from([(3, unpriced(100)), (4, unpriced(200))]),
            ..Default::default()
        })
        .unwrap();
    let mut marks: serde_json::Value = store.setting_strict(KEY_UNPRICED_HISTORY).unwrap().unwrap();
    marks["3"]["gaps"]["binance:BTCUSDT"] = "a_reason_from_the_future".into();
    seed_marks(&store, &marks.to_string());
    store
        .forget_portfolio_history(&std::collections::BTreeSet::from([3]))
        .expect("deleting does not need the mark");
    assert_eq!(
        store.portfolio_ledger().unwrap().unpriced_history,
        HashMap::from([(4, unpriced(200))])
    );
}

#[test]
fn deleting_a_portfolio_leaves_an_unreadable_setting_saying_so() {
    let store = store_with_history();
    seed_marks(&store, "not json");
    store
        .forget_portfolio_history(&std::collections::BTreeSet::from([5]))
        .unwrap();
    assert_eq!(
        store.portfolio_ledger().unwrap().unpriced_history,
        HashMap::from([(6, UnpricedHistory::to_rebuild_from(2_000))]),
        "the portfolio that remains with points is still marked"
    );
}

#[test]
fn what_the_person_entered_is_still_read_strictly() {
    let store = Store::open_in_memory().expect("open");
    store
        .connection
        .execute("INSERT INTO portfolio_transaction (id, portfolio_id, timestamp, position, payload) VALUES ('1', '3', 0, 0, 'not json')", [])
        .unwrap();
    assert!(
        store.portfolio_ledger().is_err(),
        "a transaction that does not decode blocks the load"
    );
}

#[test]
fn a_ledger_older_than_a_sync_that_deleted_a_portfolio_does_not_bring_its_marks_back() {
    let store = store_of_portfolios(&[1, 2]);
    // The host loaded both, and then a sync deleted portfolio 2.
    store
        .save_portfolio_ledger(&PortfolioLedgerSnapshot {
            portfolios: vec![portfolio(1)],
            ..Default::default()
        })
        .unwrap();
    // A rebuild of portfolio 1 is stored from what the host holds, which still has 2's.
    store
        .replace_portfolio_history(
            1,
            0,
            &[point(1)],
            &HashMap::from([(1, 3), (2, 4)]),
            &HashMap::from([(1, unpriced(0)), (2, unpriced(0))]),
        )
        .unwrap();
    // And one of 2, which is gone.
    store
        .replace_portfolio_history(
            2,
            0,
            &[point(2)],
            &HashMap::from([(1, 3), (2, 4)]),
            &HashMap::from([(1, unpriced(0)), (2, unpriced(0))]),
        )
        .unwrap();
    let loaded = store.portfolio_ledger().unwrap();
    assert_eq!(loaded.unpriced_history, HashMap::from([(1, unpriced(0))]));
    assert_eq!(loaded.invalidated_after, HashMap::from([(1, 3)]));
    assert_eq!(loaded.historical_snapshots, vec![point(1)]);
    // The same for a mark stored on its own.
    store
        .set_unpriced_history(&HashMap::from([(2, unpriced(0))]))
        .unwrap();
    assert!(
        store
            .portfolio_ledger()
            .unwrap()
            .unpriced_history
            .is_empty()
    );
}

fn seed_stale_days(store: &Store, value: &str) {
    store
        .connection
        .execute(
            "INSERT OR REPLACE INTO setting (key, value) VALUES ('portfolio.invalidatedAfter', ?1)",
            [value],
        )
        .unwrap();
}

#[test]
fn stale_days_that_cannot_be_read_stale_the_history_from_the_first_transaction() {
    use crate::model::portfolio::history::{DAY_MS, rebuild_start_fresh};
    let store = store_with_history();
    let now = 10 * DAY_MS;
    // The whole setting, one entry that is no time and one that is: the person's data loads
    // either way, and what cannot be read asks for the whole history again.
    for (value, stale) in [
        ("bad", HashMap::from([(5, 1_000), (6, 2_000)])),
        (
            r#"{"5":"later","6":3000,"x":1}"#,
            HashMap::from([(5, 1_000), (6, 3_000)]),
        ),
    ] {
        seed_stale_days(&store, value);
        let loaded = store.portfolio_ledger().expect("derived data never blocks");
        assert_eq!(loaded.invalidated_after, stale, "{value}");
        assert_eq!(loaded.transactions.len(), 4, "{value}");
        assert_eq!(
            rebuild_start_fresh(5, &loaded, now, 0),
            Some(0),
            "{value}: the day of the first transaction"
        );
    }
    // Writing a stale day on top of an unreadable setting goes on from what stands in.
    seed_stale_days(&store, "bad");
    store
        .invalidate_portfolio_history(&std::collections::BTreeMap::from([(7, 500)]))
        .expect("an edit is not blocked either");
    assert_eq!(
        store.portfolio_ledger().unwrap().invalidated_after,
        HashMap::from([(5, 1_000), (6, 2_000), (7, 500)])
    );
}

#[test]
fn history_stored_with_unconverted_amounts_is_marked_for_a_rebuild_once_and_kept_meanwhile() {
    let path = std::env::temp_dir().join(format!(
        "degenview-unconverted-{}.sqlite",
        crate::model::watchlist::new_id()
    ));
    {
        let store = Store::open(&path).unwrap();
        let euros = Portfolio {
            base_currency: PortfolioCurrency::Eur,
            ..portfolio(1)
        };
        let dollars = Portfolio {
            base_currency: PortfolioCurrency::Usd,
            ..portfolio(2)
        };
        store
            .save_portfolio_ledger(&PortfolioLedgerSnapshot {
                portfolios: vec![euros, dollars],
                transactions: vec![transaction(10, 1), transaction(20, 2)],
                historical_snapshots: vec![point(1), point(2)],
                ..Default::default()
            })
            .unwrap();
    }
    {
        let store = Store::open(&path).unwrap();
        let loaded = store.portfolio_ledger().unwrap();
        assert_eq!(
            loaded.unpriced_history,
            HashMap::from([(1, UnpricedHistory::to_rebuild_from(2_000))]),
            "only the one that mixed currencies"
        );
        assert_eq!(loaded.historical_snapshots, vec![point(1), point(2)]);
        store.set_unpriced_history(&HashMap::new()).unwrap();
    }
    let again = Store::open(&path).unwrap().portfolio_ledger().unwrap();
    assert!(again.unpriced_history.is_empty(), "once");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
