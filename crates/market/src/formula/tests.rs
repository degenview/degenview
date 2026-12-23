use crate::error::{ErrorKind, ProviderError};
use crate::ports::fakes::Rig;
use crate::venue::candles::CandleRequest;
use crate::venue::quotes::QuoteRequest;
use crate::venues::Venues;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::custom::{CustomMarket, set};
use degenview_market_core::market::quote::{OwnReading, SourceQuote};
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};

const DAY: i64 = 86_400_000;

fn bar(day: i64, close: f64) -> Kline {
    Kline {
        open_time: day * DAY,
        close_time: day * DAY + DAY - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

fn ratio() -> VenueSymbol {
    VenueSymbol::new(DataSource::Formula, "BTCUSDT/ETHUSDT")
}

fn rig() -> Rig {
    let rig = Rig::new();
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok(vec![bar(1, 10.0), bar(2, 20.0), bar(3, 40.0)]),
    );
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Ok(vec![bar(1, 5.0), bar(2, 5.0), bar(3, 8.0)]),
    );
    rig
}

#[test]
fn candles_are_made_from_the_legs_and_cut_to_the_count() {
    let rig = rig();
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 2))
        .unwrap();
    assert_eq!(
        candles.iter().map(|c| c.close).collect::<Vec<_>>(),
        [4.0, 5.0]
    );
    let mut asked = rig.legs.asked();
    asked.sort();
    // Legs that have the bars in common are asked once each.
    assert_eq!(asked, ["BINANCE:BTCUSDT 1d 100", "BINANCE:ETHUSDT 1d 100"]);
}

#[test]
fn a_legs_failure_is_the_formulas() {
    let rig = rig();
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Err(ProviderError::new(
            DataSource::Binance,
            ErrorKind::RateLimited,
        )),
    );
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let error = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 3))
        .unwrap_err();
    assert!(error.is_rate_limited());
}

#[test]
fn a_leg_with_no_time_range_has_nothing_older() {
    let rig = rig();
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Err(ProviderError::new(
            DataSource::Binance,
            ErrorKind::NoTimeRange,
        )),
    );
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            DAY,
            3,
        ))
        .unwrap();
    assert!(candles.is_empty());
}

#[test]
fn a_price_is_the_newest_day_against_the_one_before() {
    let rig = rig();
    let venues = Venues::new(&rig.context());
    let requests = [
        QuoteRequest::plain(DataSource::Formula, "BTCUSDT/ETHUSDT"),
        QuoteRequest::plain(DataSource::Formula, "BTCUSDT*2"),
        QuoteRequest::plain(DataSource::Formula, "not+a+(formula"),
    ];
    let outcome = venues
        .venue(DataSource::Formula)
        .quotes()
        .unwrap()
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome;
    let ratio = outcome.quotes["BINANCE:BTCUSDT/BINANCE:ETHUSDT"].clone();
    assert_eq!((ratio.price, ratio.previous_day_price), (5.0, Some(4.0)));
    assert_eq!(outcome.quotes["BINANCE:BTCUSDT*2"].price, 80.0);
    assert_eq!(outcome.rejected.len(), 1);
    // Bitcoin, in both, is asked once.
    assert_eq!(rig.legs.asked().len(), 2);
}

#[test]
fn a_market_still_trading_is_paged_back_to_where_a_shut_one_ended() {
    let rig = Rig::new();
    // The share's last day is the third; the coin has traded for longer since than is asked of
    // a leg at first.
    rig.legs.answer(
        "YAHOO:AAPL",
        Ok((1..=3).map(|day| bar(day, 100.0)).collect()),
    );
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok((1..=150).map(|day| bar(day, 10.0)).collect()),
    );
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "YAHOO:AAPL/BTCUSDT");
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 3))
        .unwrap();
    assert_eq!(
        candles
            .iter()
            .map(|c| c.open_time / DAY)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(rig.legs.asked().len(), 3);
}

