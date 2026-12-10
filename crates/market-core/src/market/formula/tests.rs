use super::*;
use crate::market::bucket::Grid;
use crate::{DataSource, Kline, Timeframe};

const US: DataSource = DataSource::Alpaca;

fn formula(text: &str) -> Formula {
    parse(text, US).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

fn canonical(text: &str) -> String {
    formula(text).canonical()
}

#[test]
fn tradingviews_stored_spelling() {
    for (typed, stored) in [
        (
            "BINANCE:BTCUSDT / BINANCE:ETHUSDT",
            "BINANCE:BTCUSDT/BINANCE:ETHUSDT",
        ),
        (
            "(BINANCE:BTCUSDT/BINANCE:ETHUSDT)-CRYPTOCAP:TOTAL2",
            "BINANCE:BTCUSDT/BINANCE:ETHUSDT-CRYPTOCAP:TOTAL2",
        ),
        ("BTCUSDT/ETHUSDT", "BINANCE:BTCUSDT/BINANCE:ETHUSDT"),
        (
            "(BTC/ETH)-TOTAL2",
            "BINANCE:BTCUSDT/BINANCE:ETHUSDT-CRYPTOCAP:TOTAL2",
        ),
        (
            "(binance:btcusdt-binance:ethusdt)*2",
            "(BINANCE:BTCUSDT-BINANCE:ETHUSDT)*2",
        ),
        ("1/BINANCE:BTCUSDT", "1/BINANCE:BTCUSDT"),
        ("NASDAQ:AAPL/BTCUSDT", "ALPACA:AAPL/BINANCE:BTCUSDT"),
        ("BTCUSDT^2", "BINANCE:BTCUSDT^2"),
        (
            "BTCUSDT-(ETHUSDT-SOLUSDT)",
            "BINANCE:BTCUSDT-(BINANCE:ETHUSDT-BINANCE:SOLUSDT)",
        ),
        (
            "BTCUSDT+(ETHUSDT+SOLUSDT)",
            "BINANCE:BTCUSDT+BINANCE:ETHUSDT+BINANCE:SOLUSDT",
        ),
        ("BTCUSDT/(ETHUSDT*2)", "BINANCE:BTCUSDT/(BINANCE:ETHUSDT*2)"),
        ("(BTCUSDT^2)^3", "(BINANCE:BTCUSDT^2)^3"),
    ] {
        assert_eq!(canonical(typed), stored, "{typed}");
    }
}

#[test]
fn a_venues_own_separators_stay_in_its_symbols() {
    for text in [
        "COINBASE:BTC-USD/COINBASE:ETH-USD",
        "COINBASE:BTC-USD-COINBASE:ETH-USD",
        "KRAKEN:BTC/USD/KRAKEN:ETH/USD",
        "KRAKEN:BTC/USD-100",
        "OKX:BTC-USDT*2",
        "GATEIO:BTC_USDT/GATEIO:ETH_USDT",
        "YAHOO:^GSPC/YAHOO:^IXIC",
        "YAHOO:GC=F/YAHOO:EURUSD=X",
        "YAHOO:BRK-B-YAHOO:AAPL",
        "YAHOO:AAPL-100",
        "CRYPTOCAP:BTC.D-CRYPTOCAP:ETH.D",
        "HYPERLIQUID:xyz:SP500/HYPERLIQUID:BTC",
        "BINANCE:BTCUSDT.P-BINANCE:BTCUSDT",
        "COINGECKO:wrapped-bitcoin/COINGECKO:bitcoin",
        "COINGECKO:bitcoin - 100",
    ] {
        let parsed = formula(text);
        assert_eq!(parsed.canonical(), text, "{text}");
        assert_eq!(formula(&parsed.canonical()), parsed, "{text}");
        assert!(parsed.legs().len() <= 2, "{text}: {:?}", parsed.legs());
    }
    assert_eq!(
        formula("KRAKEN:BTC/USD/KRAKEN:ETH/USD").legs()[1].symbol,
        "ETH/USD"
    );
}

#[test]
fn a_space_makes_a_separator_an_operator() {
    let parsed = formula("COINBASE:BTC - ETH");
    assert_eq!(parsed.legs().len(), 2);
    assert_eq!(parsed.legs()[0].source, DataSource::Coinbase);
}

#[test]
fn the_title_drops_the_venues() {
    assert_eq!(
        formula("(BTC/ETH)-TOTAL2").title(),
        "BTCUSDT/ETHUSDT-TOTAL2"
    );
}

#[test]
fn a_market_named_twice_is_one_leg() {
    let parsed = formula("BTCUSDT/BINANCE:BTC");
    assert_eq!(parsed.legs().len(), 1);
    assert_eq!(parsed.value(&[5.0]), 1.0);
}

#[test]
fn the_usual_order_of_operations() {
    let values = [10.0, 3.0];
    assert_eq!(formula("BTC-ETH*2").value(&values), 4.0);
    assert_eq!(formula("(BTC-ETH)*2").value(&values), 14.0);
    assert_eq!(formula("BTC-ETH-1").value(&values), 6.0);
    assert_eq!(formula("2^ETH^2").value(&[3.0]), 512.0);
}

#[test]
fn what_is_refused() {
    use FormulaError::*;
    let error = |text: &str| parse(text, US).unwrap_err();
    assert!(matches!(error("-BINANCE:BTCUSDT"), Syntax { at: 0 }));
    assert!(matches!(error("BTC+"), Syntax { .. }));
    assert!(matches!(error("(BTC/ETH"), Syntax { .. }));
    assert!(matches!(error("BTC ETH"), Syntax { .. }));
    assert!(matches!(error("BTC%ETH"), Syntax { .. }));
    assert_eq!(error("2*3"), NoSymbol);
    assert_eq!(error("HKEX:700/2"), UnknownVenue("HKEX".to_owned()));
    assert_eq!(error("2*FORMULA:BTC"), Nested);
    assert_eq!(
        error("POLYMARKET:abc*100"),
        NoCandles(DataSource::Polymarket)
    );
    let ten = "A+B+C+D+E+F+G+H+I+J";
    assert_eq!(formula(ten).legs().len(), MAX_SYMBOLS);
    assert_eq!(error(&format!("{ten}+K")), TooManySymbols);
    assert!(matches!(error(&"(".repeat(200)), Syntax { .. }));
}

#[test]
fn names_and_pairs_are_not_formulas() {
    for text in [
        "BTC",
        "BTC/USDT",
        "btc-usd",
        "BTC / USD",
        "BTC/ETH",
        "EUR/NOK",
        "BINANCE:BTC/USDT",
        "COINBASE:BTC-USD",
        "KRAKEN:BTC/USD",
        "coca-cola",
        "rolls-royce",
        "(SPY)",
        "SPDR S&P 500 (SPY)",
        "Fed: cut in June?",
        "BINANCE:BTCUSDT",
        "YAHOO:BRK-B",
        "OKX:BTC-USDT-SWAP",
    ] {
        assert_eq!(detect(text, US), None, "{text}");
    }
}

#[test]
fn formulas_are_detected() {
    for text in [
        "BTCUSDT/ETHUSDT",
        "BTCUSDT-ETHUSDT",
        "BTCUSDT/SOL",
        "TOTAL-TOTAL2",
        "(BTC/ETH)-TOTAL2",
        "1/EURUSD",
        "BINANCE:BTC-BINANCE:ETH",
        "NASDAQ:AAPL*2",
    ] {
        assert!(matches!(detect(text, US), Some(Ok(_))), "{text}");
    }
    assert_eq!(
        detect("BINANCE:BTCUSDT/", US),
        Some(Err(FormulaError::Syntax { at: 16 }))
    );
}

fn bar(open_time: i64, open: f64, high: f64, low: f64, close: f64, volume: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 86_399_999,
        open,
        high,
        low,
        close,
        volume,
    }
}

