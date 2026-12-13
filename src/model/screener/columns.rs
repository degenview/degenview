//! The columns and alert filters a script offers, read from its source before anything runs, so
//! the table has its columns while no scan has yet (as on TradingView).

use crate::i18n::tr;
use crate::pine::compiler::output_sites::{OutputKind, OutputSite};
use crate::pine::outputs::DISPLAY_SCREENER;
use std::collections::BTreeMap;

/// How many plots are columns when a script loads; the rest can be added.
pub const MAX_COLUMNS: usize = 10;
/// How many `alertcondition()`s are filters when a script loads.
pub const MAX_ALERT_FILTERS: usize = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColumnKind {
    /// `plot()`.
    Series,
    /// `plotshape()` / `plotchar()`: shown as a mark, a condition's 1 or 0 to a filter.
    Marker,
    /// `plotarrow()`.
    Arrow,
}

/// One plot of the script.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Column {
    /// The call's site number: what its output is keyed by.
    pub site: usize,
    pub kind: ColumnKind,
    /// The script's `title`. An untitled plot is named by its [`ordinal`](Self::ordinal).
    pub title: Option<String>,
    /// Its place among the script's plots, from 1.
    pub ordinal: usize,
    /// Whether the script lets the plot into the Screener (`display`).
    pub allowed: bool,
}

impl Column {
    /// What the table calls it: the script's title, else "Plot 3".
    pub fn name(&self) -> String {
        match &self.title {
            Some(title) if !title.trim().is_empty() => title.clone(),
            _ => tr!("Plot {number}", number = self.ordinal),
        }
    }
}

impl AlertColumn {
    /// What a filter pill calls it: the condition's title, else "Alert 2".
    pub fn name(&self) -> String {
        match &self.title {
            Some(title) if !title.trim().is_empty() => title.clone(),
            _ => tr!("Alert {number}", number = self.ordinal),
        }
    }
}

/// An `alertcondition()`, which a filter can ask to be on.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AlertColumn {
    pub site: usize,
    pub title: Option<String>,
    pub ordinal: usize,
}

/// What a script offers.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Columns {
    pub plots: Vec<Column>,
    pub alerts: Vec<AlertColumn>,
}

impl Columns {
    pub fn of(sites: &[OutputSite]) -> Self {
        let mut columns = Self::default();
        for site in sites {
            let kind = match site.kind {
                OutputKind::Plot => ColumnKind::Series,
                OutputKind::Marker => ColumnKind::Marker,
                OutputKind::Arrow => ColumnKind::Arrow,
                OutputKind::Condition => {
                    columns.alerts.push(AlertColumn {
                        site: site.site,
                        title: site.title.clone(),
                        ordinal: columns.alerts.len() + 1,
                    });
                    continue;
                }
            };
            columns.plots.push(Column {
                site: site.site,
                kind,
                title: site.title.clone(),
                ordinal: columns.plots.len() + 1,
                allowed: site.display_mask() & DISPLAY_SCREENER != 0,
            });
        }
        columns
    }

    /// Whether the script shows anything a screen can use.
    pub fn is_empty(&self) -> bool {
        self.plots.is_empty() && self.alerts.is_empty()
    }

    pub fn plot(&self, site: usize) -> Option<&Column> {
        self.plots.iter().find(|column| column.site == site)
    }

    pub fn alert(&self, site: usize) -> Option<&AlertColumn> {
        self.alerts.iter().find(|alert| alert.site == site)
    }

    /// The plots in the table: the first [`MAX_COLUMNS`] the script lets in, as the user changed
    /// them (`chosen`: a plot's site to whether it is shown).
    pub fn shown<'a>(&'a self, chosen: &BTreeMap<usize, bool>) -> Vec<&'a Column> {
        let mut by_default = 0;
        self.plots
            .iter()
            .filter(|column| {
                let default = column.allowed && {
                    by_default += 1;
                    by_default <= MAX_COLUMNS
                };
                chosen.get(&column.site).copied().unwrap_or(default)
            })
            .collect()
    }

    /// The alert conditions that start as filters.
    pub fn starting_alerts(&self) -> impl Iterator<Item = &AlertColumn> {
        self.alerts.iter().take(MAX_ALERT_FILTERS)
    }
}
