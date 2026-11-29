use super::*;
use crate::model::DataSource;
use crate::model::portfolio::gaps::{HistoryGap, RETRY_FIRST_MS, unpriced_assets};
use crate::model::portfolio::{PortfolioAsset, PortfolioSource, PortfolioTransactionType};
use crate::store::Store;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn store() -> SharedStore {
    Arc::new(Mutex::new(Store::open_in_memory().expect("open store")))
}

fn transaction(id: u64, portfolio_id: u64, quantity: f64) -> PortfolioTransaction {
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
        kind: PortfolioTransactionType::Buy,
        quantity,
        price: Some(50_000.0),
        price_currency: PortfolioCurrency::Usd,
        fee: 0.0,
        fee_currency: PortfolioCurrency::Usd,
        timestamp: 1_000,
        notes: String::new(),
        source: PortfolioSource::Manual,
        external_transaction_id: None,
        created_at: 1_000,
        updated_at: 1_000,
    }
}

#[test]
fn reload_picks_up_what_sync_wrote_and_repairs_a_vanished_selection() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    assert!(host.snapshot().portfolios.is_empty());
    {
        let guard = store.lock().unwrap();
        let snapshot = PortfolioLedgerSnapshot {
            portfolios: vec![Portfolio::new(7, "From iCloud", 1)],
            transactions: vec![transaction(9, 7, 1.0)],
            selected_portfolio_id: Some(99),
            ..Default::default()
        };
        guard.save_portfolio_ledger(&snapshot).unwrap();
    }
    host.reload();
    assert_eq!(host.snapshot().portfolios.len(), 1);
    assert_eq!(host.snapshot().transactions.len(), 1);
    assert_eq!(host.snapshot().selected_portfolio_id, Some(7));
}

#[test]
fn mutation_persists_before_publishing() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let id = host
        .create_portfolio("Long-term", PortfolioCurrency::Eur)
        .expect("create");
    host.add_transaction(transaction(40, id, 1.0))
        .expect("add transaction");

    assert_eq!(
        host.snapshot().portfolios[0].base_currency,
        PortfolioCurrency::Eur
    );
    let persisted = store.lock().unwrap().portfolio_ledger().expect("reload");
    assert_eq!(persisted, *host.snapshot());
}

#[test]
fn rejected_mutation_changes_neither_memory_nor_store() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let id = host
        .create_portfolio("Main", PortfolioCurrency::Usd)
        .expect("create");
    let baseline = host.snapshot().clone();

    let error = host
        .add_transaction(transaction(1, id, 0.0))
        .expect_err("zero quantity");
    assert!(matches!(
        error,
        PortfolioHostError::Mutation(PortfolioError::InvalidQuantity)
    ));
    assert_eq!(host.snapshot(), &baseline);
    assert_eq!(store.lock().unwrap().portfolio_ledger().unwrap(), baseline);
}

#[test]
fn selection_and_delete_are_durable() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let first = host
        .create_portfolio("First", PortfolioCurrency::Usd)
        .unwrap();
    let second = host
        .create_portfolio("Second", PortfolioCurrency::Usd)
        .unwrap();
    host.select(Some(first)).unwrap();
    host.delete_portfolio(first).unwrap();

    assert_eq!(host.snapshot().selected_portfolio_id, Some(second));
    assert_eq!(
        store
            .lock()
            .unwrap()
            .portfolio_ledger()
            .unwrap()
            .selected_portfolio_id,
        Some(second)
    );
}

