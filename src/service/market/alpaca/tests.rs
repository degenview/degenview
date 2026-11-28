//! What spans Alpaca's files: a venue with saved keys, and the keys it sends.

use super::Alpaca;
use crate::model::{DataSource, Timeframe, VenueSymbol};
use crate::service::market::error::ErrorKind;
use crate::service::market::ports::fakes::Rig;
use crate::service::market::venue::candles::{CandleRequest, CandleSource};
use crate::service::market::venue::search::SymbolSearch;

pub(super) fn venue(rig: &Rig) -> Alpaca {
    rig.credentials.save_alpaca("key-id", "secret");
    Alpaca::new(&rig.context())
}

pub(super) const KEY_HEADERS: [(&str, &str); 2] = [
    ("APCA-API-KEY-ID", "key-id"),
    ("APCA-API-SECRET-KEY", "secret"),
];

pub(super) fn headers_of(sent: &crate::service::market::ports::fakes::Sent) -> Vec<(&str, &str)> {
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

pub(super) fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::Alpaca, text)
}
