use super::*;
use crate::model::watchlist::WatchlistEntry;
use crate::store::Store;
use degenview_market_core::DataSource;

fn item(symbol: &str) -> WatchlistInstrument {
    WatchlistInstrument::from_market(DataSource::Binance, symbol, symbol)
}

#[test]
fn reload_takes_what_another_writer_stored_instead_of_undoing_it() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared.clone());
    let favorites = store.favorites();
    store.add_to_list(favorites, item("BTCUSDT")).unwrap();
    // Another writer (iCloud Sync) stores a new list behind this store's back.
    let mut lists: Vec<Watchlist> = shared
        .lock()
        .unwrap()
        .documents_strict("watchlist")
        .unwrap();
    lists.push(Watchlist::new("From another Mac"));
    shared
        .lock()
        .unwrap()
        .replace_documents("watchlist", &lists)
        .unwrap();
    assert_eq!(
        store.lists().len(),
        1,
        "the in-memory copy does not know yet"
    );
    store.reload();
    assert_eq!(store.lists().len(), 2);
    // The next edit keeps the other writer's list rather than writing the old copy back.
    store.add_to_list(favorites, item("ETHUSDT")).unwrap();
    let stored: Vec<Watchlist> = shared
        .lock()
        .unwrap()
        .documents_strict("watchlist")
        .unwrap();
    assert!(stored.iter().any(|l| l.name == "From another Mac"));
}

/// Two connections to one database, each with the lists as they were when it opened: the app
/// started twice.
fn opened_twice(tag: &str) -> (WatchlistStore, WatchlistStore, std::path::PathBuf) {
    let path = crate::store::other_writer::database(tag);
    let open = || {
        let store = Store::open(&path).expect("open");
        WatchlistStore::new(SharedStore::new(std::sync::Mutex::new(store)))
    };
    let (first, second) = (open(), open());
    (first, second, path)
}

fn symbols(store: &WatchlistStore, list: EntryId) -> Vec<String> {
    store
        .lists()
        .iter()
        .find(|candidate| candidate.id == list)
        .expect("the list")
        .instruments()
        .map(|item| item.instrument.symbol.clone())
        .collect()
}

#[test]
fn a_change_in_one_running_copy_keeps_the_symbols_added_in_another() {
    let (mut first, mut second, path) = opened_twice("watchlist-two-copies");
    let favorites = first.favorites();
    assert_eq!(second.favorites(), favorites);
    first.add_to_list(favorites, item("BTCUSDT")).unwrap();
    let majors = first.create_list("Majors", Some(item("ETHUSDT"))).unwrap();

    // The second copy opened before all that. Neither a change of how a list is shown, nor an
    // edit, nor a list of its own may take it back.
    let shows = second.lists()[0].display.shows_chart;
    second.set_shows_chart(favorites, !shows).unwrap();
    assert_eq!(symbols(&second, favorites), ["BTCUSDT"], "it shows them");
    first.add_to_list(majors, item("BNBUSDT")).unwrap();
    second.add_to_list(favorites, item("SOLUSDT")).unwrap();
    first.add_to_list(majors, item("XRPUSDT")).unwrap();
    let memes = second.create_list("Memes", Some(item("DOGEUSDT"))).unwrap();
    // Removed in one copy, a symbol does not come back from the other.
    first
        .remove_from_list(
            favorites,
            &InstrumentId::new(DataSource::Binance, "BTCUSDT"),
        )
        .unwrap();
    second.rename_list(memes, "Dogs").unwrap();

    let restarted = WatchlistStore::new(SharedStore::new(std::sync::Mutex::new(
        Store::open(&path).expect("open"),
    )));
    assert_eq!(symbols(&restarted, favorites), ["SOLUSDT"]);
    assert_eq!(
        symbols(&restarted, majors),
        ["ETHUSDT", "BNBUSDT", "XRPUSDT"]
    );
    assert_eq!(symbols(&restarted, memes), ["DOGEUSDT"]);
}

