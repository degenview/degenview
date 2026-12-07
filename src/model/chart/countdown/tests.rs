use super::*;
use crate::model::chart::kind::ChartGroup;
use degenview_market_core::TimeUnit;
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::market::bucket::{bucket_start_ms, next_bucket_start_ms};

fn utc(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> i64 {
    days_from_civil(year, month, day) * DAY_MS
        + hour * HOUR_MS
        + minute * MINUTE_MS
        + second * SECOND_MS
}

fn candle(timeframe: Timeframe, at_ms: i64) -> Kline {
    let open_time = bucket_start_ms(timeframe, at_ms);
    Kline {
        open_time,
        close_time: next_bucket_start_ms(timeframe, open_time) - 1,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 1.0,
    }
}

fn input<'a>(timeframe: Timeframe, newest: Option<&'a Kline>, now_ms: i64) -> CountdownInput<'a> {
    CountdownInput {
        chart_type: ChartType::Candles,
        source: DataSource::Binance,
        symbol: "BTCUSDT",
        timeframe,
        newest,
        now_ms,
        data_age_ms: Some(1_000),
        refresh_ms: 5_000,
        replay: false,
        said_open: false,
    }
}

fn remaining(timeframe: Timeframe, now_ms: i64) -> Option<i64> {
    let newest = candle(timeframe, now_ms);
    Countdown::resolve(&input(timeframe, Some(&newest), now_ms)).map(|count| count.remaining_ms)
}

#[test]
fn a_bar_under_an_hour_reads_minutes_and_seconds() {
    assert_eq!(format(9 * SECOND_MS), "00:09");
    assert_eq!(format(45 * SECOND_MS), "00:45");
    assert_eq!(format(4 * MINUTE_MS + 32 * SECOND_MS), "04:32");
    assert_eq!(format(HOUR_MS - 1), "59:59");
}

#[test]
fn seconds_count_down_to_zero_and_never_below() {
    assert_eq!(format(1_999), "00:01");
    assert_eq!(format(1_000), "00:01");
    assert_eq!(format(999), "00:00");
    assert_eq!(format(0), "00:00");
    assert_eq!(format(-5_000), "00:00");
    assert_eq!(format(i64::MIN), "00:00");
}

#[test]
fn a_bar_under_a_day_reads_hours_too() {
    assert_eq!(format(HOUR_MS), "01:00:00");
    assert_eq!(format(HOUR_MS + 24 * MINUTE_MS), "01:24:00");
    assert_eq!(format(3 * HOUR_MS + 42 * MINUTE_MS), "03:42:00");
    // TradingView on a daily bar, 2 h 36 min 39 s from the close.
    assert_eq!(
        format(2 * HOUR_MS + 36 * MINUTE_MS + 39 * SECOND_MS),
        "02:36:39"
    );
    assert_eq!(format(DAY_MS - 1), "23:59:59");
}

#[test]
fn a_bar_of_a_day_or_more_reads_days_and_hours_rounded_up() {
    assert_eq!(format(DAY_MS), "1d 0h");
    assert_eq!(format(2 * DAY_MS + 14 * HOUR_MS), "2d 14h");
    assert_eq!(format(18 * DAY_MS + 6 * HOUR_MS), "18d 6h");
    // TradingView on a weekly bar, 4 days 2 h 36 min from the close, and a monthly one.
    let left = 4 * DAY_MS + 2 * HOUR_MS + 36 * MINUTE_MS + 40 * SECOND_MS;
    assert_eq!(format(left), "4d 3h");
    assert_eq!(format(5 * DAY_MS + 2 * HOUR_MS + 36 * MINUTE_MS), "5d 3h");
    assert_eq!(format(i64::MAX), format(i64::MAX));
}

