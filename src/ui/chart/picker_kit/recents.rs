//! The markets picked before, which can be picked again without searching: how a pick becomes one
//! and how one is picked. [`MarketPickerPrefs`](crate::model::picker::market::MarketPickerPrefs)
//! keeps them.

use crate::model::picker::market::RecentMarket;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;

/// Markets remembered as recent: the pickers and the new-tab page both list them, and both scroll.
pub(crate) const RECENT_LIMIT: usize = 24;

/// Puts `result` first in `recents`, the one place both sheets record a pick. Prediction markets
/// and CoinMarketCap indices are not kept; returns whether the list changed.
pub(crate) fn record_recent(recents: &mut Vec<RecentMarket>, result: &SearchResult) -> bool {
    if result.source.is_prediction_market() || result.source == DataSource::CoinMarketCap {
        return false;
    }
    recents.retain(|recent| {
        recent.source != result.source || recent.full_symbol != result.full_symbol
    });
    recents.insert(
        0,
        RecentMarket {
            symbol: result.symbol.clone(),
            full_symbol: result.full_symbol.clone(),
            source: result.source,
            base: result.base.clone(),
            quote: result.quote.clone(),
            names: (*result.names).clone(),
            etf: result.etf,
        },
    );
    recents.truncate(RECENT_LIMIT);
    true
}

impl RecentMarket {
    pub fn result(&self) -> SearchResult {
        SearchResult {
            symbol: self.symbol.clone(),
            full_symbol: self.full_symbol.clone(),
            source: self.source,
            price: None,
            event: None,
            base: self.base.clone(),
            quote: self.quote.clone(),
            names: Box::new(self.names.clone()),
            etf: self.etf,
        }
    }
}