/// A share trades a fifth of a coin's hours, so as many candles of each have few in common.
#[test]
fn the_leg_that_reaches_back_least_is_asked_until_the_count_is_met() {
    let rig = Rig::new();
    rig.legs.answer(
        "YAHOO:AAPL",
        Ok((1..=8).map(|day| bar(day * 5, 100.0)).collect()),
    );
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok((1..=40).map(|day| bar(day, 10.0)).collect()),
    );
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "YAHOO:AAPL/BTCUSDT");
    let days = |request: &CandleRequest<'_>| {
        let candles = venues.venue(DataSource::Formula).candles().fetch(request);
        candles
            .unwrap()
            .iter()
            .map(|c| c.open_time / DAY)
            .collect::<Vec<_>>()
    };
    let latest = CandleRequest::latest(&symbol, Timeframe::DAY_1, 4);
    assert_eq!(days(&latest), [25, 30, 35, 40]);
    // A page of older history fills the same way.
    let older = CandleRequest::between(&symbol, Timeframe::DAY_1, 0, 25 * DAY, 4);
    assert_eq!(days(&older), [5, 10, 15, 20]);
    // And where the legs have no more, the formula has what they have in common.
    let all = CandleRequest::latest(&symbol, Timeframe::DAY_1, 20);
    assert_eq!(days(&all).len(), 8);
}

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
/// Thursday 2026-12-10, a day New York is five hours behind UTC.
const THURSDAY: i64 = 20_797 * DAY;

/// Candles one after another from `from` until `to`, in minutes of [`THURSDAY`]. Each price is
/// the minute it was made at, and the volume one.
fn candles_of(minutes: i64, from: i64, to: i64) -> Vec<Kline> {
    (from..to)
        .step_by(minutes as usize)
        .map(|minute| Kline {
            open_time: THURSDAY + minute * MINUTE,
            close_time: THURSDAY + (minute + minutes) * MINUTE - 1,
            open: minute as f64,
            high: (minute + minutes) as f64,
            low: minute as f64,
            close: (minute + minutes) as f64,
            volume: 1.0,
        })
        .collect()
}

/// A share's session, 14:30 to 21:00 UTC, as Yahoo cuts its hours: the last is a half.
fn share_hours() -> Vec<Kline> {
    let mut hours = candles_of(60, 14 * 60 + 30, 20 * 60 + 30);
    hours.extend(candles_of(30, 20 * 60 + 30, 21 * 60));
    hours
}

/// The share's price less the coin's: zero where both are of the same minute.
fn spread() -> VenueSymbol {
    VenueSymbol::new(DataSource::Formula, "YAHOO:AAPL-BTCUSDT")
}

/// When each candle opens, as hours and minutes of [`THURSDAY`], and that both legs' prices in it
/// are of the same time.
fn opens(candles: &[Kline]) -> Vec<(i64, i64)> {
    candles
        .iter()
        .map(|candle| {
            assert_eq!((candle.open, candle.close), (0.0, 0.0));
            let minute = (candle.open_time - THURSDAY) / MINUTE;
            (minute.div_euclid(60), minute.rem_euclid(60))
        })
        .collect()
}

/// The coin's hours are made of its half hours, cut where the share's are and paged back to the
/// share's close.
#[test]
fn a_shares_hours_are_joined_with_the_same_hours_of_a_coin() {
    let rig = Rig::new();
    rig.legs.answer("YAHOO:AAPL", Ok(share_hours()));
    // Three days on from the close.
    rig.legs
        .answer("BINANCE:BTCUSDT", Ok(candles_of(30, 0, 4 * 24 * 60)));
    let venues = Venues::new(&rig.context());
    let symbol = spread();
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 4))
        .unwrap();
    assert_eq!(opens(&candles), [(17, 30), (18, 30), (19, 30), (20, 30)]);
    assert_eq!(candles[3].close_time, THURSDAY + 21 * HOUR - 1);
    let mut asked = rig.legs.asked();
    asked.sort();
    assert_eq!(
        asked,
        [
            "BINANCE:BTCUSDT 30m 10",
            "BINANCE:BTCUSDT 30m 100",
            "YAHOO:AAPL 1h 100",
        ]
    );
}