#[test]
fn flags_and_symbol_displays_set_in_two_running_copies_are_both_kept() {
    let (mut first, mut second, path) = opened_twice("watchlist-two-flags");
    let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let eth = InstrumentId::new(DataSource::Binance, "ETHUSDT");
    let favorites = first.favorites();
    let majors = first.create_list("Majors", None).unwrap();
    first.set_flag(&btc, Some(WatchlistFlag::Blue));
    second.set_flag(&eth, Some(WatchlistFlag::Red));
    first
        .set_symbol_display(majors, WatchlistSymbolDisplay::Ticker)
        .unwrap();
    // The next change of any list takes the other copy's display in with the lists.
    second.create_list("Later", None).unwrap();
    let display = |store: &WatchlistStore, id: EntryId| {
        let list = store.lists().iter().find(|list| list.id == id);
        list.map(|list| list.display.symbol_display)
    };
    assert_eq!(
        display(&second, majors),
        Some(WatchlistSymbolDisplay::Ticker)
    );
    second
        .set_symbol_display(
            second.lists().last().unwrap().id,
            WatchlistSymbolDisplay::Ticker,
        )
        .unwrap();
    second
        .set_symbol_display(favorites, WatchlistSymbolDisplay::Ticker)
        .unwrap();

    let restarted = WatchlistStore::new(SharedStore::new(std::sync::Mutex::new(
        Store::open(&path).expect("open"),
    )));
    assert_eq!(
        restarted.flags().get(&btc.key()),
        Some(&WatchlistFlag::Blue)
    );
    assert_eq!(restarted.flags().get(&eth.key()), Some(&WatchlistFlag::Red));
    assert!(
        restarted
            .lists()
            .iter()
            .all(|list| list.display.symbol_display == WatchlistSymbolDisplay::Ticker)
    );
}

#[test]
fn a_change_that_waited_for_another_writer_is_made_to_what_it_wrote() {
    use crate::store::other_writer::while_another_writes;
    let (mut store, _, path) = opened_twice("watchlist-late-writer");
    let favorites = store.favorites();
    let renamed = r#"UPDATE watchlist
        SET payload = replace(payload, '"name":"Favorites"', '"name":"Mine"')"#;
    while_another_writes(&path, renamed, || {
        store.add_to_list(favorites, item("BTCUSDT"))
    })
    .unwrap();
    assert_eq!(store.lists()[0].name, "Mine");
    assert_eq!(symbols(&store, favorites), ["BTCUSDT"]);
}

/// Choosing another Apple Account's data clears the table and tells nobody.
#[test]
fn an_edit_does_not_bring_back_lists_the_database_no_longer_holds() {
    let (mut store, favorites, shared) = seeded();
    store.add_to_list(favorites, item("BTCUSDT")).unwrap();
    let old = store.create_list("Old", Some(item("ETHUSDT"))).unwrap();
    shared
        .lock()
        .unwrap()
        .replace_documents::<Watchlist>("watchlist", &[])
        .unwrap();
    // Favorites is always there, so its star works, on a list that is empty by now.
    store.add_to_list(favorites, item("SOLUSDT")).unwrap();
    assert_eq!(symbols(&store, favorites), ["SOLUSDT"]);
    assert_eq!(
        store.add_to_list(old, item("XRPUSDT")),
        Err(WatchlistError::NotFound)
    );
    assert_eq!(WatchlistStore::new(shared).lists().len(), 1);
}

#[test]
fn reload_recreates_a_missing_favorites_list_and_recovers_from_a_bad_row() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared.clone());
    shared
        .lock()
        .unwrap()
        .replace_documents::<Watchlist>("watchlist", &[])
        .unwrap();
    store.reload();
    assert!(store.lists().iter().any(|l| l.is_favorites));
    assert!(!store.load_failed());
}

#[test]
fn round_trips_lists_and_flags_through_the_store() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    {
        let mut store = WatchlistStore::new(shared.clone());
        let favorites = store.favorites();
        store.add_to_list(favorites, item("BTCUSDT")).unwrap();
        let id = store
            .create_list("Meme", Some(item("DOGEUSDT")))
            .expect("list");
        store.set_flag(
            &InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            Some(WatchlistFlag::Blue),
        );
        let _ = id;
    }
    let reloaded = WatchlistStore::new(shared);
    assert_eq!(reloaded.lists().len(), 2);
    let favorites = reloaded.favorites();
    let list = reloaded.lists().iter().find(|l| l.id == favorites).unwrap();
    assert!(list.contains(&InstrumentId::new(DataSource::Binance, "BTCUSDT")));
    assert!(
        reloaded
            .flags()
            .contains_key(&InstrumentId::new(DataSource::Binance, "BTCUSDT").key())
    );
}

