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

/// A future's step is not always one in its last place: gold is written `2,650.10` and steps by
/// 0.1, and a Treasury's step has more places than its price.
#[test]
fn a_future_is_offered_in_its_exchanges_step_and_written_in_its_own_places() {
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let host = Arc::new(Mutex::new(PaperHost::load(store)));
    let backend = PaperBackend::new(host.clone());
    host.lock()
        .unwrap()
        .ensure_default_account()
        .expect("account");
    for (symbol, step, precision) in [
        ("ES=F", "0.25", "0.01"),
        ("GC=F", "0.1", "0.01"),
        ("ZT=F", "0.00390625", "0.00001"),
        ("YM=F", "1", "1"),
    ] {
        let market = MarketRef {
            source: "yahoo".to_owned(),
            symbol: symbol.to_owned(),
        };
        match backend.market(&market) {
            MarketAccess::Ready(rules) => {
                assert_eq!(rules.price_step.near(), step.parse().unwrap(), "{symbol}");
                assert_eq!(
                    rules.price_precision,
                    precision.parse().unwrap(),
                    "{symbol}"
                );
            }
            MarketAccess::Unavailable(reason) => panic!("{symbol}: {}", reason.text),
        }
    }
}
