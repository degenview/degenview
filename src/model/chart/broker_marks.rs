//! What a chart shows of the marks an IBKR statement puts on it.
//!
//! These are view state, not statement data: the workspace hands every market chart the cost
//! basis, fills and sold options of its holding each frame whether or not they are drawn, so
//! hiding a mark leaves it ready to be shown again without another statement read. A chart starts
//! with all of them shown, and a layout keeps what the user chose.

use serde::{Deserialize, Serialize};

/// The three kinds of mark a statement adds to a market chart.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BrokerMark {
    /// The dashed level at what a share of the market cost the account.
    CostBasis,
    /// The arrows at the prices the account bought and sold shares of it.
    Trades,
    /// The bands of the options the account sold against it.
    SoldOptions,
}

/// Which of a statement's marks a chart draws, one switch per kind.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct BrokerMarks {
    pub cost_basis: bool,
    pub trades: bool,
    pub sold_options: bool,
}

impl Default for BrokerMarks {
    fn default() -> Self {
        Self {
            cost_basis: true,
            trades: true,
            sold_options: true,
        }
    }
}

impl BrokerMarks {
    /// Whether `mark` is drawn.
    pub fn shown(self, mark: BrokerMark) -> bool {
        match mark {
            BrokerMark::CostBasis => self.cost_basis,
            BrokerMark::Trades => self.trades,
            BrokerMark::SoldOptions => self.sold_options,
        }
    }

    /// Shows or hides `mark`.
    pub fn set(&mut self, mark: BrokerMark, shown: bool) {
        match mark {
            BrokerMark::CostBasis => self.cost_basis = shown,
            BrokerMark::Trades => self.trades = shown,
            BrokerMark::SoldOptions => self.sold_options = shown,
        }
    }

    /// Hides `mark` when it shows, and shows it when it is hidden.
    pub fn toggle(&mut self, mark: BrokerMark) {
        self.set(mark, !self.shown(mark));
    }

    /// Whether every mark is drawn. A chart row that has not changed the defaults leaves the
    /// field out, so a layout an older build writes is unchanged and reads back the same.
    pub fn all_shown(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chart_starts_with_every_mark_shown() {
        let marks = BrokerMarks::default();
        assert!(marks.all_shown());
        for mark in [
            BrokerMark::CostBasis,
            BrokerMark::Trades,
            BrokerMark::SoldOptions,
        ] {
            assert!(marks.shown(mark), "{mark:?}");
        }
    }

    #[test]
    fn each_mark_hides_and_shows_on_its_own() {
        let mut marks = BrokerMarks::default();
        marks.toggle(BrokerMark::Trades);
        assert!(!marks.shown(BrokerMark::Trades));
        assert!(marks.shown(BrokerMark::CostBasis));
        assert!(marks.shown(BrokerMark::SoldOptions));
        assert!(!marks.all_shown());
        marks.set(BrokerMark::Trades, true);
        assert!(marks.all_shown());
    }

    #[test]
    fn an_old_row_reads_as_every_mark_shown() {
        let marks: BrokerMarks = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(marks.all_shown());
        let row = serde_json::to_value(BrokerMarks::default()).unwrap();
        assert_eq!(
            row,
            serde_json::json!({
                "cost_basis": true,
                "trades": true,
                "sold_options": true,
            })
        );
        let hidden = BrokerMarks {
            sold_options: false,
            ..BrokerMarks::default()
        };
        let back: BrokerMarks =
            serde_json::from_value(serde_json::to_value(hidden).unwrap()).unwrap();
        assert_eq!(back, hidden);
    }
}