#[test]
fn remapping_an_asset_moves_its_transactions_durably_and_only_in_scope() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let first = host
        .create_portfolio("First", PortfolioCurrency::Usd)
        .unwrap();
    let second = host
        .create_portfolio("Second", PortfolioCurrency::Usd)
        .unwrap();
    host.add_transaction(transaction(10, first, 1.0)).unwrap();
    host.add_transaction(transaction(11, second, 2.0)).unwrap();
    let mut destination = transaction(0, first, 0.0).asset;
    destination.key = "coinbase:BTC-USD".into();
    destination.source = DataSource::Coinbase;

    let scope: HashSet<u64> = [first].into_iter().collect();
    host.remap_asset("binance:BTCUSDT", &destination, &scope)
        .unwrap();
    let key_of = |id: u64| {
        host.snapshot()
            .transactions
            .iter()
            .find(|transaction| transaction.id == id)
            .map(|transaction| transaction.asset.key.clone())
    };
    assert_eq!(key_of(10).as_deref(), Some("coinbase:BTC-USD"));
    assert_eq!(
        key_of(11).as_deref(),
        Some("binance:BTCUSDT"),
        "other portfolios are untouched"
    );
    let saved = store.lock().unwrap().portfolio_ledger().unwrap();
    assert!(
        saved
            .transactions
            .iter()
            .any(|t| t.id == 10 && t.asset.key == "coinbase:BTC-USD"),
        "persisted before it was published"
    );
    // Remapping to the same market, or an asset nobody holds, changes nothing and is not an error.
    host.remap_asset("coinbase:BTC-USD", &destination, &scope)
        .unwrap();
    host.remap_asset("none", &destination, &scope).unwrap();
    assert!(host.last_error().is_none());
}

/// A rebuilt stretch from `from` that priced everything.
fn stretch(portfolio_id: u64, from: i64, snapshots: Vec<PortfolioSnapshot>) -> RebuiltHistory {
    RebuiltHistory {
        portfolio_id,
        from,
        snapshots: Some(snapshots),
        ..Default::default()
    }
}

fn rebuilt(portfolio_id: u64, basis: u64) -> HistoryResult {
    HistoryResult {
        portfolio_id,
        history: Some(stretch(portfolio_id, 0, vec![point(portfolio_id, 0, 1.0)])),
        basis,
    }
}

#[test]
fn a_rebuild_is_stored_only_for_the_transactions_it_was_computed_from() {
    let mut host = PortfolioHost::load(store());
    let portfolio = host
        .create_portfolio("Main", PortfolioCurrency::Usd)
        .unwrap();
    host.add_transaction(transaction(1, portfolio, 1.0))
        .unwrap();
    let own = |host: &PortfolioHost| transactions_fingerprint(&host.ledger.snapshot().transactions);
    let before = own(&host);

    // An edit lands while the rebuild runs, in the same day: its result is stale.
    host.add_transaction(transaction(2, portfolio, 2.0))
        .unwrap();
    host.accept_rebuilt(rebuilt(portfolio, before), 10);
    assert!(host.ledger.snapshot().historical_snapshots.is_empty());
    assert!(
        host.ledger
            .snapshot()
            .invalidated_after
            .contains_key(&portfolio)
    );

    // A result for what the portfolio holds now is stored and settles the marker.
    host.accept_rebuilt(rebuilt(portfolio, own(&host)), 10);
    assert_eq!(host.ledger.snapshot().historical_snapshots.len(), 1);
    assert!(
        !host
            .ledger
            .snapshot()
            .invalidated_after
            .contains_key(&portfolio)
    );
}

fn point(portfolio_id: u64, timestamp: i64, value: f64) -> PortfolioSnapshot {
    PortfolioSnapshot {
        portfolio_id,
        timestamp,
        value,
        net_contributions: value,
        realized_pnl: 0.0,
        unrealized_pnl: 0.0,
        is_complete: true,
    }
}

/// The row ids of the two big tables: a delete-and-reinsert gives every row a new one.
fn row_ids(store: &SharedStore) -> (String, String) {
    let guard = store.lock().unwrap();
    let ids = |table: &str| -> String {
        guard
            .raw_connection()
            .query_row(
                &format!("SELECT COALESCE(group_concat(rowid), '') FROM {table}"),
                [],
                |row| row.get(0),
            )
            .unwrap()
    };
    (ids("portfolio_transaction"), ids("portfolio_snapshot"))
}

