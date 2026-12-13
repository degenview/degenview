//! What a screen is: the choices that are kept between runs.

use super::filter::Filter;
use crate::model::pine::instance::StoredInput;
use crate::model::watchlist::EntryId;
use degenview_market_core::Timeframe;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many bars of the timeframe a script is run over (TradingView's, for the same reason: a
/// screen must stay cheap for hundreds of markets).
pub const SCAN_BARS: u32 = 500;

/// The timeframes a screen runs on.
pub const TIMEFRAMES: [Timeframe; 10] = [
    Timeframe::MINUTE_1,
    Timeframe::MINUTE_5,
    Timeframe::MINUTE_15,
    Timeframe::MINUTE_30,
    Timeframe::HOUR_1,
    Timeframe::HOUR_2,
    Timeframe::HOUR_4,
    Timeframe::DAY_1,
    Timeframe::WEEK_1,
    Timeframe::MONTH_1,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    Symbol,
    /// A plot, by its call site.
    Plot(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Sort {
    pub key: SortKey,
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScreenSpec {
    /// The watchlist that is scanned; the first one while none is chosen.
    pub watchlist: Option<EntryId>,
    /// The script: a bundled indicator's id (`builtin:…`) or a saved script's id; the default
    /// indicator while none is chosen.
    pub script: Option<String>,
    pub timeframe: Timeframe,
    /// Input values the user changed.
    pub inputs: BTreeMap<String, StoredInput>,
    pub filters: Vec<Filter>,
    /// Plots the user showed or hid, by call site.
    pub columns: BTreeMap<usize, bool>,
    pub sort: Option<Sort>,
}

impl Default for ScreenSpec {
    fn default() -> Self {
        Self {
            watchlist: None,
            script: None,
            timeframe: Timeframe::DAY_1,
            inputs: BTreeMap::new(),
            filters: Vec::new(),
            columns: BTreeMap::new(),
            sort: None,
        }
    }
}

impl ScreenSpec {
    /// Whether a scan made with `other` holds the rows this one shows: the choices a rescan, not a
    /// filter, follows (the source, the script, its inputs and the timeframe).
    pub fn same_scan(&self, other: &Self) -> bool {
        self.watchlist == other.watchlist
            && self.script == other.script
            && self.timeframe == other.timeframe
            && self.inputs == other.inputs
    }

    /// A new script starts clean: its filters, columns and inputs are of the old one.
    pub fn choose_script(&mut self, script: Option<String>) {
        if self.script != script {
            self.script = script;
            self.inputs.clear();
            self.filters.clear();
            self.columns.clear();
            self.sort = None;
        }
    }
}
