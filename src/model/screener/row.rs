//! What one market's run left in the table: the last two bars' value of each plot and the last
//! two bars' prices, so a filter that needs the previous bar (a cross) is answered from the row
//! alone, and a screen can be filtered again without scanning.

use std::collections::BTreeMap;

/// A plot's value on the last two bars.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cell {
    pub last: Option<f64>,
    pub previous: Option<f64>,
    /// The plot's colour on the last bar, `0xRRGGBBAA`.
    pub colour: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

/// Why a market has no values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RowError {
    /// The provider had no candles for it.
    NoCandles,
    /// The provider refused or failed; its words.
    Candles(String),
    /// The script stopped on it; the error's words.
    Script(String),
    /// The run ended before the last bar without saying why.
    Incomplete,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum RowState {
    /// Not scanned yet.
    #[default]
    Waiting,
    Ready,
    Failed(RowError),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// The market's `InstrumentId::key()`.
    pub key: String,
    /// What the watchlist calls it (its ticker).
    pub label: String,
    pub state: RowState,
    /// By the plot's call site.
    pub cells: BTreeMap<usize, Cell>,
    /// Whether each `alertcondition()` fired on the last bar, by call site.
    pub alerts: BTreeMap<usize, bool>,
    pub last_bar: Option<Bar>,
    pub previous_bar: Option<Bar>,
}

impl Row {
    pub fn waiting(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            ..Self::default()
        }
    }

    pub fn failed(key: impl Into<String>, label: impl Into<String>, error: RowError) -> Self {
        Self {
            state: RowState::Failed(error),
            ..Self::waiting(key, label)
        }
    }

    pub fn is_ready(&self) -> bool {
        self.state == RowState::Ready
    }

    pub fn cell(&self, site: usize) -> Option<&Cell> {
        self.cells.get(&site)
    }
}
