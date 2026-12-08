//! A user's data to candles with the public API alone: no app, no window, no files. What a web or
//! phone app does with the bytes it is handed.
//!
//! ```text
//! cargo run -p degenview-data --example headless
//! ```

use degenview_data::detect::detect;
use degenview_data::ingest::Ingest;
use degenview_data_core::{
    CandleQuery, MemoryStore, Observation, ObservationStore, StoreError, SymbolCode,
    SymbolDefinition, candles,
};
use degenview_market_core::Timeframe;
use std::collections::BTreeMap;
use std::error::Error;

const SAMPLE: &str = "time,price,qty\n\
    2024-03-05T14:30:00Z,10.0,2\n\
    2024-03-05T14:30:30Z,10.5,1\n\
    2024-03-05T14:31:10Z,10.2,4\n";

fn main() -> Result<(), Box<dyn Error>> {
    let found = detect(SAMPLE.as_bytes(), true)?;
    let mapping = found.mapping.ok_or("no columns recognised")?;
    let code = SymbolCode::parse("DEMO")?;
    let mut series = SymbolDefinition::new(code.clone(), "demo", mapping.values.kind());
    series.has_volume = true;

    let store = MemoryStore::new();
    let mut ingest = Ingest::new(
        &found.format,
        &mapping,
        &BTreeMap::new(),
        std::slice::from_ref(&series),
    )?;
    let mut sink = |code: &SymbolCode, batch: &[Observation]| store.write(code, batch).map(drop);
    // The host says what time it is: here, a fixed one.
    let now_ms = 1_709_700_000_000;
    ingest.push::<StoreError>(SAMPLE.as_bytes(), now_ms, &mut sink)??;
    ingest.finish::<StoreError>(now_ms, &mut sink)??;

    let bars = candles(
        &store,
        CandleQuery {
            definition: &series,
            field: None,
            timeframe: Timeframe::MINUTE_1,
            until_ms: None,
            from_ms: None,
            count: 100,
        },
    )?;
    for bar in bars {
        println!(
            "{} open {} high {} low {} close {} volume {}",
            bar.open_time, bar.open, bar.high, bar.low, bar.close, bar.volume
        );
    }
    Ok(())
}
