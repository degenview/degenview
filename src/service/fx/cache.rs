//! The rates kept on disk between runs, so a restart (or a network outage) still has a rate.

use super::bitcoin::DailyClose;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

pub(super) const CURRENT_FILE: &str = "alert_fx_rates.json";
pub(super) const HISTORICAL_FILE: &str = "portfolio_fx_history.json";
pub(super) const BITCOIN_FILE: &str = "bitcoin_power_law_history.json";

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct CurrentCache {
    pub(super) fetched_at: i64,
    pub(super) rates: HashMap<String, f64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct HistoricalCache {
    #[serde(default)]
    pub(super) rates_by_day: BTreeMap<String, HashMap<String, f64>>,
    /// The start of the latest day a range fetch asked for. A day after it was never asked for,
    /// so a stored earlier day does not stand in for it.
    #[serde(default)]
    pub(super) asked_through_ms: Option<i64>,
    /// When that fetch was made: a day it asked for that had not yet been published then is
    /// asked for again once this is an hour old.
    #[serde(default)]
    pub(super) asked_at_ms: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct BitcoinCache {
    pub(super) fetched_at: i64,
    pub(super) closes: Vec<DailyClose>,
}

pub(super) fn load<T: for<'de> Deserialize<'de>>(
    directory: &Option<PathBuf>,
    name: &str,
) -> Option<T> {
    let text = std::fs::read_to_string(directory.as_ref()?.join(name)).ok()?;
    serde_json::from_str(&text).ok()
}

pub(super) fn save<T: Serialize>(directory: &Option<PathBuf>, name: &str, value: &T) {
    let Some(directory) = directory else {
        return;
    };
    let _ = std::fs::create_dir_all(directory);
    if let Ok(text) = serde_json::to_string(value) {
        let path = directory.join(name);
        let temporary = directory.join(format!("{name}.tmp"));
        if std::fs::write(&temporary, text).is_ok() {
            let _ = std::fs::rename(&temporary, path);
        }
    }
}
