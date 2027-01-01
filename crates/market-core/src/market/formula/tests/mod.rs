use super::*;
use crate::market::bucket::Grid;
use crate::market::metatrader::{Kind, TerminalMarket, publish_markets};
use crate::market::venue;
use crate::{DataSource, Kline, Timeframe};

const US: DataSource = DataSource::Alpaca;

fn formula(text: &str) -> Formula {
    parse(text, US).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

fn canonical(text: &str) -> String {
    formula(text).canonical()
}

/// Publishes the symbols of a terminal. A list replaces the one before and is the process's, so
/// every test here publishes this one.
pub(super) fn publish_terminal() {
    let market = |kind, base: &str| TerminalMarket {
        kind,
        base: base.to_owned(),
        currency: "USD".to_owned(),
        ..TerminalMarket::default()
    };
    publish_markets(
        [
            ("EURUSD.hours", Kind::Forex, "EUR"),
            ("GBPUSD.hours", Kind::Forex, "GBP"),
            ("XAUUSD.hours", Kind::Commodity, "XAU"),
            // Some brokers file their metals with the currencies.
            ("XAGUSD.hours", Kind::Forex, "XAG"),
            ("US500.hours", Kind::Index, ""),
            ("AAPL.hours", Kind::Stock, ""),
            ("BTCUSD.hours", Kind::Crypto, "BTC"),
            ("BRENT", Kind::Commodity, ""),
            ("BRENT-FEB27", Kind::Future, ""),
            ("BRENT-MAR27", Kind::Future, ""),
            ("BRENT-27", Kind::Future, ""),
            // Ends like the venue of the next symbol: `MT5:BRENT-BINANCE:FEB27USDT`.
            ("BRENT-BINANCE", Kind::Future, ""),
            ("WTI-27-FEB.r", Kind::Future, ""),
            ("BTC/USD", Kind::Crypto, "BTC"),
            // Told apart by case alone.
            ("WTI-MAR27", Kind::Future, ""),
            ("wti-mar27", Kind::Future, ""),
        ]
        .map(|(name, kind, base)| (name.to_owned(), market(kind, base))),
    );
}

/// The candles of `formula` from those of its legs.
fn combine(formula: &Formula, series: &[Vec<Kline>], timeframe: Timeframe) -> Vec<Kline> {
    Plan::new(formula, timeframe).candles(series)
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
            "BINANCE:BTCUSDT+(BINANCE:ETHUSDT+BINANCE:SOLUSDT)",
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
fn sums_and_differences_carry_no_float_noise() {
    let spread = formula("BTC-ETH");
    assert_eq!(spread.value(&[80_000.1, 35_720.4]), 44_279.7);
    // The noise of the large prices, far above the difference's own last digit.
    assert_eq!(spread.value(&[64_123.45, 64_100.01]), 23.44);
    assert_eq!(formula("BTC+ETH").value(&[0.1, 0.2]), 0.3);
    assert_eq!(spread.value(&[0.000_000_03, 0.000_000_01]), 0.000_000_02);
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

/// The leg open the least of its week gives the hours, whether a session grid or a schedule says
/// them, and whichever side of the formula it is written on.
#[test]
fn a_formula_keeps_the_hours_of_the_leg_open_least_whichever_side_it_is_written_on() {
    let formula = DataSource::Formula;
    for (share, other, keeps) in [
        ("VCI:FPT", "BINANCE:BTCUSDT", DataSource::Vci),
        ("VCI:FPT", "OANDA:EUR_USD", DataSource::Vci),
        ("MOEX:SBER", "BINANCE:BTCUSDT", DataSource::Moex),
        ("MOEX:SBER", "OANDA:EUR_USD", DataSource::Moex),
        ("MOEX:SBER", "YAHOO:GC=F", DataSource::Moex),
        ("MOEX:SBER", "YAHOO:AAPL", DataSource::Yahoo),
        ("MOEX:SBER", "VCI:FPT", DataSource::Vci),
        ("VCI:FPT", "YAHOO:AAPL", DataSource::Vci),
        ("YAHOO:EURUSD=X", "OANDA:EUR_USD", DataSource::Yahoo),
    ] {
        for symbol in [format!("{share}*{other}"), format!("{other}*{share}")] {
            assert_eq!(formula.hours_market(&symbol).0, keeps, "{symbol}");
        }
    }
    // Open as many days, but gold rests for an hour of each.
    for (gold, pair) in [
        ("OANDA:XAU_USD", "OANDA:EUR_USD"),
        ("OANDA:XAU_USD", "YAHOO:EURUSD=X"),
        ("TIINGO:xauusd", "TIINGO:eurusd"),
    ] {
        for symbol in [format!("{gold}*{pair}"), format!("{pair}*{gold}")] {
            let (_, name) = formula.hours_market(&symbol);
            assert_eq!(gold.split_once(':').unwrap().1, name, "{symbol}");
        }
    }
    // Two of Yahoo's: Paris is open longer than New York, Riyadh not as long.
    for (first, second, keeps) in [
        ("DCAM.PA", "AAPL", "AAPL"),
        ("2222.SR", "AAPL", "2222.SR"),
        ("DCAM.PA", "2222.SR", "2222.SR"),
    ] {
        for (a, b) in [(first, second), (second, first)] {
            let symbol = format!("YAHOO:{a}*YAHOO:{b}");
            assert_eq!(&*formula.hours_market(&symbol).1, keeps, "{symbol}");
        }
    }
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
        "KRAKEN:JITOSOL/SOL",
        "OKSOL/SOL",
        "MEXC:AIINU/USD1",
        "SPCX/USD1",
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
    assert_eq!(
        legs("YAHOO:M&M.NS/YAHOO:J&KBANK.NS"),
        ["M&M.NS", "J&KBANK.NS"]
    );
    assert_eq!(legs("NSE:M&M/NSE:TCS"), ["M&M.NS", "TCS.NS"]);
    assert_eq!(legs("YAHOO:AAPL-MSFT"), ["AAPL", "MSFT"]);
    assert_eq!(legs("YAHOO:AAPL-BTCUSDT"), ["AAPL", "BTCUSDT"]);
    assert_eq!(legs("HYPERLIQUID:PURR/USDC*2"), ["PURR/USDC"]);
    assert_eq!(legs("OKX:BTC-USDT-SWAP^2"), ["BTC-USDT-SWAP"]);
    // Pairs priced in a coin are markets, so what is between them is arithmetic.
    assert_eq!(legs("ETHBTC/SOLBTC"), ["ETHBTC", "SOLBTC"]);
    assert_eq!(legs("LINKBTC-ETHBTC"), ["LINKBTC", "ETHBTC"]);
    assert_eq!(legs("BINANCE:LINKETH/UNIETH"), ["LINKETH", "UNIETH"]);
    assert_eq!(legs("OKX:BTC-USDT-OKX:ETH-USDT"), ["BTC-USDT", "ETH-USDT"]);
    assert_eq!(legs("HYPERLIQUID:ETH/HYPERLIQUID:BTC"), ["ETH", "BTC"]);
    assert_eq!(legs("YAHOO:AAPL-YAHOO:MSFT"), ["AAPL", "MSFT"]);
    assert_eq!(legs("YAHOO:AAPL - MSFT"), ["AAPL", "MSFT"]);
}

/// A broker's own names hold hyphens and slashes, and the terminal's list tells them.
#[test]
fn a_brokers_symbols_with_operators_in_them_are_legs() {
    publish_terminal();
    let spread = "'MT5:BRENT-FEB27'-'MT5:BRENT-MAR27'";
    for text in [
        "MT5:BRENT-FEB27 - MT5:BRENT-MAR27",
        "(MT5:BRENT-FEB27) - (MT5:BRENT-MAR27)",
        "MT5:BRENT-FEB27-MT5:BRENT-MAR27",
        "mt5: BRENT-FEB27 -MT5:BRENT-MAR27",
        // In the broker's spelling, whatever case it is typed in.
        "mt5:brent-feb27 - mt5:Brent-Mar27",
        spread,
    ] {
        assert_eq!(legs_of(text), ["BRENT-FEB27", "BRENT-MAR27"], "{text}");
        assert_eq!(
            venue::resolve(text, US),
            Some((DataSource::Formula, spread.to_owned())),
            "{text}"
        );
    }
    assert_eq!(formula(spread).value(&[71.5, 70.0]), 1.5);
    assert_eq!(formula(spread).title(), "'BRENT-FEB27'-'BRENT-MAR27'");
    for (text, legs) in [
        (
            "MT5:BRENT-FEB27 / MT5:BRENT-MAR27",
            &["BRENT-FEB27", "BRENT-MAR27"][..],
        ),
        ("MT5:BRENT-FEB27-1", &["BRENT-FEB27"]),
        ("2*(MT5:BRENT-FEB27-MT5:BRENT)", &["BRENT-FEB27", "BRENT"]),
        ("MT5:BTC/USD/BTCUSDT", &["BTC/USD", "BTCUSDT"]),
        ("MT5:WTI-27-FEB.r*2", &["WTI-27-FEB.r"]),
        ("MT5:wti-mar27*2", &["wti-mar27"]),
        // Two names it may be: neither is guessed.
        ("MT5:Wti-Mar27*2", &["Wti", "MAR27USDT"]),
    ] {
        assert_eq!(legs_of(text), legs, "{text}");
    }
    for name in ["MT5:BRENT-FEB27", "MT5:WTI-27-FEB.r", "MT5:BTC/USD"] {
        assert_eq!(detect(name, US), None, "{name}");
    }
}

/// What a terminal lists changes neither text already filed nor arithmetic on its symbols.
#[test]
fn a_terminals_list_changes_no_formula_that_reads_without_it() {
    publish_terminal();
    for filed in [
        // `BRENT-27` is listed too, and only quotes name it.
        "MT5:BRENT-27",
        "MT5:BRENT-27/BINANCE:BTCUSDT",
        "MT5:BRENT-BINANCE:FEB27USDT",
        "MT5:BRENT-(MT5:BRENT+1)",
        "MT5:EURUSD.hours-MT5:GBPUSD.hours",
        // Gone from the list since it was filed.
        "'MT5:BRENT-FEB26'-'MT5:BRENT-MAR26'",
    ] {
        assert_eq!(canonical(filed), filed);
    }
    assert_eq!(legs_of("MT5:BRENT-27"), ["BRENT"]);
    assert_eq!(legs_of("MT5:BRENT-BTCUSDT"), ["BRENT", "BTCUSDT"]);
    assert_eq!(legs_of("MT5:BRENT -FEB27*2"), ["BRENT", "FEB27USDT"]);
}

/// As on TradingView, quotes make a symbol of whatever stands between them.
#[test]
fn a_quoted_symbol_is_one_leg_whatever_it_holds() {
    for (text, filed) in [
        (
            "'MT5:BRENT-27' - 'MT5:BRENT-28'",
            "'MT5:BRENT-27'-'MT5:BRENT-28'",
        ),
        ("'MT5:EURUSD+'+1", "'MT5:EURUSD+'+1"),
        (
            "2*' mt5 : Volatility 75 Index '",
            "2*'MT5:Volatility 75 Index'",
        ),
        // Dropped where the venue's naming reads the symbol whole.
        (
            "'COINBASE:BTC-USD'-'KRAKEN:BTC/USD'",
            "COINBASE:BTC-USD-KRAKEN:BTC/USD",
        ),
        ("'BTCUSDT'/'NASDAQ:AAPL'", "BINANCE:BTCUSDT/ALPACA:AAPL"),
        // A hyphen before a word that is no market is no part of a name here.
        ("'MT5:EURUSD+' - BTC", "'MT5:EURUSD+'-BINANCE:BTCUSDT"),
        ("'COINGECKO:a+b'-100", "'COINGECKO:a+b'-100"),
    ] {
        assert_eq!(canonical(text), filed, "{text}");
        assert_eq!(canonical(filed), filed, "{text}");
        assert!(matches!(detect(text, US), Some(Ok(_))), "{text}");
    }
    // Why it cannot be read is said, not searched for.
    for (text, error) in [
        ("2*'MT5:BRENT-27", FormulaError::Syntax { at: 15 }),
        ("'MT5:BRENT-27' - 'MT5:BR", FormulaError::Syntax { at: 24 }),
        ("'MT5:'*2", FormulaError::Syntax { at: 0 }),
        ("'ALPACA:..'*2", FormulaError::Syntax { at: 0 }),
        ("2*'TIINGO:+'", FormulaError::Syntax { at: 2 }),
        // Either would cut the line of a watchlist written as text.
        ("'MT5:A|B'*2", FormulaError::Syntax { at: 0 }),
        ("'MT5:A,B'*2", FormulaError::Syntax { at: 0 }),
        ("'FORMULA:BTC'*2", FormulaError::Nested),
        (
            "'HKEX:7-0'*2",
            FormulaError::UnknownVenue("HKEX".to_owned()),
        ),
    ] {
        assert_eq!(detect(text, US), Some(Err(error)), "{text}");
    }
    for empty in ["''*2", "' '*2"] {
        assert!(parse(empty, US).is_err(), "{empty}");
    }
    for name in ["'MT5:BRENT-27'", "'MT5:BRENT-27", "rock 'n' roll-x"] {
        assert_eq!(detect(name, US), None, "{name}");
    }
}

/// Any formula reads back from the text it is filed under, whatever the shapes of its symbols
/// and the order of its arithmetic; and no text panics the reader.
#[test]
fn random_formulas_read_back_and_random_text_never_panics() {
    const LEGS: [&str; 28] = [
        "BINANCE:BTCUSDT",
        "BINANCE:ETHUSDT.P",
        "COINBASE:BTC-USD",
        "KRAKEN:BTC/USD",
        "OKX:BTC-USDT-SWAP",
        "KUCOIN:ETH-USDT",
        "GATEIO:ETH_USDT",
        "BITVAVO:BTC-EUR",
        "OANDA:EUR_USD",
        "YAHOO:BRK-B",
        "YAHOO:NOVO-B.CO",
        "YAHOO:BAJAJ-AUTO.NS",
        "YAHOO:BTC-INR",
        "YAHOO:^GSPC",
        "YAHOO:GC=F",
        "YAHOO:EURUSD=X",
        "ALPACA:AAPL",
        "HYPERLIQUID:PURR/USDC",
        "HYPERLIQUID:xyz:SP500",
        "HYPERLIQUID:@107",
        "COINGECKO:wrapped-bitcoin",
        "CRYPTOCAP:TOTAL2",
        "BIQUOTE:EURUSD",
        "BITSTAMP:BTCUSD",
        "MT5:EURUSD.r",
        "'MT5:BRENT-27'",
        "'MT5:EURUSD+'",
        "'MT5:Volatility 75 Index'",
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    fn write(next: &mut impl FnMut(usize) -> usize, depth: usize, out: &mut String) {
        if depth > 3 || next(3) == 0 {
            match next(6) {
                0 => out.push_str(["1", "100", "0.5", "2"][next(4)]),
                _ => out.push_str(LEGS[next(LEGS.len())]),
            }
            return;
        }
        let wrapped = next(3) == 0;
        if wrapped {
            out.push('(');
        }
        write(next, depth + 1, out);
        out.push(' ');
        out.push(['+', '-', '*', '/', '^'][next(5)]);
        out.push(' ');
        write(next, depth + 1, out);
        if wrapped {
            out.push(')');
        }
    }
    let mut read = 0;
    for _ in 0..4_000 {
        let mut text = String::new();
        write(&mut next, 0, &mut text);
        let Ok(formula) = parse(&text, DataSource::Yahoo) else {
            continue;
        };
        read += 1;
        let canonical = formula.canonical();
        let again = parse(&canonical, DataSource::Yahoo).expect(&canonical);
        assert_eq!(again.canonical(), canonical, "{text}");
        assert_eq!(again, formula, "{text} -> {canonical}");
        assert!(!formula.title().is_empty());
    }
    assert!(read > 2_000, "{read}");
    const PIECES: [&str; 21] = [
        "(", ")", "+", "-", "*", "/", "^", ":", " ", ".", "BTC", "USDT", "BINANCE", "FORMULA:",
        "1", "=", "é", "漢", "_", "!", "'",
    ];
    for _ in 0..20_000 {
        let text: String = (0..next(24)).map(|_| PIECES[next(PIECES.len())]).collect();
        let _ = detect(&text, DataSource::Yahoo);
        if let Ok(formula) = parse(&text, DataSource::Yahoo) {
            let canonical = formula.canonical();
            let _ = (formula.title(), parse(&canonical, DataSource::Yahoo));
        }
    }
}

/// A currency pair's day and week are stamped the evening before; they pair with the day and week
/// they trade, not the ones before.
#[test]
fn a_bar_stamped_the_evening_before_belongs_to_the_next_day() {
    const DAY: i64 = 86_400_000;
    const HOUR: i64 = 3_600_000;
    // 2026-11-16 is a Monday.
    let monday = 20_773 * DAY;
    let bar = |open_time: i64, close: f64| Kline {
        open_time,
        close_time: open_time + DAY - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 0.0,
    };
    let formula = parse("YAHOO:AAPL*YAHOO:EURUSD=X", DataSource::Yahoo).unwrap();
    for (timeframe, step) in [(Timeframe::DAY_1, DAY), (Timeframe::WEEK_1, 7 * DAY)] {
        let share = vec![bar(monday, 2.0), bar(monday + step, 3.0)];
        let pair = vec![
            bar(monday - 3 * HOUR, 10.0),
            bar(monday + step - 3 * HOUR, 100.0),
        ];
        let candles = combine(&formula, &[share, pair], timeframe);
        assert_eq!(
            candles
                .iter()
                .map(|c| (c.open_time, c.close))
                .collect::<Vec<_>>(),
            [(monday, 20.0), (monday + step, 300.0)]
        );
    }
}

/// TradingView's week of `(BINANCE:ETHUSDT+BINANCE:SOLUSDT)/BINANCE:BNBUSDT` from 2026-11-30 and
/// the seven days it is made of, read off its chart.
#[test]
fn a_week_rolled_up_from_days_is_tradingviews() {
    const DAY: i64 = 86_400_000;
    let monday = 20_787 * DAY;
    let days = [
        [3.112157951, 3.143216036, 3.10077135, 3.133220363],
        [3.133238391, 3.142126575, 3.067589059, 3.067589059],
        [3.067571388, 3.085627231, 3.063961103, 3.072826476],
        [3.072789396, 3.242198937, 3.072789396, 3.242198937],
        [3.242112562, 3.419611123, 3.222475366, 3.419611123],
        [3.419531686, 3.419531686, 3.208783048, 3.26114365],
        [3.261196839, 3.283273517, 3.256122293, 3.256122293],
    ];
    let candles: Vec<Kline> = days
        .iter()
        .enumerate()
        .map(|(day, [open, high, low, close])| Kline {
            open_time: monday + day as i64 * DAY,
            close_time: monday + (day as i64 + 1) * DAY - 1,
            open: *open,
            high: *high,
            low: *low,
            close: *close,
            volume: 1.0,
        })
        .collect();
    let ratio = formula("BTCUSDT*1");
    let plan = Plan::new(&ratio, Timeframe::WEEK_1);
    let weeks = plan.candles(std::slice::from_ref(&candles));
    assert_eq!(weeks.len(), 1);
    let week = &weeks[0];
    assert_eq!(
        (week.open, week.high, week.low, week.close),
        (3.112157951, 3.419611123, 3.063961103, 3.256122293)
    );
    assert_eq!((week.open_time, week.volume), (monday, 7.0));
    assert_eq!(plan.asked(0), Timeframe::DAY_1);
    // A week that starts on Tuesday lacks Monday, which a venue may stamp the evening before.
    assert_eq!(plan.missing(0, monday, &candles[0]), None);
    let evening = monday - 4 * 3_600_000;
    assert_eq!(
        plan.missing(0, monday, &candles[1]),
        Some((evening, monday + DAY))
    );
    let days = Plan::new(&ratio, Timeframe::DAY_1);
    assert_eq!(days.asked(0), Timeframe::DAY_1);
    assert_eq!(days.missing(0, monday, &candles[1]), None);
}

/// Every spelling of one market a venue's naming reads, bare and with its prefix, stays one market.
#[test]
fn a_venues_spellings_of_one_market_are_not_arithmetic() {
    let mut split = Vec::new();
    for (source, spellings) in crate::market::grammar::pinned::SPELLINGS {
        // A prediction market's ids are never typed; `BTC/USD/X` is no market and does divide.
        let typed = spellings
            .iter()
            .filter(|spelling| !source.is_line_chart() && **spelling != "BTC/USD/X");
        for spelling in typed {
            let prefixed = format!("{}:{spelling}", source.watchlist_slug());
            for text in [(*spelling).to_owned(), prefixed] {
                if matches!(detect(&text, US), Some(Ok(_))) {
                    split.push(text);
                }
            }
        }
    }
    assert!(split.is_empty(), "{split:?}");
    for text in [
        "BINANCE:BTC/USDT.P",
        "BYBIT:btc-usdt.p",
        "BITGET:ETH/USDC.P",
        "SOL/BNB.P",
    ] {
        assert_eq!(detect(text, US), None, "{text}");
    }
    assert_eq!(
        legs_of("BINANCE:ETHUSDT.P/BINANCE:BTCUSDT.P"),
        ["ETHUSDT.P", "BTCUSDT.P"]
    );
    assert_eq!(legs_of("ETHUSDT/BTCUSDT.P"), ["ETHUSDT", "BTCUSDT.P"]);
    assert_eq!(legs_of("TOTAL2/BTC"), ["TOTAL2", "BTCUSDT"]);
}

fn legs_of(text: &str) -> Vec<String> {
    let read = detect(text, US).and_then(Result::ok);
    let read = read.unwrap_or_else(|| panic!("{text} is no formula"));
    read.legs().iter().map(|leg| leg.symbol.clone()).collect()
}

/// A day's last `7h` candle is three hours long: it is not the next day's first one.
#[test]
fn a_candle_cut_short_at_midnight_keeps_its_own_bar() {
    const HOUR: i64 = 3_600_000;
    let at = |open: i64, close: i64| {
        let mut bar = bar(open * HOUR, 2.0, 2.0, 2.0, 2.0, 1.0);
        bar.close_time = close * HOUR - 1;
        bar
    };
    let leg = vec![at(14, 21), at(21, 24), at(24, 31)];
    let both = combine(
        &formula("BTC/ETH"),
        &[leg.clone(), leg],
        Timeframe::parse("7h").unwrap(),
    );
    assert_eq!(
        both.iter()
            .map(|bar| bar.open_time / HOUR)
            .collect::<Vec<_>>(),
        [14, 21, 24]
    );
}

/// The canonical text is the formula: floating point adds and multiplies in the order written.
#[test]
fn the_canonical_text_keeps_the_order_of_the_arithmetic() {
    for text in [
        "BTC+(10000000000000000-10000000000000000)",
        "BTC+(ETH+SOL)",
        "BTC*(ETH/SOL)",
        "BTC*(ETH*SOL)",
        "BTC^(ETH^2)",
        "(BTC^ETH)^2",
    ] {
        let read = formula(text);
        assert_eq!(formula(&read.canonical()), read, "{text}");
    }
    assert_eq!(
        canonical("(BTC+ETH)+SOL"),
        "BINANCE:BTCUSDT+BINANCE:ETHUSDT+BINANCE:SOLUSDT"
    );
}

/// A formula is filed under its canonical text, which must itself be short enough to read.
#[test]
fn a_formula_whose_canonical_text_is_too_long_is_refused() {
    let times = |count: usize| vec!["BTC"; count].join("+");
    let longest = formula(&times(37)).canonical();
    assert!(parse(&format!("FORMULA:{longest}"), US).is_ok());
    assert_eq!(parse(&times(40), US), Err(FormulaError::TooLong));
    assert_eq!(detect(&times(40), US), Some(Err(FormulaError::TooLong)));
}

/// A pair after a venue is one market only where the venue is the whole text's: what stands before
/// it is arithmetic.
#[test]
fn arithmetic_before_a_venue_is_not_taken_for_its_prefix() {
    for (text, leg) in [
        ("1/COINBASE:BTC-USD", "BTC-USD"),
        ("100*KRAKEN:BTC/USD", "BTC/USD"),
        ("2^OKX:BTC-USDT", "BTC-USDT"),
    ] {
        assert_eq!(
            legs_of(text).last().map(String::as_str),
            Some(leg),
            "{text}"
        );
    }
}

#[test]
fn no_symbol_starts_with_a_dot() {
    // Filed as Yahoo Finance's `-X`, `NASDAQ:.X` could not be read back.
    for text in ["BTCUSDT+NASDAQ:.X", "BTCUSDT+.X", "BTCUSDT*.5"] {
        assert!(parse(text, DataSource::Yahoo).is_err(), "{text}");
    }
}

#[test]
fn an_exchange_prefix_spells_its_leg_as_the_symbol_alone_is_spelled() {
    for (text, canonical) in [
        ("TSX:RY/NASDAQ:AAPL", "YAHOO:RY.TO/ALPACA:AAPL"),
        ("TSX:BBD.B-TSXV:DEF", "YAHOO:BBD-B.TO-YAHOO:DEF.V"),
        ("1/tsx:RY.TO", "1/YAHOO:RY.TO"),
    ] {
        assert_eq!(formula(text).canonical(), canonical, "{text}");
    }
}

#[test]
fn a_formula_claims_no_more_of_its_candles_than_its_legs_do() {
    use crate::market::session::SessionMode;
    let formula = DataSource::Formula;
    let hour = Timeframe::HOUR_1;
    assert!(!formula.has_extended_hours("YAHOO:AAPL/BINANCE:BTCUSDT"));
    // Volume where a leg has one to add.
    assert!(!formula.provides_volume("1/YAHOO:EURUSD=X", hour));
    assert!(!formula.provides_volume("CRYPTOCAP:TOTAL-CRYPTOCAP:TOTAL2", hour));
    assert!(formula.provides_volume("YAHOO:EURUSD=X*BINANCE:BTCUSDT", hour));
    // No countdown, bar clock or live price over a market that shuts or answers late.
    let shutting = "BINANCE:BTCUSDT/BIQUOTE:EURUSD";
    assert!(!formula.counts_down_bars_of(shutting));
    assert_eq!(formula.bar_clock(shutting), None);
    assert_eq!(formula.bar_clock("1/OANDA:EUR_USD"), None);
    for symbol in [shutting, "1/CRYPTOCAP:TOTAL"] {
        assert!(
            !formula.bars_are_real_time(symbol, hour, SessionMode::Regular),
            "{symbol}"
        );
    }
    let coins = "BINANCE:ETHUSDT/BINANCE:BTCUSDT";
    assert!(formula.counts_down_bars_of(coins) && formula.bar_clock(coins).is_some());
    assert!(formula.bars_are_real_time(coins, hour, SessionMode::Regular));
}

#[test]
fn a_pair_written_joined_is_spelled_as_its_venue_writes_it() {
    for (text, symbol) in [
        ("COINBASE:BTCUSD", "BTC-USD"),
        ("OKX:ETHUSDT", "ETH-USDT"),
        ("KRAKEN:XBTUSD", "BTC/USD"),
        ("KUCOIN:SOLUSDT", "SOL-USDT"),
        ("GATEIO:PEPEUSDT", "PEPE_USDT"),
        ("BITVAVO:BTCEUR", "BTC-EUR"),
        ("COINBASE:ETHBTC", "ETH-BTC"),
        ("OANDA:EURUSD", "EUR_USD"),
        ("OANDA:SPX500USD", "SPX500_USD"),
        // Venues that join them too, and what is written apart already.
        ("BINANCE:BTCUSDT", "BTCUSDT"),
        ("BYBIT:BTCUSDT.P", "BTCUSDT.P"),
        ("COINBASE:BTC-USD", "BTC-USD"),
        ("OANDA:EUR_USD", "EUR_USD"),
        // A token on its own, though it ends like a pair.
        ("COINBASE:WBTC", "WBTC-USD"),
        ("COINBASE:CBETH", "CBETH-USD"),
        ("COINBASE:PYUSD", "PYUSD-USD"),
        ("KUCOIN:STETH", "STETH-USDT"),
        // TradingView's tickers are pairs: Sonic, Gravity, Curve and Threshold in dollars.
        ("COINBASE:SUSD", "S-USD"),
        ("COINBASE:GUSD", "G-USD"),
        ("COINBASE:CRVUSD", "CRV-USD"),
        ("COINBASE:TUSD", "T-USD"),
        // The same letters are a token where the venue lists it and not that pair.
        ("KUCOIN:TUSD", "TUSD-USDT"),
        ("KRAKEN:AIXBT", "AIXBT/USD"),
        ("KRAKEN:AIXBTUSD", "AIXBT/USD"),
        ("OKX:OKSOL", "OKSOL-USDT"),
        ("GATEIO:龙虾USDT", "龙虾_USDT"),
    ] {
        assert_eq!(legs_of(&format!("{text}*2")), [symbol], "{text}");
    }
    // Coinbase's premium over Binance, as it is typed there.
    assert_eq!(
        legs_of("COINBASE:BTCUSD/BINANCE:BTCUSDT"),
        ["BTC-USD", "BTCUSDT"]
    );
}

/// A venue that writes a separator inside its pairs does not take any word after one: what
/// follows a whole pair, a number or another market is arithmetic.
#[test]
fn arithmetic_after_a_pair_venue_symbol_is_not_part_of_its_name() {
    for (text, symbols) in [
        ("COINBASE:BTCUSD-1", &["BTC-USD"][..]),
        ("coinbase:btcusd-1", &["BTC-USD"]),
        ("COINBASE:BTC-1", &["BTC-USD"]),
        ("KRAKEN:XBTUSD/2", &["BTC/USD"]),
        ("KRAKEN:XBTUSD/ETHUSDT", &["BTC/USD", "ETHUSDT"]),
        ("OKX:BTCUSDT-ETHUSDT", &["BTC-USDT", "ETHUSDT"]),
        ("KUCOIN:ETH-100", &["ETH-USDT"]),
        ("BITVAVO:BTCEUR-AAPL", &["BTC-EUR", "AAPL"]),
        // Money, and a coin after what is no pair yet, are still the quote.
        ("COINBASE:ETH-BTC*2", &["ETH-BTC"]),
        ("COINBASE:CBETH-ETH*2", &["CBETH-ETH"]),
        ("COINBASE:CBETH-USD-1", &["CBETH-USD"]),
    ] {
        assert_eq!(legs_of(text), symbols, "{text}");
    }
    assert_eq!(
        canonical("(COINBASE:BTCUSD-1)*100"),
        "(COINBASE:BTC-USD-1)*100"
    );
}

/// Publishes series of the user's for these tests: `FX_CPI` and `FX_RATE` are values that stand,
/// `FX_GOLD` is candles. The table is the process's, so the codes are these tests' own.
fn own_series() {
    use crate::market::custom::{CustomMarket, set};
    let values = CustomMarket {
        holds_value: true,
        point_in_time: true,
        ..CustomMarket::default()
    };
    set("FX_CPI", values.clone());
    set("FX_RATE", values);
    set(
        "FX_GOLD",
        CustomMarket {
            grid: Grid::UsEquities,
            simulates_orders: true,
            ..CustomMarket::default()
        },
    );
}

fn flat(day: i64, close: f64) -> Kline {
    let at = day * 86_400_000;
    bar(at, close, close, close, close, 1.0)
}

fn closes(text: &str, series: &[Vec<Kline>]) -> Vec<(i64, f64)> {
    combine(&formula(text), series, Timeframe::DAY_1)
        .iter()
        .map(|candle| (candle.open_time / 86_400_000, candle.close))
        .collect()
}

#[test]
fn the_users_own_series_are_markets_of_a_formula() {
    assert_eq!(
        canonical("custom:gold / binance:btcusdt"),
        "CUSTOM:GOLD/BINANCE:BTCUSDT"
    );
    // A field of a series, and two series against each other.
    assert_eq!(
        canonical("CUSTOM:CPI.YOY-CUSTOM:RATE_US"),
        "CUSTOM:CPI.YOY-CUSTOM:RATE_US"
    );
    assert_eq!(canonical("100*custom:cpi"), "100*CUSTOM:CPI");
}

#[test]
fn a_value_stands_until_the_next_and_never_before_its_first() {
    own_series();
    let market = vec![flat(1, 10.0), flat(2, 20.0), flat(3, 30.0), flat(4, 40.0)];
    // Published on the second day and again on the fourth.
    let figure = vec![flat(2, 2.0), flat(4, 4.0)];
    assert_eq!(
        closes(
            "BINANCE:BTCUSDT/CUSTOM:FX_CPI",
            &[market.clone(), figure.clone()]
        ),
        [(2, 10.0), (3, 15.0), (4, 10.0)]
    );
    // Which leg is written first makes no difference to where the bars are.
    assert_eq!(
        closes(
            "CUSTOM:FX_CPI*BINANCE:BTCUSDT",
            &[figure.clone(), market.clone()]
        ),
        [(2, 40.0), (3, 60.0), (4, 160.0)]
    );
    // A standing value is one price for its bar and brings no volume.
    let standing = combine(
        &formula("BINANCE:BTCUSDT/CUSTOM:FX_CPI"),
        &[
            vec![bar(3 * 86_400_000, 10.0, 40.0, 8.0, 20.0, 7.0)],
            figure,
        ],
        Timeframe::DAY_1,
    );
    let candle = &standing[0];
    assert_eq!(
        (candle.open, candle.high, candle.low, candle.close),
        (5.0, 20.0, 4.0, 10.0)
    );
    assert_eq!(candle.volume, 7.0);
    // The user's candles are matched as a market's are: no day without one.
    assert_eq!(
        closes(
            "BINANCE:BTCUSDT/CUSTOM:FX_GOLD",
            &[market, vec![flat(1, 5.0), flat(3, 5.0)]]
        ),
        [(1, 2.0), (3, 6.0)]
    );
}

#[test]
fn values_alone_have_a_bar_wherever_any_of_them_has_one() {
    own_series();
    assert_eq!(
        closes(
            "CUSTOM:FX_CPI-CUSTOM:FX_RATE",
            &[
                vec![flat(1, 10.0), flat(3, 12.0)],
                vec![flat(2, 4.0), flat(4, 5.0)]
            ]
        ),
        [(2, 6.0), (3, 8.0), (4, 7.0)]
    );
}

#[test]
fn a_formula_answers_for_the_users_data_in_it() {
    own_series();
    let source = DataSource::Formula;
    let figures = "CUSTOM:FX_CPI-CUSTOM:FX_RATE";
    let beside_a_coin = "BINANCE:BTCUSDT/CUSTOM:FX_CPI";
    let beside_candles = "CUSTOM:FX_GOLD/BINANCE:BTCUSDT";
    let markets = "BINANCE:ETHUSDT/BINANCE:BTCUSDT";
    assert_eq!(source.own_series(figures), ["FX_CPI", "FX_RATE"]);
    assert!(source.own_series(markets).is_empty());
    for own in [figures, beside_a_coin, beside_candles] {
        assert!(source.reads_own_data(own), "{own}");
        assert!(source.restates_history(own), "{own}");
    }
    assert!(!source.restates_history(markets));
    assert_eq!(source.series_of_values(figures), Some(true));
    assert!(source.holds_last_value(figures));
    assert_eq!(source.series_of_values(beside_a_coin), Some(false));
    assert!(source.is_point_in_time(beside_a_coin));
    assert!(!source.is_point_in_time(beside_candles));
    assert!(source.simulates_orders(beside_candles));
    assert!(source.simulates_orders(markets));
    assert!(!source.simulates_orders(beside_a_coin));
    // A value that stands keeps no hours: the formula keeps those of the legs that make bars.
    assert_eq!(source.market_grid(beside_a_coin), Grid::Utc);
    assert_eq!(source.market_grid(beside_candles), Grid::UsEquities);
}

#[test]
fn a_formula_over_a_terminals_history_reads_the_terminal() {
    let source = DataSource::Formula;
    assert!(source.reads_terminal("MT5:EURUSD/MT5:GBPUSD"));
    assert!(source.reads_terminal("BINANCE:BTCUSDT/MT5:EURUSD"));
    assert!(!source.reads_terminal("BINANCE:ETHUSDT/BINANCE:BTCUSDT"));
    assert!(DataSource::MetaTrader.reads_terminal("EURUSD"));
    assert!(!DataSource::Binance.reads_terminal("BTCUSDT"));
}

mod spans;

/// Some exchanges number their pools after a tag of their own: the number is part of the id, and
/// a space takes it away. A pool's address is no tag, so what follows one is arithmetic.
#[test]
fn a_numbered_pool_is_one_market_and_an_address_less_a_number_is_a_formula() {
    for text in [
        "DEXSCREENER:pcs-1",
        "DEXSCREENER:liquidswap-82",
        "DEXSCREENER:near/refv1-4512",
    ] {
        assert_eq!(detect(text, US), None, "{text}");
    }
    for text in [
        "DEXSCREENER:pcs - 1",
        "DEXSCREENER:Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE-100",
        "DEXSCREENER:solana/Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE-100",
        "DEXSCREENER:ethereum/0x88e6a0c2ddd26feeb64f039a2c41296fcb3f5640-100",
    ] {
        assert!(
            matches!(detect(text, US), Some(Ok(formula)) if formula.is_arithmetic()),
            "{text}"
        );
    }
}

/// dxFeed writes a pair and a statistic of one market with a slash, a venue after a colon and a
/// future with a leading slash: none of them is a formula.
#[test]
fn a_dxfeed_id_with_a_slash_is_one_market() {
    for text in [
        "DXFEED:EUR/USD",
        "DXFEED:BTC/USD:CXDXF",
        "DXFEED:/ES:XCME",
        "DXFEED:$TOP10L/Q",
    ] {
        let id = text.strip_prefix("DXFEED:").unwrap_or_default();
        assert_eq!(
            crate::market::venue::resolve(text, DataSource::Alpaca),
            Some((DataSource::DxFeed, id.to_owned())),
            "{text}"
        );
        assert_eq!(detect(text, US), None, "{text}");
    }
}