/// The first bar a request cuts short is asked for whole, and left out where that fails or the
/// leg's venue only gives its newest candles: the next older page ends where the bar after it
/// opens, and brings it.
#[test]
fn a_first_hour_a_leg_sent_half_of_is_completed() {
    for (rest, expected) in [
        (None, vec![(18, 30), (19, 30), (20, 30)]),
        (Some(ErrorKind::RateLimited), vec![(19, 30), (20, 30)]),
        (Some(ErrorKind::NoTimeRange), vec![(19, 30), (20, 30)]),
    ] {
        let rig = Rig::new();
        rig.legs.answer("YAHOO:AAPL", Ok(share_hours()));
        rig.legs
            .answer("BINANCE:BTCUSDT", Ok(candles_of(30, 0, 21 * 60)));
        // Its newest candles start at 19:00, in the middle of the share's hour.
        rig.legs.hold_from("BINANCE:BTCUSDT", THURSDAY + 19 * HOUR);
        if let Some(kind) = rest {
            rig.legs.fail_ranges(
                "BINANCE:BTCUSDT",
                ProviderError::new(DataSource::Binance, kind),
            );
        }
        let venues = Venues::new(&rig.context());
        let symbol = spread();
        let candles = venues
            .venue(DataSource::Formula)
            .candles()
            .fetch(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 3))
            .unwrap();
        assert_eq!(opens(&candles), expected);
    }
}

/// Pages of history that end where the last one began meet with no bar cut or missing, and a range
/// that ends inside a bar has all of it.
#[test]
fn pages_and_ranges_hold_whole_hours() {
    let rig = Rig::new();
    rig.legs.answer("YAHOO:AAPL", Ok(share_hours()));
    rig.legs
        .answer("BINANCE:BTCUSDT", Ok(candles_of(30, 0, 24 * 60)));
    let venues = Venues::new(&rig.context());
    let symbol = spread();
    let page = |start_ms: i64, end_ms: i64, max: usize| {
        let request = CandleRequest::between(&symbol, Timeframe::HOUR_1, start_ms, end_ms, max);
        let candles = venues.venue(DataSource::Formula).candles().fetch(&request);
        opens(&candles.unwrap())
    };
    let end = THURSDAY + 21 * HOUR;
    assert_eq!(page(0, end, 3), [(18, 30), (19, 30), (20, 30)]);
    let half = 30 * MINUTE;
    assert_eq!(
        page(0, THURSDAY + 18 * HOUR + half, 3),
        [(15, 30), (16, 30), (17, 30)]
    );
    assert_eq!(page(0, THURSDAY + 15 * HOUR + half, 3), [(14, 30)]);
    assert_eq!(
        page(THURSDAY + 16 * HOUR, THURSDAY + 18 * HOUR, 9),
        [(16, 30), (17, 30)]
    );
}

/// New York and Paris trade together for two hours: both are asked for half hours, and a bar
/// that reaches past the shut of one ends there for both.
#[test]
fn two_exchanges_are_joined_while_both_are_open() {
    let rig = Rig::new();
    rig.legs
        .answer("YAHOO:AAPL", Ok(candles_of(30, 14 * 60 + 30, 21 * 60)));
    rig.legs
        .answer("YAHOO:DCAM.PA", Ok(candles_of(30, 8 * 60, 16 * 60 + 30)));
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "YAHOO:AAPL-YAHOO:DCAM.PA");
    let fetch = |timeframe: &str| {
        let timeframe = Timeframe::parse(timeframe).unwrap();
        let request = CandleRequest::latest(&symbol, timeframe, 10);
        let candles = venues.venue(DataSource::Formula).candles().fetch(&request);
        candles.unwrap()
    };
    assert_eq!(opens(&fetch("1h")), [(14, 30), (15, 30)]);
    let bar = &fetch("4h")[..];
    assert_eq!(opens(bar), [(14, 30)]);
    assert_eq!(bar[0].volume, 8.0, "four half hours of each");
    assert!(rig.legs.asked().iter().all(|asked| asked.contains(" 30m ")));
}

