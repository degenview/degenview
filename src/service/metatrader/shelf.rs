//! Charts' candles kept on this computer, for a chart to show before the terminal answers. Kept
//! only where the user asks for it, per broker's server, and never read by alerts or scripts.

use crate::service::cache::disk::{DiskCache, Kind, digest_name};
use degenview_data::metatrader::ServerClock;
use degenview_market_core::Kline;
use serde::{Deserialize, Serialize};

/// Open time, close time, open, high, low, close, volume.
type Row = (i64, i64, f64, f64, f64, f64, f64);

#[derive(Deserialize, Serialize)]
struct Shelved {
    /// The broker clock the times were moved to UTC with: another one makes them wrong.
    clock: ServerClock,
    rows: Vec<Row>,
}

pub(super) fn read(disk: &DiskCache, series: &str, clock: ServerClock) -> Option<Vec<Kline>> {
    let stored = disk.read(Kind::Candles, &digest_name(series))?;
    let shelved: Shelved = serde_json::from_slice(&stored.bytes).ok()?;
    if shelved.clock != clock || shelved.rows.is_empty() {
        return None;
    }
    Some(
        shelved
            .rows
            .into_iter()
            .map(
                |(open_time, close_time, open, high, low, close, volume)| Kline {
                    open_time,
                    close_time,
                    open,
                    high,
                    low,
                    close,
                    volume,
                },
            )
            .collect(),
    )
}

pub(super) fn write(disk: &DiskCache, series: &str, clock: ServerClock, candles: &[Kline]) {
    let generation = disk.generation();
    let shelved = Shelved {
        clock,
        rows: candles
            .iter()
            .map(|bar| {
                (
                    bar.open_time,
                    bar.close_time,
                    bar.open,
                    bar.high,
                    bar.low,
                    bar.close,
                    bar.volume,
                )
            })
            .collect(),
    };
    if let Ok(bytes) = serde_json::to_vec(&shelved) {
        disk.write(Kind::Candles, &digest_name(series), &bytes, generation);
    }
}
