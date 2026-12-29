use super::ForexCom;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::forexcom::ForexComCredentials;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const ACCOUNTS: &str = r#"{"clientAccounts":[{"clientAccountId":77}],"tradingAccounts":[{"tradingAccountType":"CFD"}]}"#;
const MARKETS: &str =
    r#"{"Markets":[{"MarketId":401,"Name":"EUR/USD"},{"MarketId":402,"Name":"Germany 40"}]}"#;

fn login() -> ForexComCredentials {
    ForexComCredentials {
        username: "DA1".into(),
        password: "secret".into(),
        app_key: "app".into(),
    }
}

fn venue(rig: &Rig) -> ForexCom {
    ForexCom::new(&rig.context())
}

fn signed_in(rig: &Rig, token: &str) {
    rig.http.on(
        "/v2/session",
        &format!(r#"{{"session":"{token}","statusCode":0}}"#),
    );
    rig.http.on("ClientAndTradingAccount", ACCOUNTS);
}

fn posts(rig: &Rig) -> usize {
    rig.http
        .urls()
        .iter()
        .filter(|url| url.ends_with("/v2/session"))
        .count()
}

#[test]
fn without_a_login_nothing_is_sent() {
    let rig = Rig::new();
    let failure = venue(&rig).search_tickers("eur").unwrap_err();
    assert_eq!(failure.kind, ErrorKind::MissingKey);
    assert!(rig.http.sent().is_empty());
}

#[test]
fn a_saved_market_is_asked_for_by_the_number_its_name_is_found_under() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    signed_in(&rig, "t1");
    rig.http.on("/market/search", MARKETS);
    rig.http.on(
        "/market/401/barhistory",
        r#"{"PriceBars":[{"BarDate":"/Date(1700000000000)/","Open":1.0,"High":2.0,"Low":0.5,"Close":1.5}],"PartialPriceBar":{"BarDate":"/Date(1700000060000)/","Open":1.5,"High":1.6,"Low":1.4,"Close":1.55}}"#,
    );
    let symbol = VenueSymbol::new(DataSource::ForexCom, "EUR_USD");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 2))
        .expect("candles");
    let closes: Vec<_> = candles.iter().map(|candle| candle.close).collect();
    assert_eq!(closes, [1.5, 1.55]);
    let history = rig
        .http
        .sent()
        .into_iter()
        .find(|sent| sent.url.contains("barhistory"))
        .expect("a history request");
    // The newest bars, so that the forming one comes with them.
    assert!(
        history.url.contains("/barhistory?interval=MINUTE&span=1"),
        "{}",
        history.url
    );
    assert_eq!(
        history.headers,
        [
            ("UserName".to_owned(), "DA1".to_owned()),
            ("Session".to_owned(), "t1".to_owned())
        ]
    );
}

#[test]
fn bars_before_a_time_gone_by_are_asked_for_up_to_it() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    signed_in(&rig, "t1");
    rig.http.on("/market/search", MARKETS);
    // An empty small page is asked for again at the full size before it ends the history.
    for _ in 0..2 {
        rig.http
            .on("/market/401/barhistorybefore", r#"{"PriceBars":[]}"#);
    }
    let symbol = VenueSymbol::new(DataSource::ForexCom, "EUR_USD");
    let end = 1_700_000_000_000;
    let request = CandleRequest::between(&symbol, Timeframe::MINUTE_1, 0, end, 10);
    venue(&rig).fetch_candles(&request).expect("candles");
    let asked = rig.http.urls().pop().expect("a history request");
    assert!(asked.contains("barhistorybefore?"), "{asked}");
    assert!(asked.contains("toTimestampUTC=1700000000&"), "{asked}");
}

