//! What the connection has subscribed, and the requests that bring it to what the watchers want.

use crate::ctrader::wire::payload_type;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ctrader) enum Subscription {
    /// Spot prices (`ProtoOASubscribeSpotsReq`).
    Spots(i64),
    /// The forming trendbar of a period (`ProtoOASubscribeLiveTrendbarReq`), which needs the
    /// symbol's spots.
    Trendbars(i64, &'static str),
}

impl Subscription {
    pub fn symbol_id(self) -> i64 {
        match self {
            Self::Spots(symbol_id) | Self::Trendbars(symbol_id, _) => symbol_id,
        }
    }
}

#[derive(Default)]
pub(super) struct Subscribed {
    pub spots: BTreeSet<i64>,
    pub trendbars: BTreeSet<(i64, &'static str)>,
}

impl Subscribed {
    /// The requests that leave exactly `wanted` subscribed, in the order cTrader asks for:
    /// trendbars are dropped before their spots and added after them.
    pub fn change(
        &mut self,
        account: u64,
        wanted: impl Iterator<Item = Subscription>,
    ) -> Vec<(u32, Value)> {
        let mut next = Self::default();
        for subscription in wanted {
            next.spots.insert(subscription.symbol_id());
            if let Subscription::Trendbars(symbol_id, period) = subscription {
                next.trendbars.insert((symbol_id, period));
            }
        }
        let trendbar = |symbol_id: i64, period: &str| json!({ "ctidTraderAccountId": account, "symbolId": symbol_id, "period": period });
        let spots =
            |symbols: Vec<i64>| json!({ "ctidTraderAccountId": account, "symbolId": symbols });
        let mut requests = Vec::new();
        for &(symbol_id, period) in self.trendbars.difference(&next.trendbars) {
            requests.push((
                payload_type::UNSUBSCRIBE_LIVE_TRENDBAR_REQ,
                trendbar(symbol_id, period),
            ));
        }
        let dropped: Vec<i64> = self.spots.difference(&next.spots).copied().collect();
        if !dropped.is_empty() {
            requests.push((payload_type::UNSUBSCRIBE_SPOTS_REQ, spots(dropped)));
        }
        let added: Vec<i64> = next.spots.difference(&self.spots).copied().collect();
        if !added.is_empty() {
            let mut payload = spots(added);
            payload["subscribeToSpotTimestamp"] = json!(true);
            requests.push((payload_type::SUBSCRIBE_SPOTS_REQ, payload));
        }
        for &(symbol_id, period) in next.trendbars.difference(&self.trendbars) {
            requests.push((
                payload_type::SUBSCRIBE_LIVE_TRENDBAR_REQ,
                trendbar(symbol_id, period),
            ));
        }
        *self = next;
        requests
    }
}