#[test]
fn the_text_changes_where_the_next_repaint_is_asked() {
    for remaining in [
        1,
        999,
        1_000,
        1_001,
        61_500,
        HOUR_MS,
        DAY_MS - 1,
        DAY_MS,
        DAY_MS + 1,
        3 * DAY_MS + 2 * HOUR_MS + 36 * MINUTE_MS,
    ] {
        let wait = next_repaint(remaining).as_millis() as i64;
        assert!(wait >= 1, "{remaining}");
        assert_eq!(
            format(remaining - wait + 1),
            format(remaining),
            "the text holds until just before the repaint ({remaining})"
        );
        if remaining < SECOND_MS {
            // The last second: the next text is the next bar's, and the repaint is asked for the
            // moment after the close.
            assert!(wait > remaining, "{remaining}");
        } else {
            assert_ne!(
                format(remaining - wait),
                format(remaining),
                "and is different at it ({remaining})"
            );
        }
    }
    assert_eq!(next_repaint(-3), Duration::from_millis(1));
}

#[test]
fn every_timeframe_closes_where_the_bucket_grid_does() {
    let now = utc(2026, 11, 25, 21, 23, 20) + 400;
    assert_eq!(remaining(Timeframe::MINUTE_5, now), Some(99_600));
    assert_eq!(remaining(Timeframe::MINUTE_1, now), Some(39_600));
    assert_eq!(
        remaining(Timeframe::HOUR_1, now),
        Some(36 * MINUTE_MS + 39_600)
    );
    // TradingView at the same moment: a daily bar `02:36:39`, a weekly one `4d 3h`, a monthly
    // one `5d 3h`.
    let day = remaining(Timeframe::DAY_1, now).expect("daily");
    assert_eq!(format(day), "02:36:39");
    let week = remaining(Timeframe::WEEK_1, now).expect("weekly");
    assert_eq!(format(week), "4d 3h");
    let month = remaining(Timeframe::MONTH_1, now).expect("monthly");
    assert_eq!(format(month), "5d 3h");
}

#[test]
fn months_close_on_their_own_length_and_the_year_turns() {
    let february = utc(2028, 2, 10, 0, 0, 0);
    assert_eq!(
        remaining(Timeframe::MONTH_1, february),
        Some(utc(2028, 3, 1, 0, 0, 0) - february),
        "a leap February has 29 days"
    );
    let december = utc(2026, 12, 31, 23, 0, 0);
    assert_eq!(remaining(Timeframe::MONTH_1, december), Some(HOUR_MS));
    assert_eq!(remaining(Timeframe::YEAR_1, december), Some(HOUR_MS));
    let quarter = utc(2026, 11, 25, 0, 0, 0);
    assert_eq!(
        remaining(Timeframe::new(3, TimeUnit::Month).expect("3M"), quarter),
        Some(utc(2027, 1, 1, 0, 0, 0) - quarter)
    );
}

#[test]
fn a_week_closes_on_monday_midnight_utc() {
    let wednesday = utc(2026, 11, 25, 12, 0, 0);
    assert_eq!(
        remaining(Timeframe::WEEK_1, wednesday),
        Some(utc(2026, 11, 30, 0, 0, 0) - wednesday)
    );
}

#[test]
fn an_intraday_bar_is_cut_short_at_midnight() {
    let timeframe = Timeframe::new(22, TimeUnit::Minute).expect("22m");
    // The last bucket of the day opens at 23:50 and closes at midnight.
    let late = utc(2026, 11, 25, 23, 55, 0);
    assert_eq!(remaining(timeframe, late), Some(5 * MINUTE_MS));
}

#[test]
fn the_count_is_exact_at_a_close_and_just_after_it() {
    let close = utc(2026, 11, 25, 21, 25, 0);
    assert_eq!(remaining(Timeframe::MINUTE_5, close - 1), Some(1));
    assert_eq!(
        remaining(Timeframe::MINUTE_5, close),
        Some(5 * MINUTE_MS - 1),
        "the next bar opens at the close, with just under its length left"
    );
}

#[test]
fn the_count_rolls_over_before_the_next_candle_arrives() {
    let timeframe = Timeframe::MINUTE_5;
    let behind = candle(timeframe, utc(2026, 11, 25, 21, 20, 0));
    let now = utc(2026, 11, 25, 21, 25, 3);
    let count = Countdown::resolve(&input(timeframe, Some(&behind), now)).expect("counts");
    assert_eq!(count.remaining_ms, 5 * MINUTE_MS - 3 * SECOND_MS);
    assert_eq!(count.close_ms, utc(2026, 11, 25, 21, 30, 0));
}

