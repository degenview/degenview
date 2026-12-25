//! What a person is shown when the app searches a venue: the venue lists its markets unordered and
//! says what it looked for and how many to keep (`degenview_market::venue::search::Found`), and
//! `rank::settle` puts them in order. Each test gives a venue the answer its exchange would send
//! and reads the symbols in the order the app shows them.

use crate::service::discovery::rank::settle;
use degenview_market::ports::fakes::Rig;
use degenview_market::venues::Venues;
use degenview_market_core::DataSource;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};

/// The symbols shown for `query` on `source`, in order.
fn shown(venues: &Venues, source: DataSource, query: &str) -> Vec<String> {
    let found = venues
        .venue(source)
        .search()
        .search_tickers(query)
        .expect("hits");
    settle(found).into_iter().map(|hit| hit.symbol).collect()
}

/// A catalog of four markets of one asset on `source`, for the exchanges that rank their main
/// quote first.
fn main_quote_comes_first(source: DataSource, body: &str, expected: [&str; 4], url: &str) {
    let rig = Rig::new();
    rig.http.on(url, body);
    let venues = Venues::new(&rig.context());
    assert_eq!(shown(&venues, source, "btc"), expected);
}

#[test]
fn the_crypto_market_caps_are_found_by_ticker_alias_and_name_and_ask_nobody() {
    let rig = Rig::new();
    let venues = Venues::new(&rig.context());
    let cap = DataSource::CryptoCap;
    assert_eq!(
        shown(&venues, cap, "total"),
        [
            "TOTAL — Crypto Total Market Cap",
            "TOTAL2 — Crypto Total Market Cap Excluding BTC",
            "TOTAL3 — Crypto Total Market Cap Excluding BTC and ETH",
            "OTHERS — Crypto Total Market Cap Excluding Top 10",
        ]
    );
    assert_eq!(shown(&venues, cap, "btcd"), ["BTC.D — Bitcoin Dominance"]);
    assert_eq!(shown(&venues, cap, "dominance").len(), 4);
    assert_eq!(shown(&venues, cap, "usdtd"), ["USDT.D — Tether Dominance"]);
    assert!(shown(&venues, cap, "AAPL").is_empty());
    assert!(rig.http.urls().is_empty());
}

#[test]
fn okx_ranks_usdt_first() {
    main_quote_comes_first(
        DataSource::Okx,
        r#"{"code":"0","data":[
            {"instId":"ETH-BTC","state":"live","baseCcy":"ETH","quoteCcy":"BTC"},
            {"instId":"WBTC-USDT","state":"live","baseCcy":"WBTC","quoteCcy":"USDT"},
            {"instId":"BTC-EUR","state":"live","baseCcy":"BTC","quoteCcy":"EUR"},
            {"instId":"BTC-USDT","state":"live","baseCcy":"BTC","quoteCcy":"USDT"}]}"#,
        ["BTC-USDT", "BTC-EUR", "WBTC-USDT", "ETH-BTC"],
        "/public/instruments?instType=SPOT",
    );
}

#[test]
fn coinbase_ranks_usd_first() {
    main_quote_comes_first(
        DataSource::Coinbase,
        r#"[{"id":"ETH-BTC","base_currency":"ETH","quote_currency":"BTC","status":"online"},
            {"id":"WBTC-USD","base_currency":"WBTC","quote_currency":"USD","status":"online"},
            {"id":"BTC-EUR","base_currency":"BTC","quote_currency":"EUR","status":"online"},
            {"id":"BTC-USD","base_currency":"BTC","quote_currency":"USD","status":"online"}]"#,
        ["BTC-USD", "BTC-EUR", "WBTC-USD", "ETH-BTC"],
        "/products",
    );
}

#[test]
fn mexc_ranks_usdt_first() {
    main_quote_comes_first(
        DataSource::Mexc,
        r#"{"symbols":[
            {"symbol":"ETHBTC","status":"1","baseAsset":"ETH","quoteAsset":"BTC","isSpotTradingAllowed":true},
            {"symbol":"WBTCUSDT","status":"1","baseAsset":"WBTC","quoteAsset":"USDT","isSpotTradingAllowed":true},
            {"symbol":"BTCEUR","status":"1","baseAsset":"BTC","quoteAsset":"EUR","isSpotTradingAllowed":true},
            {"symbol":"BTCUSDT","status":"1","baseAsset":"BTC","quoteAsset":"USDT","isSpotTradingAllowed":true}]}"#,
        ["BTCUSDT", "BTCEUR", "WBTCUSDT", "ETHBTC"],
        "/exchangeInfo",
    );
}

