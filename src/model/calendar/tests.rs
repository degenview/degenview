use super::*;
use DataSource::{Alpaca, Binance, Biquote, Coinbase, CryptoCap, Deriv, Oanda, Polymarket, Yahoo};

#[test]
fn a_market_follows_the_economies_of_its_currencies() {
    for (source, symbol, expected) in [
        (Oanda, "EUR_USD", &["eu", "us"][..]),
        (Biquote, "EURUSD", &["eu", "us"]),
        (Binance, "BTCUSDT", &["us"]),
        (Coinbase, "BTC-EUR", &["eu"]),
        (Binance, "ETHBTC", &[]),
        (Oanda, "XAU_USD", &["us"]),
        (Oanda, "GBP_JPY", &["gb", "jp"]),
        (Yahoo, "EURUSD=X", &["eu", "us"]),
        (Yahoo, "USDJPY=X", &["us", "jp"]),
        (Yahoo, "EURGBP=X", &["eu", "gb"]),
        (Alpaca, "NOK", &["us"]),
    ] {
        assert_eq!(countries(source, symbol), expected, "{source:?} {symbol}");
    }
}

#[test]
fn shares_and_cash_indices_are_marked_only_on_request() {
    for (source, symbol, expected) in [
        (Alpaca, "AAPL", "us"),
        (Biquote, "AAPL", "us"),
        (Yahoo, "^GSPC", "us"),
        (Yahoo, "SAP.DE", "eu"),
    ] {
        assert_eq!(
            offered(source, symbol),
            Some(Offer::OnRequest),
            "{source:?} {symbol}"
        );
        assert_eq!(countries(source, symbol), [expected], "{source:?} {symbol}");
    }
}

#[test]
fn a_market_of_no_economy_is_offered_none() {
    for (source, symbol) in [(Deriv, "R_75"), (Polymarket, "123")] {
        assert_eq!(offered(source, symbol), None, "{source:?} {symbol}");
        assert!(countries(source, symbol).is_empty(), "{source:?} {symbol}");
    }
    // Offered, and following nothing.
    assert_eq!(offered(Binance, "ETHBTC"), Some(Offer::Marked));
}

#[test]
fn index_cfds_the_dollar_index_and_market_caps_follow_their_currency() {
    for (source, symbol, expected) in [
        (Oanda, "SPX500_USD", "us"),
        (Oanda, "DE30_EUR", "eu"),
        (Biquote, "US500", "us"),
        (Biquote, "DE30", "eu"),
        (Biquote, "UK100", "gb"),
        (Biquote, "JP225", "jp"),
        (Biquote, "DXY", "us"),
        (CryptoCap, "TOTAL", "us"),
        (CryptoCap, "BTC.D", "us"),
    ] {
        assert_eq!(
            offered(source, symbol),
            Some(Offer::Marked),
            "{source:?} {symbol}"
        );
        assert_eq!(countries(source, symbol), [expected], "{source:?} {symbol}");
    }
}

#[test]
fn a_figure_is_written_with_its_magnitude_and_no_idle_decimals() {
    let event = |unit, digits| EconomicEvent {
        at_ms: 0,
        country: "us".into(),
        name: "x".into(),
        actual: None,
        forecast: None,
        prior: None,
        unit,
        digits,
        exact_time: true,
        importance: Default::default(),
        sector: None,
    };
    let percent = Unit {
        percent: true,
        scale: None,
    };
    let millions = Unit {
        percent: false,
        scale: Some('M'),
    };
    assert_eq!(event(percent, 1).figure(Some(0.0)), "0%");
    assert_eq!(event(percent, 2).figure(Some(2.65)), "2.65%");
    assert_eq!(event(percent, 1).figure(Some(-0.5)), "-0.5%");
    assert_eq!(event(millions, 3).figure(Some(1.191)), "1.191M");
    assert_eq!(event(Unit::default(), 0).figure(Some(181.0)), "181");
    assert_eq!(event(Unit::default(), 0).figure(Some(100.0)), "100");
    assert_eq!(event(Unit::default(), 1).figure(Some(-0.0)), "0");
    assert_eq!(event(percent, 1).figure(None), "—");
}