/// A page that fails while topping up costs no bar already made; with none made it is the answer,
/// since an empty page would end the history.
#[test]
fn a_failed_top_up_keeps_the_bars_there_are() {
    let rig = Rig::new();
    rig.legs.answer(
        "YAHOO:AAPL",
        Ok((1..=40).map(|day| bar(day * 5, 100.0)).collect()),
    );
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok((1..=200).map(|day| bar(day, 10.0)).collect()),
    );
    rig.legs.fail_ranges(
        "BINANCE:BTCUSDT",
        ProviderError::new(DataSource::Binance, ErrorKind::RateLimited),
    );
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "YAHOO:AAPL/BTCUSDT");
    let fetch =
        |request: &CandleRequest<'_>| venues.venue(DataSource::Formula).candles().fetch(request);
    let some = fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 100)).unwrap();
    assert!(!some.is_empty() && some.len() < 100);
    // Nothing in common below day 5.
    let none = CandleRequest::between(&symbol, Timeframe::DAY_1, 0, 5 * DAY, 4);
    rig.legs.answer("YAHOO:AAPL", Ok(vec![bar(1, 1.0)]));
    rig.legs.answer("BINANCE:BTCUSDT", Ok(vec![bar(3, 1.0)]));
    assert!(fetch(&none).unwrap_err().is_rate_limited());
}

/// Days from Monday 2026-11-16 on.
fn day_after_monday(day: i64, close: f64) -> Kline {
    bar(20_773 + day, close)
}

#[test]
fn a_week_is_the_formulas_days_rolled_up() {
    let rig = Rig::new();
    // Their ratio peaks on a day neither leg's week would show: 10/1, then 12/6.
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok([8.0, 10.0, 12.0, 9.0]
            .into_iter()
            .enumerate()
            .map(|(day, close)| day_after_monday(day as i64, close))
            .collect()),
    );
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Ok([4.0, 1.0, 6.0, 3.0]
            .into_iter()
            .enumerate()
            .map(|(day, close)| day_after_monday(day as i64, close))
            .collect()),
    );
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let weeks = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::WEEK_1, 1))
        .unwrap();
    assert_eq!(weeks.len(), 1);
    let week = &weeks[0];
    assert_eq!(week.open_time, 20_773 * DAY);
    assert_eq!(
        (week.open, week.high, week.low, week.close, week.volume),
        (2.0, 10.0, 2.0, 3.0, 8.0)
    );
    // Each leg is asked for its days, once: never for its weeks, and for nothing older.
    let mut asked = rig.legs.asked();
    asked.sort();
    assert_eq!(asked, ["BINANCE:BTCUSDT 1d 100", "BINANCE:ETHUSDT 1d 100"]);
}

#[test]
fn a_first_week_a_leg_sent_part_of_is_completed() {
    let rig = Rig::new();
    for leg in ["BINANCE:BTCUSDT", "BINANCE:ETHUSDT"] {
        rig.legs.answer(
            leg,
            Ok((0..5)
                .map(|day| day_after_monday(day, 10.0 + day as f64))
                .collect()),
        );
    }
    // Its newest candles start on Wednesday; Monday and Tuesday are only had by asking.
    rig.legs.hold_from("BINANCE:ETHUSDT", 20_775 * DAY);
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let weeks = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::WEEK_1, 5))
        .unwrap();
    assert_eq!(weeks.len(), 1);
    assert_eq!((weeks[0].volume, weeks[0].open_time), (10.0, 20_773 * DAY));
}