#[test]
fn rows_and_flags_saved_under_two_spellings_of_one_market_load_as_one() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    {
        let mut favorites = Watchlist::new("Favorites");
        favorites.is_favorites = true;
        for symbol in ["BTC", "ETHUSDT", "BTCUSDT"] {
            favorites.add(item(symbol), None).ok();
        }
        // Rows from before the spellings shared a key: both sit in the document.
        favorites.push_unchecked(item("BTCUSDT"));
        let store = shared.lock().unwrap();
        store
            .replace_documents("watchlist", &[favorites])
            .expect("seed lists");
        store
            .set_setting(
                "watchlist.flags",
                &Flags::from([
                    ("BINANCE:BTC".to_owned(), WatchlistFlag::Blue),
                    ("BINANCE:ETHUSDT".to_owned(), WatchlistFlag::Red),
                ]),
            )
            .expect("seed flags");
    }
    let loaded = WatchlistStore::new(shared.clone());
    let favorites = loaded
        .lists()
        .iter()
        .find(|list| list.is_favorites)
        .unwrap();
    let symbols: Vec<&str> = favorites
        .instruments()
        .map(|item| item.instrument.symbol.as_str())
        .collect();
    assert_eq!(symbols, ["BTC", "ETHUSDT"], "the first BTC row stays, once");
    assert_eq!(
        loaded.flags().get("BINANCE:BTCUSDT"),
        Some(&WatchlistFlag::Blue),
        "the flag follows the market"
    );
    assert!(!loaded.flags().contains_key("BINANCE:BTC"));
    // And it was written back, so the next start has nothing to repair.
    let again = WatchlistStore::new(shared);
    assert_eq!(again.flags(), loaded.flags());
    assert_eq!(
        again
            .lists()
            .iter()
            .find(|list| list.is_favorites)
            .unwrap()
            .instruments()
            .count(),
        2
    );
}

#[test]
fn a_flag_an_older_build_respelled_stays_on_its_perpetual_without_being_written_back() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut watchlists = WatchlistStore::new(shared.clone());
    // What iCloud Sync brings back from a build that reads `.P` as part of a spot asset's name.
    let respelled = Flags::from([("BYBIT:BTCUSDT.PUSDT".to_owned(), WatchlistFlag::Blue)]);
    shared
        .lock()
        .unwrap()
        .set_setting("watchlist.flags", &respelled)
        .expect("sync");
    watchlists.reload();
    let current = Flags::from([("BYBIT:BTCUSDT.P".to_owned(), WatchlistFlag::Blue)]);
    assert_eq!(watchlists.flags(), &current);
    let stored = |shared: &SharedStore| {
        shared
            .lock()
            .unwrap()
            .setting_strict::<Flags>("watchlist.flags")
            .expect("read")
    };
    assert_eq!(
        stored(&shared),
        Some(respelled),
        "no echo to the older build"
    );
    // The next start saves it under today's key.
    assert_eq!(WatchlistStore::new(shared.clone()).flags(), &current);
    assert_eq!(stored(&shared), Some(current));
}

#[test]
fn unreadable_watchlist_is_reported_and_preserved() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    shared
        .lock()
        .unwrap()
        .connection
        .execute(
            "INSERT INTO watchlist (id, position, payload) VALUES ('broken', 0, 'not json')",
            [],
        )
        .expect("seed");
    let mut list = WatchlistStore::new(shared.clone());
    assert!(list.load_failed());
    assert_eq!(list.save_error(), None, "nothing was being saved");
    list.reload();
    assert!(list.load_failed());
    assert_eq!(list.save_error(), None, "nor when it is read again");
    let count: i64 = shared
        .lock()
        .unwrap()
        .connection
        .query_row(
            "SELECT COUNT(*) FROM watchlist WHERE id = 'broken'",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(count, 1);
}

/// A row that turns unreadable while the app runs, as one written by another device would.
#[test]
fn a_failed_reload_is_not_a_failed_save_and_keeps_the_lists_in_memory() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut watchlists = WatchlistStore::new(shared.clone());
    let favorites = watchlists.favorites();
    watchlists
        .add_to_list(favorites, item("BTCUSDT"))
        .expect("add");
    let held = watchlists.lists().to_vec();
    shared
        .lock()
        .unwrap()
        .connection
        .execute(
            r#"INSERT INTO watchlist (id, position, payload) VALUES ('broken', 1, '{"broken":true}')"#,
            [],
        )
        .expect("seed");

    watchlists.reload();
    assert!(watchlists.load_failed());
    assert_eq!(watchlists.save_error(), None, "nothing was being saved");
    assert_eq!(watchlists.lists(), held);
    assert_eq!(
        watchlists.add_to_list(favorites, item("ETHUSDT")),
        Err(WatchlistError::PersistenceUnavailable)
    );
}

