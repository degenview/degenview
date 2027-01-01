//! The star and the watchlist menu of a card's header: what the lists held when the frame began,
//! and the changes the cards asked for.

use crate::model::watchlist::{Watchlist, WatchlistError};
use crate::ui::{ChartCardAction, WatchlistMembership};
use crate::workspace::ChartWorkspace;
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::lock;
use std::collections::HashSet;

/// The lists' markets, by `InstrumentId::key`, as every card of the frame sees them.
pub(super) struct Lists {
    favorites: HashSet<String>,
    lists: Vec<List>,
}

struct List {
    id: u64,
    name: String,
    markets: HashSet<String>,
}

impl Lists {
    fn of(lists: &[Watchlist]) -> Self {
        Self {
            favorites: favorite_keys(lists),
            lists: lists
                .iter()
                .map(|list| List {
                    id: list.id,
                    name: list.name.clone(),
                    markets: markets(list),
                })
                .collect(),
        }
    }

    pub(super) fn is_favorite(&self, instrument: &InstrumentId) -> bool {
        self.favorites.contains(&instrument.key())
    }

    /// Every list, and whether it holds `instrument`.
    pub(super) fn memberships(&self, instrument: &InstrumentId) -> Vec<WatchlistMembership> {
        let key = instrument.key();
        self.lists
            .iter()
            .map(|list| WatchlistMembership {
                id: list.id,
                name: list.name.clone(),
                contains_market: list.markets.contains(&key),
            })
            .collect()
    }
}

fn markets(list: &Watchlist) -> HashSet<String> {
    list.instruments()
        .map(|item| item.instrument.key())
        .collect()
}

/// The markets of the Favorites list, by `InstrumentId::key`, so the star reads "on" for a
/// market however its row was spelled and agrees with what adding to the list refuses.
fn favorite_keys(lists: &[Watchlist]) -> HashSet<String> {
    lists
        .iter()
        .find(|list| list.is_favorites)
        .map(markets)
        .unwrap_or_default()
}

/// What the cards' headers asked of the watchlists, in the order the cards were drawn.
#[derive(Default)]
pub(super) struct ListRequests {
    /// Charts whose star was pressed.
    starred: Vec<u64>,
    changes: Vec<ListChange>,
}

struct ListChange {
    chart_id: u64,
    list_id: u64,
    included: bool,
}

impl ListRequests {
    pub(super) fn collect(&mut self, chart_id: u64, action: &ChartCardAction) {
        if action.toggle_favorite {
            self.starred.push(chart_id);
        }
        if let Some((list_id, included)) = action.watchlist_change {
            self.changes.push(ListChange {
                chart_id,
                list_id,
                included,
            });
        }
    }

    fn is_empty(&self) -> bool {
        self.starred.is_empty() && self.changes.is_empty()
    }
}

/// What a star or membership toggle has to report: finding the market already in (or already out
/// of) the list is no failure; anything else says why it was refused.
fn star_result(result: Result<bool, WatchlistError>) -> Result<(), WatchlistError> {
    match result {
        Err(WatchlistError::Duplicate(_) | WatchlistError::NotFound) => Ok(()),
        other => other.map(|_| ()),
    }
}

impl ChartWorkspace {
    pub(super) fn read_lists(&self) -> Lists {
        Lists::of(lock(&self.watchlist).lists())
    }

    /// Applies what the headers asked for. A star turns into what `shown`, the lists as the user
    /// saw them, did not say.
    pub(super) fn change_lists(&mut self, requests: ListRequests, shown: &Lists) {
        if requests.is_empty() {
            return;
        }
        let favorites = lock(&self.watchlist).favorites();
        for chart_id in requests.starred {
            if let Some(index) = self.chart_index(chart_id) {
                let instrument = Self::chart_instrument(&self.charts[index]);
                let included = !shown.is_favorite(&instrument);
                self.set_listed(index, &instrument, favorites, included);
            }
        }
        for change in requests.changes {
            if let Some(index) = self.chart_index(change.chart_id) {
                let instrument = Self::chart_instrument(&self.charts[index]);
                self.set_listed(index, &instrument, change.list_id, change.included);
            }
        }
    }

    /// Puts the market of a chart on a list or takes it off.
    fn set_listed(
        &mut self,
        index: usize,
        instrument: &InstrumentId,
        list_id: u64,
        included: bool,
    ) {
        let result = if included {
            let item = self.favorite_item(&self.charts[index]);
            lock(&self.watchlist).add_to_list(list_id, item)
        } else {
            lock(&self.watchlist).remove_from_list(list_id, instrument)
        };
        self.watchlist_pane.report(star_result(result));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::watchlist::WatchlistInstrument;
    use degenview_market_core::DataSource;

    #[test]
    fn the_star_is_on_for_a_favorite_spelled_differently_from_the_chart() {
        let mut favorites = Watchlist::new("Favorites");
        favorites.is_favorites = true;
        for (source, symbol) in [
            (DataSource::Binance, "btc"),
            (DataSource::Coinbase, "ETH/USD"),
        ] {
            favorites
                .add(
                    WatchlistInstrument::new(InstrumentId::new(source, symbol), symbol, symbol),
                    None,
                )
                .unwrap();
        }
        let keys = favorite_keys(&[Watchlist::new("Other"), favorites]);
        for (source, symbol) in [
            (DataSource::Binance, "BTCUSDT"),
            (DataSource::Coinbase, "ETH-USD"),
        ] {
            assert!(keys.contains(&InstrumentId::new(source, symbol).key()));
        }
        assert!(!keys.contains(&InstrumentId::new(DataSource::Binance, "ETHUSDT").key()));
    }
}
