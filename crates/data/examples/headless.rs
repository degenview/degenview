//! The crates without the app: a CSV goes in, candles come out.
//!
//! `cargo run -p degenview-data --example headless`

use degenview_data::detect::detect;
use degenview_data::ingest::Ingest;
use degenview_data_core::{
    CandleQuery, DataKind, MemoryStore, Observation, ObservationStore, StoreError, SymbolCode,
    SymbolDefinition, candles,
};
use degenview_market_core::Timeframe;
use std::collections::BTreeMap;

const CSV: &str = "\
date,open,high,low,close,volume
2026-01-05,100,104,99,103,1200
2026-01-06,103,108,102,107,1500
2026-01-07,107,109,101,102,2100
";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let found = detect(CSV.as_bytes(), true)?;
    let mapping = found.mapping.ok_or("no times or numbers found")?;

    let code = SymbolCode::parse("SHOP_SALES")?;
    let mut series = SymbolDefinition::new(code.clone(), "example", DataKind::Candles);
    series.resolution = found.resolution;
    series.has_volume = true;

    let store = MemoryStore::default();
    let mut ingest = Ingest::new(
        &found.format,
        &mapping,
        &BTreeMap::new(),
        std::slice::from_ref(&series),
    )?;
    let mut sink = |code: &SymbolCode, batch: &[Observation]| -> Result<(), StoreError> {
        store.write(code, batch).map(drop)
    };
    // The host reads the bytes and tells the time.
    let now_ms = 1_800_000_000_000;
    ingest.push(CSV.as_bytes(), now_ms, &mut sink)??;
    ingest.finish(now_ms, &mut sink)??;
    println!("rows accepted: {}", ingest.report().accepted);

    for bar in candles(
        &store,
        CandleQuery {
            definition: &series,
            field: None,
            timeframe: Timeframe::DAY_1,
            until_ms: None,
            from_ms: None,
            count: 10,
        },
    )? {
        println!(
            "CUSTOM:{code} open_time={} o={} h={} l={} c={} v={}",
            bar.open_time, bar.open, bar.high, bar.low, bar.close, bar.volume
        );
    }
    Ok(())
}
