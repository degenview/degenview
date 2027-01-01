//! What the market pickers remember, each one `setting` that stays on this computer.

use super::Store;
use crate::model::picker::market::{MarketPickerPrefs, RecentMarket};
use std::sync::Mutex;

const RECENT_KEY: &str = "addTicker.recentMarkets";
const OFFER_DISMISSED_KEY: &str = "symbolPicker.alpacaOfferDismissed";

impl MarketPickerPrefs for Mutex<Store> {
    fn recent_markets(&self) -> Vec<RecentMarket> {
        self.lock()
            .ok()
            .and_then(|store| store.setting(RECENT_KEY))
            .unwrap_or_default()
    }

    fn set_recent_markets(&self, recents: &[RecentMarket]) {
        if let Ok(store) = self.lock() {
            let _ = if recents.is_empty() {
                store.remove_setting(RECENT_KEY)
            } else {
                store.set_setting(RECENT_KEY, &recents)
            };
        }
    }

    fn offer_dismissed(&self) -> bool {
        self.lock()
            .ok()
            .and_then(|store| store.setting(OFFER_DISMISSED_KEY))
            .unwrap_or_default()
    }

    fn dismiss_offer(&self) {
        if let Ok(store) = self.lock() {
            let _ = store.set_setting(OFFER_DISMISSED_KEY, &true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

    fn market(symbol: &str) -> RecentMarket {
        RecentMarket {
            symbol: symbol.to_owned(),
            full_symbol: symbol.to_owned(),
            source: DataSource::Binance,
            base: None,
            quote: None,
            names: Default::default(),
            etf: false,
        }
    }

    /// The text other builds and the other pickers read.
    #[test]
    fn what_is_written_is_what_earlier_builds_wrote() {
        let store = Mutex::new(Store::open_in_memory().expect("open"));
        store.set_recent_markets(&[market("BTCUSDT")]);
        store.dismiss_offer();
        let raw = |key: &str| store.lock().unwrap().setting::<serde_json::Value>(key);
        assert_eq!(
            raw("addTicker.recentMarkets"),
            Some(serde_json::json!([{
                "symbol": "BTCUSDT",
                "fullSymbol": "BTCUSDT",
                "source": "binance",
                "names": {},
            }]))
        );
        assert_eq!(
            raw("symbolPicker.alpacaOfferDismissed"),
            Some(serde_json::json!(true))
        );

        store.set_recent_markets(&[]);
        assert_eq!(raw("addTicker.recentMarkets"), None, "cleared, not emptied");
    }

    #[test]
    fn a_store_that_cannot_be_used_reads_as_empty() {
        let store = Mutex::new(Store::open_in_memory().expect("open"));
        store.set_recent_markets(&[market("BTCUSDT")]);
        store.dismiss_offer();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = store.lock().unwrap();
            panic!("poisoned on purpose");
        }));
        assert!(store.recent_markets().is_empty());
        assert!(!store.offer_dismissed());
        store.set_recent_markets(&[]);
        store.dismiss_offer();
    }
}