#[test]
fn selecting_a_portfolio_does_not_rewrite_the_ledger() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let first = host.create_portfolio("A", PortfolioCurrency::Usd).unwrap();
    let second = host.create_portfolio("B", PortfolioCurrency::Usd).unwrap();
    host.add_transaction(transaction(1, first, 1.0)).unwrap();
    host.store_history(stretch(first, 0, vec![point(first, 10, 1.0)]), 0)
        .unwrap();
    let before = row_ids(&store);

    host.select(Some(second)).unwrap();
    host.select(Some(first)).unwrap();
    assert_eq!(
        row_ids(&store),
        before,
        "no transaction or snapshot row was rewritten"
    );
    assert!(matches!(
        host.select(Some(999)),
        Err(PortfolioHostError::Mutation(
            PortfolioError::PortfolioNotFound
        ))
    ));
    host.select(Some(second)).unwrap();
    assert_eq!(
        PortfolioHost::load(store).snapshot().selected_portfolio_id,
        Some(second)
    );
}

#[test]
fn a_rebuild_replaces_only_its_portfolios_later_history() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let first = host.create_portfolio("A", PortfolioCurrency::Usd).unwrap();
    let second = host.create_portfolio("B", PortfolioCurrency::Usd).unwrap();
    host.add_transaction(transaction(1, first, 1.0)).unwrap();
    host.store_history(
        stretch(
            first,
            0,
            vec![
                point(first, 0, 1.0),
                point(first, 10, 2.0),
                point(first, 20, 3.0),
            ],
        ),
        0,
    )
    .unwrap();
    host.store_history(stretch(second, 0, vec![point(second, 5, 7.0)]), 0)
        .unwrap();
    let other_before: String = store
        .lock()
        .unwrap()
        .raw_connection()
        .query_row(
            "SELECT group_concat(rowid) FROM portfolio_snapshot WHERE portfolio_id = ?1",
            [second.to_string()],
            |row| row.get(0),
        )
        .unwrap();

    host.store_history(stretch(first, 10, vec![point(first, 10, 9.0)]), 0)
        .unwrap();

    let other_after: String = store
        .lock()
        .unwrap()
        .raw_connection()
        .query_row(
            "SELECT group_concat(rowid) FROM portfolio_snapshot WHERE portfolio_id = ?1",
            [second.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        other_before, other_after,
        "the other portfolio was not touched"
    );
    // What is in memory is what a restart reads.
    let stored = store.lock().unwrap().portfolio_ledger().unwrap();
    assert_eq!(
        stored.historical_snapshots,
        host.snapshot().historical_snapshots
    );
    let mine: Vec<(i64, f64)> = stored
        .historical_snapshots
        .iter()
        .filter(|p| p.portfolio_id == first)
        .map(|p| (p.timestamp, p.value))
        .collect();
    assert_eq!(mine, [(0, 1.0), (10, 9.0)], "the stale tail is gone");
    assert!(!stored.invalidated_after.contains_key(&first));
}

#[test]
fn a_preference_that_cannot_be_saved_is_reported() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    store
        .lock()
        .unwrap()
        .raw_connection()
        .execute_batch("DROP TABLE setting")
        .unwrap();
    assert!(host.last_error().is_none());
    host.set_privacy_mode(true);
    assert!(matches!(
        host.last_error(),
        Some(PortfolioHostError::Persistence(_))
    ));
    host.clear_error();
    host.set_reporting_currency(None, PortfolioCurrency::Chf);
    assert!(host.last_error().is_some());
}

#[test]
fn privacy_and_reporting_currency_are_remembered_per_selection() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let euro = host
        .create_portfolio("Euros", PortfolioCurrency::Eur)
        .unwrap();
    assert!(!host.privacy_mode());
    host.set_privacy_mode(true);
    assert!(host.privacy_mode());

    assert_eq!(
        host.reporting_currency_for(Some(euro)),
        PortfolioCurrency::Eur,
        "its own currency until chosen"
    );
    assert_eq!(host.reporting_currency_for(None), PortfolioCurrency::Usd);
    host.set_reporting_currency(Some(euro), PortfolioCurrency::Gbp);
    host.set_reporting_currency(None, PortfolioCurrency::Chf);
    assert_eq!(
        host.reporting_currency_for(Some(euro)),
        PortfolioCurrency::Gbp
    );
    assert_eq!(host.reporting_currency_for(None), PortfolioCurrency::Chf);

    // A new window reads the same answers from the store.
    let again = PortfolioHost::load(store);
    assert!(again.privacy_mode());
    assert_eq!(
        again.reporting_currency_for(Some(euro)),
        PortfolioCurrency::Gbp
    );
    assert_eq!(
        again.reporting_currency_for(Some(999)),
        PortfolioCurrency::Usd,
        "unknown selection"
    );
}

