//! What spans Oanda's files: the saved login, and a venue built on the test rig.

use super::Oanda;
use crate::model::market::oanda::{OandaCredentials, OandaEnvironment};
use crate::model::{DataSource, Timeframe, VenueSymbol};
use crate::service::market::error::ErrorKind;
use crate::service::market::ports::fakes::Rig;
use crate::service::market::venue::candles::{CandleRequest, CandleSource};
use crate::service::market::venue::search::SymbolSearch;

pub(super) fn practice_login() -> OandaCredentials {
    OandaCredentials {
        account_id: "101-001".into(),
        access_token: "tok".into(),
        environment: OandaEnvironment::Practice,
    }
}

pub(super) fn venue(rig: &Rig) -> Oanda {
    Oanda::new(&rig.context())
}

#[test]
fn without_a_saved_login_nothing_is_asked_and_the_key_is_what_is_missing() {
    let rig = Rig::new();
    let oanda = venue(&rig);
    let error = oanda
        .fetch_candles(&CandleRequest::latest(
            &symbol("EUR_USD"),
            Timeframe::MINUTE_1,
            3,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::MissingKey);
    assert_eq!(
        oanda.search_tickers("eur").unwrap_err().kind,
        ErrorKind::MissingKey
    );
    assert!(rig.http.urls().is_empty());
}

pub(super) fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::Oanda, text)
}
