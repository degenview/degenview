use super::*;
use DataSource::{
    Alpaca, Binance, CoinGecko, Coinbase, Deriv, Hyperliquid, MetaTrader, Oanda, Okx, Polymarket,
    Tiingo, Yahoo,
};

fn of(source: DataSource, symbol: &str) -> Option<Subject> {
    subject(source, symbol, None)
}

fn share(ticker: &str) -> Option<Subject> {
    Some(Subject::Share {
        ticker: ticker.to_owned(),
    })
}

fn coin(ticker: &str) -> Option<Subject> {
    Some(Subject::Coin {
        ticker: ticker.to_owned(),
    })
}

fn quoted(symbol: &str) -> Option<Subject> {
    Some(Subject::Quoted {
        symbol: symbol.to_owned(),
    })
}

#[test]
fn shares_are_asked_for_by_ticker() {
    assert_eq!(of(Alpaca, "AAPL"), share("AAPL"));
    assert_eq!(of(Yahoo, "BRK-B"), share("BRK.B"));
    // An exchange's suffix is no US share, whether or not the app knows that exchange's hours.
    for symbol in ["SHEL.L", "7203.T", "0700.HK"] {
        assert_eq!(
            of(Yahoo, symbol),
            Some(Subject::Listing {
                symbol: symbol.to_owned(),
                company: None,
            })
        );
    }
    assert_eq!(of(Alpaca, "AAPL261218C00200000"), share("AAPL"));
    assert_eq!(
        subject(Yahoo, "SIE.DE", Some("Siemens AG")),
        Some(Subject::Listing {
            symbol: "SIE.DE".to_owned(),
            company: Some("Siemens AG".to_owned()),
        })
    );
}

#[test]
fn coins_are_the_asset_a_pair_trades() {
    assert_eq!(of(Binance, "BTCUSDT"), coin("BTC"));
    assert_eq!(of(Binance, "1000PEPEUSDT"), coin("PEPE"));
    // A forex broker's coin is no currency pair.
    assert_eq!(of(Oanda, "BTC_USD"), coin("BTC"));
}

#[test]
fn indices_futures_pairs_and_metals_are_asked_for_by_yahoo_symbol() {
    assert_eq!(of(Yahoo, "^GSPC"), quoted("^GSPC"));
    assert_eq!(of(Yahoo, "GC=F"), quoted("GC=F"));
    assert_eq!(of(Yahoo, "EURUSD=X"), quoted("EURUSD=X"));
    assert_eq!(of(Oanda, "EUR_USD"), quoted("EURUSD=X"));
    assert_eq!(of(Tiingo, "eurusd"), quoted("EURUSD=X"));
    assert_eq!(of(Oanda, "XAU_USD"), quoted("GC=F"));
    assert_eq!(of(Oanda, "SPX500_USD"), quoted("^GSPC"));
}

#[test]
fn markets_no_feed_writes_about_have_none() {
    assert_eq!(of(Polymarket, "0xabc"), None);
    assert_eq!(of(DataSource::Formula, "BTCUSDT/ETHUSDT"), None);
    assert_eq!(of(DataSource::Custom, "CPI"), None);
    assert_eq!(of(DataSource::CoinMarketCap, "FNG"), None);
}

#[test]
fn yahoo_is_asked_in_the_words_it_answers_to() {
    let term = |source, symbol, coin| of(source, symbol).and_then(|s| s.search_term(coin));
    assert_eq!(term(Yahoo, "BRK-B", None).as_deref(), Some("BRK-B"));
    assert_eq!(
        term(Binance, "BTCUSDT", Some("Bitcoin")).as_deref(),
        Some("bitcoin")
    );
    assert_eq!(term(Binance, "BTCUSDT", None), None);
    assert_eq!(term(Oanda, "XAU_USD", None).as_deref(), Some("GC=F"));
}

#[test]
fn a_symbol_is_not_taken_for_what_it_only_spells() {
    assert_eq!(of(Yahoo, "JPY=X"), quoted("JPY=X"));
    assert_eq!(of(Yahoo, "BTC-USD"), coin("BTC"));
    assert_eq!(of(Yahoo, "SUI20947-USD"), coin("SUI"));
    assert_eq!(of(Alpaca, "BTC/USD"), coin("BTC"));
    // Coins that share an index's or a commodity's letters.
    assert_eq!(of(Binance, "SPXUSDT"), coin("SPX"));
    assert_eq!(of(Coinbase, "SPX-USD"), coin("SPX"));
    assert_eq!(of(Coinbase, "PEPE-USD"), coin("PEPE"));
    assert_eq!(of(Okx, "GOLD-USDT"), coin("GOLD"));
    assert_eq!(of(Hyperliquid, "HYPE"), coin("HYPE"));
    assert_eq!(of(Yahoo, "API3-USD"), coin("API3"));
    assert_eq!(of(Binance, "XAUUSDT"), quoted("GC=F"));
    assert_eq!(of(Binance, "EURUSDT"), quoted("EURUSD=X"));
    assert_eq!(of(DataSource::Bitstamp, "eurusd"), quoted("EURUSD=X"));
    assert_eq!(of(Oanda, "DE30_EUR"), quoted("^GDAXI"));
    assert_eq!(of(Oanda, "JP225_USD"), quoted("^N225"));
    assert_eq!(of(Oanda, "CORN_USD"), None);
    assert_eq!(of(MetaTrader, "EURUSD"), quoted("EURUSD=X"));
    assert_eq!(of(Deriv, "frxEURUSD"), quoted("EURUSD=X"));
    assert_eq!(of(Hyperliquid, "xyz:NVDA"), None);
    // A CoinGecko symbol is an id, so its ticker has to be told.
    assert_eq!(of(CoinGecko, "bitcoin"), None);
    assert_eq!(subject(CoinGecko, "bitcoin", Some("btc")), coin("BTC"));
}

#[test]
fn a_foreign_share_of_unknown_company_is_asked_for_only_with_an_exchange_suffix() {
    let term = |symbol: &str| {
        Subject::Listing {
            symbol: symbol.to_owned(),
            company: None,
        }
        .search_term(None)
    };
    assert_eq!(term("SIE.DE").as_deref(), Some("SIE.DE"));
    assert_eq!(term("T"), None);
}
