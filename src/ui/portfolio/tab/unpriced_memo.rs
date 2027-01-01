//! The assets a history leaves out, worked out again only when another ledger or scope is shown.
//!
//! Finding them reads every transaction of the portfolios in view, and a frame is drawn many
//! times a second while nothing about the ledger changes.

use crate::model::portfolio::gaps::UnpricedAsset;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct UnpricedMemo {
    /// The ledger (`PortfolioHost::revision`) and the portfolios the assets were found for.
    found_for: Option<(u64, HashSet<u64>)>,
    assets: Arc<[UnpricedAsset]>,
}

impl UnpricedMemo {
    /// The assets of `portfolios` in the ledger `revision`, from `find` unless it was asked for
    /// already.
    pub fn assets(
        &mut self,
        revision: u64,
        portfolios: &HashSet<u64>,
        find: impl FnOnce() -> Vec<UnpricedAsset>,
    ) -> Arc<[UnpricedAsset]> {
        let fresh = self
            .found_for
            .as_ref()
            .is_some_and(|(held, scope)| *held == revision && scope == portfolios);
        if !fresh {
            self.assets = find().into();
            self.found_for = Some((revision, portfolios.clone()));
        }
        Arc::clone(&self.assets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::portfolio::gaps::HistoryGap;
    use crate::model::portfolio::{PortfolioAsset, PortfolioCurrency};
    use std::collections::HashMap;

    fn one_asset() -> Vec<UnpricedAsset> {
        vec![UnpricedAsset {
            asset: PortfolioAsset {
                key: "binance:BTCUSDT".into(),
                symbol: "BTC".into(),
                name: "Bitcoin".into(),
                source: degenview_market_core::DataSource::Binance,
                quote_currency: PortfolioCurrency::Usd,
                metadata: HashMap::new(),
            },
            gap: HistoryGap::Unreachable,
            is_held: true,
            since: None,
        }]
    }

    #[test]
    fn the_assets_are_found_again_only_for_another_ledger_or_scope() {
        let mut memo = UnpricedMemo::default();
        let finds = std::cell::Cell::new(0);
        let ask = |memo: &mut UnpricedMemo, revision, scope: &[u64]| {
            let scope: HashSet<u64> = scope.iter().copied().collect();
            memo.assets(revision, &scope, || {
                finds.set(finds.get() + 1);
                one_asset()
            })
            .len()
        };
        assert_eq!(ask(&mut memo, 1, &[1, 2]), 1);
        assert_eq!(ask(&mut memo, 1, &[2, 1]), 1);
        assert_eq!(finds.get(), 1, "the same ledger and the same portfolios");
        ask(&mut memo, 2, &[1, 2]);
        assert_eq!(finds.get(), 2, "another ledger");
        ask(&mut memo, 2, &[1]);
        assert_eq!(finds.get(), 3, "another scope");
    }
}
