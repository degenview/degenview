//! What the market pickers (the symbol picker, the portfolio's asset picker) remember.

use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::AssetNames;
use serde::{Deserialize, Serialize};

/// A market picked before, kept so it can be picked again without searching. The price is
/// dropped, since it would be stale.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentMarket {
    pub symbol: String,
    pub full_symbol: String,
    pub source: DataSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(default)]
    pub names: AssetNames,
    /// An exchange-traded fund, which the ETFs tab lists and the Stocks tab does not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub etf: bool,
}

/// What a market picker asks of whoever keeps its settings. One list of recent markets serves every
/// picker and the new-tab page. Nothing here can fail for a picker: what cannot be read is as if
/// never saved, and what cannot be saved is lost.
pub trait MarketPickerPrefs: Send + Sync {
    /// The markets picked before, newest first.
    fn recent_markets(&self) -> Vec<RecentMarket>;
    /// Replaces the whole list.
    fn set_recent_markets(&self, recents: &[RecentMarket]);
    /// Whether the user closed the card advertising Alpaca.
    fn offer_dismissed(&self) -> bool;
    fn dismiss_offer(&self);
}
