use super::*;
use crate::calendar::days_from_civil;
use crate::market::formula::{Plan, parse};
use crate::market::session::forex;
use crate::{DataSource, Timeframe};

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;

fn hours(market: &str) -> Hours {
    let formula = parse(&format!("{market}*2"), DataSource::Yahoo).expect(market);
    Hours::of(&formula.legs()[0])
}

const MARKETS: [&str; 15] = [
    "YAHOO:AAPL",
    "YAHOO:SHOP.TO",
    "YAHOO:DCAM.PA",
    "YAHOO:2222.SR",
    "YAHOO:ECOPETROL.CL",
    "YAHOO:^VIX",
    "YAHOO:GC=F",
    "YAHOO:ZC=F",
    "YAHOO:EURUSD=X",
    "VCI:FPT",
    "MOEX:SBER",
    "OANDA:EUR_USD",
    "OANDA:XAU_USD",
    "TIINGO:xauusd",
    "BINANCE:BTCUSDT",
];

/// Whether `hours` is open at each five minutes of 2026.
fn year(hours: Hours) -> Vec<bool> {
    let (from, to) = (days_from_civil(2026, 1, 1), days_from_civil(2027, 1, 1));
    (from * DAY_MS..to * DAY_MS)
        .step_by(5 * MINUTE_MS as usize)
        .map(|t_ms| match hours.open {
            Open::Weekdays => forex::is_open(t_ms),
            _ => hours.trades_at(t_ms),
        })
        .collect()
}

/// Walks every session of a year: a market said to trade through another's is open all of each
/// one, or none of it.
#[test]
fn a_market_that_spans_anothers_hours_never_opens_or_shuts_in_them() {
    let years: Vec<(Hours, Vec<bool>)> = MARKETS
        .iter()
        .map(|market| (hours(market), year(hours(market))))
        .collect();
    let mut spanned = 0;
    for ((wide, open), market) in years.iter().zip(MARKETS) {
        for ((narrow, sessions), other) in years.iter().zip(MARKETS) {
            if !narrow.are_known() || !wide.spans(*narrow) {
                continue;
            }
            spanned += 1;
            for at in 1..sessions.len() {
                if sessions[at - 1] && sessions[at] {
                    assert_eq!(open[at - 1], open[at], "{market} in {other}, step {at}");
                }
            }
        }
    }
    assert!(spanned > 30, "{spanned}");
}

/// The shorter candles are only good if no open, shut or bar falls inside one.
#[test]
fn nothing_opens_shuts_or_starts_a_bar_inside_a_step() {
    let steps: Vec<i64> = MARKETS
        .iter()
        .map(|market| hours(market).step_ms() / MINUTE_MS)
        .collect();
    assert_eq!(
        steps,
        [30, 30, 30, 60, 30, 15, 60, 5, 60, 15, 5, 60, 60, 60, 60]
    );
    for market in MARKETS {
        let hours = hours(market);
        let step = hours.step_ms();
        let per_step = (step / (5 * MINUTE_MS)) as usize;
        for (at, open) in year(hours).chunks(per_step).enumerate() {
            assert!(
                open.iter().all(|other| *other == open[0]),
                "{market}, step {at}"
            );
        }
        let start = days_from_civil(2026, 1, 1) * DAY_MS;
        for timeframe in [Timeframe::HOUR_1, Timeframe::HOUR_4] {
            for t_ms in (start..start + 365 * DAY_MS).step_by(7 * 3_600_000) {
                let bar = hours.grid().bucket_start_ms(timeframe, t_ms);
                assert_eq!(bar.rem_euclid(step), 0, "{market} {timeframe} {t_ms}");
            }
        }
    }
}

