//! What spans Alpaca's files: a venue with saved keys, and the keys it sends.

use super::Alpaca;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::search::SymbolSearch;
use degenview_market_core::market::feed::AlpacaPlan;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

/// A venue with saved keys, on the free plan.
pub(super) fn venue(rig: &Rig) -> Alpaca {
    rig.credentials.save_alpaca("key-id", "secret");
    basic(rig)
}

/// A venue that takes the free plan as known, so that only what a test is about is sent.
pub(super) fn basic(rig: &Rig) -> Alpaca {
    let alpaca = Alpaca::new(&rig.context());
    alpaca.assume_plan(AlpacaPlan::Basic);
    alpaca
}

pub(super) const KEY_HEADERS: [(&str, &str); 2] = [
    ("APCA-API-KEY-ID", "key-id"),
    ("APCA-API-SECRET-KEY", "secret"),
];

pub(super) fn headers_of(sent: &crate::ports::fakes::Sent) -> Vec<(&str, &str)> {
    sent.headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// Three daily bars, newest first, as Alpaca answers `sort=desc`.
pub(super) const DAYS: &str = r#"{"bars":[
    {"t":"2026-11-13T05:00:00Z","o":3,"h":4,"l":2.5,"c":3.5,"v":30},
    {"t":"2026-11-12T05:00:00Z","o":2,"h":3,"l":1.5,"c":2.5,"v":20},
    {"t":"2026-11-11T05:00:00Z","o":1,"h":2,"l":0.5,"c":1.5,"v":10}
],"next_page_token":null}"#;

#[test]
fn without_saved_keys_nothing_is_asked_and_the_key_is_what_is_missing() {
    let rig = Rig::new();
    let alpaca = Alpaca::new(&rig.context());
    assert_eq!(
        alpaca
            .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
            .unwrap_err()
            .kind,
        ErrorKind::MissingKey
    );
    assert_eq!(
        alpaca.search_tickers("apple").unwrap_err().kind,
        ErrorKind::MissingKey
    );
    assert!(rig.http.urls().is_empty());
}

#[test]
fn a_sign_in_signs_bars_and_the_asset_list_with_its_token_and_no_keys() {
    let rig = Rig::new();
    rig.credentials.save_alpaca_token("the-token");
    rig.http.on("/AAPL/bars?", DAYS);
    rig.http.on(
        "/v2/assets",
        r#"[{"symbol":"AAPL","name":"Apple Inc. Common Stock","exchange":"NASDAQ","status":"active","tradable":true}]"#,
    );
    let alpaca = basic(&rig);
    alpaca
        .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
        .expect("bars");
    alpaca.search_tickers("apple").expect("a search");
    // The ETF directories search also reads are not Alpaca's and carry no login.
    let sent = rig.http.sent();
    let alpaca_only: Vec<_> = sent
        .iter()
        .filter(|request| request.url.contains("alpaca.markets"))
        .collect();
    assert_eq!(alpaca_only.len(), 2);
    for request in alpaca_only {
        assert_eq!(
            headers_of(request),
            [("Authorization", "Bearer the-token")],
            "{}",
            request.url
        );
    }
}

#[test]
fn a_sign_in_that_is_removed_leaves_the_venue_without_a_key() {
    let rig = Rig::new();
    rig.credentials.save_alpaca_token("the-token");
    let alpaca = Alpaca::new(&rig.context());
    rig.credentials.forget_alpaca();
    assert_eq!(
        alpaca
            .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), Timeframe::DAY_1, 3))
            .unwrap_err()
            .kind,
        ErrorKind::MissingKey
    );
}

pub(super) fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::Alpaca, text)
}
