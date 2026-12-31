//! How fast data gets in and out of the series file.
//!
//! `cargo run --release -p degenview-data-sqlite --example bench -- <import|ticks|push|clear>`
//! (run one part at a time under `/usr/bin/time -l` for its peak memory)

use degenview_data::detect::detect;
use degenview_data::ingest::Ingest;
use degenview_data::push::{Context, Permissions, Request, handle};
use degenview_data_core::{
    CandleCache, CandleQuery, DataKind, Observation, ObservationStore, StoreError, SymbolCode,
    SymbolDefinition, Values, candles, latest_value,
};
use degenview_data_sqlite::SqliteStore;
use degenview_market_core::Timeframe;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Instant;

const START_MS: i64 = 1_700_000_000_000;
const NOW_MS: i64 = 1_800_000_000_000;

type Failure = Box<dyn std::error::Error>;

fn store(name: &str) -> Result<(SqliteStore, std::path::PathBuf), Failure> {
    let path = std::env::temp_dir().join(format!("degenview-bench-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    Ok((SqliteStore::open(&path)?, path))
}

fn size_mb(path: &std::path::Path) -> f64 {
    ["", "-wal"]
        .iter()
        .filter_map(|end| std::fs::metadata(format!("{}{end}", path.display())).ok())
        .map(|file| file.len() as f64 / 1e6)
        .sum()
}

fn remove(path: &std::path::Path) {
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{end}", path.display()));
    }
}

fn series(code: &str, kind: DataKind) -> Result<SymbolDefinition, Failure> {
    Ok(SymbolDefinition::new(
        SymbolCode::parse(code)?,
        "bench",
        kind,
    ))
}

/// A million rows of CSV, read the way a file source reads them.
fn import(kind: DataKind) -> Result<(), Failure> {
    const ROWS: i64 = 1_000_000;
    let candle = kind == DataKind::Candles;
    let mut csv = String::from(if candle {
        "time,open,high,low,close,volume\n"
    } else {
        "time,price\n"
    });
    for row in 0..ROWS {
        let price = 100.0 + (row % 997) as f64 / 10.0;
        if candle {
            let time = START_MS + row * 60_000;
            writeln!(
                csv,
                "{time},{price},{},{},{price},{}",
                price + 1.0,
                price - 1.0,
                row % 5_000
            )?;
        } else {
            writeln!(csv, "{},{price}", START_MS + row * 100)?;
        }
    }
    let found = detect(&csv.as_bytes()[..64 * 1024], false)?;
    let mapping = found.mapping.ok_or("not detected")?;
    let mut definition = series("IMPORT", kind)?;
    if candle {
        definition.resolution = Some(Timeframe::MINUTE_1);
        definition.has_volume = true;
    }
    let (store, path) = store("import")?;
    let started = Instant::now();
    let mut ingest = Ingest::new(
        &found.format,
        &mapping,
        &BTreeMap::new(),
        std::slice::from_ref(&definition),
    )?;
    let mut sink = |code: &SymbolCode, batch: &[Observation]| -> Result<(), StoreError> {
        store.write(code, batch).map(drop)
    };
    for chunk in csv.as_bytes().chunks(64 * 1024) {
        ingest.push(chunk, NOW_MS, &mut sink)??;
    }
    ingest.finish(NOW_MS, &mut sink)??;
    let took = started.elapsed().as_secs_f64();
    println!(
        "import {ROWS} {} rows ({:.0} MB CSV): {took:.1} s, {:.0} rows/s, file {:.0} MB",
        if candle { "candle" } else { "price" },
        csv.len() as f64 / 1e6,
        ROWS as f64 / took,
        size_mb(&path),
    );
    remove(&path);
    Ok(())
}

fn query(
    store: &SqliteStore,
    definition: &SymbolDefinition,
    timeframe: Timeframe,
) -> Result<(), Failure> {
    let started = Instant::now();
    let bars = candles(
        store,
        CandleQuery {
            definition,
            field: None,
            timeframe,
            until_ms: None,
            from_ms: None,
            count: 500,
        },
    )?;
    println!(
        "  newest 500 {} bars: {} bars in {:.1} ms",
        timeframe.label(),
        bars.len(),
        started.elapsed().as_secs_f64() * 1e3
    );
    Ok(())
}

/// What a chart already showing the series pays when one more value arrives.
fn live(
    store: &SqliteStore,
    definition: &SymbolDefinition,
    timeframe: Timeframe,
    from_ms: i64,
) -> Result<(), Failure> {
    let cache = CandleCache::new();
    let wanted = CandleQuery {
        definition,
        field: None,
        timeframe,
        until_ms: None,
        from_ms: None,
        count: 500,
    };
    cache.candles(store, wanted)?;
    let mut spent = 0.0;
    for step in 0..100 {
        let time = from_ms + step * 100;
        store.write(
            &definition.code,
            &[Observation::at(time, Values::Tick { price: 101.5 })],
        )?;
        let started = Instant::now();
        cache.candles(store, wanted)?;
        spent += started.elapsed().as_secs_f64();
    }
    println!(
        "  {} chart, one more tick: {:.2} ms",
        timeframe.label(),
        spent * 10.0
    );
    Ok(())
}

/// Writes `count` ticks a tenth of a second apart.
fn write_ticks(store: &SqliteStore, code: &SymbolCode, count: i64) -> Result<(), Failure> {
    const BATCH: i64 = 10_000;
    for first in (0..count).step_by(BATCH as usize) {
        let batch: Vec<Observation> = (first..first + BATCH)
            .map(|index| {
                let time = START_MS + index * 100;
                Observation {
                    event_ms: time,
                    available_ms: time,
                    ingested_ms: NOW_MS,
                    key: String::new(),
                    values: Values::Tick {
                        price: 100.0 + (index % 997) as f64 / 10.0,
                    },
                }
            })
            .collect();
        store.write(code, &batch)?;
    }
    Ok(())
}

/// What a window waits for when a long series is cleared, and a writer while it is swept.
fn clear() -> Result<(), Failure> {
    const TICKS: i64 = 1_300_000;
    let definition = series("CLEAR", DataKind::Ticks)?;
    let (store, path) = store("clear")?;
    write_ticks(&store, &definition.code, TICKS)?;
    let started = Instant::now();
    store.clear(&definition.code)?;
    println!(
        "clear {TICKS} ticks: {:.2} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    let (mut all, mut longest) = (0.0_f64, 0.0_f64);
    loop {
        let started = Instant::now();
        let more = store.sweep()?;
        let took = started.elapsed().as_secs_f64();
        all += took;
        longest = longest.max(took);
        if !more {
            break;
        }
    }
    println!(
        "  swept in {all:.1} s, the longest part {:.1} ms",
        longest * 1e3
    );
    remove(&path);
    Ok(())
}

/// Ten million ticks a tenth of a second apart, then what a chart asks of them.
fn ticks() -> Result<(), Failure> {
    const TICKS: i64 = 10_000_000;
    let definition = series("TICKS", DataKind::Ticks)?;
    let (store, path) = store("ticks")?;
    let started = Instant::now();
    write_ticks(&store, &definition.code, TICKS)?;
    let took = started.elapsed().as_secs_f64();
    println!(
        "write {TICKS} ticks: {took:.1} s, {:.0} rows/s, file {:.0} MB",
        TICKS as f64 / took,
        size_mb(&path)
    );
    for timeframe in [Timeframe::MINUTE_1, Timeframe::HOUR_1, Timeframe::DAY_1] {
        query(&store, &definition, timeframe)?;
    }
    for (turn, timeframe) in [Timeframe::MINUTE_1, Timeframe::HOUR_1, Timeframe::DAY_1]
        .into_iter()
        .enumerate()
    {
        let after = START_MS + (TICKS + turn as i64 * 100) * 100;
        live(&store, &definition, timeframe, after)?;
    }
    let started = Instant::now();
    for _ in 0..100 {
        latest_value(&store, &definition, None, None)?;
        store.coverage(&definition.code)?;
        store.revision(&definition.code)?;
    }
    println!(
        "  latest value, coverage and revision: {:.2} ms",
        started.elapsed().as_secs_f64() * 10.0
    );
    remove(&path);
    Ok(())
}

/// The push API's own work for a request, without the HTTP around it.
fn push() -> Result<(), Failure> {
    let definition = series("PUSH", DataKind::Ticks)?;
    let all = std::slice::from_ref(&definition);
    let (store, path) = store("push")?;
    for (batch, requests) in [(1_i64, 5_000_i64), (500, 200)] {
        let bodies: Vec<String> = (0..requests)
            .map(|request| {
                let observations: Vec<String> = (0..batch)
                    .map(|index| {
                        let time = START_MS + batch * 1_000_000 + request * batch + index;
                        format!("{{\"time\":{time},\"price\":101.5}}")
                    })
                    .collect();
                format!(
                    "{{\"symbol\":\"PUSH\",\"observations\":[{}]}}",
                    observations.join(",")
                )
            })
            .collect();
        let context = Context {
            source: "bench",
            permissions: Permissions::default(),
            series: all,
            store: &store,
            now_ms: NOW_MS,
        };
        let started = Instant::now();
        for body in &bodies {
            handle(
                Request {
                    method: "POST",
                    path: "/v1/observations",
                    query: "",
                    body: body.as_bytes(),
                },
                &context,
            )
            .map_err(|error| error.message)?;
        }
        let took = started.elapsed().as_secs_f64();
        println!(
            "push {requests} requests of {batch}: {:.0} requests/s, {:.0} observations/s",
            requests as f64 / took,
            (requests * batch) as f64 / took
        );
    }
    remove(&path);
    Ok(())
}

fn main() -> Result<(), Failure> {
    match std::env::args().nth(1).as_deref() {
        Some("import") => {
            import(DataKind::Candles)?;
            import(DataKind::Ticks)
        }
        Some("ticks") => ticks(),
        Some("push") => push(),
        Some("clear") => clear(),
        _ => Err("name a part: import, ticks, push or clear".into()),
    }
}