#[test]
fn a_market_with_no_trade_in_the_bar_still_counts() {
    let timeframe = Timeframe::MINUTE_1;
    let quiet = candle(timeframe, utc(2026, 11, 25, 20, 0, 0));
    let now = utc(2026, 11, 25, 21, 25, 30);
    assert!(Countdown::resolve(&input(timeframe, Some(&quiet), now)).is_some());
}

#[test]
fn the_count_is_a_function_of_the_clock_alone() {
    let timeframe = Timeframe::MINUTE_5;
    let newest = candle(timeframe, utc(2026, 11, 25, 21, 20, 0));
    let at =
        |now| Countdown::resolve(&input(timeframe, Some(&newest), now)).map(|c| c.remaining_ms);
    let start = utc(2026, 11, 25, 21, 21, 0);
    // A missed frame, a sleep and a clock set back change nothing but the instant asked about.
    assert_eq!(at(start), Some(4 * MINUTE_MS));
    assert_eq!(at(start + 90 * SECOND_MS), Some(150 * SECOND_MS));
    assert_eq!(at(start), Some(4 * MINUTE_MS));
}

#[test]
fn a_provider_off_the_grid_shows_nothing() {
    let timeframe = Timeframe::MINUTE_5;
    let now = utc(2026, 11, 25, 21, 23, 0);
    let mut newest = candle(timeframe, now);
    newest.close_time += 60_000;
    assert_eq!(
        Countdown::resolve(&input(timeframe, Some(&newest), now)),
        None
    );
    newest.close_time -= 60_000 - 999;
    assert!(Countdown::resolve(&input(timeframe, Some(&newest), now)).is_some());
}

#[test]
fn nothing_loaded_stale_or_replayed_shows_nothing() {
    let timeframe = Timeframe::MINUTE_5;
    let now = utc(2026, 11, 25, 21, 23, 0);
    let newest = candle(timeframe, now);
    let show = |change: &dyn Fn(&mut CountdownInput)| {
        let mut data = input(timeframe, Some(&newest), now);
        change(&mut data);
        Countdown::resolve(&data)
    };
    assert!(show(&|_| {}).is_some());
    assert_eq!(show(&|data| data.newest = None), None, "no candles");
    assert_eq!(show(&|data| data.replay = true), None, "a replay");
    assert_eq!(
        show(&|data| data.data_age_ms = None),
        None,
        "nothing ever arrived"
    );
    assert!(show(&|data| data.data_age_ms = Some(-1_000)).is_some());
    assert_eq!(
        show(&|data| data.data_age_ms = Some(-3_600_000)),
        None,
        "a clock set back an hour"
    );
    assert!(show(&|data| data.data_age_ms = Some(14_999)).is_some());
    assert_eq!(
        show(&|data| data.data_age_ms = Some(15_001)),
        None,
        "three refreshes without an answer"
    );
}

#[test]
fn a_slow_source_is_given_its_own_time_to_answer() {
    let timeframe = Timeframe::HOUR_1;
    let now = utc(2026, 11, 25, 21, 23, 0);
    let newest = candle(timeframe, now);
    let mut data = input(timeframe, Some(&newest), now);
    data.source = DataSource::Kraken;
    data.refresh_ms = 15_000;
    data.data_age_ms = Some(40_000);
    assert!(Countdown::resolve(&data).is_some());
    data.data_age_ms = Some(46_000);
    assert_eq!(Countdown::resolve(&data), None);
}

#[test]
fn price_based_types_have_no_countdown_and_heikin_ashi_has() {
    for chart_type in ChartType::ALL {
        let price_based = chart_type.group() == ChartGroup::PriceBased;
        assert_eq!(
            chart_type.is_time_based(),
            !price_based || chart_type == ChartType::HeikinAshi,
            "{chart_type:?}"
        );
        assert_eq!(
            eligible(chart_type, DataSource::Binance, "BTCUSDT"),
            chart_type.is_time_based()
        );
    }
}

