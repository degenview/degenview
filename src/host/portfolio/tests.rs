use super::*;
use crate::model::portfolio::gaps::KeyState;
use crate::model::portfolio::gaps::{HistoryGap, RETRY_FIRST_MS, unpriced_assets};
use crate::model::portfolio::history::rebuild_start_fresh;
use crate::model::portfolio::{PortfolioAsset, PortfolioSource, PortfolioTransactionType};
use crate::service::keychain::api_keys::AlpacaCredentials;
use crate::service::keychain::key_standing::KeyStamp;
use crate::store::Store;
use degenview_market_core::DataSource;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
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
        rebuild_start_fresh(portfolio, restarted.snapshot(), now + 1_000, 0),
        None,
        "not before it is due"
    );
    assert_eq!(
        rebuild_start_fresh(portfolio, restarted.snapshot(), now + RETRY_FIRST_MS, 0),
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
        rebuild_start_fresh(portfolio, restarted.snapshot(), later + DAY_MS / 4, 0),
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
        assert_eq!(
            rebuild_start_fresh(portfolio, host.snapshot(), later, 0),
            None
        );
    }
    assert_eq!(
        rebuild_start_fresh(portfolio, host.snapshot(), now + RETRY_FIRST_MS, 0),
        Some(day(20))
    );
}

#[test]
fn a_failure_asking_cannot_mend_waits_for_the_ledger_and_the_next_day_not_for_the_clock() {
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
        rebuild_start_fresh(portfolio, host.snapshot(), now + DAY_MS - 1, 0),
        None
    );
    let mut more = transaction(2, portfolio, 1.0);
    more.timestamp = 12 * DAY_MS;
    host.add_transaction(more).unwrap();
    assert!(
        rebuild_start_fresh(portfolio, host.snapshot(), now + 1, 0).is_some(),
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
    assert_eq!(
        rebuild_start_fresh(first, host.snapshot(), now + 1, 0),
        None
    );
    assert!(rebuild_start_fresh(second, host.snapshot(), now + 1, 0).is_some());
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
        rebuild_start_fresh(portfolio, host.snapshot(), day(21), 0),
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
        rebuild_start_fresh(portfolio, host.snapshot(), day(21) + 1_000, 0),
        Some(day(10)),
        "the old verdict is asked again, from where it began"
    );
}

/// The run of the app the tests start in, and the one a "restart" moves to.
const FIRST_RUN: u64 = 1;

thread_local! {
    /// How the keys stand for the test on this thread, by provider, and the run counting them.
    static ALPACA_KEY: Cell<KeyStamp> = const { Cell::new(KeyStamp { configured: Some(false), run: FIRST_RUN, revision: 0 }) };
    static OANDA_KEY: Cell<KeyStamp> = const { Cell::new(KeyStamp { configured: Some(false), run: FIRST_RUN, revision: 0 }) };
    static RUN: Cell<u64> = const { Cell::new(FIRST_RUN) };
}

fn set_keys(source: DataSource, configured: bool, revision: u64) {
    let stamp = KeyStamp {
        configured: Some(configured),
        run: RUN.get(),
        revision,
    };
    match source {
        DataSource::Alpaca => ALPACA_KEY.set(stamp),
        _ => OANDA_KEY.set(stamp),
    }
}

/// The app starts again: the keys are as they were, and the stores count their changes anew.
fn restart_counting_keys() {
    RUN.set(RUN.get() + 1);
    for (source, stamp) in [
        (DataSource::Alpaca, ALPACA_KEY.get()),
        (DataSource::Oanda, OANDA_KEY.get()),
    ] {
        set_keys(source, stamp.configured.unwrap_or_default(), 0);
    }
}

fn known(source: DataSource) -> Option<KeyStamp> {
    match source {
        DataSource::Alpaca => Some(ALPACA_KEY.get()),
        DataSource::Oanda => Some(OANDA_KEY.get()),
        _ => None,
    }
}

/// A lookup nobody should ask for: the keys the tests set are known.
fn never_looked_up(_: DataSource) -> Option<KeyState> {
    None
}

/// Keys whose state the test on this thread sets, and which nobody has to look up.
const KEYS: Keys = Keys {
    known,
    sample: never_looked_up,
    run: the_run_that_built_the_marks,
};

/// The run the marks of these tests were built in (a rebuild that sets none), so a mark is never
/// woken for the run unless a test says so.
fn the_run_that_built_the_marks() -> u64 {
    0
}

