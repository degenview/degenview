//! Every intraday bar of a formula is the same span of time from each of its legs.

use super::*;
use crate::calendar::days_from_civil;
use crate::market::custom::{CustomMarket, set};
use crate::market::session::forex;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

fn frame(text: &str) -> Timeframe {
    Timeframe::parse(text).expect(text)
}

/// 2026-12-`day` at `hour:minute` UTC. New York is five hours behind.
fn at(day: i64, hour: i64, minute: i64) -> i64 {
    days_from_civil(2026, 12, day) * DAY_MS + hour * HOUR_MS + minute * MINUTE_MS
}

/// Candles of `length` one after another from `from` until `to`, the prices told by `price`.
fn run(from: i64, to: i64, length: i64, price: impl Fn(i64) -> f64) -> Vec<Kline> {
    (from..to)
        .step_by(length as usize)
        .map(|open_time| Kline {
            open_time,
            close_time: open_time + length - 1,
            open: price(open_time),
            high: price(open_time) + 3.0,
            low: price(open_time) - 3.0,
            close: price(open_time + length),
            volume: 1.0,
        })
        .collect()
}

/// #1314: the hour of a share opens on the half, a coin's on the hour.
#[test]
fn a_shares_hour_is_divided_by_the_same_hour_of_a_coin() {
    let ratio = formula("YAHOO:AAPL-BINANCE:BTCUSDT");
    let plan = Plan::new(&ratio, Timeframe::HOUR_1);
    // Yahoo keeps the share's hours for longer than its half hours.
    assert_eq!(
        (plan.asked(0), plan.asked(1)),
        (Timeframe::HOUR_1, frame("30m"))
    );
    let price = |t_ms: i64| ((t_ms - at(10, 0, 0)) / MINUTE_MS) as f64;
    let mut share = run(at(10, 14, 30), at(10, 20, 30), HOUR_MS, price);
    share.extend(run(at(10, 20, 30), at(10, 21, 0), HOUR_MS / 2, price));
    let coin = run(at(10, 0, 0), at(11, 0, 0), HOUR_MS / 2, price);
    let bars = plan.candles(&[share, coin]);
    let opens: Vec<i64> = (14..=20).map(|hour| at(10, hour, 30)).collect();
    assert_eq!(
        bars.iter().map(|bar| bar.open_time).collect::<Vec<_>>(),
        opens
    );
    for bar in &bars {
        // The prices tell the time: no difference is the same moment.
        assert_eq!((bar.open, bar.close), (0.0, 0.0), "{}", bar.open_time);
        assert_eq!(
            bar.volume,
            if bar.open_time == opens[6] { 2.0 } else { 3.0 }
        );
    }
    // The last is the half hour before the close.
    assert_eq!(bars[6].close_time, at(10, 21, 0) - 1);
}