/// Bars read from TradingView, 2026-12-09: `BINANCE:BTCUSDT`, `BINANCE:ETHUSDT` and the spread of
/// the two, daily.
#[test]
fn tradingviews_daily_bars() {
    let btc = vec![
        bar(
            1_796_515_200_000,
            43077.93,
            47314.31,
            42938.99,
            46428.74,
            44661.41339,
        ),
        bar(
            1_796_601_600_000,
            46428.48,
            48766.96,
            45867.57,
            47428.06,
            47593.23317,
        ),
    ];
    let eth = vec![
        bar(
            1_796_515_200_000,
            1329.78,
            1464.74,
            1327.04,
            1431.96,
            655539.9257,
        ),
        bar(
            1_796_601_600_000,
            1431.97,
            1518.35,
            1416.83,
            1442.96,
            572676.6059,
        ),
    ];
    let spread = combine(&formula("BTCUSDT/ETHUSDT"), &[btc, eth], Timeframe::DAY_1);
    let expected = [
        (
            32.39477958760096,
            32.42321014553479,
            32.30219014978768,
            32.42321014553479,
            700201.33909,
        ),
        (
            32.42280215367641,
            32.86858956589233,
            32.11839167517371,
            32.86858956589233,
            620269.83907,
        ),
    ];
    assert_eq!(spread.len(), 2);
    for (bar, (open, high, low, close, volume)) in spread.iter().zip(expected) {
        for (got, want) in [
            (bar.open, open),
            (bar.high, high),
            (bar.low, low),
            (bar.close, close),
            (bar.volume, volume),
        ] {
            assert!((got - want).abs() <= want.abs() * 1e-12, "{got} {want}");
        }
    }
}

#[test]
fn a_bar_needs_every_leg_and_a_value() {
    let day = 86_400_000;
    let a = vec![
        bar(day, 1.0, 1.0, 1.0, 1.0, 1.0),
        bar(2 * day, 2.0, 2.0, 2.0, 2.0, 1.0),
        bar(3 * day, 3.0, 3.0, 3.0, 3.0, 1.0),
    ];
    // Stamped five hours into its day, as a New York midnight; none on day two; zero on day three.
    let b = vec![
        bar(day + 18_000_000, 1.0, 1.0, 1.0, 1.0, 1.0),
        bar(3 * day, 0.0, 0.0, 0.0, 0.0, 1.0),
    ];
    let out = combine(&formula("BTC/ETH"), &[a, b], Timeframe::DAY_1);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].open_time, day);
}