/// Follows the keys as a frame does, with no way to draw.
fn follow(host: &mut PortfolioHost, now: i64, keys: Keys) {
    host.follow_marks(&egui::Context::default(), now, keys);
}

fn alpaca_state() -> KeyState {
    state_of(known(DataSource::Alpaca).unwrap()).unwrap()
}

/// A portfolio bought on day 10 whose rebuild at day 20 could not price an asset for want of
/// Alpaca's key, which is as `known` finds it now.
fn waiting_for_alpaca(host: &mut PortfolioHost, gap: HistoryGap) -> (u64, u64, i64) {
    waiting_for_alpaca_as(host, gap, alpaca_state())
}

/// Like [`waiting_for_alpaca`], with the key as `state` says it was when the rebuild asked.
fn waiting_for_alpaca_as(
    host: &mut PortfolioHost,
    gap: HistoryGap,
    state: KeyState,
) -> (u64, u64, i64) {
    use crate::model::portfolio::history::DAY_MS;
    let (portfolio, basis) = bought_on_day_10(host, "Main", 1);
    let now = 20 * DAY_MS;
    let mut result = with_gaps(
        portfolio,
        10 * DAY_MS,
        now,
        None,
        &[("alpaca:AAPL", gap)],
        basis,
    );
    if let Some(rebuilt) = result.history.as_mut() {
        rebuilt.keys = HashMap::from([(DataSource::Alpaca, state)]);
    }
    host.accept_rebuilt(result, now);
    (portfolio, basis, now)
}

#[test]
fn a_saved_key_ends_the_wait_of_what_needs_one_and_only_then() {
    use crate::model::portfolio::history::DAY_MS;
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    set_keys(DataSource::Alpaca, false, 0);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::NoKey);
    let far = now + 365 * DAY_MS;
    let waiting =
        |host: &PortfolioHost, at: i64| rebuild_start_fresh(portfolio, host.snapshot(), at, 0);

    // The same keys, however often it is looked at, and the app starting again, change nothing.
    follow(&mut host, far, KEYS);
    follow(&mut host, far + 1_000, KEYS);
    assert_eq!(
        waiting(&host, far),
        Some(10 * DAY_MS),
        "a new day asks again, but the keys did not wake the mark"
    );
    assert_eq!(host.snapshot().unpriced_history[&portfolio].retry_at, None);
    let mut restarted = PortfolioHost::load(store.clone());
    follow(&mut restarted, far, KEYS);
    assert_eq!(
        restarted.snapshot().unpriced_history[&portfolio].retry_at,
        None
    );

    // Another provider's key, saved or removed, is not this one's.
    set_keys(DataSource::Oanda, true, 1);
    follow(&mut host, far + 2_000, KEYS);
    assert_eq!(host.snapshot().unpriced_history[&portfolio].retry_at, None);

    // The key it waits for, saved: due at once, and saved so that a restart still knows.
    set_keys(DataSource::Alpaca, true, 1);
    follow(&mut host, far + 3_000, KEYS);
    assert_eq!(
        host.snapshot().unpriced_history[&portfolio].retry_at,
        Some(far + 3_000)
    );
    assert_eq!(waiting(&host, far + 3_000), Some(10 * DAY_MS));
    let restarted = PortfolioHost::load(store);
    assert_eq!(
        restarted.snapshot().unpriced_history[&portfolio].retry_at,
        Some(far + 3_000)
    );
}

#[test]
fn a_key_that_was_refused_and_is_saved_again_wakes_what_waited_for_it() {
    use crate::model::portfolio::history::DAY_MS;
    let mut host = PortfolioHost::load(store());
    set_keys(DataSource::Alpaca, true, 4);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::Denied);
    let retry_at = |host: &PortfolioHost| host.snapshot().unpriced_history[&portfolio].retry_at;
    follow(&mut host, now + 1, KEYS);
    assert_eq!(
        retry_at(&host),
        Some(now + DAY_MS),
        "only the day's wait, which the plan may need"
    );
    // Replaced by another: still saved, but saved again.
    set_keys(DataSource::Alpaca, true, 5);
    follow(&mut host, now + 2, KEYS);
    assert_eq!(retry_at(&host), Some(now + 2));
}