#[test]
fn each_leg_is_asked_for_what_its_bars_can_be_made_of() {
    for (text, timeframe, asked) in [
        // One market's hours, whoever serves them.
        ("BINANCE:BTCUSDT/COINBASE:ETH-USD", "1h", ["1h", "1h"]),
        ("YAHOO:AAPL/ALPACA:MSFT", "45m", ["45m", "45m"]),
        ("OANDA:EUR_USD/OANDA:GBP_USD", "4h", ["4h", "4h"]),
        // A share against what never shuts while it trades.
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "30m", ["30m", "30m"]),
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "45m", ["45m", "15m"]),
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "7m", ["7m", "1m"]),
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "4h", ["4h", "30m"]),
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "24h", ["24h", "30m"]),
        ("YAHOO:AAPL/OANDA:EUR_USD", "1h", ["1h", "30m"]),
        ("YAHOO:AAPL/YAHOO:GC=F", "1h", ["1h", "30m"]),
        // `^VIX` is calculated all through a share's session, and shuts at a quarter past.
        ("YAHOO:SPY/YAHOO:^VIX", "1h", ["1h", "15m"]),
        ("BINANCE:BTCUSDT/YAHOO:ZC=F", "1h", ["5m", "1h"]),
        ("VCI:FPT/BINANCE:BTCUSDT", "1h", ["1h", "15m"]),
        ("BINANCE:BTCUSDT/YAHOO:GC=F", "1h", ["1h", "1h"]),
        // One shuts while the other trades: both in the shorter candles.
        ("YAHOO:AAPL/YAHOO:DCAM.PA", "1h", ["30m", "30m"]),
        ("YAHOO:AAPL/YAHOO:SHOP.TO", "1h", ["30m", "30m"]),
        ("YAHOO:AAPL/OANDA:SPX500_USD", "1h", ["30m", "30m"]),
        ("BINANCE:BTCUSDT/OANDA:SPX500_USD", "4h", ["1h", "1h"]),
        ("BINANCE:BTCUSDT/OANDA:SPX500_USD", "1h", ["1h", "1h"]),
        // Gold rests for an hour a day, when no exchange is open.
        ("YAHOO:AAPL/OANDA:XAU_USD", "1h", ["1h", "30m"]),
        ("COINGECKO:bitcoin/OANDA:XAU_USD", "4h", ["1h", "4h"]),
        ("OANDA:XAU_USD/COINGECKO:bitcoin", "4h", ["4h", "1h"]),
        ("OANDA:EUR_USD/OANDA:XAU_USD", "4h", ["1h", "4h"]),
        ("OANDA:XAU_USD/OANDA:EUR_USD", "4h", ["4h", "1h"]),
        ("BIQUOTE:XAUUSD/BIQUOTE:XAGUSD", "4h", ["4h", "4h"]),
        ("BIQUOTE:UKOIL/BIQUOTE:USOIL", "4h", ["1h", "1h"]),
        ("OANDA:EUR_USD/BINANCE:BTCUSDT", "4h", ["4h", "1h"]),
        ("OANDA:EUR_USD/BINANCE:BTCUSDT", "1h", ["1h", "1h"]),
        // Days and longer are not cut on hours.
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "1D", ["1D", "1D"]),
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "1W", ["1D", "1D"]),
    ] {
        let formula = formula(text);
        let plan = Plan::new(&formula, frame(timeframe));
        assert_eq!(
            [plan.asked(0), plan.asked(1)],
            asked.map(frame),
            "{text} {timeframe}"
        );
    }
    let ratio = formula("YAHOO:AAPL/BINANCE:BTCUSDT");
    let plan = Plan::new(&ratio, Timeframe::HOUR_4);
    assert_eq!((plan.count(0, 10), plan.count(1, 10)), (10, 11 * 8));
}

/// Candles that end where a market shuts are no use where a leg has none so short, or where a bar
/// would take hundreds of them.
#[test]
fn a_leg_is_asked_for_candles_it_has() {
    // Candles of four hours of the user's own, on the UTC clock.
    set(
        "SPANS_FUND",
        CustomMarket {
            candles: Some(Timeframe::HOUR_4),
            ..CustomMarket::default()
        },
    );
    for (text, timeframe, asked) in [
        // Tiingo's shortest are half hours. Grains pause and shut on five minutes, but every bar of
        // theirs starts on the hour.
        ("TIINGO:eurusd/YAHOO:ZC=F", "30m", ["30m", "30m"]),
        ("TIINGO:eurusd/YAHOO:ZC=F", "1h", ["30m", "1h"]),
        ("TIINGO:eurusd/TIINGO:xauusd", "1h", ["1h", "1h"]),
        ("TIINGO:eurusd/OANDA:XAU_USD", "30m", ["30m", "30m"]),
        // Every bar starts at the same moment, so the chart's own length serves.
        // Oanda's four hours count from 17:00 New York.
        ("CUSTOM:SPANS_FUND/OANDA:EUR_USD", "4h", ["1h", "4h"]),
        ("CUSTOM:SPANS_FUND/BINANCE:BTCUSDT", "4h", ["4h", "4h"]),
        // A share's do not: nothing the leg has can be put beside them.
        ("CUSTOM:SPANS_FUND/YAHOO:AAPL", "4h", ["30m", "4h"]),
        // Moscow opens at ten to ten.
        ("MOEX:SBER/BINANCE:BTCUSDT", "1h", ["1h", "5m"]),
        ("MOEX:SBER/BINANCE:BTCUSDT", "2h", ["2h", "5m"]),
        ("MOEX:SBER/BINANCE:BTCUSDT", "4h", ["4h", "10m"]),
        ("MOEX:SBER/BINANCE:BTCUSDT", "12h", ["12h", "30m"]),
        ("MOEX:SBER/OANDA:XAU_USD", "1h", ["1h", "5m"]),
        ("BINANCE:BTCUSDT/YAHOO:ZC=F", "12h", ["30m", "12h"]),
        ("MOEX:SBER/TIINGO:eurusd", "1h", ["1h", "30m"]),
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "12h", ["12h", "30m"]),
        // More than usual, where nothing between them and the bar itself fits.
        ("YAHOO:AAPL/BINANCE:BTCUSDT", "23h", ["23h", "30m"]),
        ("OANDA:EUR_USD/BINANCE:BTCUSDT", "185m", ["185m", "5m"]),
    ] {
        let formula = formula(text);
        let plan = Plan::new(&formula, frame(timeframe));
        assert_eq!(
            [plan.asked(0), plan.asked(1)],
            asked.map(frame),
            "{text} {timeframe}"
        );
    }
}