#[test]
fn only_sources_with_utc_candles_count_down() {
    let counting: Vec<_> = DataSource::ALL
        .into_iter()
        .filter(|source| source.counts_down_bars())
        .collect();
    assert_eq!(
        counting,
        [
            DataSource::Binance,
            DataSource::Coinbase,
            DataSource::Okx,
            DataSource::Kraken,
            DataSource::Bybit,
            DataSource::Bitget,
            DataSource::Gate,
            DataSource::Mexc,
            DataSource::Bitvavo,
            DataSource::Bitstamp,
            DataSource::Hyperliquid,
            DataSource::DexScreener,
            DataSource::Oanda,
            DataSource::Biquote,
        ]
    );
}

#[test]
fn biquote_publishes_no_hours_so_it_counts_down_only_while_said_open() {
    let four_hours = Timeframe::new(4, TimeUnit::Hour).unwrap();
    let now = utc(2026, 11, 27, 22, 30, 0);
    // Its market shut inside this bar, so the newest candle is still the one of now.
    let forming = candle(four_hours, now);
    let counts = |source, said_open| {
        Countdown::resolve(&CountdownInput {
            source,
            said_open,
            ..input(four_hours, Some(&forming), now)
        })
        .is_some()
    };
    assert!(counts(DataSource::Biquote, true));
    assert!(
        !counts(DataSource::Biquote, false),
        "the market may be shut"
    );
    assert!(
        counts(DataSource::Binance, false),
        "a market that never shuts is not asked"
    );
}

#[test]
fn the_axis_is_measured_with_the_widest_text_of_each_form() {
    assert_eq!(widest_texts(Timeframe::MINUTE_5), ["59:59"]);
    assert_eq!(widest_texts(Timeframe::HOUR_1), ["59:59"]);
    assert_eq!(
        widest_texts(Timeframe::new(4, TimeUnit::Hour).unwrap()),
        ["23:59:59"]
    );
    assert_eq!(widest_texts(Timeframe::DAY_1), ["23:59:59"]);
    assert_eq!(widest_texts(Timeframe::WEEK_1), ["23:59:59", "6d 23h"]);
}

#[test]
fn no_text_is_wider_than_the_one_the_axis_is_measured_with() {
    let width = |text: &str| text.chars().count();
    for timeframe in [
        Timeframe::SECOND_1,
        Timeframe::MINUTE_5,
        Timeframe::HOUR_1,
        Timeframe::new(4, TimeUnit::Hour).unwrap(),
        Timeframe::DAY_1,
        Timeframe::WEEK_1,
        Timeframe::MONTH_1,
        Timeframe::YEAR_1,
    ] {
        let widest = widest_texts(timeframe).iter().map(|text| width(text)).max();
        // Walk a bar: its first instant, its last, and some between.
        let start = bucket_start_ms(timeframe, utc(2026, 11, 25, 13, 7, 9));
        let end = next_bucket_start_ms(timeframe, start);
        for at in [start, start + 1, start + (end - start) / 3, end - 1] {
            let text = Countdown::resolve(&input(timeframe, Some(&candle(timeframe, at)), at))
                .expect("counts")
                .text();
            assert!(
                Some(width(&text)) <= widest,
                "{timeframe:?} at {at}: {text}"
            );
        }
    }
}

#[test]
fn a_years_short_last_period_counts_down_to_the_next_years_first() {
    // The three-week period that opens on 29 December 2025 lasts one week (TradingView).
    let three_weeks = Timeframe::new(3, TimeUnit::Week).unwrap();
    let newest = candle(three_weeks, utc(2025, 12, 31, 0, 0, 0));
    assert_eq!(newest.open_time, utc(2025, 12, 29, 0, 0, 0));
    let countdown =
        Countdown::resolve(&input(three_weeks, Some(&newest), utc(2026, 1, 4, 0, 0, 0)))
            .expect("counts");
    assert_eq!(countdown.text(), format(DAY_MS));
}