/// A rebuild result of `portfolio` at `through` that left `gaps` out of `snapshots`, or priced
/// nothing when there are none.
fn with_gaps(
    portfolio: u64,
    from: i64,
    through: i64,
    snapshots: Option<Vec<PortfolioSnapshot>>,
    gaps: &[(&str, HistoryGap)],
    basis: u64,
) -> HistoryResult {
    HistoryResult {
        portfolio_id: portfolio,
        history: Some(RebuiltHistory {
            portfolio_id: portfolio,
            from,
            through,
            snapshots,
            gaps: gaps
                .iter()
                .map(|(key, gap)| ((*key).to_owned(), *gap))
                .collect(),
            ..Default::default()
        }),
        basis,
    }
}

/// A portfolio with one purchase on day 10, and the fingerprint of its transactions.
fn bought_on_day_10(host: &mut PortfolioHost, name: &str, id: u64) -> (u64, u64) {
    use crate::model::portfolio::history::DAY_MS;
    let portfolio = host.create_portfolio(name, PortfolioCurrency::Usd).unwrap();
    let mut bought = transaction(id, portfolio, 1.0);
    bought.timestamp = 10 * DAY_MS + 5_000;
    host.add_transaction(bought).unwrap();
    let basis = transactions_fingerprint(
        host.snapshot()
            .transactions
            .iter()
            .filter(|tx| tx.portfolio_id == portfolio),
    );
    (portfolio, basis)
}

#[test]
fn an_asset_a_rebuild_could_not_price_is_tried_again_after_a_restart_until_it_is_filled_in() {
    use crate::model::portfolio::history::DAY_MS;
    let day = |n: i64| n * DAY_MS;
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let now = day(20) + 7 * 3_600_000;
    let days = |value: f64| -> Vec<PortfolioSnapshot> {
        (10..=20).map(|n| point(portfolio, day(n), value)).collect()
    };

    // The range request for BTC failed: the stretch is stored without it.
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            day(10),
            now,
            Some(days(0.0)),
            &[("binance:BTCUSDT", HistoryGap::Unreachable)],
            basis,
        ),
        now,
    );

    // A restart still knows, says so, and tries again once it is due, from where it was.
    let restarted = PortfolioHost::load(store.clone());
    let scope = HashSet::from([portfolio]);
    let unpriced = unpriced_assets(restarted.snapshot(), &scope, &[]);
    assert_eq!(
        unpriced
            .iter()
            .map(|item| (item.asset.key.as_str(), item.gap))
            .collect::<Vec<_>>(),
        [("binance:BTCUSDT", HistoryGap::Unreachable)]
    );
    assert_eq!(
        rebuild_start(portfolio, restarted.snapshot(), now + 1_000, 0),
        None,
        "not before it is due"
    );
    assert_eq!(
        rebuild_start(portfolio, restarted.snapshot(), now + RETRY_FIRST_MS, 0),
        Some(day(10))
    );

    // The next attempt prices it: the gap is filled in and nothing is left to retry.
    let mut host = restarted;
    let later = now + RETRY_FIRST_MS;
    host.accept_rebuilt(
        HistoryResult {
            portfolio_id: portfolio,
            history: Some(stretch(portfolio, day(10), days(50_000.0))),
            basis,
        },
        later,
    );
    let restarted = PortfolioHost::load(store);
    assert!(restarted.snapshot().unpriced_history.is_empty());
    assert_eq!(
        rebuild_start(portfolio, restarted.snapshot(), later + DAY_MS / 4, 0),
        None
    );
    assert!(
        restarted
            .snapshot()
            .historical_snapshots
            .iter()
            .all(|p| p.value == 50_000.0)
    );
}

