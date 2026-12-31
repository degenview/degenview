//! The largest size the paper venue offers is one its engine takes.

use std::sync::{Arc, Mutex};

use degenview_brokers::{MarketRef, Side};
use degenview_market_core::DataSource;

use super::backend::PaperBackend;
use crate::clock::now_ms;
use crate::host::paper::PaperHost;
use crate::model::paper::{PaperAccountSettings, PaperCurrency, PaperInstrument, PaperQuote};
use crate::store::Store;
use crate::trading::backend::TradingBackend;
use crate::trading::draft::TradeDraft;
use crate::trading::model::OrderClass;

fn placed(backend: &PaperBackend, market: &MarketRef, draft: &TradeDraft) -> Result<(), String> {
    backend
        .submit(market, draft, &backend.binding())
        .wait()
        .map(drop)
}

#[test]
fn the_most_a_market_order_can_be_is_taken_with_slippage_and_older_exits_counted() {
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("store")));
    let host = Arc::new(Mutex::new(PaperHost::load(store)));
    let backend = PaperBackend::new(host.clone());
    let settings = PaperAccountSettings {
        slippage_ticks: 3.0,
        ..PaperAccountSettings::default()
    };
    {
        let mut host = host.lock().unwrap();
        host.create_account("Main", PaperCurrency::Usd, 100_000.0, settings)
            .expect("account");
        host.process_quote(PaperQuote {
            instrument_key: PaperInstrument::chart("EURUSD=X", "EURUSD=X", DataSource::Yahoo).key,
            bid: None,
            ask: None,
            last: Some(1.1),
            timestamp: now_ms(),
            is_market_open: true,
        })
        .expect("quote");
    }
    let market = MarketRef {
        source: "yahoo".to_owned(),
        symbol: "EURUSD=X".to_owned(),
    };

    let mut buy = TradeDraft::new(Side::Buy);
    buy.class = OrderClass::Market;
    let most = backend.max_size(&market, &buy).expect("funds to spend");
    buy.size_text = most.to_string();
    assert_eq!(placed(&backend, &market, &buy), Ok(()), "{most}");

    // All of it is sold by a resting limit, so nothing is left that closes for free.
    let mut exit = TradeDraft::new(Side::Sell);
    exit.price_text = "1.2".to_owned();
    exit.size_text = most.to_string();
    assert_eq!(placed(&backend, &market, &exit), Ok(()));
    let mut again = TradeDraft::new(Side::Sell);
    again.price_text = "1.3".to_owned();
    if let Some(size) = backend.max_size(&market, &again) {
        assert!(size < most, "{size}");
        again.size_text = size.to_string();
        assert_eq!(placed(&backend, &market, &again), Ok(()), "{size}");
    }
}
