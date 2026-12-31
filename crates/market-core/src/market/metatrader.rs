//! What a MetaTrader 5 terminal's markets are. Only the terminal knows them: the host publishes
//! its symbol list and its broker's clock here, and the methods of [`crate::DataSource`] read them
//! as they read the tables of indices and futures.

use crate::market::bucket::{Grid, ZoneRules};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

/// The kind of instrument, from the folders of a symbol's path in the terminal's tree. Brokers
/// name theirs differently, so several spellings fold into one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    Forex,
    Commodity,
    Crypto,
    Index,
    Stock,
    Fund,
    Future,
    Bond,
    #[default]
    Other,
}

impl Kind {
    /// The kind of a symbol filed at `path`, `Forex\Majors\EURUSD`.
    pub fn of_path(path: &str) -> Self {
        let top = path.split(['\\', '/']).next().unwrap_or_default().trim();
        match top.to_ascii_lowercase().as_str() {
            "forex" | "fx" | "currencies" => Self::Forex,
            "metals" | "metal" | "commodities" | "commodity" | "energy" | "oil" => Self::Commodity,
            "crypto" | "cryptocurrency" | "cryptocurrencies" => Self::Crypto,
            "indices" | "index" | "indexes" => Self::Index,
            "stocks" | "stock" | "shares" | "equities" | "equity" | "nasdaq" | "nyse" => {
                Self::Stock
            }
            "etf" | "etfs" => Self::Fund,
            "futures" | "future" => Self::Future,
            "bonds" | "bond" => Self::Bond,
            _ if in_an_index_folder(path) => Self::Index,
            _ => Self::Other,
        }
    }

    /// Whether its symbols name a pair of assets.
    pub fn is_pair(self) -> bool {
        matches!(self, Self::Forex | Self::Commodity | Self::Crypto)
    }

    /// Whether it rests over the weekend, as currencies and exchanges do.
    pub fn shuts_at_weekends(self) -> bool {
        self != Self::Crypto
    }

    /// What a script's `syminfo.type` reads.
    pub fn syminfo(self) -> &'static str {
        match self {
            Self::Forex => "forex",
            Self::Commodity => "commodity",
            Self::Crypto => "crypto",
            Self::Index => "index",
            Self::Stock => "stock",
            Self::Fund => "fund",
            Self::Future => "futures",
            Self::Bond => "bond",
            Self::Other => "cfd",
        }
    }
}

/// Whether a folder of `path` is named for the indices in it, as `Volatility Indices` and
/// `Derived\\Crash Boom Indices` are. The last part of a path is the symbol's own name.
fn in_an_index_folder(path: &str) -> bool {
    path.rsplit_once(['\\', '/']).is_some_and(|(folders, _)| {
        folders.split(['\\', '/']).any(|folder| {
            folder.split_whitespace().next_back().is_some_and(|word| {
                ["indices", "indexes", "index"]
                    .iter()
                    .any(|index| word.eq_ignore_ascii_case(index))
            })
        })
    })
}

/// The facts of one of the terminal's symbols.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalMarket {
    pub kind: Kind,
    /// The currency a pair's base is, `EUR` of `EURUSD.r`; empty for what is no pair.
    pub base: String,
    /// The currency its prices are in.
    pub currency: String,
    /// Decimal places of its prices.
    pub digits: u8,
    /// The smallest price step, where the terminal says one.
    pub tick_size: Option<f64>,
}

#[derive(Default)]
struct Published {
    /// By the broker's name, in its own spelling and case.
    markets: HashMap<String, Arc<TerminalMarket>>,
    /// The offsets of the broker's server clock.
    clock: Option<&'static ZoneRules>,
    /// Every clock published since the app started, for [`clock_named`].
    clocks: Vec<&'static ZoneRules>,
    /// How often the clock has changed since the app started.
    epoch: u64,
}

static PUBLISHED: RwLock<Option<Published>> = RwLock::new(None);

fn read<T>(read: impl FnOnce(&Published) -> Option<T>) -> Option<T> {
    let published = PUBLISHED.read().unwrap_or_else(PoisonError::into_inner);
    published.as_ref().and_then(read)
}

fn write(write: impl FnOnce(&mut Published)) {
    let mut published = PUBLISHED.write().unwrap_or_else(PoisonError::into_inner);
    write(published.get_or_insert_default());
}

/// Replaces what is known of the terminal's symbols: those left out are forgotten.
pub fn publish_markets(markets: impl IntoIterator<Item = (String, TerminalMarket)>) {
    let markets = markets
        .into_iter()
        .map(|(name, market)| (name, Arc::new(market)))
        .collect();
    write(|published| published.markets = markets);
}

/// Sets the broker's server clock, which its bars are cut on. Says whether it is another than
/// before, which makes every bar read on the old one wrong.
pub fn publish_clock(rules: &'static ZoneRules) -> bool {
    let mut changed = false;
    write(|published| {
        changed = published.clock.is_some_and(|held| held != rules);
        published.epoch += u64::from(changed);
        published.clock = Some(rules);
        if !published.clocks.contains(&rules) {
            published.clocks.push(rules);
        }
    });
    changed
}

/// The broker clock of this name, the one now or an earlier one: a zone no time zone database has,
/// which `syminfo.timezone` names and scripts hand back to the calendar functions.
pub fn clock_named(name: &str) -> Option<&'static ZoneRules> {
    read(|published| {
        published
            .clocks
            .iter()
            .find(|rules| rules.name == name)
            .copied()
    })
}

/// Grows with every change of the clock, for whoever holds bars to read them again.
pub fn epoch() -> u64 {
    read(|published| Some(published.epoch)).unwrap_or_default()
}

/// What is known of the symbol `name`.
pub fn find(name: &str) -> Option<Arc<TerminalMarket>> {
    read(|published| published.markets.get(name).cloned())
}

/// Where the terminal's bars are cut: on the broker's clock, UTC until one is known.
pub fn grid() -> Grid {
    read(|published| published.clock).map_or(Grid::Utc, Grid::Zoned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folders_of_the_path_name_the_kind() {
        for (path, kind) in [
            ("Forex\\Majors\\EURUSD", Kind::Forex),
            ("Stocks/NASDAQ/US", Kind::Stock),
            ("Metals", Kind::Commodity),
            ("Energy", Kind::Commodity),
            ("Cryptocurrency", Kind::Crypto),
            ("Indexes\\US500", Kind::Index),
            ("", Kind::Other),
            ("Options", Kind::Other),
            ("Volatility Indices\\Volatility 5 (1s) Index", Kind::Index),
            ("Derived/Crash Boom Indices/Boom 500 Index", Kind::Index),
            // A top folder the app knows says more than one below it.
            ("Stocks\\US Index\\AAPL", Kind::Stock),
            // Neither a symbol's own name nor a folder of something else on indices counts.
            ("Volatility 10 Index", Kind::Other),
            ("CFD\\Volatility 10 Index", Kind::Other),
            ("Index Options\\US500", Kind::Other),
        ] {
            assert_eq!(Kind::of_path(path), kind, "{path}");
        }
    }
}