#[test]
fn a_reload_keeps_what_a_wait_counted_in_this_run() {
    let mut host = PortfolioHost::load(store());
    // The key was replaced twice in this run before the rebuild asked: it was refused as it was.
    set_keys(DataSource::Alpaca, true, 2);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::Denied);
    let retry_at = |host: &PortfolioHost| host.snapshot().unpriced_history[&portfolio].retry_at;
    let before = retry_at(&host);
    // Sync rewrote the ledger underneath: what is read back is what the mark said.
    host.reload();
    follow(&mut host, now + 1, KEYS);
    assert_eq!(
        retry_at(&host),
        before,
        "the key did not change, so reading the mark again wakes nothing"
    );
    // A key replaced after the reload is still found.
    set_keys(DataSource::Alpaca, true, 3);
    follow(&mut host, now + 2, KEYS);
    assert_eq!(retry_at(&host), Some(now + 2));
}

#[test]
fn the_apps_own_key_stores_wake_a_mark_when_a_key_is_saved_through_them() {
    use crate::model::portfolio::history::DAY_MS;
    let shared = crate::service::keychain::shared_stores::SharedStores::take();
    let credentials = shared.alpaca();
    let saved = |key: &str| AlpacaCredentials {
        key_id: key.to_owned(),
        secret_key: "secret".to_owned(),
    };
    credentials.save(&AlpacaCredentials::default()).unwrap();
    // What a worker finds, through the same functions the app wires in.
    let sampled = (Keys::APP.sample)(DataSource::Alpaca).expect("Alpaca needs a key");
    assert!(!sampled.configured);
    assert_eq!(sampled.run, crate::service::keychain::key_standing::run());
    assert_eq!((Keys::APP.sample)(DataSource::Binance), None);
    assert!((Keys::APP.known)(DataSource::Binance).is_none());

    let mut host = PortfolioHost::load(store());
    let (portfolio, _, now) = waiting_for_alpaca_as(&mut host, HistoryGap::NoKey, sampled);
    let retry_at = |host: &PortfolioHost| host.snapshot().unpriced_history[&portfolio].retry_at;
    follow(&mut host, now + 1, Keys::APP);
    assert_eq!(retry_at(&host), None, "the key is as it was");
    assert!(
        host.sampling.is_none(),
        "and a frame knew it without asking"
    );
    credentials.save(&saved("PK-1")).unwrap();
    follow(&mut host, now + 2, Keys::APP);
    assert_eq!(retry_at(&host), Some(now + 2), "a key saved wakes the mark");

    // A key the venue refused waits for it to be replaced, and for the day.
    let known = state_of((Keys::APP.known)(DataSource::Alpaca).unwrap()).unwrap();
    let mut refused_host = PortfolioHost::load(store());
    let (refused, _, _) = waiting_for_alpaca_as(&mut refused_host, HistoryGap::Denied, known);
    let denied_retry = |host: &PortfolioHost| host.snapshot().unpriced_history[&refused].retry_at;
    credentials.save(&saved("PK-1")).unwrap();
    follow(&mut refused_host, now + 3, Keys::APP);
    assert_eq!(
        denied_retry(&refused_host),
        Some(now + DAY_MS),
        "the same key saved again is no change"
    );
    credentials.save(&saved("PK-2")).unwrap();
    follow(&mut refused_host, now + 4, Keys::APP);
    assert_eq!(denied_retry(&refused_host), Some(now + 4));
    credentials.save(&AlpacaCredentials::default()).unwrap();
}

#[test]
fn a_mark_this_version_cannot_read_does_not_block_the_portfolios() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let (first, first_basis) = bought_on_day_10(&mut host, "A", 1);
    let (second, second_basis) = bought_on_day_10(&mut host, "B", 2);
    let now = 20 * crate::model::portfolio::history::DAY_MS;
    for (portfolio, basis) in [(first, first_basis), (second, second_basis)] {
        host.accept_rebuilt(
            with_gaps(
                portfolio,
                10 * crate::model::portfolio::history::DAY_MS,
                now,
                None,
                &[("binance:BTCUSDT", HistoryGap::Unreachable)],
                basis,
            ),
            now,
        );
    }
    // A newer build wrote a reason this one does not know for the first portfolio only.
    {
        let guard = store.lock().unwrap();
        let connection = guard.raw_connection();
        let written: String = connection
            .query_row(
                "SELECT value FROM setting WHERE key = 'portfolio.unpricedHistory'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let mut marks: serde_json::Value = serde_json::from_str(&written).unwrap();
        marks[first.to_string()]["gaps"]["binance:BTCUSDT"] = "a_reason_from_the_future".into();
        connection
            .execute(
                "UPDATE setting SET value = ?1 WHERE key = 'portfolio.unpricedHistory'",
                [marks.to_string()],
            )
            .unwrap();
    }

    let mut loaded = PortfolioHost::load(store.clone());
    assert!(
        !loaded.load_failed(),
        "a derived mark is not the person's data"
    );
    assert_eq!(loaded.snapshot().portfolios.len(), 2);
    assert_eq!(
        loaded.snapshot().unpriced_history[&second],
        host.snapshot().unpriced_history[&second],
        "the other portfolio keeps its own"
    );
    assert_eq!(
        rebuild_start_fresh(first, loaded.snapshot(), now + 1, 0),
        Some(10 * crate::model::portfolio::history::DAY_MS),
        "the one that cannot be read is rebuilt, from where its stretch began"
    );
    loaded
        .add_transaction(transaction(3, first, 1.0))
        .expect("the ledger is not blocked");
    loaded
        .delete_portfolio(second)
        .expect("nor is a portfolio's deletion");
}