/// Half hours of a currency beside Moscow, which opens within one: the first is part of the bar all
/// the same.
#[test]
fn a_candle_longer_than_the_step_is_read_where_a_market_opens_in_it() {
    let formula = formula("MOEX:SBER/TIINGO:eurusd");
    let plan = Plan::new(&formula, Timeframe::HOUR_1);
    let days = at(8, 0, 0)..at(9, 0, 0);
    let open: Vec<i64> = days
        .clone()
        .step_by(5 * MINUTE_MS as usize)
        .filter(|t_ms| schedule("MOEX:SBER", *t_ms))
        .collect();
    let first = open[0];
    assert_ne!(first % (HOUR_MS / 2), 0, "it opens within a half hour");
    let hours: BTreeSet<i64> = open.iter().map(|t_ms| t_ms - t_ms % HOUR_MS).collect();
    let share: Vec<Kline> = hours
        .iter()
        .flat_map(|hour| run(*hour, hour + 1, HOUR_MS, |_| 2.0))
        .collect();
    let currency = run(days.start, days.end, HOUR_MS / 2, |_| 1.0);
    let opens: BTreeSet<i64> = plan
        .candles(&[share, currency])
        .iter()
        .map(|bar| bar.open_time)
        .collect();
    assert_eq!(opens, hours);
}