/// What a build without a venue does after a rollback to it on the same profile: it can read none
/// of the lists, and must leave every row for the build that wrote them.
#[test]
fn a_row_of_a_venue_this_build_lacks_leaves_every_list_as_it_was_stored() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut newer = WatchlistStore::new(shared.clone());
    let favorites = newer.favorites();
    newer.add_to_list(favorites, item("BTCUSDT")).unwrap();
    let mut lists: Vec<Watchlist> = shared
        .lock()
        .unwrap()
        .documents_strict("watchlist")
        .unwrap();
    let mut other = Watchlist::new("Newer venue");
    other.entries.push(WatchlistEntry::Instrument(
        WatchlistInstrument::from_market(DataSource::Bitget, "BTCUSDT", "BTCUSDT"),
    ));
    lists.push(other);
    shared
        .lock()
        .unwrap()
        .replace_documents("watchlist", &lists)
        .unwrap();
    let stored = || -> Vec<String> {
        let store = shared.lock().unwrap();
        let mut rows = store
            .connection
            .prepare("SELECT payload FROM watchlist ORDER BY position")
            .expect("query");
        rows.query_map([], |row| row.get(0))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("payloads")
    };
    shared
        .lock()
        .unwrap()
        .connection
        .execute(
            r#"UPDATE watchlist SET payload = replace(payload, '"bitget"', '"venue_to_come"')"#,
            [],
        )
        .expect("rename the venue");
    let before = stored();
    assert!(before.iter().any(|row| row.contains("venue_to_come")));

    let mut older = WatchlistStore::new(shared.clone());
    assert!(older.load_failed());
    let favorites = older.favorites();
    let _ = older.add_to_list(favorites, item("ETHUSDT"));
    assert_eq!(stored(), before);
}

#[test]
fn unreadable_flags_are_not_overwritten() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    shared
        .lock()
        .unwrap()
        .connection
        .execute(
            "INSERT INTO setting (key, value) VALUES ('watchlist.flags', 'bad')",
            [],
        )
        .expect("seed");
    let mut watchlists = WatchlistStore::new(shared.clone());
    assert!(watchlists.load_failed());
    assert_eq!(watchlists.save_error(), None);
    watchlists.set_flag(
        &InstrumentId::new(DataSource::Binance, "BTCUSDT"),
        Some(WatchlistFlag::Blue),
    );
    let value: String = shared
        .lock()
        .unwrap()
        .connection
        .query_row(
            "SELECT value FROM setting WHERE key = 'watchlist.flags'",
            [],
            |row| row.get(0),
        )
        .expect("read");
    assert_eq!(value, "bad");
}

#[test]
fn failed_write_restores_the_stored_list_and_reports_error() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut watchlists = WatchlistStore::new(shared.clone());
    let favorites = watchlists.favorites();
    shared
        .lock()
        .unwrap()
        .connection
        .execute_batch(
            "CREATE TRIGGER reject_watchlist_delete BEFORE DELETE ON watchlist
             BEGIN SELECT RAISE(ABORT, 'save failed'); END;",
        )
        .expect("trigger");
    assert_eq!(
        watchlists.create_list("Unsaved", None),
        Err(WatchlistError::SaveFailed)
    );
    assert!(watchlists.save_error().is_some());
    assert_eq!(watchlists.lists().len(), 1);
    assert_eq!(watchlists.favorites(), favorites);
    assert_eq!(
        shared
            .lock()
            .unwrap()
            .documents::<Watchlist>("watchlist")
            .len(),
        1
    );
}

fn seeded() -> (WatchlistStore, EntryId, SharedStore) {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let store = WatchlistStore::new(shared.clone());
    let favorites = store.favorites();
    (store, favorites, shared)
}

#[test]
fn a_refused_change_says_why_and_leaves_the_list_as_it_was() {
    let (mut store, favorites, _) = seeded();
    assert_eq!(store.add_to_list(favorites, item("BTCUSDT")), Ok(true));
    let before = store.lists().to_vec();
    assert!(matches!(
        store.add_to_list(favorites, item("btc")),
        Err(WatchlistError::Duplicate(_))
    ));
    assert_eq!(
        store.add_to_list(9, item("ETHUSDT")),
        Err(WatchlistError::NotFound)
    );
    assert_eq!(
        store.remove_entry(favorites, 12345),
        Err(WatchlistError::NotFound)
    );
    assert_eq!(
        store.add_section(favorites, "   "),
        Err(WatchlistError::EmptyName)
    );
    assert_eq!(store.lists(), before.as_slice());
}