#[test]
fn a_rebuild_that_priced_nothing_keeps_the_history_and_is_not_asked_for_before_the_marks_time() {
    use crate::model::portfolio::history::DAY_MS;
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let day = |n: i64| n * DAY_MS;
    host.accept_rebuilt(
        HistoryResult {
            portfolio_id: portfolio,
            history: Some(stretch(
                portfolio,
                day(10),
                (10..=19).map(|n| point(portfolio, day(n), 1.0)).collect(),
            )),
            basis,
        },
        day(19),
    );
    let kept = host.snapshot().historical_snapshots.clone();

    let now = day(20) + 3_600_000;
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            day(20),
            now,
            None,
            &[("binance:BTCUSDT", HistoryGap::Unreachable)],
            basis,
        ),
        now,
    );
    assert_eq!(host.snapshot().historical_snapshots, kept);
    let saved = store.lock().unwrap().portfolio_ledger().unwrap();
    assert_eq!(
        saved.historical_snapshots, kept,
        "nor did the store lose them"
    );
    assert_eq!(
        saved.unpriced_history[&portfolio].retry_at,
        Some(now + RETRY_FIRST_MS)
    );
    // Day 20 is missing and unpriced, which the mark says was tried: not asked again each frame.
    for later in [now, now + 60_000, now + RETRY_FIRST_MS - 1] {
        assert_eq!(rebuild_start(portfolio, host.snapshot(), later, 0), None);
    }
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), now + RETRY_FIRST_MS, 0),
        Some(day(20))
    );
}

#[test]
fn a_failure_asking_cannot_mend_waits_for_the_ledger_not_for_the_clock() {
    use crate::model::portfolio::history::DAY_MS;
    let mut host = PortfolioHost::load(store());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let now = 20 * DAY_MS;
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            10 * DAY_MS,
            now,
            None,
            &[("binance:BTCUSDT", HistoryGap::NotListed)],
            basis,
        ),
        now,
    );
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), now + 365 * DAY_MS, 0),
        None
    );
    let mut more = transaction(2, portfolio, 1.0);
    more.timestamp = 12 * DAY_MS;
    host.add_transaction(more).unwrap();
    assert!(
        rebuild_start(portfolio, host.snapshot(), now + 1, 0).is_some(),
        "a change to the ledger asks again"
    );
}

#[test]
fn an_edit_to_one_portfolio_does_not_ask_again_about_anothers_unpriced_stretch() {
    use crate::model::portfolio::history::DAY_MS;
    let mut host = PortfolioHost::load(store());
    let (first, first_basis) = bought_on_day_10(&mut host, "A", 1);
    let (second, _) = bought_on_day_10(&mut host, "B", 2);
    let now = 20 * DAY_MS;
    host.accept_rebuilt(
        with_gaps(
            first,
            10 * DAY_MS,
            now,
            None,
            &[("binance:BTCUSDT", HistoryGap::Unreachable)],
            first_basis,
        ),
        now,
    );
    let mut edit = transaction(3, second, 2.0);
    edit.timestamp = 12 * DAY_MS;
    host.add_transaction(edit).unwrap();
    assert_eq!(rebuild_start(first, host.snapshot(), now + 1, 0), None);
    assert!(rebuild_start(second, host.snapshot(), now + 1, 0).is_some());
}

#[test]
fn an_unlisted_market_that_a_later_day_priced_is_asked_for_once_more() {
    use crate::model::portfolio::history::DAY_MS;
    let day = |n: i64| n * DAY_MS;
    let mut host = PortfolioHost::load(store());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            day(10),
            day(20),
            Some((10..=20).map(|n| point(portfolio, day(n), 1.0)).collect()),
            &[("binance:BTCUSDT", HistoryGap::NotListed)],
            basis,
        ),
        day(20),
    );
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), day(21), 0),
        Some(day(21)),
        "only the new day, however late: nothing of the old stretch is due"
    );
    // The new day priced the market it was said not to list.
    let mut next = with_gaps(portfolio, day(21), day(21), None, &[], basis);
    let Some(rebuilt) = next.history.as_mut() else {
        unreachable!()
    };
    rebuilt.snapshots = Some(vec![point(portfolio, day(21), 1.0)]);
    rebuilt.priced = ["binance:BTCUSDT".to_owned()].into();
    host.accept_rebuilt(next, day(21));
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), day(21) + 1_000, 0),
        Some(day(10)),
        "the old verdict is asked again, from where it began"
    );
}