/// A venue that gives its newest candles only may leave the oldest week with a few of its days: it
/// stays, as leaving it out would leave no year at all. An hour is not told from a whole one, so it
/// goes.
#[test]
fn part_of_a_week_stays_where_a_venue_keeps_nothing_older_and_part_of_an_hour_does_not() {
    let rig = Rig::new();
    let days = |from: i64| Ok((from..12).map(|day| day_after_monday(day, 10.0)).collect());
    rig.legs.answer("BINANCE:BTCUSDT", days(0));
    rig.legs.answer("BINANCE:ETHUSDT", days(2));
    let newest_only = || ProviderError::new(DataSource::Binance, ErrorKind::NoTimeRange);
    rig.legs.fail_ranges("BINANCE:ETHUSDT", newest_only());
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let request = CandleRequest::latest(&symbol, Timeframe::WEEK_1, 5);
    let weeks = venues.venue(DataSource::Formula).candles().fetch(&request);
    let opens: Vec<i64> = weeks.unwrap().iter().map(|week| week.open_time).collect();
    assert_eq!(opens, [20_773 * DAY, 20_780 * DAY]);

    let rig = Rig::new();
    // Two hours of the share's, and only the second half of the first from the coin.
    let from = 17 * 60 + 30;
    rig.legs
        .answer("YAHOO:AAPL", Ok(candles_of(60, from, from + 120)));
    rig.legs
        .answer("BINANCE:BTCUSDT", Ok(candles_of(30, from + 30, 24 * 60)));
    rig.legs.fail_ranges("BINANCE:BTCUSDT", newest_only());
    let venues = Venues::new(&rig.context());
    let symbol = spread();
    let request = CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5);
    let hours = venues.venue(DataSource::Formula).candles().fetch(&request);
    let opens: Vec<i64> = hours.unwrap().iter().map(|hour| hour.open_time).collect();
    assert_eq!(opens, [THURSDAY + (from + 60) * MINUTE]);
}

#[test]
fn a_range_from_a_week_takes_the_day_stamped_the_evening_before_it() {
    let rig = Rig::new();
    for leg in ["BINANCE:BTCUSDT", "BINANCE:ETHUSDT"] {
        // Days stamped 21:00 the evening before, as a currency pair's are.
        rig.legs.answer(
            leg,
            Ok((0..5)
                .map(|day| {
                    let mut bar = day_after_monday(day, 10.0);
                    bar.open_time -= 3 * 3_600_000;
                    bar
                })
                .collect()),
        );
    }
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let weeks = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::between(
            &symbol,
            Timeframe::WEEK_1,
            20_773 * DAY,
            20_780 * DAY,
            5,
        ))
        .unwrap();
    assert_eq!(weeks.len(), 1);
    assert_eq!(weeks[0].volume, 10.0);
}

#[test]
fn a_venue_that_keeps_no_older_days_ends_at_a_whole_week() {
    let rig = Rig::new();
    // Kraken's 720 days, the first of them a Wednesday.
    let first = 20_775 - 7 * 103;
    for leg in ["KRAKEN:BTC/USD", "KRAKEN:ETH/USD"] {
        rig.legs.answer(
            leg,
            Ok((0..720).map(|day| bar(first + day, 10.0)).collect()),
        );
    }
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "KRAKEN:BTC/USD/KRAKEN:ETH/USD");
    let weeks = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::WEEK_1, 300))
        .unwrap();
    assert_eq!(weeks[0].open_time, (20_773 - 7 * 102) * DAY);
    // Nothing older is asked for.
    assert_eq!(rig.legs.asked().len(), 2);
}