#[test]
fn bybit_ranks_usdt_first() {
    main_quote_comes_first(
        DataSource::Bybit,
        r#"{"retCode":0,"result":{"nextPageCursor":"","list":[
            {"symbol":"ETHBTC","baseCoin":"ETH","quoteCoin":"BTC","status":"Trading"},
            {"symbol":"WBTCUSDT","baseCoin":"WBTC","quoteCoin":"USDT","status":"Trading"},
            {"symbol":"BTCEUR","baseCoin":"BTC","quoteCoin":"EUR","status":"Trading"},
            {"symbol":"BTCUSDT","baseCoin":"BTC","quoteCoin":"USDT","status":"Trading"}]}}"#,
        ["BTCUSDT", "BTCEUR", "WBTCUSDT", "ETHBTC"],
        "instruments-info?category=spot&limit=1000",
    );
}

#[test]
fn gateio_ranks_usdt_first() {
    main_quote_comes_first(
        DataSource::Gate,
        r#"[{"id":"ETH_BTC","base":"ETH","quote":"BTC","trade_status":"tradable"},
            {"id":"WBTC_USDT","base":"WBTC","quote":"USDT","trade_status":"tradable"},
            {"id":"BTC_EUR","base":"BTC","quote":"EUR","trade_status":"tradable"},
            {"id":"BTC_USDT","base":"BTC","quote":"USDT","trade_status":"tradable"}]"#,
        ["BTC_USDT", "BTC_EUR", "WBTC_USDT", "ETH_BTC"],
        "/currency_pairs",
    );
}

#[test]
fn binance_ranks_both_markets_together_and_cuts_each_to_twenty() {
    let rig = Rig::new();
    rig.http.on(
        "api.binance.com/api/v3/exchangeInfo",
        r#"{"symbols":[
            {"symbol":"ETHBTC","status":"TRADING","baseAsset":"ETH","quoteAsset":"BTC"},
            {"symbol":"WBTCUSDT","status":"TRADING","baseAsset":"WBTC","quoteAsset":"USDT"},
            {"symbol":"BTCEUR","status":"TRADING","baseAsset":"BTC","quoteAsset":"EUR"},
            {"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
    );
    rig.http.on(
        "fapi.binance.com/fapi/v1/exchangeInfo",
        r#"{"symbols":[
            {"symbol":"BTCUSDC","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDC"},
            {"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT"}]}"#,
    );
    let venues = Venues::new(&rig.context());
    assert_eq!(
        shown(&venues, DataSource::Binance, "btc"),
        [
            "BTCUSDT",
            "BTCUSDT.P",
            "BTCUSDC.P",
            "BTCEUR",
            "WBTCUSDT",
            "ETHBTC"
        ]
    );
}

#[test]
fn kraken_ranks_a_search_by_the_legacy_name_as_the_common_name() {
    let rig = Rig::new();
    rig.http.on(
        "/AssetPairs",
        r#"{"error":[],"result":{
            "TBTCUSD":{"wsname":"TBTC/USD","status":"online"},
            "WBTCUSD":{"wsname":"WBTC/USD","status":"online"},
            "SNXXBT":{"wsname":"SNX/XBT","status":"online"},
            "XXBTZEUR":{"wsname":"XBT/EUR","status":"online"},
            "XXBTZUSD":{"wsname":"XBT/USD","status":"online"}}}"#,
    );
    let venues = Venues::new(&rig.context());
    let ranked = |query| shown(&venues, DataSource::Kraken, query);
    assert_eq!(
        ranked("xbt"),
        ["BTC/USD", "BTC/EUR", "TBTC/USD", "WBTC/USD", "SNX/BTC"]
    );
    assert_eq!(ranked("btc"), ranked("xbt"));
    assert_eq!(ranked("xbt/usd"), ["BTC/USD", "TBTC/USD", "WBTC/USD"]);
    assert_eq!(ranked("xbtusd"), ranked("btc/usd"));
}

