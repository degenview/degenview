//! The paper venue offers only markets its account can book. A file of its own: the venue's code
//! names no particular exchange.

use std::sync::{Arc, Mutex};

use degenview_brokers::MarketRef;

use super::backend::PaperBackend;
use crate::host::paper::PaperHost;
use crate::store::Store;
use crate::trading::backend::TradingBackend;
use crate::trading::model::{MarketAccess, UnavailableKind};

#[test]
fn the_ticket_refuses_a_market_in_money_the_account_does_not_hold() {
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let host = Arc::new(Mutex::new(PaperHost::load(store)));
    let backend = PaperBackend::new(host.clone());
    host.lock()
        .unwrap()
        .ensure_default_account()
        .expect("account");
    let market = |symbol: &str| MarketRef {
        source: "coinbase".to_owned(),
        symbol: symbol.to_owned(),
    };

    match backend.market(&market("BTC-EUR")) {
        MarketAccess::Unavailable(reason) => {
            assert_eq!(reason.kind, UnavailableKind::NotThisVenue);
            assert!(reason.text.contains("EUR paper account"), "{}", reason.text);
        }
        MarketAccess::Ready(_) => panic!("a euro market in a dollar account"),
    }
    match backend.market(&market("BTC-USD")) {
        MarketAccess::Ready(rules) => assert_eq!(rules.quote_asset, "USD"),
        MarketAccess::Unavailable(reason) => panic!("{}", reason.text),
    }
}