#[test]
fn the_markets_asked_for_are_those_the_open_account_trades() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    rig.http
        .on("/v2/session", r#"{"session":"t1","statusCode":1}"#);
    // Numbers with a fraction, and a CFD account that has been closed.
    rig.http.on(
        "ClientAndTradingAccount",
        r#"{"clientAccounts":[{"clientAccountId":77.0}],"tradingAccounts":[{"tradingAccountType":"CFD","tradingAccountStatus":"Closed"},{"tradingAccountType":"Spread","tradingAccountStatus":"Open"}]}"#,
    );
    rig.http.on(
        "/market/search",
        r#"{"Markets":[{"MarketId":401.0,"Name":"EUR/USD"}]}"#,
    );
    let found = venue(&rig).search_tickers("eur").expect("hits").hits;
    assert_eq!(found[0].symbol, "EUR_USD");
    let asked = rig.http.urls().pop().expect("a search");
    assert!(
        asked.contains("cfdProductType=false&spreadProductType=true"),
        "{asked}"
    );
    assert!(asked.ends_with("ClientAccountId=77"), "{asked}");
}

#[test]
fn a_session_no_longer_taken_is_replaced_once() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    signed_in(&rig, "old");
    rig.http.on_raw(
        "/market/search",
        401,
        r#"{"ErrorCode":4011,"HttpStatus":401}"#,
        &[],
    );
    signed_in(&rig, "new");
    rig.http.on("/market/search", MARKETS);
    let found = venue(&rig).search_tickers("e").expect("hits").hits;
    assert_eq!(found[0].symbol, "EUR_USD");
    assert_eq!(found[0].quote.as_deref(), Some("USD"));
    assert_eq!(found[1].symbol, "GERMANY_40");
    assert_eq!(posts(&rig), 2);
}

#[test]
fn a_refused_password_is_not_sent_again_at_once() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    rig.http.on_raw(
        "/v2/session",
        401,
        r#"{"ErrorCode":4010,"HttpStatus":401}"#,
        &[],
    );
    let venue = venue(&rig);
    for _ in 0..3 {
        let failure = venue.search_tickers("eur").unwrap_err();
        assert_eq!(failure.kind, ErrorKind::Unauthorized);
    }
    assert_eq!(posts(&rig), 1);
}

#[test]
fn a_quote_is_measured_from_the_day_before() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    signed_in(&rig, "t1");
    rig.http.on("/market/search", MARKETS);
    rig.http.on(
        "/market/401/barhistory",
        r#"{"PriceBars":[{"BarDate":"/Date(1700000000000)/","Open":1.0,"High":1.0,"Low":1.0,"Close":1.10}],"PartialPriceBar":{"BarDate":"/Date(1700086400000)/","Open":1.1,"High":1.2,"Low":1.1,"Close":1.21}}"#,
    );
    let fetched = venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::ForexCom, "EUR_USD")],
        )
        .expect("quotes");
    let quote = &fetched.outcome.quotes["EUR_USD"];
    assert_eq!((quote.price, quote.previous_day_price), (1.21, Some(1.10)));
    assert!(!quote.market_closed);
}

#[test]
fn a_session_the_broker_opened_is_the_charts_too() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    rig.http.on("ClientAndTradingAccount", ACCOUNTS);
    rig.http.on("/market/search", MARKETS);
    let venue = venue(&rig);
    let opened = venue.shared_session(&login(), None, || Ok::<_, ()>("b1".to_owned()), |_| false);
    assert_eq!(opened, Ok("b1".to_owned()));
    venue.search_tickers("e").expect("hits");
    assert_eq!(posts(&rig), 0);
    // And the other way about: the broker is handed the one held, and signs in only when
    // that one is no longer taken.
    let held = venue.shared_session(&login(), None, || Err("asked"), |_| true);
    assert_eq!(held, Ok("b1".to_owned()));
    let renewed = venue.shared_session(
        &login(),
        Some("b1"),
        || Ok::<_, ()>("b2".to_owned()),
        |_| false,
    );
    assert_eq!(renewed, Ok("b2".to_owned()));
}

#[test]
fn a_login_the_broker_had_refused_is_not_sent_by_the_chart() {
    let rig = Rig::new();
    rig.credentials.save_forexcom(login());
    let venue = venue(&rig);
    let refused = venue.shared_session(&login(), None, || Err("bad password"), |_| true);
    assert_eq!(refused, Err(Some("bad password")));
    venue.search_tickers("e").expect_err("refused");
    assert_eq!(posts(&rig), 0);
}