#[test]
fn a_shares_hours_meet_a_coins() {
    let hour = 3_600_000;
    let at = |open_time| {
        let mut bar = bar(open_time, 2.0, 2.0, 2.0, 2.0, 1.0);
        bar.close_time = open_time + hour - 1;
        bar
    };
    // 14:30 against 15:00, and so on.
    let share = vec![at(14 * hour + hour / 2), at(15 * hour + hour / 2)];
    let coin = vec![at(14 * hour), at(15 * hour), at(16 * hour)];
    let both = combine(
        &formula("BTC/ETH"),
        &[share.clone(), coin],
        Timeframe::HOUR_1,
    );
    assert_eq!(
        both.iter().map(|bar| bar.open_time).collect::<Vec<_>>(),
        [15 * hour, 16 * hour]
    );
    let shares = combine(
        &formula("BTC/ETH"),
        &[share.clone(), share],
        Timeframe::HOUR_1,
    );
    assert_eq!(shares[0].open_time, 14 * hour + hour / 2);
}

#[test]
fn a_bare_share_or_index_is_not_looked_for_on_an_exchange() {
    let formula = parse("AAPL/SPY*^GSPC+SOL", US).unwrap();
    assert_eq!(
        formula.canonical(),
        "ALPACA:AAPL/ALPACA:SPY*YAHOO:^GSPC+BINANCE:SOLUSDT"
    );
    assert_eq!(detect("BRK/B", US), None);
}

#[test]
fn a_formula_keeps_the_hours_of_the_leg_that_trades_least_and_is_as_late_as_the_latest() {
    let formula = DataSource::Formula;
    let grid = |symbol: &str| formula.market_grid(symbol);
    assert_eq!(grid("BINANCE:BTCUSDT/BINANCE:ETHUSDT"), Grid::Utc);
    assert_eq!(grid("YAHOO:AAPL/BINANCE:BTCUSDT"), Grid::UsEquities);
    assert_eq!(grid("OANDA:EUR_USD/YAHOO:AAPL"), Grid::UsEquities);
    let (source, symbol) = formula.hours_market("BINANCE:BTCUSDT*OANDA:EUR_USD");
    assert_eq!((source, &*symbol), (DataSource::Oanda, "EUR_USD"));
    assert!(formula.counts_down_bars_of("BINANCE:BTCUSDT/BINANCE:ETHUSDT"));
    assert!(!formula.counts_down_bars_of("YAHOO:AAPL/BINANCE:BTCUSDT"));
    assert_eq!(formula.data_delay("BINANCE:BTCUSDT*2"), None);
    assert_eq!(
        formula.data_delay("YAHOO:GC=F/BINANCE:BTCUSDT"),
        DataSource::Yahoo.data_delay("GC=F")
    );
}

/// Two assets' names with a separator are one pair on any venue, whatever it is priced in.
#[test]
fn two_assets_names_are_a_pair_and_not_a_division() {
    for pair in [
        "SOL/BNB",
        "BINANCE:SOL/BNB",
        "sol-bnb",
        "OANDA:XAU/XAG",
        "BIQUOTE:USD/INR",
        "JUP/SOL",
        "BTC/SOL",
    ] {
        assert!(detect(pair, DataSource::Yahoo).is_none(), "{pair}");
    }
    for formula in ["AAPL/SOL", "ETHUSDT/SOL", "BTC/TOTAL2", "SOL/BNB*2"] {
        assert!(
            matches!(detect(formula, DataSource::Yahoo), Some(Ok(_))),
            "{formula}"
        );
    }
}

/// A hyphen a provider writes inside a symbol stays in it.
#[test]
fn a_providers_hyphenated_symbol_is_one_leg() {
    let legs = |text: &str| {
        let formula = parse(text, DataSource::Yahoo).unwrap();
        formula
            .legs()
            .iter()
            .map(|leg| leg.symbol.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(legs("YAHOO:NOVO-B.CO / 7"), ["NOVO-B.CO"]);
    assert_eq!(legs("YAHOO:BTC-USD/YAHOO:GC=F"), ["BTC-USD", "GC=F"]);
    assert_eq!(legs("YAHOO:BTC-BRL / 2"), ["BTC-BRL"]);
    assert_eq!(legs("YAHOO:BTC-INR / 2"), ["BTC-INR"]);
    assert_eq!(legs("YAHOO:BAJAJ-AUTO.NS / 2"), ["BAJAJ-AUTO.NS"]);
    assert_eq!(legs("YAHOO:AAPL-MSFT"), ["AAPL", "MSFT"]);
    assert_eq!(legs("YAHOO:AAPL-BTCUSDT"), ["AAPL", "BTCUSDT"]);
    assert_eq!(legs("YAHOO:AAPL-YAHOO:MSFT"), ["AAPL", "MSFT"]);
    assert_eq!(legs("YAHOO:AAPL - MSFT"), ["AAPL", "MSFT"]);
}
