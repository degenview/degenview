use super::*;
use DataSource::{
    Alpaca, Binance, Biquote, Coinbase, CryptoCap, Custom, Deriv, Formula, Oanda, Polymarket,
    Tiingo, Yahoo,
};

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
        (Yahoo, "GBPUSD=X", &["gb", "us"]),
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
    for (source, symbol) in [
        (Deriv, "R_75"),
        (Polymarket, "123"),
        (Custom, "mine"),
        (Formula, "BTCUSDT/ETHUSDT"),
    ] {
        assert_eq!(offered(source, symbol), None, "{source:?} {symbol}");
        assert!(countries(source, symbol).is_empty(), "{source:?} {symbol}");
    }
    // Offered, and following nothing.
    assert_eq!(offered(Binance, "ETHBTC"), Some(Offer::Marked));
}

#[test]
fn cfds_the_dollar_index_and_market_caps_follow_their_currency() {
    for (source, symbol, expected) in [
        (Oanda, "SPX500_USD", "us"),
        (Oanda, "DE30_EUR", "eu"),
        // A dealer's metals, oil and bonds are marked too, whatever type they read as.
        (Oanda, "XAU_USD", "us"),
        (Oanda, "WTICO_USD", "us"),
        (Oanda, "USB10Y_USD", "us"),
        (Oanda, "DE10YB_EUR", "eu"),
        (Tiingo, "xauusd", "us"),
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
fn london_prices_in_pence_are_britains() {
    assert_eq!(country_of("GBp"), Some("gb"));
    assert_eq!(country_of("GBP"), Some("gb"));
}