/// A candle of the forex day, as the fold makes it.
fn forex_candle(
    symbol_source: DataSource,
    symbol: &str,
    timeframe: Timeframe,
    at_ms: i64,
) -> Kline {
    let grid = symbol_source.market_grid(symbol);
    let open_time = grid.bucket_start_ms(timeframe, at_ms);
    Kline {
        close_time: grid.next_bucket_start_ms(timeframe, open_time) - 1,
        ..candle(timeframe, open_time)
    }
}

/// What is left of the bar `symbol` is filling when its data has reached `market_ms`: the clock of
/// a late market is that much further on.
fn yahoo_remaining(symbol: &str, timeframe: Timeframe, market_ms: i64) -> Option<i64> {
    let now_ms = 2 * market_ms - DataSource::Yahoo.market_time_ms(symbol, market_ms);
    let newest = forex_candle(DataSource::Yahoo, symbol, timeframe, market_ms);
    Countdown::resolve(&CountdownInput {
        source: DataSource::Yahoo,
        symbol,
        ..input(timeframe, Some(&newest), now_ms)
    })
    .map(|count| count.remaining_ms)
}

#[test]
fn a_yahoo_future_and_pair_count_down_but_a_stock_does_not() {
    let candles = ChartType::Candles;
    assert!(eligible(candles, DataSource::Yahoo, "GC=F"));
    assert!(eligible(candles, DataSource::Yahoo, "EURUSD=X"));
    assert!(!eligible(candles, DataSource::Yahoo, "AAPL"));
    assert!(!eligible(candles, DataSource::Yahoo, "^GSPC"));
    assert!(!eligible(ChartType::Renko, DataSource::Yahoo, "GC=F"));
}

#[test]
fn the_bar_of_a_pair_closes_on_the_forex_day() {
    // Wednesday 14 January 2026, 10:07:09 UTC: 05:07:09 in New York. A 4h bar of the forex day
    // opens at 01:00 New York and closes at 05:00... the next opens at 09:00 New York (14:00 UTC).
    let now = utc(2026, 1, 14, 10, 7, 9);
    let four_hours = Timeframe::new(4, TimeUnit::Hour).unwrap();
    assert_eq!(
        yahoo_remaining("EURUSD=X", four_hours, now),
        Some(utc(2026, 1, 14, 14, 0, 0) - now)
    );
    // The UTC grid would have said 12:00.
    assert_ne!(
        yahoo_remaining("EURUSD=X", four_hours, now),
        Some(utc(2026, 1, 14, 12, 0, 0) - now)
    );
    // A day closes at 17:00 New York: 22:00 UTC.
    assert_eq!(
        yahoo_remaining("GC=F", Timeframe::DAY_1, now),
        Some(utc(2026, 1, 14, 22, 0, 0) - now)
    );
}

#[test]
fn a_week_of_a_pair_closes_on_friday_evening() {
    // Wednesday 14 January 2026; the week closes on Friday 16 January at 17:00 New York.
    let now = utc(2026, 1, 14, 10, 0, 0);
    assert_eq!(
        yahoo_remaining("EURUSD=X", Timeframe::WEEK_1, now),
        Some(utc(2026, 1, 16, 22, 0, 0) - now)
    );
}

#[test]
fn nothing_counts_down_while_the_market_is_shut() {
    // Saturday 17 January 2026.
    let saturday = utc(2026, 1, 17, 12, 0, 0);
    assert_eq!(
        yahoo_remaining("EURUSD=X", Timeframe::HOUR_1, saturday),
        None
    );
    assert_eq!(yahoo_remaining("GC=F", Timeframe::HOUR_1, saturday), None);
    // Sunday 18 January: the pair opens at 17:00 New York (22:00 UTC), the future at 18:00.
    let sunday = utc(2026, 1, 18, 22, 30, 0);
    assert!(yahoo_remaining("EURUSD=X", Timeframe::HOUR_1, sunday).is_some());
    assert_eq!(yahoo_remaining("GC=F", Timeframe::HOUR_1, sunday), None);
    assert!(yahoo_remaining("GC=F", Timeframe::HOUR_1, utc(2026, 1, 18, 23, 30, 0)).is_some());
    // The future's daily break, Wednesday 22:00 to 23:00 UTC, while the pair trades through it.
    let break_ms = utc(2026, 1, 14, 22, 30, 0);
    assert_eq!(yahoo_remaining("GC=F", Timeframe::HOUR_1, break_ms), None);
    assert!(yahoo_remaining("EURUSD=X", Timeframe::HOUR_1, break_ms).is_some());
}