/// Two legs stamped differently make a bar stamped at the bucket's start, which may be where the
/// range ends: it is not part of it, and does not push out the one that is.
#[test]
fn a_bar_stamped_at_the_end_of_a_range_is_not_in_it() {
    let rig = Rig::new();
    for (leg, evening) in [("BINANCE:BTCUSDT", 3), ("BINANCE:ETHUSDT", 2)] {
        rig.legs.answer(
            leg,
            Ok((10..13)
                .map(|day| {
                    let mut bar = bar(day, day as f64);
                    bar.open_time -= evening * HOUR;
                    bar
                })
                .collect()),
        );
    }
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            12 * DAY,
            1,
        ))
        .unwrap();
    assert_eq!(
        candles.iter().map(|c| c.open_time).collect::<Vec<_>>(),
        [11 * DAY]
    );
}

/// A series of values and one of candles of the user's, with codes of these tests' own.
fn own_series() {
    set(
        "VX_CPI",
        CustomMarket {
            holds_value: true,
            ..CustomMarket::default()
        },
    );
}

fn newest(known_day: i64, value: f64) -> SourceQuote {
    SourceQuote {
        price: value,
        timestamp_ms: Some(known_day * DAY),
        ..SourceQuote::default()
    }
}

#[test]
fn a_value_standing_since_before_a_range_is_found() {
    own_series();
    let rig = Rig::new();
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok((1..=40).map(|day| bar(day, 100.0)).collect()),
    );
    rig.legs.answer("CUSTOM:VX_CPI", Ok(vec![bar(2, 4.0)]));
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "BINANCE:BTCUSDT/CUSTOM:VX_CPI");
    let candles = venues.venue(DataSource::Formula).candles();
    let closes = |request: &CandleRequest<'_>| -> Vec<f64> {
        candles
            .fetch(request)
            .unwrap()
            .iter()
            .map(|candle| candle.close)
            .collect()
    };
    // A page of older history long after the only value.
    let page = CandleRequest::between(&symbol, Timeframe::DAY_1, 20 * DAY, 25 * DAY, 5);
    assert_eq!(closes(&page), [25.0; 5]);
    // The newest candles: the value's age does not drag the market back to it.
    let latest = CandleRequest::latest(&symbol, Timeframe::DAY_1, 10);
    assert_eq!(closes(&latest), [25.0; 10]);
    let newest_asked = rig
        .legs
        .asked()
        .iter()
        .filter(|asked| asked.starts_with("BINANCE:"))
        .count();
    assert_eq!(newest_asked, 2, "one request per formula request");
}

#[test]
fn a_price_says_which_of_the_users_values_made_it() {
    own_series();
    let rig = rig();
    rig.legs.answer("CUSTOM:VX_CPI", Ok(vec![bar(1, 2.0)]));
    // The series is imported into while the price is made: it is made again.
    rig.legs
        .answer_own("VX_CPI", vec![newest(1, 2.0), newest(3, 4.0)]);
    let venues = Venues::new(&rig.context());
    let requests = [
        QuoteRequest::plain(DataSource::Formula, "BINANCE:BTCUSDT/CUSTOM:VX_CPI"),
        QuoteRequest::plain(DataSource::Formula, "BTCUSDT/ETHUSDT"),
    ];
    let outcome = venues
        .venue(DataSource::Formula)
        .quotes()
        .unwrap()
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome;
    let own = &outcome.quotes["BINANCE:BTCUSDT/CUSTOM:VX_CPI"];
    assert_eq!(own.price, 20.0);
    assert_eq!(
        own.own,
        [OwnReading {
            series: "VX_CPI".to_owned(),
            known_ms: 3 * DAY,
            value: 4.0,
        }]
    );
    let series_reads = rig
        .legs
        .asked()
        .iter()
        .filter(|asked| asked.starts_with("CUSTOM:"))
        .count();
    assert_eq!(series_reads, 2);
    assert!(
        outcome.quotes["BINANCE:BTCUSDT/BINANCE:ETHUSDT"]
            .own
            .is_empty()
    );
}