#[test]
fn a_change_that_changes_nothing_writes_nothing() {
    let (mut store, favorites, shared) = seeded();
    store.add_to_list(favorites, item("BTCUSDT")).unwrap();
    // Any write now fails: an unchanged toggle must not even try.
    shared
        .lock()
        .unwrap()
        .connection
        .execute_batch(
            "CREATE TRIGGER no_writes BEFORE DELETE ON watchlist
             BEGIN SELECT RAISE(ABORT, 'written'); END;",
        )
        .unwrap();
    let sort = store.lists()[0].display.sort;
    assert_eq!(store.set_sort(favorites, sort), Ok(false));
    assert_eq!(
        store.set_shows_description(favorites, store.lists()[0].display.shows_description),
        Ok(false)
    );
    assert_eq!(
        store.set_shows_chart(favorites, store.lists()[0].display.shows_chart),
        Ok(false)
    );
    assert_eq!(
        store.set_symbol_display(favorites, store.lists()[0].display.symbol_display),
        Ok(false)
    );
    assert_eq!(store.rename_list(favorites, "Favorites"), Ok(false));
    let id = store.lists()[0].instruments().next().unwrap().id;
    assert_eq!(store.move_instruments(favorites, &[id], None), Ok(false));
    assert_eq!(store.save_error(), None, "nothing was written");
    // A real change does try, and reports the failed save.
    assert_eq!(
        store.rename_list(favorites, "Other"),
        Err(WatchlistError::SaveFailed)
    );
    assert_eq!(
        store.lists()[0].name,
        "Favorites",
        "the unsaved name is not kept"
    );
}

#[test]
fn symbol_display_persists_independently_of_watchlist_rows() {
    use crate::model::watchlist::WatchlistSymbolDisplay;
    let (mut store, favorites, shared) = seeded();
    assert_eq!(
        store.lists()[0].display.symbol_display,
        WatchlistSymbolDisplay::CompanyName
    );
    assert_eq!(
        store.set_symbol_display(favorites, WatchlistSymbolDisplay::Ticker),
        Ok(true)
    );
    assert_eq!(
        store.lists()[0].display.symbol_display,
        WatchlistSymbolDisplay::Ticker
    );

    // Reopening from the same database does not rewrite the watchlist table and keeps the choice.
    let reopened = WatchlistStore::new(std::sync::Arc::clone(&shared));
    assert_eq!(
        reopened.lists()[0].display.symbol_display,
        WatchlistSymbolDisplay::Ticker
    );

    // Duplicating carries the choice; deleting cleans up the setting entry.
    let copy_id = store.duplicate_list(favorites, "Copy").unwrap();
    let copy = store.lists().iter().find(|l| l.id == copy_id).unwrap();
    assert_eq!(copy.display.symbol_display, WatchlistSymbolDisplay::Ticker);
    assert_eq!(store.delete_list(copy_id), Ok(true));
    let saved: std::collections::HashMap<String, WatchlistSymbolDisplay> = shared
        .lock()
        .unwrap()
        .setting_strict("watchlist.symbolDisplay")
        .unwrap()
        .unwrap_or_default();
    assert!(!saved.contains_key(&copy_id.to_string()));
    assert_eq!(
        saved.get(&favorites.to_string()),
        Some(&WatchlistSymbolDisplay::Ticker)
    );
}

#[test]
fn startup_does_not_rewrite_clean_watchlists() {
    let (_store, _favorites, shared) = seeded();
    shared
        .lock()
        .unwrap()
        .connection
        .execute_batch(
            "CREATE TRIGGER no_startup_writes BEFORE DELETE ON watchlist
             BEGIN SELECT RAISE(ABORT, 'written on startup'); END;",
        )
        .unwrap();
    let reopened = WatchlistStore::new(std::sync::Arc::clone(&shared));
    assert!(!reopened.load_failed());
    assert_eq!(reopened.save_error(), None);
}

#[test]
fn names_are_cleaned_and_bounded() {
    let (mut store, favorites, _) = seeded();
    let long = "x".repeat(crate::model::watchlist::MAX_NAME_CHARS);
    assert!(store.create_list(&long, None).is_ok());
    assert_eq!(
        store.create_list(&format!("{long}x"), None),
        Err(WatchlistError::NameTooLong)
    );
    assert_eq!(
        store.create_list("a\u{7}b", None),
        Err(WatchlistError::InvalidName)
    );
    assert_eq!(
        store.create_list("  ", None),
        Err(WatchlistError::EmptyName)
    );
    let id = store.create_list("  Two\n words\t here ", None).unwrap();
    let name = store
        .lists()
        .iter()
        .find(|list| list.id == id)
        .unwrap()
        .name
        .clone();
    assert_eq!(name, "Two words here");
    assert_eq!(
        store.rename_list(favorites, ""),
        Err(WatchlistError::EmptyName)
    );
    assert_eq!(
        store.duplicate_list(favorites, "\u{0}"),
        Err(WatchlistError::InvalidName)
    );
}