/// A market of the test below: its id, and when it trades.
type Market = (&'static str, fn(i64) -> bool);

fn grid(market: &str) -> Grid {
    let formula = parse(&format!("{market}*2"), DataSource::Yahoo).expect(market);
    let leg = &formula.legs()[0];
    leg.source.market_grid(&leg.symbol)
}

fn schedule(market: &str, t_ms: i64) -> bool {
    let formula = parse(&format!("{market}*2"), DataSource::Yahoo).expect(market);
    let leg = &formula.legs()[0];
    leg.source
        .schedule(&leg.symbol)
        .expect(market)
        .is_open(t_ms)
}

const MARKETS: [Market; 16] = [
    ("BINANCE:BTCUSDT", |_| true),
    ("OANDA:EUR_USD", forex::is_open),
    ("YAHOO:EURUSD=X", |t_ms| Grid::Forex.trades_at(t_ms)),
    ("YAHOO:GC=F", |t_ms| Grid::Globex.trades_at(t_ms)),
    ("YAHOO:ZC=F", |t_ms| Grid::Grains.trades_at(t_ms)),
    ("YAHOO:AAPL", |t_ms| Grid::UsEquities.is_trading(t_ms)),
    ("YAHOO:SHOP.TO", |t_ms| Grid::Toronto.is_trading(t_ms)),
    ("YAHOO:^VIX", |t_ms| Grid::CboeFull.is_trading(t_ms)),
    ("YAHOO:DCAM.PA", |t_ms| schedule("YAHOO:DCAM.PA", t_ms)),
    ("YAHOO:2222.SR", |t_ms| schedule("YAHOO:2222.SR", t_ms)),
    ("YAHOO:ECOPETROL.CL", |t_ms| {
        schedule("YAHOO:ECOPETROL.CL", t_ms)
    }),
    ("VCI:FPT", |t_ms| schedule("VCI:FPT", t_ms)),
    ("MOEX:SBER", |t_ms| schedule("MOEX:SBER", t_ms)),
    ("OANDA:XAU_USD", |t_ms| Grid::Globex.trades_at(t_ms)),
    // Hours this crate does not know: here with no rest in the day, or with one of three hours.
    ("OANDA:SPX500_USD", |t_ms| {
        Grid::Globex.trades_at(t_ms) || Grid::Globex.trades_at(t_ms - HOUR_MS)
    }),
    ("OANDA:BCO_USD", |t_ms| {
        (0..3).all(|hours| Grid::Globex.trades_at(t_ms - hours * HOUR_MS))
    }),
];

/// Every pair of markets with hours of their own, over weeks with a clock change in Europe but not
/// yet in New York, New York's own, and Thanksgiving with its half day. Each price is the time it
/// was made at, so a formula that subtracts one leg from the other is zero at a bar's open and at
/// its close where both legs start and end there together.
#[test]
fn every_bar_is_the_same_span_of_time_from_each_leg() {
    const TICK_MS: i64 = 5 * MINUTE_MS;
    let start = days_from_civil(2026, 10, 26) * DAY_MS;
    let ticks: Vec<i64> = [(0, 14), (28, 35)]
        .iter()
        .flat_map(|(from, to)| {
            (start + from * DAY_MS..start + to * DAY_MS).step_by(TICK_MS as usize)
        })
        .collect();
    let price = |t_ms: i64| ((t_ms - start) / MINUTE_MS) as f64;
    let open: Vec<Vec<i64>> = MARKETS
        .iter()
        .map(|(_, trades)| ticks.iter().copied().filter(|t_ms| trades(*t_ms)).collect())
        .collect();
    // A leg's candles as its venue sends them, cut on the leg's own grid.
    let sent: RefCell<HashMap<(usize, Timeframe), Vec<Kline>>> = RefCell::default();
    let candles = |market: usize, timeframe: Timeframe| {
        sent.borrow_mut()
            .entry((market, timeframe))
            .or_insert_with(|| {
                let grid = grid(MARKETS[market].0);
                let mut made: Vec<Kline> = Vec::new();
                for &t_ms in &open[market] {
                    let bucket = grid.bucket_start_ms(timeframe, t_ms);
                    let (from, to) = (price(t_ms), price(t_ms + TICK_MS));
                    let tick = Kline {
                        open_time: bucket,
                        close_time: grid.next_bucket_start_ms(timeframe, t_ms) - 1,
                        open: from,
                        high: to,
                        low: from,
                        close: to,
                        volume: 1.0,
                    };
                    match made.last_mut() {
                        Some(last) if last.open_time == bucket => last.absorb(&tick),
                        _ => made.push(tick),
                    }
                }
                made
            })
            .clone()
    };
    let mut wrong = Vec::new();
    let (mut checked, mut loose) = (0, 0);
    for first in 0..MARKETS.len() {
        for second in first + 1..MARKETS.len() {
            let text = format!("{} - {}", MARKETS[first].0, MARKETS[second].0);
            let formula = formula(&text);
            let common: BTreeSet<i64> = open[first]
                .iter()
                .copied()
                .filter(|t_ms| open[second].binary_search(t_ms).is_ok())
                .collect();
            let kept = DataSource::Formula.market_grid(&formula.canonical());
            for timeframe in ["45m", "1h", "185m", "4h"].map(frame) {
                let plan = Plan::new(&formula, timeframe);
                // Where the candles are longer than the step, a bar in which a market opens or
                // shuts may hold as much more of the other.
                let made_of = [plan.asked(0), plan.asked(1)]
                    .into_iter()
                    .filter(|asked| *asked != timeframe)
                    .map(Timeframe::nominal_ms)
                    .max()
                    .filter(|length| *length > plan.step_ms);
                loose += usize::from(made_of.is_some());
                let most = made_of.map_or(0.0, |ms| (ms / MINUTE_MS) as f64);
                let bars = plan.candles(&[
                    candles(first, plan.asked(0)),
                    candles(second, plan.asked(1)),
                ]);
                // A bar wherever both trade, and nowhere else.
                let expected: BTreeSet<i64> = common
                    .iter()
                    .map(|t_ms| kept.bucket_start_ms(timeframe, *t_ms))
                    .collect();
                let opens: BTreeSet<i64> = bars.iter().map(|bar| bar.open_time).collect();
                let apart = bars
                    .iter()
                    .filter(|bar| bar.open.abs().max(bar.close.abs()) > most)
                    .count();
                if opens != expected || opens.len() != bars.len() || apart > 0 {
                    wrong.push(format!(
                        "{text} {timeframe}: {} bars for {}, {apart} of two spans",
                        bars.len(),
                        expected.len()
                    ));
                }
                checked += bars.len();
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(checked > 10_000, "{checked}");
    // Four hours beside Moscow or grains, and nothing else.
    assert!((1..=29).contains(&loose), "{loose}");
}

/// Seven minutes start over at the open for a share and at midnight for a coin.
#[test]
fn minutes_that_do_not_divide_the_half_hour_are_the_same_too() {
    let ratio = formula("YAHOO:AAPL-BINANCE:BTCUSDT");
    let price = |t_ms: i64| ((t_ms - at(10, 0, 0)) / MINUTE_MS) as f64;
    for (minutes, bars_a_day, last) in [(7, 56, 5), (45, 9, 30)] {
        let plan = Plan::new(&ratio, frame(&format!("{minutes}m")));
        let length = minutes * MINUTE_MS;
        let close = at(10, 21, 0);
        let mut share = run(at(10, 14, 30), close - last * MINUTE_MS, length, price);
        share.extend(run(
            close - last * MINUTE_MS,
            close,
            last * MINUTE_MS,
            price,
        ));
        let coin = run(
            at(10, 0, 0),
            at(11, 0, 0),
            plan.asked(1).nominal_ms(),
            price,
        );
        let bars = plan.candles(&[share.clone(), coin]);
        assert_eq!(bars.len(), bars_a_day, "{minutes}m");
        for (bar, own) in bars.iter().zip(&share) {
            assert_eq!(bar.open_time, own.open_time);
            assert_eq!((bar.open, bar.close), (0.0, 0.0), "{minutes}m");
        }
    }
}

/// A value of the user's stands from when it was published, on the share's bars as on any: one
/// from after the close is not read in the bar that closed before it.
#[test]
fn a_value_that_stands_is_read_in_no_bar_that_ends_before_it() {
    set(
        "SPANS_CPI",
        CustomMarket {
            holds_value: true,
            ..CustomMarket::default()
        },
    );
    let ratio = formula("YAHOO:AAPL*CUSTOM:SPANS_CPI");
    let plan = Plan::new(&ratio, frame("2h"));
    assert_eq!((plan.asked(0), plan.asked(1)), (frame("2h"), frame("30m")));
    let share: Vec<Kline> = [10, 11]
        .iter()
        .flat_map(|day| run(at(*day, 14, 30), at(*day, 21, 0), 2 * HOUR_MS, |_| 1.0))
        .collect();
    let value = |t_ms: i64, value: f64| run(t_ms, t_ms + 1, HOUR_MS / 2, |_| value);
    let values = [
        // Before the open, in a bar, after the close.
        value(at(10, 14, 0), 2.0),
        value(at(10, 17, 0), 3.0),
        value(at(10, 21, 0), 4.0),
    ]
    .concat();
    let closes: Vec<f64> = plan
        .candles(&[share, values])
        .iter()
        .map(|bar| bar.close)
        .collect();
    assert_eq!(closes, [2.0, 3.0, 3.0, 3.0, 4.0, 4.0, 4.0, 4.0]);
}

/// The same of three legs, whichever of them shuts first, and of a series of the user's kept in a
/// zone half an hour off the others.
#[test]
fn three_legs_are_read_in_the_same_span() {
    static INDIA: crate::market::bucket::ZoneRules = crate::market::bucket::ZoneRules {
        name: "Asia/Kolkata",
        // The sun's time in Calcutta, to the second, until 1870.
        first_offset_ms: 21_208_000,
        changes: &[(-3_155_694_808_000, 5 * HOUR_MS + HOUR_MS / 2)],
        week_starts_sunday: false,
        intraday_from_ms: 0,
    };
    set(
        "SPANS_INDIA",
        CustomMarket {
            grid: Grid::Zoned(&INDIA),
            holds_value: true,
            ..CustomMarket::default()
        },
    );
    let asked = |text: &str, timeframe: &str| -> Vec<Timeframe> {
        let formula = formula(text);
        let plan = Plan::new(&formula, frame(timeframe));
        (0..formula.legs().len()).map(|i| plan.asked(i)).collect()
    };
    let frames = |texts: &[&str]| texts.iter().map(|text| frame(text)).collect::<Vec<_>>();
    assert_eq!(
        asked("YAHOO:AAPL/BINANCE:BTCUSDT*OANDA:EUR_USD", "1h"),
        frames(&["1h", "30m", "30m"])
    );
    assert_eq!(
        asked("YAHOO:AAPL/YAHOO:DCAM.PA*BINANCE:BTCUSDT", "4h"),
        frames(&["30m", "30m", "30m"])
    );
    // Only the value is cut on its own clock, and nobody else is asked for less because of it.
    assert_eq!(
        asked("BINANCE:BTCUSDT/OANDA:EUR_USD*CUSTOM:SPANS_INDIA", "4h"),
        frames(&["1h", "4h", "30m"])
    );
    assert_eq!(
        asked("BINANCE:BTCUSDT*CUSTOM:SPANS_INDIA", "1h"),
        frames(&["1h", "30m"])
    );

    // Each price is its time. The day's hours in New York and Paris have two in common.
    let price = |t_ms: i64| ((t_ms - at(10, 0, 0)) / MINUTE_MS) as f64;
    let formula = formula("YAHOO:AAPL+YAHOO:DCAM.PA-BINANCE:BTCUSDT*2");
    let plan = Plan::new(&formula, Timeframe::HOUR_1);
    let half = HOUR_MS / 2;
    let bars = plan.candles(&[
        run(at(10, 14, 30), at(10, 21, 0), half, price),
        run(at(10, 8, 0), at(10, 16, 30), half, price),
        run(at(10, 0, 0), at(11, 0, 0), half, price),
    ]);
    assert_eq!(bars.len(), 2);
    for bar in bars {
        assert_eq!((bar.open, bar.close), (0.0, 0.0), "{}", bar.open_time);
    }
}

/// With nothing but values of the user's there is a bar wherever one came, as long as the chart's
/// also outside the hours of a leg that has some.
#[test]
fn values_alone_make_whole_bars_at_any_time() {
    let values = |grid| CustomMarket {
        grid,
        holds_value: true,
        ..CustomMarket::default()
    };
    set("SPANS_LATE", values(Grid::Utc));
    set("SPANS_DAY", values(Grid::UsEquities));
    let formula = formula("CUSTOM:SPANS_LATE*CUSTOM:SPANS_DAY");
    let plan = Plan::new(&formula, Timeframe::HOUR_1);
    let point = |t_ms: i64, value: f64| run(t_ms, t_ms + 1, MINUTE_MS, move |_| value);
    let bars = plan.candles(&[
        [point(at(10, 15, 40), 2.0), point(at(10, 23, 0), 3.0)].concat(),
        point(at(10, 15, 30), 10.0),
    ]);
    let closes: Vec<f64> = bars.iter().map(|bar| bar.close).collect();
    assert_eq!(closes, [20.0, 30.0]);
    for bar in &bars {
        assert!(bar.close_time >= bar.open_time + HOUR_MS / 2 - 1, "{bar:?}");
    }
    assert_eq!(bars[0].open_time, at(10, 15, 30));
}

#[test]
fn a_range_that_ends_inside_a_bar_reaches_for_all_of_it() {
    let ratio = formula("YAHOO:AAPL/BINANCE:BTCUSDT");
    let plan = Plan::new(&ratio, Timeframe::HOUR_1);
    let (from, to) = (at(10, 14, 30), at(10, 17, 0));
    assert_eq!(plan.reach(0, from, to), (from, to));
    assert_eq!(plan.reach(1, from, to), (from, at(10, 17, 30)));
    assert_eq!(
        plan.reach(1, from, at(10, 17, 30)),
        (from, at(10, 17, 30)),
        "a bar opens there"
    );
    assert_eq!(plan.reach(1, 0, i64::MAX), (0, i64::MAX));
    // The coin's candles start half an hour into the bar from 14:30.
    let coin = run(at(10, 15, 0), at(10, 16, 0), HOUR_MS / 2, |_| 1.0);
    assert_eq!(plan.missing(1, from, &coin[0]), Some((from, at(10, 15, 0))));
    assert_eq!(plan.missing(1, at(10, 15, 30), &coin[0]), None);
    assert_eq!(plan.missing(0, from, &coin[0]), None);
}
