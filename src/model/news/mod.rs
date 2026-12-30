//! What the news panel and a chart's news marker show: which feeds can be asked about a market
//! ([`subject`]), and how their stories become one list ([`feed`]).

pub mod feed;
pub mod subject;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub use subject::{Subject, subject};

/// Whose news the panel lists.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The focused chart's market.
    #[default]
    Symbol,
    /// The markets of the watchlist on show.
    Watchlist,
    /// Everything the feeds publish.
    All,
}

/// How the panel was left.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NewsFilters {
    pub scope: Scope,
    /// Publishers whose stories are left out, by the name shown beside them.
    pub hidden: BTreeSet<String>,
}

/// The stories to ask the feeds for.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Query {
    /// About these markets.
    About(Vec<Subject>),
    Everything,
}

impl Query {
    /// A query about `subjects`, each once, at most [`Self::MARKETS`] of them; `None` for none.
    pub fn about(subjects: impl IntoIterator<Item = Subject>) -> Option<Self> {
        let mut held: Vec<Subject> = Vec::new();
        for subject in subjects {
            if held.len() == Self::MARKETS {
                break;
            }
            if !held.contains(&subject) {
                held.push(subject);
            }
        }
        (!held.is_empty()).then_some(Self::About(held))
    }

    /// The most markets one list is made of: Yahoo is asked once for each.
    pub const MARKETS: usize = 40;

    pub fn subjects(&self) -> &[Subject] {
        match self {
            Self::About(subjects) => subjects,
            Self::Everything => &[],
        }
    }
}