#[test]
fn hours_that_are_not_known_are_no_other_markets() {
    for index in ["OANDA:SPX500_USD", "TIINGO:us30usd", "BIQUOTE:US500"] {
        assert!(!hours(index).are_known(), "{index}");
        assert!(!hours(index).spans(hours("YAHOO:AAPL")), "{index}");
        assert!(!hours(index).same(hours("YAHOO:AAPL")), "{index}");
    }
    // Biquote's Brent rests from 22:00 to 01:00 UTC, its other oil for one hour of those.
    assert!(!hours("BIQUOTE:UKOIL").same(hours("BIQUOTE:USOIL")));
    assert!(!hours("BIQUOTE:US500").same(hours("OANDA:SPX500_USD")));
    assert!(!hours("TIINGO:us30usd").same(hours("TIINGO:eurusd")));
    assert!(hours("BINANCE:BTCUSDT").spans(hours("YAHOO:AAPL")));
    assert!(hours("OANDA:EUR_USD").spans(hours("YAHOO:AAPL")));
    // `^VIX` is shut after New York's half day, when Toronto still trades.
    assert!(hours("YAHOO:^VIX").spans(hours("YAHOO:AAPL")));
    assert!(!hours("YAHOO:^VIX").spans(hours("YAHOO:SHOP.TO")));
    assert!(hours("OANDA:EUR_USD").same(hours("OANDA:GBP_USD")));
    assert!(hours("BINANCE:BTCUSDT").same(hours("COINBASE:ETH-USD")));
    assert!(hours("YAHOO:AAPL").same(hours("ALPACA:MSFT")));
    assert!(hours("TIINGO:eurusd").are_known());
    assert!(hours("TIINGO:eurusd").same(hours("TIINGO:gbpusd")));
    // The same clock, but other days off and half days.
    let (new_york, toronto) = (hours("YAHOO:AAPL"), hours("YAHOO:SHOP.TO"));
    assert!(!new_york.same(toronto));
    assert!(new_york.cut_like(toronto));
}

/// A terminal tells no hours. Its currency pairs keep one another's, as every provider's do, so a
/// chart of two asks it for no shorter candles; nothing is taken as known of its other symbols.
#[test]
fn the_currency_pairs_of_one_terminal_keep_the_same_hours() {
    use crate::market::metatrader::{Kind, TerminalMarket, publish_markets};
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
        ]
        .map(|(name, kind, base)| (name.to_owned(), market(kind, base))),
    );
    let asked = |text: &str| {
        let formula = parse(text, DataSource::Yahoo).expect(text);
        let plan = Plan::new(&formula, Timeframe::HOUR_4);
        [plan.asked(0), plan.asked(1)]
    };
    assert_eq!(
        asked("MT5:EURUSD.hours/MT5:GBPUSD.hours"),
        [Timeframe::HOUR_4; 2]
    );
    let euro = hours("MT5:EURUSD.hours");
    for other in ["XAUUSD", "XAGUSD", "US500", "AAPL"] {
        let hours = hours(&format!("MT5:{other}.hours"));
        assert!(!hours.are_known() && !hours.same(euro), "{other}");
        let text = format!("MT5:{other}.hours/MT5:EURUSD.hours");
        assert_eq!(asked(&text), [Timeframe::HOUR_1; 2], "{other}");
    }
    assert_eq!(
        asked("MT5:EURUSD.hours/BINANCE:BTCUSDT"),
        [Timeframe::HOUR_1; 2]
    );
    assert!(hours("MT5:BTCUSD.hours").spans(hours("YAHOO:AAPL")));
}

/// Gold rests for an hour a day, whoever quotes it and whichever day they cut it on.
#[test]
fn a_metal_keeps_the_hours_of_a_globex_future() {
    // Biquote's gold, 2026-12-18 to 21: shut from Friday 22:00 to Sunday 23:00 UTC, and on Monday
    // from 22:00 to 23:00.
    let at = |day: i64, hour: i64| (days_from_civil(2026, 12, day) * 24 + hour) * 3_600_000;
    for gold in [
        "BIQUOTE:XAUUSD",
        "OANDA:XAU_USD",
        "TIINGO:xauusd",
        "TWELVEDATA:XAU/USD",
    ] {
        let gold = hours(gold);
        for (day, hour, open) in [
            (18, 21, true),
            (18, 22, false),
            (20, 22, false),
            (20, 23, true),
            (21, 21, true),
            (21, 22, false),
            (21, 23, true),
        ] {
            assert_eq!(gold.trades_at(at(day, hour)), open, "{day} {hour} {gold:?}");
        }
        assert!(gold.spans(hours("YAHOO:AAPL")), "{gold:?}");
        assert!(gold.spans(hours("YAHOO:GC=F")), "{gold:?}");
        assert!(hours("YAHOO:GC=F").spans(gold), "{gold:?}");
        assert!(hours("OANDA:EUR_USD").spans(gold), "{gold:?}");
        assert!(!gold.spans(hours("OANDA:EUR_USD")), "{gold:?}");
    }
    assert!(hours("BIQUOTE:XAUUSD").same(hours("OANDA:XAG_USD")));
    assert!(hours("TIINGO:xauusd").cut_like(hours("TIINGO:eurusd")));
    // A dealer of the bazaar shuts for the night.
    for shop in ["BIQUOTE:XAUUSD_HRM", "BIQUOTE:USDTRY_HKN"] {
        assert!(!hours(shop).are_known(), "{shop}");
        assert!(!hours(shop).spans(hours("YAHOO:AAPL")), "{shop}");
    }
}