#[test]
fn only_an_edit_of_the_content_moves_the_timestamp() {
    let (mut store, favorites, shared) = seeded();
    let stamp = |store: &WatchlistStore| store.lists()[0].updated_at_ms;
    let mut old = store.lists().to_vec();
    old.iter_mut().for_each(|list| list.updated_at_ms = 1);
    shared
        .lock()
        .unwrap()
        .replace_documents("watchlist", &old)
        .unwrap();
    store.reload();
    store
        .set_sort(favorites, crate::model::watchlist::WatchlistSort::default())
        .unwrap();
    store
        .set_column(
            favorites,
            crate::model::watchlist::WatchlistColumn::Volume,
            true,
        )
        .unwrap();
    assert_eq!(stamp(&store), 1, "display settings are not an edit");
    store.add_to_list(favorites, item("BTCUSDT")).unwrap();
    let added = stamp(&store);
    assert!(added > 1);
    let _ = store.add_to_list(favorites, item("btc"));
    assert_eq!(stamp(&store), added, "a refused add is not an edit");
    store.rename_list(favorites, "Mine").unwrap();
    assert!(stamp(&store) >= added);
}

#[test]
fn a_failed_import_changes_nothing_and_a_full_list_keeps_what_fit() {
    let (mut store, favorites, _) = seeded();
    let text: String = (0..crate::model::watchlist::MAX_ENTRIES_PER_LIST + 50)
        .map(|index| format!("BINANCE:S{index:04}USDT\n"))
        .collect();
    let report = store
        .import_into(favorites, &text, DataSource::Alpaca)
        .unwrap();
    assert_eq!(report.added, crate::model::watchlist::MAX_ENTRIES_PER_LIST);
    assert!(report.truncated);
    assert!(report.summary().contains("stopped early"));
    assert_eq!(
        store.add_to_list(favorites, item("EXTRAUSDT")),
        Err(WatchlistError::ListFull)
    );
    assert_eq!(
        store.import_into(77, "BINANCE:BTCUSDT", DataSource::Alpaca),
        Err(WatchlistError::NotFound)
    );
}

#[test]
fn the_list_count_is_bounded() {
    let (mut store, _, _) = seeded();
    while store.lists().len() < MAX_LISTS {
        store.create_list("L", None).unwrap();
    }
    assert_eq!(
        store.create_list("one more", None),
        Err(WatchlistError::TooManyLists)
    );
    let first = store.lists()[0].id;
    assert_eq!(
        store.duplicate_list(first, "copy"),
        Err(WatchlistError::TooManyLists)
    );
}

#[test]
fn lists_added_together_keep_what_may_be_a_list_and_fits() {
    let (mut store, _, shared) = seeded();
    while store.lists().len() < MAX_LISTS - 2 {
        store.create_list("L", None).unwrap();
    }
    let answers = store.add_lists(
        ["  One\n here ", "  ", "Two", "No room"]
            .map(Watchlist::new)
            .into(),
    );
    assert!(answers[0].is_ok() && answers[2].is_ok(), "{answers:?}");
    assert_eq!(answers[1], Err(WatchlistError::EmptyName));
    assert_eq!(answers[3], Err(WatchlistError::TooManyLists));
    let names: Vec<_> = WatchlistStore::new(shared)
        .lists()
        .iter()
        .map(|list| list.name.clone())
        .filter(|name| name != "L" && name != "Favorites")
        .collect();
    assert_eq!(names, ["One here", "Two"]);
}

#[test]
fn a_second_favorites_list_and_a_repeated_row_id_are_repaired_on_load() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    {
        let mut first = Watchlist::new("Favorites");
        first.is_favorites = true;
        let mut second = Watchlist::new("Also favorites");
        second.is_favorites = true;
        let a = item("BTCUSDT");
        let mut b = item("ETHUSDT");
        b.id = a.id;
        second.push_unchecked(a);
        second.push_unchecked(b);
        shared
            .lock()
            .unwrap()
            .replace_documents("watchlist", &[first, second])
            .unwrap();
    }
    let loaded = WatchlistStore::new(shared.clone());
    assert!(!loaded.load_failed());
    assert_eq!(
        loaded
            .lists()
            .iter()
            .filter(|list| list.is_favorites)
            .count(),
        1
    );
    assert_eq!(
        loaded.lists()[1].name,
        "Also favorites",
        "nothing was deleted"
    );
    assert!(loaded.lists().iter().all(|list| list.validate().is_empty()));
    assert_eq!(loaded.lists()[1].instruments().count(), 2);
}