#[test]
fn oanda_ranks_the_dollar_first() {
    let rig = Rig::new();
    rig.credentials.save_oanda(OandaCredentials {
        account_id: "101-001".into(),
        access_token: "tok".into(),
        environment: OandaEnvironment::Practice,
    });
    rig.http.on(
        "/accounts/101-001/instruments",
        r#"{"instruments":[{"name":"GBP_EUR"},{"name":"EUR_GBP"},{"name":"EUR_USD"}]}"#,
    );
    let venues = Venues::new(&rig.context());
    // The pairs it trades, then the `*_EUR` index CFDs it only quotes: after their own market.
    assert_eq!(
        shown(&venues, DataSource::Oanda, "eur"),
        [
            "EUR_USD", "EUR_GBP", "GBP_EUR", "DE30_EUR", "EU50_EUR", "FR40_EUR"
        ]
    );
}

#[test]
fn alpaca_ranks_by_the_company() {
    let rig = Rig::new();
    rig.credentials.save_alpaca("key-id", "secret");
    rig.http.on(
        "/v2/assets?",
        r#"[{"symbol":"PAPL","name":"Pineapple Holdings","tradable":true},
            {"symbol":"AAPL","name":"Apple Inc. Common Stock","tradable":true}]"#,
    );
    let venues = Venues::new(&rig.context());
    let found = venues
        .venue(DataSource::Alpaca)
        .search()
        .search_tickers("  apple ")
        .expect("hits");
    let shown: Vec<String> = settle(found)
        .into_iter()
        .map(|hit| hit.full_symbol)
        .collect();
    assert_eq!(shown, ["AAPL", "PAPL"]);
}

#[test]
fn dexscreener_ranks_by_what_was_asked_and_keeps_twenty() {
    let pair = |base: &str, quote: &str, liquidity: u32| {
        format!(
            r#"{{"baseToken":{{"symbol":"{base}"}},"quoteToken":{{"symbol":"{quote}"}},"pairAddress":"{base}{quote}","liquidity":{{"usd":{liquidity}}}}}"#
        )
    };
    let mut pairs = vec![pair("WIF", "SOL", 5000), pair("WIF", "USDC", 1000)];
    pairs.extend((0..24).map(|n| pair(&format!("ZZ{n}"), "SOL", 100 + n)));
    let rig = Rig::new();
    let body = format!(r#"{{"pairs":[{}]}}"#, pairs.join(","));
    rig.http
        .on("/search?q=wif", &body)
        .on("/search?q=wif", &body);
    let venues = Venues::new(&rig.context());
    let shown = shown(&venues, DataSource::DexScreener, "wif");
    assert_eq!(shown.len(), 20);
    // The deepest pool leads only among the pairs that rank alike.
    assert_eq!(shown[..3], ["WIF/USDC", "WIF/SOL", "ZZ23/SOL"]);
}

#[test]
fn coingecko_keeps_its_own_order_and_the_first_twenty_coins() {
    let coins: Vec<String> = (0..25)
        .map(|n| format!(r#"{{"id":"coin-{n}","symbol":"c{n}","name":"Coin {n}"}}"#))
        .collect();
    let rig = Rig::new();
    let body = format!(r#"{{"coins":[{}]}}"#, coins.join(","));
    rig.http
        .on("/search?query=coin", &body)
        .on("/search?query=coin", &body);
    let venues = Venues::new(&rig.context());
    let shown = shown(&venues, DataSource::CoinGecko, "coin");
    assert_eq!(shown.len(), 20);
    assert_eq!(shown[..2], ["C0", "C1"]);
    assert_eq!(shown[19], "C19");
}

#[test]
fn hyperliquids_perpetual_ranks_as_its_assets_main_market() {
    let rig = Rig::new();
    rig.http
        .on(
            "/info",
            r#"{"universe":[{"name":"HYPER"},{"name":"HYPE"}]}"#,
        )
        .on("/info", "[null]")
        .on(
            "/info",
            r#"{"tokens":[{"name":"USDC","index":0},{"name":"HYPE","index":150},
                    {"name":"USDE","index":235}],
                "universe":[{"name":"@255","tokens":[150,235]},
                    {"name":"@107","tokens":[150,0]}]}"#,
        );
    let venues = Venues::new(&rig.context());
    assert_eq!(
        shown(&venues, DataSource::Hyperliquid, "hype"),
        ["HYPE/USDC", "HYPE", "HYPE/USDE", "HYPER"]
    );
}
