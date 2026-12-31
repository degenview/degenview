use super::*;
use degenview_data_core::{
    CandleQuery, DataKind, FieldName, MemoryStore, SymbolDefinition, Values, candles,
};
use degenview_market_core::Timeframe;
use std::hash::{BuildHasher, RandomState};
use std::path::PathBuf;

/// A database file removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        // Randomly keyed, so that tests and test runs beside each other get files of their own.
        let name = format!("degenview-data-{:x}.sqlite", RandomState::new().hash_one(0));
        Self(std::env::temp_dir().join(name))
    }

    fn open(&self) -> SqliteStore {
        SqliteStore::open(&self.0).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

fn code(text: &str) -> SymbolCode {
    SymbolCode::parse(text).unwrap()
}

fn tick(at: i64, price: f64) -> Observation {
    Observation::at(at, Values::Tick { price })
}

/// One of each kind of values, with and without the optional parts.
fn every_kind() -> Vec<Observation> {
    let field = |name| FieldName::parse(name).unwrap();
    [
        Values::Bar {
            open: 0.1,
            high: 0.3,
            low: -0.2,
            close: 0.1 + 0.2,
            volume: None,
        },
        Values::Trade {
            price: 5.0,
            size: Some(0.25),
        },
        Values::Tick { price: -37.6 },
        Values::Quote {
            bid: Some(1.0),
            ask: None,
            bid_size: None,
            ask_size: Some(2.0),
        },
        Values::Fields(vec![(field("a"), 1e-300), (field("b"), 1.0 / 3.0)]),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, values)| Observation::at(index as i64, values))
    .collect()
}

/// Everything a store answers, for one series, so two stores can be compared.
fn answers(store: &dyn ObservationStore, series: &SymbolCode) -> impl PartialEq + std::fmt::Debug {
    let ranges = [
        Range::default(),
        Range {
            from_ms: Some(2),
            until_ms: Some(4),
            newest: None,
        },
        Range {
            newest: Some(2),
            ..Range::default()
        },
        Range {
            from_ms: Some(i64::MIN),
            until_ms: Some(i64::MAX),
            newest: Some(100),
        },
        Range {
            until_ms: Some(i64::MIN),
            ..Range::default()
        },
    ];
    (
        ranges.map(|range| store.read(series, range).unwrap()),
        store.coverage(series).unwrap(),
        store.revision(series).unwrap(),
        store.changed_since(series, 0).unwrap(),
        store.changed_since(series, 1).unwrap(),
    )
}

#[test]
fn answers_what_the_in_memory_store_answers() {
    let scratch = Scratch::new();
    let (file, memory) = (scratch.open(), MemoryStore::new());
    let series = code("S");
    let stores: [&dyn ObservationStore; 2] = [&file, &memory];
    let same = |step: &str| {
        assert_eq!(
            format!("{:?}", answers(&file, &series)),
            format!("{:?}", answers(&memory, &series)),
            "after {step}"
        );
    };
    same("nothing");
    let all = every_kind();
    let outcomes = stores.map(|store| store.write(&series, &all).unwrap());
    assert_eq!(outcomes[0], outcomes[1]);
    assert_eq!(outcomes[0].inserted, 5);
    same("the first write");
    let again = stores.map(|store| store.write(&series, &all).unwrap());
    assert_eq!(again[0], again[1]);
    assert_eq!((again[0].unchanged, again[0].revision), (5, 1));
    same("writing it again");
    let correction = [tick(2, 9.0), tick(40, 1.0)];
    let corrected = stores.map(|store| store.write(&series, &correction).unwrap());
    assert_eq!(corrected[0], corrected[1]);
    assert_eq!((corrected[0].replaced, corrected[0].inserted), (1, 1));
    same("a correction");
    let swapped = [tick(2, 7.0), tick(3, 8.0)];
    let replaced = stores.map(|store| store.replace(&series, 2, 41, &swapped).unwrap());
    assert_eq!(replaced[0], replaced[1]);
    assert_eq!(replaced[0].inserted, 2);
    same("a replacement");
    // Removing alone is a change too.
    let emptied = stores.map(|store| store.replace(&series, 3, 4, &[]).unwrap());
    assert_eq!(emptied[0], emptied[1]);
    assert_eq!(emptied[0].revision, replaced[0].revision + 1);
    same("a replacement by nothing");
    let removed = stores.map(|store| store.delete(&series, 0, 2).unwrap());
    assert_eq!(removed, [2, 2]);
    same("a deletion");
    for store in stores {
        store.clear(&series).unwrap();
    }
    same("clearing");
    assert_eq!(file.coverage(&series).unwrap(), None);
}

#[test]
fn data_outlives_the_store_and_series_stay_apart() {
    let scratch = Scratch::new();
    {
        let store = scratch.open();
        store.write(&code("A"), &[tick(1, 1.0)]).unwrap();
        store.write(&code("B"), &[tick(2, 2.0)]).unwrap();
    }
    let store = scratch.open();
    assert_eq!(
        store.read(&code("A"), Range::default()).unwrap(),
        [tick(1, 1.0)]
    );
    assert_eq!(store.revision(&code("B")).unwrap(), 1);
}

#[test]
fn another_connections_write_is_noticed() {
    let scratch = Scratch::new();
    let (writer, reader) = (scratch.open(), scratch.open());
    let before = reader.data_version().unwrap();
    writer.write(&code("A"), &[tick(1, 1.0)]).unwrap();
    assert_ne!(reader.data_version().unwrap(), before);
    assert_eq!(reader.revision(&code("A")).unwrap(), 1);
}