#[test]
fn edit_list_is_one_change_that_reports_each_market() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared.clone());
    let id = store.create_list("Majors", Some(item("BTCUSDT"))).unwrap();
    let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let sol = InstrumentId::new(DataSource::Binance, "SOLUSDT");

    let (edit, changed) = store
        .edit_list(
            id,
            ListChanges {
                rename: Some("  Core  ".into()),
                add: vec![(item("BTCUSDT"), Place::End), (item("ETHUSDT"), Place::End)],
                remove: vec![sol.clone()],
                ..ListChanges::default()
            },
        )
        .unwrap();
    assert!(changed);
    assert!(edit.renamed);
    assert_eq!(edit.already_present, std::slice::from_ref(&btc));
    assert_eq!(edit.added.len(), 1);
    assert_eq!(edit.not_present, [sol]);
    let list = store.lists().iter().find(|l| l.id == id).unwrap();
    assert_eq!(list.name, "Core");
    assert_eq!(list.instruments().count(), 2);

    // Asking for what is already so writes nothing.
    let (edit, changed) = store
        .edit_list(
            id,
            ListChanges {
                rename: Some("Core".into()),
                add: vec![(item("BTCUSDT"), Place::End)],
                ..ListChanges::default()
            },
        )
        .unwrap();
    assert!(!changed);
    assert!(!edit.renamed);
}

#[test]
fn a_refused_edit_changes_nothing() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared);
    let id = store.create_list("Majors", Some(item("BTCUSDT"))).unwrap();
    let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    // A name that is refused after the markets were valid: nothing is removed or added.
    let bad = store.edit_list(
        id,
        ListChanges {
            rename: Some("   ".into()),
            add: vec![(item("ETHUSDT"), Place::End)],
            remove: vec![btc],
            ..ListChanges::default()
        },
    );
    assert_eq!(bad, Err(WatchlistError::EmptyName));
    let list = store.lists().iter().find(|l| l.id == id).unwrap();
    assert_eq!(list.name, "Majors");
    assert_eq!(list.instruments().count(), 1);
    assert_eq!(
        store.edit_list(999, ListChanges::default()),
        Err(WatchlistError::NotFound)
    );
}

#[test]
fn sections_can_be_made_filled_renamed_and_deleted_in_one_change() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared);
    let id = store.create_list("Majors", Some(item("BTCUSDT"))).unwrap();
    let sol = InstrumentId::new(DataSource::Binance, "SOLUSDT");

    // A section made by this change is usable by title in the same change.
    let (edit, changed) = store
        .edit_list(
            id,
            ListChanges {
                add_sections: vec!["Alts".into(), "Stables".into()],
                add: vec![
                    (item("ETHUSDT"), Place::Section("alts".into())),
                    (item("USDCUSDT"), Place::Section("Stables".into())),
                ],
                moves: vec![
                    (
                        InstrumentId::new(DataSource::Binance, "BTCUSDT"),
                        Place::Top,
                    ),
                    (sol, Place::Top),
                ],
                ..ListChanges::default()
            },
        )
        .unwrap();
    assert!(changed);
    assert_eq!(edit.sections_added, ["Alts", "Stables"]);
    assert_eq!(edit.added.len(), 2);
    assert_eq!(edit.moved.len(), 1);
    assert_eq!(edit.not_present.len(), 1, "SOLUSDT was never in the list");
    let list = store.lists().iter().find(|l| l.id == id).unwrap();
    let order: Vec<String> = list
        .entries
        .iter()
        .map(|entry| match entry {
            WatchlistEntry::Section(section) => format!("[{}]", section.title),
            WatchlistEntry::Instrument(item) => item.instrument.key(),
        })
        .collect();
    assert_eq!(
        order,
        [
            "BINANCE:BTCUSDT",
            "[Alts]",
            "BINANCE:ETHUSDT",
            "[Stables]",
            "BINANCE:USDCUSDT"
        ]
    );

    // Rename by title, move a market into it, delete the other section.
    let (edit, _) = store
        .edit_list(
            id,
            ListChanges {
                rename_sections: vec![("Alts".into(), "Altcoins".into())],
                moves: vec![(
                    InstrumentId::new(DataSource::Binance, "BTCUSDT"),
                    Place::Section("Altcoins".into()),
                )],
                delete_sections: vec!["Stables".into()],
                ..ListChanges::default()
            },
        )
        .unwrap();
    assert_eq!(edit.sections_renamed, ["Altcoins"]);
    assert_eq!(edit.sections_deleted, ["Stables"]);
    let list = store.lists().iter().find(|l| l.id == id).unwrap();
    assert_eq!(list.sections().count(), 1);
    assert_eq!(list.sections().next().unwrap().title, "Altcoins");
    // Deleting a header keeps its markets: USDC joined the section above.
    assert_eq!(list.instruments().count(), 3);
}

