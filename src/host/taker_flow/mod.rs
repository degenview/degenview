//! The taker-flow feeds' owner, shared by every window: it opens the trade sockets of each asset a
//! panel asks about while one is drawn, closes them when none is, and hands each frame the latest
//! [`Snapshot`] without blocking or recomputing it when nothing changed. The feeds' lifetimes are
//! a [`LeaseMap`], one entry per asset.

use crate::clock::now_ms;
use crate::host::lease_map::{LeaseMap, Running};
use crate::host::main_window_notify;
use crate::host::memo::Memo;
use crate::service::taker_flow::{EuroRate, TakerFlowFeed, lists_traditional};
use degenview_market_core::DataSource;
use degenview_market_core::exchange::Exchange;
use degenview_market_core::lock::lock;
use degenview_market_core::taker_flow::{Flow, FlowAsset, Snapshot, perpetual_of};
use eframe::egui;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The totals roll off as time passes, so the panel looks again this often even when quiet.
const REFRESH: Duration = Duration::from_secs(1);

/// What a snapshot was made for: the flow's revision and the second.
type Made = (u64, i64);

type Feeds<F> = LeaseMap<FlowAsset, Flow, F, Memo<Made, Snapshot>>;

/// What the exchanges' lists said of the perpetuals charts have asked about; `None` while one is
/// being looked up.
type Kinds = Arc<Mutex<HashMap<(Exchange, String), Option<bool>>>>;

/// How long a list that could not be had is left before it is asked for again.
const LOOKUP_RETRY: Duration = Duration::from_secs(10);

/// A cheap handle: clones share the feeds.
#[derive(Clone)]
pub struct TakerFlowHost {
    feeds: Arc<Mutex<Feeds<TakerFlowFeed>>>,
    kinds: Kinds,
    euro: EuroRate,
}

impl Running for TakerFlowFeed {
    fn is_running(&self) -> bool {
        TakerFlowFeed::is_running(self)
    }
}

impl TakerFlowHost {
    /// `euro` is the rate its feeds convert euro markets by.
    pub fn new(euro: EuroRate) -> Self {
        Self {
            feeds: Arc::new(Mutex::new(LeaseMap::default())),
            kinds: Kinds::default(),
            euro,
        }
    }

    /// Called by a panel each frame it is drawn for a chart of `symbol` on `source`: keeps the
    /// sockets of its asset open (opening them, with an empty record, if they are not) and returns
    /// what they have traded. `None` for a chart without a flow, and while the exchange's list has
    /// not yet said what the chart's perpetual is of.
    pub fn watch(
        &self,
        ctx: &egui::Context,
        source: DataSource,
        symbol: &str,
    ) -> Option<Arc<Snapshot>> {
        let traditional = match perpetual_of(source, symbol) {
            Some(perpetual) => self.traditional(ctx, perpetual)?,
            None => false,
        };
        let asset = FlowAsset::of_chart(source, symbol, traditional)?;
        let mut feeds = lock(&self.feeds);
        let now = now_ms();
        let entry = feeds.entry_for(&asset, now, Flow::default, |flow, lease| {
            let euro = Arc::clone(&self.euro);
            TakerFlowFeed::start(
                &asset,
                Arc::clone(flow),
                euro,
                lease.clone(),
                main_window_notify(ctx),
            )
        });
        ctx.request_repaint_after(REFRESH);
        Some(snapshot(&entry.record, &mut entry.cache, now))
    }

    /// What the exchange's list says of a chart's perpetual, looked up off the UI thread the first
    /// time it is asked for and kept: a listing does not change what its ticker names.
    fn traditional(&self, ctx: &egui::Context, perpetual: (Exchange, String)) -> Option<bool> {
        let mut kinds = lock(&self.kinds);
        if let Some(known) = kinds.get(&perpetual) {
            return *known;
        }
        kinds.insert(perpetual.clone(), None);
        let (kinds, ctx) = (Arc::clone(&self.kinds), ctx.clone());
        std::thread::spawn(move || {
            match lists_traditional(perpetual.0, &perpetual.1) {
                Some(traditional) => {
                    lock(&kinds).insert(perpetual, Some(traditional));
                }
                // Forgotten after a wait, so that a panel still drawn asks again.
                None => {
                    std::thread::sleep(LOOKUP_RETRY);
                    lock(&kinds).remove(&perpetual);
                }
            }
            ctx.request_repaint();
        });
        None
    }
}

/// The flow as of `now_ms`, reused while its revision and the second hold.
fn snapshot(record: &Mutex<Flow>, cache: &mut Memo<Made, Snapshot>, now_ms: i64) -> Arc<Snapshot> {
    let flow = lock(record);
    cache.get_or((flow.revision(), now_ms / 1_000), || flow.snapshot(now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::exchange::{Exchange, ExchangeMarket, Market};
    use degenview_market_core::taker_flow::{Taker, Trade};

    const NOW: i64 = 5_000_000_000;

    fn trade(notional: f64) -> Trade {
        Trade {
            venue: ExchangeMarket {
                exchange: Exchange::Bybit,
                market: Market::Spot,
            },
            notional,
            taker: Taker::Sell,
            time_ms: NOW,
        }
    }

    #[test]
    fn a_snapshot_is_reused_until_the_flow_or_the_second_changes() {
        let flow = Mutex::new(Flow::default());
        let mut cache = Memo::default();
        let first = snapshot(&flow, &mut cache, NOW);
        assert!(Arc::ptr_eq(&first, &snapshot(&flow, &mut cache, NOW + 500)));

        let later = snapshot(&flow, &mut cache, NOW + 1_000);
        assert!(!Arc::ptr_eq(&first, &later));

        lock(&flow).push(trade(50.0), NOW);
        let added = snapshot(&flow, &mut cache, NOW + 1_000);
        assert!(!Arc::ptr_eq(&later, &added));
        assert!(added.has_trades);
    }

    #[test]
    fn each_asset_is_snapshotted_from_its_own_flow() {
        let (btc, eth) = (Mutex::new(Flow::default()), Mutex::new(Flow::default()));
        lock(&btc).push(trade(1_000.0), NOW);
        let (mut btc_cache, mut eth_cache) = (Memo::default(), Memo::default());
        let seen = snapshot(&btc, &mut btc_cache, NOW);
        assert_eq!(seen.all.minute.sell, 1_000.0);
        assert!(!snapshot(&eth, &mut eth_cache, NOW).has_trades);
    }
}