#[test]
fn a_wake_up_that_could_not_be_saved_is_not_lost_and_is_tried_again_after_a_pause() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    set_keys(DataSource::Alpaca, false, 0);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::NoKey);
    let before = host.snapshot().clone();
    let rename = |from: &str, to: &str| {
        store
            .lock()
            .unwrap()
            .raw_connection()
            .execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
            .unwrap();
    };

    set_keys(DataSource::Alpaca, true, 1);
    rename("setting", "setting_away");
    follow(&mut host, now + 1_000, KEYS);
    assert!(matches!(
        host.last_error(),
        Some(PortfolioHostError::Persistence(_))
    ));
    assert_eq!(
        host.snapshot(),
        &before,
        "nothing was stored, so nothing changed"
    );

    // The store is back, so only the pause keeps the mark from waking now: it is not tried again
    // before the pause is over, and not forgotten, since the key is still found new after it.
    rename("setting_away", "setting");
    let failed_at = now + 1_000;
    follow(&mut host, failed_at + 1_000, KEYS);
    follow(&mut host, failed_at + SAVE_RETRY_MS - 1, KEYS);
    assert_eq!(host.snapshot(), &before, "paused");
    follow(&mut host, failed_at + SAVE_RETRY_MS, KEYS);
    assert_eq!(
        host.snapshot().unpriced_history[&portfolio].retry_at,
        Some(failed_at + SAVE_RETRY_MS)
    );
}

#[test]
fn a_key_saved_while_the_app_was_closed_wakes_what_waited_for_it() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    set_keys(DataSource::Alpaca, false, 0);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::NoKey);
    // The next run finds the key saved, having counted nothing yet.
    restart_counting_keys();
    set_keys(DataSource::Alpaca, true, 0);
    let mut restarted = PortfolioHost::load(store);
    follow(&mut restarted, now + 1, KEYS);
    assert_eq!(
        restarted.snapshot().unpriced_history[&portfolio].retry_at,
        Some(now + 1)
    );
}

#[test]
fn a_refused_key_replaced_after_a_restart_wakes_what_waited_for_it() {
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    set_keys(DataSource::Alpaca, true, 4);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::Denied);
    // A new run counts from 0, and the count the mark read back holds is of the run before.
    let mut restarted = PortfolioHost::load(store);
    restart_counting_keys();
    set_keys(DataSource::Alpaca, true, 0);
    follow(&mut restarted, now + 1, KEYS);
    let retry_at = |host: &PortfolioHost| host.snapshot().unpriced_history[&portfolio].retry_at;
    let waiting = retry_at(&restarted);
    assert_eq!(
        waiting,
        Some(now + crate::model::portfolio::history::DAY_MS),
        "the app starting changes nothing: the day's wait is all there is"
    );
    set_keys(DataSource::Alpaca, true, 1);
    follow(&mut restarted, now + 2, KEYS);
    assert_eq!(retry_at(&restarted), Some(now + 2));
}

/// Whether the lookup of the test below has been made, and the thread that made it.
static LOOKED_UP: AtomicBool = AtomicBool::new(false);
static LOOKED_UP_BY: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
/// Lets the lookup answer. `follow_marks` starts the worker and then reads what is known again in
/// the same call, so a worker that answers at once (it does on a fast machine) would be seen by
/// that very frame, and the frame before the answer would never be observed.
static LOOKUP_MAY_ANSWER: AtomicBool = AtomicBool::new(false);

fn known_once_looked_up(source: DataSource) -> Option<KeyStamp> {
    (source == DataSource::Alpaca).then(|| KeyStamp {
        configured: LOOKED_UP.load(Ordering::SeqCst).then_some(true),
        run: FIRST_RUN,
        revision: 0,
    })
}