#[test]
fn an_unknown_or_ambiguous_section_refuses_the_whole_change() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared);
    let id = store.create_list("Mixed", None).unwrap();
    store
        .edit_list(
            id,
            ListChanges {
                add_sections: vec!["Same".into(), "same".into()],
                ..ListChanges::default()
            },
        )
        .unwrap();
    let ambiguous = store.edit_list(
        id,
        ListChanges {
            add: vec![(item("BTCUSDT"), Place::Section("SAME".into()))],
            ..ListChanges::default()
        },
    );
    assert!(matches!(
        ambiguous,
        Err(WatchlistError::AmbiguousSection(_))
    ));
    let unknown = store.edit_list(
        id,
        ListChanges {
            add_sections: vec!["Extra".into()],
            add: vec![(item("BTCUSDT"), Place::Section("Nope".into()))],
            ..ListChanges::default()
        },
    );
    assert_eq!(unknown, Err(WatchlistError::NotFound));
    let list = store.lists().iter().find(|l| l.id == id).unwrap();
    assert_eq!(
        list.sections().count(),
        2,
        "no 'Extra' section and no market"
    );
    assert_eq!(list.instruments().count(), 0);
    // The section id works too, even when titles collide.
    let first = list.sections().next().unwrap().id;
    store
        .edit_list(
            id,
            ListChanges {
                add: vec![(item("BTCUSDT"), Place::Section(first.to_string()))],
                ..ListChanges::default()
            },
        )
        .unwrap();
}

#[test]
fn a_resolved_company_is_neither_saved_nor_an_edit_of_the_list() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared.clone());
    let favorites = store.favorites();
    let ant = WatchlistInstrument::from_market(DataSource::Alpaca, "ANT", "ANT");
    store.add_to_list(favorites, ant).unwrap();
    let stored = |shared: &SharedStore| -> Vec<Watchlist> {
        shared
            .lock()
            .unwrap()
            .documents_strict("watchlist")
            .unwrap()
    };
    let before = stored(&shared);
    let edited_at = store.lists()[0].updated_at_ms;

    store.resolve_companies(&|_| Some("Anthropic, PBC Class A".to_owned()));
    let row = store.lists()[0].instruments().next().unwrap();
    assert_eq!(row.shown_name(), "Anthropic, PBC Class A");
    // Another Mac removing the row must not lose to an edit that never happened: nothing was
    // written and the list's edit time is as it was.
    assert_eq!(stored(&shared), before);
    assert_eq!(store.lists()[0].updated_at_ms, edited_at);
    // A change made afterwards still saves, and the company is not part of it.
    store.add_to_list(favorites, item("BTCUSDT")).unwrap();
    let row = store.lists()[0].instruments().next().unwrap();
    assert_eq!(row.shown_name(), "Anthropic, PBC Class A", "still shown");
    let saved = stored(&shared);
    assert!(
        saved[0]
            .instruments()
            .all(|row| row.name != "Anthropic, PBC Class A")
    );
}

#[test]
fn a_preview_names_what_an_edit_takes_away_and_leaves_the_list_alone() {
    let shared = SharedStore::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("store"),
    ));
    let mut store = WatchlistStore::new(shared);
    let id = store.create_list("Majors", Some(item("BTCUSDT"))).unwrap();
    store.add_section(id, "Stables").unwrap();
    let list = store.lists().iter().find(|l| l.id == id).unwrap().clone();
    let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let changes = ListChanges {
        remove: vec![
            btc.clone(),
            InstrumentId::new(DataSource::Binance, "SOLUSDT"),
        ],
        delete_sections: vec!["stables".into()],
        ..ListChanges::default()
    };
    let edit = preview_edit(&list, &changes).unwrap();
    assert_eq!(edit.removed, [btc]);
    assert_eq!(edit.headers_deleted.len(), 1);
    assert_eq!(store.lists().iter().find(|l| l.id == id), Some(&list));
}