#[test]
fn a_reader_too_far_behind_is_told_to_reload() {
    let scratch = Scratch::new();
    let store = scratch.open();
    for at in 0..i64::try_from(CHANGES_KEPT).unwrap() + 10 {
        store.write(&code("A"), &[tick(at, 1.0)]).unwrap();
    }
    let latest = store.revision(&code("A")).unwrap();
    let stale = store.changed_since(&code("A"), 1).unwrap().unwrap();
    assert_eq!(stale.from_ms, i64::MIN);
    let close = store
        .changed_since(&code("A"), latest - 2)
        .unwrap()
        .unwrap();
    assert_eq!(close.from_ms, i64::try_from(latest).unwrap() - 2);
}

#[test]
fn a_file_of_a_newer_layout_is_refused_and_left_alone() {
    let scratch = Scratch::new();
    drop(scratch.open());
    let connection = Connection::open(&scratch.0).unwrap();
    connection
        .pragma_update(None, "user_version", schema::VERSION + 1)
        .unwrap();
    drop(connection);
    let error = SqliteStore::open(&scratch.0).err().expect("refused");
    assert!(error.0.contains("layout"), "{error}");
}

#[test]
fn candles_are_read_from_the_file() {
    let scratch = Scratch::new();
    let store = scratch.open();
    let definition = SymbolDefinition::new(code("T"), "test", DataKind::Ticks);
    let ticks: Vec<_> = (0..20_000).map(|at| tick(at * 1_000, at as f64)).collect();
    store.write(&definition.code, &ticks).unwrap();
    let bars = candles(
        &store,
        CandleQuery {
            definition: &definition,
            field: None,
            timeframe: Timeframe::HOUR_1,
            until_ms: None,
            from_ms: None,
            count: 3,
        },
    )
    .unwrap();
    let opens: Vec<_> = bars.iter().map(|bar| bar.open).collect();
    assert_eq!(opens, [10_800.0, 14_400.0, 18_000.0]);
    assert_eq!(bars[0].close, 14_399.0);
}

#[test]
fn a_checkpoint_survives_reopening_and_goes_with_the_series() {
    let file = Scratch::new();
    let code = code("MARKED");
    {
        let store = file.open();
        assert_eq!(store.checkpoint(&code).unwrap(), None);
        store.set_checkpoint(&code, 5).unwrap();
        store.set_checkpoint(&code, 9).unwrap();
        assert_eq!(store.coverage(&code).unwrap(), None);
    }
    let store = file.open();
    assert_eq!(store.checkpoint(&code).unwrap(), Some(9));
    store.clear(&code).unwrap();
    assert_eq!(store.checkpoint(&code).unwrap(), None);
}

/// How many rows the file holds: of series, observations and changes.
fn rows(scratch: &Scratch) -> [i64; 3] {
    let connection = Connection::open(&scratch.0).unwrap();
    ["series", "observation", "change"].map(|table| {
        connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    })
}

#[test]
fn a_cleared_series_is_empty_at_once_and_swept_later() {
    let scratch = Scratch::new();
    let store = scratch.open();
    let many: Vec<_> = (0..SWEPT as i64 * 2 + 10).map(|at| tick(at, 1.0)).collect();
    store.write(&code("GONE"), &many).unwrap();
    store.write(&code("KEPT"), &many[..3]).unwrap();
    store.clear(&code("GONE")).unwrap();

    // Nothing has been removed yet, and nobody can tell.
    assert_eq!(rows(&scratch)[1], many.len() as i64 + 3);
    let nothing: [Observation; 0] = [];
    let read = |name| store.read(&code(name), Range::default()).unwrap();
    assert_eq!(read("GONE"), nothing);
    assert_eq!(store.coverage(&code("GONE")).unwrap(), None);
    assert_eq!(store.revision(&code("GONE")).unwrap(), 2);

    // Written again before the sweep, by an app that was started again meanwhile.
    drop(store);
    let store = scratch.open();
    store.write(&code("GONE"), &many[..2]).unwrap();
    assert_eq!(store.revision(&code("GONE")).unwrap(), 3);

    let mut sweeps = 0;
    while store.sweep().unwrap() {
        sweeps += 1;
    }
    assert_eq!(sweeps, 3, "a part at a time");
    let read = |name| store.read(&code(name), Range::default()).unwrap();
    assert_eq!(read("GONE"), many[..2]);
    assert_eq!(read("KEPT"), many[..3]);
    assert_eq!(rows(&scratch), [2, 5, 3]);
    assert!(!store.sweep().unwrap());
}

#[test]
fn a_series_cleared_twice_before_a_sweep_goes_whole() {
    let scratch = Scratch::new();
    let store = scratch.open();
    for _ in 0..2 {
        store.write(&code("A"), &[tick(1, 1.0)]).unwrap();
        store.clear(&code("A")).unwrap();
    }
    // Nothing is held: there is nothing to clear, and no change to tell of.
    store.clear(&code("A")).unwrap();
    assert_eq!(store.revision(&code("A")).unwrap(), 4);
    while store.sweep().unwrap() {}
    assert_eq!(rows(&scratch), [1, 0, 1]);
    assert_eq!(store.revision(&code("A")).unwrap(), 4);
}