#[test]
fn a_late_future_counts_down_the_bar_it_is_still_filling() {
    // Wednesday 14 January 2026, 10:07 UTC. Gold's data has reached 09:57, in the hour from 09:00;
    // the pair's is current, in the hour from 10:00.
    let now = utc(2026, 1, 14, 10, 7, 0);
    for (symbol, filling_since, left) in [
        ("GC=F", utc(2026, 1, 14, 9, 0, 0), 3 * MINUTE_MS),
        ("EURUSD=X", utc(2026, 1, 14, 10, 0, 0), 53 * MINUTE_MS),
    ] {
        let newest = forex_candle(DataSource::Yahoo, symbol, Timeframe::HOUR_1, filling_since);
        let count = Countdown::resolve(&CountdownInput {
            source: DataSource::Yahoo,
            symbol,
            ..input(Timeframe::HOUR_1, Some(&newest), now)
        })
        .expect("counts");
        assert_eq!(count.remaining_ms, left, "{symbol}");
    }
}

#[test]
fn a_grains_bar_stops_where_its_market_shuts() {
    // Wednesday 14 January 2026, 19:02 UTC: 14:02 in New York. Corn shuts for the afternoon at 14:20,
    // so the hour that began at 14:00 has 18 minutes left, not 58.
    let now = utc(2026, 1, 14, 19, 2, 0);
    assert_eq!(
        yahoo_remaining("ZC=F", Timeframe::HOUR_1, now),
        Some(utc(2026, 1, 14, 19, 20, 0) - now)
    );
    // Gold trades on to the hour's end.
    assert_eq!(
        yahoo_remaining("GC=F", Timeframe::HOUR_1, now),
        Some(utc(2026, 1, 14, 20, 0, 0) - now)
    );
    // The day's last trade is at 14:20, the week's on Friday at 14:20.
    assert_eq!(
        yahoo_remaining("ZC=F", Timeframe::DAY_1, now),
        Some(utc(2026, 1, 14, 19, 20, 0) - now)
    );
    assert_eq!(
        yahoo_remaining("ZC=F", Timeframe::WEEK_1, now),
        Some(utc(2026, 1, 16, 19, 20, 0) - now)
    );
    // 09:40 in New York: the hour from 09:00 had no trading before 09:30 and runs to 10:00.
    let morning = utc(2026, 1, 14, 14, 40, 0);
    assert_eq!(
        yahoo_remaining("ZC=F", Timeframe::HOUR_1, morning),
        Some(utc(2026, 1, 14, 15, 0, 0) - morning)
    );
    // Between its sessions there is nothing to count: 15:00 in New York.
    assert_eq!(
        yahoo_remaining("ZC=F", Timeframe::HOUR_1, utc(2026, 1, 14, 20, 0, 0)),
        None
    );
}

#[test]
fn a_bar_that_trades_on_after_a_pause_counts_down_to_its_own_end() {
    // Corn rests from 08:45 to 09:30 New York. The three hour bar from 08:00 to 11:00 trades again
    // and runs to 11:00 (16:00 UTC): at 10:00 an hour is left, not the 00:00 the pause would give.
    let three_hours = Timeframe::new(3, TimeUnit::Hour).unwrap();
    let now = utc(2026, 1, 14, 15, 0, 0);
    assert_eq!(
        yahoo_remaining("ZC=F", three_hours, now),
        Some(utc(2026, 1, 14, 16, 0, 0) - now)
    );
    // Before the pause the same bar still ends at 11:00, as the market is shut at 08:45 only.
    let early = utc(2026, 1, 14, 13, 20, 0);
    assert_eq!(
        yahoo_remaining("ZC=F", three_hours, early),
        Some(utc(2026, 1, 14, 16, 0, 0) - early)
    );
}