fn look_up(_: DataSource) -> Option<KeyState> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !LOOKUP_MAY_ANSWER.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    *degenview_market_core::lock::lock(&LOOKED_UP_BY) = Some(std::thread::current().id());
    LOOKED_UP.store(true, Ordering::SeqCst);
    Some(KeyState {
        configured: true,
        run: FIRST_RUN,
        revision: 0,
    })
}

#[test]
fn a_key_nobody_has_looked_at_is_looked_up_off_the_frame_and_wakes_nothing_before() {
    let mut host = PortfolioHost::load(store());
    set_keys(DataSource::Alpaca, false, 0);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::NoKey);
    let keys = Keys {
        known: known_once_looked_up,
        sample: look_up,
        run: the_run_that_built_the_marks,
    };
    follow(&mut host, now + 1, keys);
    assert_eq!(
        host.snapshot().unpriced_history[&portfolio].retry_at,
        None,
        "not known yet, so nothing is decided"
    );
    let lookup = host.sampling.take().expect("a worker was asked");
    LOOKUP_MAY_ANSWER.store(true, Ordering::SeqCst);
    assert!(lookup.wait().is_some());
    assert_ne!(
        *degenview_market_core::lock::lock(&LOOKED_UP_BY),
        Some(std::thread::current().id()),
        "the frame's thread never reached for the Keychain"
    );
    follow(&mut host, now + 2, keys);
    assert_eq!(
        host.snapshot().unpriced_history[&portfolio].retry_at,
        Some(now + 2),
        "found saved: it was not when the stretch was built"
    );
    assert!(host.sampling.is_none(), "known now: no more lookups");
}

#[test]
fn a_frame_that_knows_every_key_looks_nothing_up() {
    let mut host = PortfolioHost::load(store());
    set_keys(DataSource::Alpaca, false, 0);
    waiting_for_alpaca(&mut host, HistoryGap::NoKey);
    follow(
        &mut host,
        21 * crate::model::portfolio::history::DAY_MS,
        KEYS,
    );
    assert!(host.sampling.is_none(), "no worker was asked");
}

struct FlatFx;

impl PortfolioFxRates for FlatFx {
    fn conversion(
        &self,
        _: PortfolioCurrency,
        _: PortfolioCurrency,
        _: Option<i64>,
    ) -> Result<crate::service::fx::Conversion, String> {
        Err("no rates".to_owned())
    }

    fn conversions(
        &self,
        _: PortfolioCurrency,
        _: PortfolioCurrency,
        _: &[i64],
    ) -> HashMap<i64, Result<crate::service::fx::Conversion, String>> {
        HashMap::new()
    }
}