#[test]
fn a_saved_key_ends_the_wait_of_what_needs_one_and_only_then() {
    use crate::model::portfolio::history::DAY_MS;
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let now = 20 * DAY_MS;
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            10 * DAY_MS,
            now,
            None,
            &[("binance:BTCUSDT", HistoryGap::NoKey)],
            basis,
        ),
        now,
    );
    let far = now + 365 * DAY_MS;
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), far, 0),
        None,
        "no timer asks again"
    );

    // The first look after the start counts: a key may have arrived while the app was closed.
    host.follow_keys(0, far);
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), far, 0),
        Some(10 * DAY_MS)
    );
    // Asked and still without one: waiting for the next change, and nothing else wakes it.
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            10 * DAY_MS,
            far,
            None,
            &[("binance:BTCUSDT", HistoryGap::NoKey)],
            basis,
        ),
        far,
    );
    host.follow_keys(0, far + 1);
    assert_eq!(
        rebuild_start(portfolio, host.snapshot(), far + DAY_MS, 0),
        None
    );
    // A key saved ends the wait, and it is saved, so a restart still knows.
    host.follow_keys(1, far + 2);
    assert!(rebuild_start(portfolio, host.snapshot(), far + 2, 0).is_some());
    let restarted = PortfolioHost::load(store);
    assert!(rebuild_start(portfolio, restarted.snapshot(), far + 2, 0).is_some());
}

#[test]
fn a_history_write_that_fails_leaves_the_ledger_and_the_mark_as_they_were() {
    use crate::model::portfolio::history::DAY_MS;
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let portfolio = host
        .create_portfolio("Main", PortfolioCurrency::Usd)
        .unwrap();
    host.add_transaction(transaction(1, portfolio, 1.0))
        .unwrap();
    let basis = transactions_fingerprint(&host.snapshot().transactions);
    host.accept_rebuilt(rebuilt(portfolio, basis), 0);
    let before = host.snapshot().clone();

    store
        .lock()
        .unwrap()
        .raw_connection()
        .execute_batch("DROP TABLE setting")
        .unwrap();
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            0,
            DAY_MS,
            Some(vec![point(portfolio, 0, 7.0)]),
            &[("binance:BTCUSDT", HistoryGap::Unreachable)],
            basis,
        ),
        DAY_MS,
    );
    assert!(matches!(
        host.last_error(),
        Some(PortfolioHostError::Persistence(_))
    ));
    assert_eq!(
        host.snapshot(),
        &before,
        "not a point and not a mark changed"
    );
    assert!(!host.history.can_start(portfolio, DAY_MS), "and it pauses");
}

#[test]
fn deleting_a_portfolio_forgets_what_its_history_could_not_price() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let kept = host.create_portfolio("A", PortfolioCurrency::Usd).unwrap();
    let gone = host.create_portfolio("B", PortfolioCurrency::Usd).unwrap();
    for (id, portfolio) in [(1, kept), (2, gone)] {
        host.add_transaction(transaction(id, portfolio, 1.0))
            .unwrap();
        let basis = transactions_fingerprint(
            host.snapshot()
                .transactions
                .iter()
                .filter(|tx| tx.portfolio_id == portfolio),
        );
        host.accept_rebuilt(
            with_gaps(
                portfolio,
                0,
                10,
                Some(vec![point(portfolio, 0, 1.0)]),
                &[("binance:BTCUSDT", HistoryGap::NotListed)],
                basis,
            ),
            10,
        );
    }
    assert_eq!(host.snapshot().unpriced_history.len(), 2);
    host.delete_portfolio(gone).unwrap();
    assert_eq!(
        host.snapshot().unpriced_history.keys().collect::<Vec<_>>(),
        [&kept]
    );
    let saved = store.lock().unwrap().portfolio_ledger().unwrap();
    assert_eq!(saved.unpriced_history.keys().collect::<Vec<_>>(), [&kept]);
}