#[test]
fn the_frame_reads_the_keys_it_is_given_and_nothing_else_wakes_a_mark() {
    let mut host = PortfolioHost::load(store());
    set_keys(DataSource::Alpaca, false, 0);
    let (portfolio, _, now) = waiting_for_alpaca(&mut host, HistoryGap::NoKey);
    let fx: Arc<dyn PortfolioFxRates> = Arc::new(FlatFx);
    let ctx = egui::Context::default();
    // No portfolio is in view, so no rebuild is started: only the keys are followed.
    let nothing = HashSet::new();
    for frame in 1..4 {
        host.drive_history_with(&ctx, &nothing, now + frame, &fx, KEYS);
    }
    assert_eq!(host.snapshot().unpriced_history[&portfolio].retry_at, None);
    set_keys(DataSource::Alpaca, true, 1);
    host.drive_history_with(&ctx, &nothing, now + 10, &fx, KEYS);
    assert_eq!(
        host.snapshot().unpriced_history[&portfolio].retry_at,
        Some(now + 10)
    );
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

fn run_5() -> u64 {
    5
}

fn run_6() -> u64 {
    6
}

#[test]
fn a_new_run_asks_once_more_for_a_venue_that_failed_before_it() {
    use crate::model::portfolio::history::DAY_MS;
    let store = store();
    let mut host = PortfolioHost::load(store.clone());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let now = 20 * DAY_MS;
    let mut failed = with_gaps(
        portfolio,
        10 * DAY_MS,
        now,
        None,
        &[("binance:BTCUSDT", HistoryGap::Unreachable)],
        basis,
    );
    failed.history.as_mut().unwrap().run = 5;
    host.accept_rebuilt(failed, now);
    let retry_at = |host: &PortfolioHost| host.snapshot().unpriced_history[&portfolio].retry_at;
    assert_eq!(retry_at(&host), Some(now + RETRY_FIRST_MS));
    let in_run = |run| Keys { run, ..KEYS };

    // The run that asked waits for its backoff.
    follow(&mut host, now + 1, in_run(run_5));
    assert_eq!(retry_at(&host), Some(now + RETRY_FIRST_MS));

    // The app restarted online: the same mark, in another run, is asked about now.
    let mut restarted = PortfolioHost::load(store.clone());
    follow(&mut restarted, now + 2, in_run(run_6));
    assert_eq!(retry_at(&restarted), Some(now + 2));
    let mark = &restarted.snapshot().unpriced_history[&portfolio];
    assert_eq!(mark.attempts, 1, "the backoff goes on counting");
    follow(&mut restarted, now + 3, in_run(run_6));
    assert_eq!(
        retry_at(&restarted),
        Some(now + 2),
        "once, not on every frame"
    );
    assert_eq!(
        rebuild_start_fresh(portfolio, restarted.snapshot(), now + 3, 0),
        Some(10 * DAY_MS)
    );

    // It failed again in this run: the wait is the next of the backoff, and the run stays asked.
    let mut again = with_gaps(
        portfolio,
        10 * DAY_MS,
        now + 4,
        None,
        &[("binance:BTCUSDT", HistoryGap::Unreachable)],
        basis,
    );
    again.history.as_mut().unwrap().run = 6;
    restarted.accept_rebuilt(again, now + 4);
    let mark = restarted.snapshot().unpriced_history[&portfolio].clone();
    assert_eq!(
        (mark.attempts, mark.retry_at),
        (2, Some(now + 4 + 2 * RETRY_FIRST_MS))
    );
    follow(&mut restarted, now + 5, in_run(run_6));
    assert_eq!(restarted.snapshot().unpriced_history[&portfolio], mark);
}

#[test]
fn an_idle_window_is_woken_when_a_stretch_is_due_again() {
    use crate::model::portfolio::history::DAY_MS;
    let mut host = PortfolioHost::load(store());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let scope = HashSet::from([portfolio]);
    // Built at day 0 of the clock these tests use, long before `now`: no new day to wait for.
    let now = 20 * DAY_MS;
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            10 * DAY_MS,
            0,
            None,
            &[
                ("binance:BTCUSDT", HistoryGap::Unreachable),
                ("alpaca:AAPL", HistoryGap::Denied),
            ],
            basis,
        ),
        now,
    );
    assert_eq!(
        host.next_history_wake(&scope, now),
        Some(now + RETRY_FIRST_MS),
        "the shorter of a venue's wait and a refused key's day"
    );
    assert_eq!(host.next_history_wake(&scope, now + RETRY_FIRST_MS), None);
    assert_eq!(
        host.next_history_wake(&HashSet::new(), now),
        None,
        "a portfolio nobody is looking at is not waited for"
    );
    // A rebuild held back after its result could not be stored is allowed again at a known time.
    host.history.defer(portfolio, now + RETRY_FIRST_MS);
    let held_until = host.next_history_wake(&scope, now + RETRY_FIRST_MS);
    assert!(held_until.is_some_and(|at| at > now + RETRY_FIRST_MS));
}

#[test]
fn the_wake_is_for_the_portfolios_that_are_rebuilt_and_for_a_mark_that_could_not_be_saved() {
    use crate::model::portfolio::history::DAY_MS;
    let mut host = PortfolioHost::load(store());
    let (portfolio, basis) = bought_on_day_10(&mut host, "Main", 1);
    let scope = HashSet::from([portfolio]);
    let now = 20 * DAY_MS;
    host.accept_rebuilt(
        with_gaps(
            portfolio,
            10 * DAY_MS,
            0,
            None,
            &[("binance:BTCUSDT", HistoryGap::Unreachable)],
            basis,
        ),
        now,
    );
    assert_eq!(
        host.next_history_wake(&scope, now),
        Some(now + RETRY_FIRST_MS)
    );
    // The mark that could not be saved is tried again after its pause, which may come first.
    host.keys_paused_until = now + 60_000;
    assert_eq!(host.next_history_wake(&scope, now), Some(now + 60_000));
    host.keys_paused_until = 0;
    // An archived portfolio is never rebuilt, so nothing is waited for on its account.
    let mut archived = host.snapshot().portfolios[0].clone();
    archived.is_archived = true;
    host.update_portfolio(archived).unwrap();
    assert_eq!(host.next_history_wake(&scope, now), None);
}
