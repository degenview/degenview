use super::*;
use degenview_market_core::Timeframe;
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::market::bucket::Grid;

const HOUR_MS: i64 = 3_600_000;

/// A bar opening at `hour:30`-style New York wall time `ms_of_day` of `date`.
fn candle(date: (i64, i64, i64), ms_of_day: i64) -> Kline {
    let midnight = days_from_civil(date.0, date.1, date.2) * DAY_MS;
    // US daylight time throughout these fixtures (August 2024).
    let open_time = midnight + 4 * HOUR_MS + ms_of_day;
    Kline {
        open_time,
        close_time: open_time + HOUR_MS,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 0.0,
    }
}

fn calendar(timeframe: Timeframe) -> Calendar {
    Calendar {
        grid: Grid::UsEquities,
        timeframe,
    }
}

/// Wed 7, Thu 8, Fri 9, Mon 12 August 2024.
fn daily() -> Vec<Kline> {
    [7, 8, 9, 12]
        .map(|date| candle((2024, 8, date), 0))
        .to_vec()
}

/// Hourly bars round the clock, as a coin's, from 2026-12-16 10:00 UTC, four of them.
fn coin_hours() -> (Vec<Kline>, Calendar) {
    let start = days_from_civil(2026, 12, 16) * DAY_MS + 10 * HOUR_MS;
    let bars = (0..4)
        .map(|hour| {
            let open_time = start + hour * HOUR_MS;
            Kline {
                open_time,
                close_time: open_time + HOUR_MS - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 0.0,
            }
        })
        .collect();
    let calendar = Calendar {
        grid: Grid::Utc,
        timeframe: Timeframe::HOUR_1,
    };
    (bars, calendar)
}

#[test]
fn a_release_sits_on_the_bar_trading_at_its_instant_and_ahead_of_the_newest() {
    let (bars, hours) = coin_hours();
    let start = bars[0].open_time;
    let at = |ms| bar_of_instant(ms, &bars, hours, true);
    assert_eq!(at(start - 1), None);
    assert_eq!(at(start), Some(0));
    assert_eq!(at(start + HOUR_MS + HOUR_MS / 2), Some(1));
    assert_eq!(at(start + 6 * HOUR_MS + HOUR_MS / 2), Some(6));
    assert_eq!(
        bar_of_instant(start + 6 * HOUR_MS, &bars, hours, false),
        None
    );
}

fn release_at(at_ms: i64, exact_time: bool) -> EconomicEvent {
    EconomicEvent {
        at_ms,
        country: "us".to_owned(),
        name: "CPI".to_owned(),
        actual: None,
        forecast: None,
        prior: None,
        unit: Default::default(),
        digits: 1,
        exact_time,
        importance: crate::Importance::High,
        sector: None,
    }
}

#[test]
fn a_release_in_a_shut_market_waits_for_the_next_bar() {
    let open = 9 * HOUR_MS + HOUR_MS / 2;
    let bars = vec![
        candle((2024, 8, 8), open),
        candle((2024, 8, 9), open),
        candle((2024, 8, 12), open),
    ];
    let hours = calendar(Timeframe::HOUR_1);
    let at = |date, ms| candle(date, ms).open_time;
    let marked = |instant| bar_of_instant(instant, &bars, hours, true);
    // Before Friday's open, and over the weekend.
    assert_eq!(marked(at((2024, 8, 9), 8 * HOUR_MS)), Some(1));
    assert_eq!(marked(at((2024, 8, 10), open)), Some(2));
    assert_eq!(marked(at((2024, 8, 9), open)), Some(1));
    // Past the newest bar, the slot of Tuesday's open: the seven hours of Monday on.
    assert_eq!(marked(at((2024, 8, 13), 8 * HOUR_MS)), Some(9));

    // A daily bar holds its whole date, the hours after the close included.
    let days = daily()
        .into_iter()
        .map(|bar| Kline {
            close_time: bar.open_time + DAY_MS - 1,
            ..bar
        })
        .collect::<Vec<_>>();
    let marked = |instant| bar_of_instant(instant, &days, calendar(Timeframe::DAY_1), true);
    assert_eq!(marked(at((2024, 8, 9), 17 * HOUR_MS)), Some(2));
    assert_eq!(marked(at((2024, 8, 10), 12 * HOUR_MS)), Some(3));
}

#[test]
fn a_currency_day_stamped_by_its_date_takes_the_releases_of_its_trading_day() {
    let midnight = |date: i64| days_from_civil(2024, 8, date) * DAY_MS;
    let bars = [8, 9, 12].map(|date| Kline {
        open_time: midnight(date),
        close_time: midnight(date) + DAY_MS - 1,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 0.0,
    });
    let days = Calendar {
        grid: Grid::Forex,
        timeframe: Timeframe::DAY_1,
    };
    let marked = |instant| bar_of_instant(instant, &bars, days, true);
    // 23:50 UTC on Thursday is past New York's 17:00: Friday's trading day.
    assert_eq!(marked(midnight(8) + 23 * HOUR_MS), Some(1));
    assert_eq!(marked(midnight(8) + 12 * HOUR_MS), Some(0));
    // Saturday waits for Monday.
    assert_eq!(marked(midnight(10) + 12 * HOUR_MS), Some(2));
}

#[test]
fn a_release_after_a_lines_ask_was_read_is_on_its_newest_point() {
    let at = |hour: i64| days_from_civil(2024, 8, 9) * DAY_MS + hour * HOUR_MS;
    let point = |open_time, close_time| Kline {
        open_time,
        close_time,
        open: 0.5,
        high: 0.5,
        low: 0.5,
        close: 0.5,
        volume: 0.0,
    };
    // An hourly line, the ask on its newest point read five minutes after the sample.
    let bars = [point(at(10), at(10)), point(at(11), at(11) + 300_000)];
    // A line has no clock of its own; its releases are marked by the forex week.
    let hours = Calendar {
        grid: Grid::Forex,
        timeframe: Timeframe::HOUR_1,
    };
    assert_eq!(
        bar_of_instant(at(11) + HOUR_MS / 2, &bars, hours, true),
        Some(1)
    );
}

#[test]
fn a_release_of_an_unknown_time_stays_to_the_end_of_its_date() {
    let date = days_from_civil(2024, 8, 9) * DAY_MS;
    let held = [release_at(date, false), release_at(date, true)];
    let marked = |now| {
        super::marked(&held, &["us"], crate::Importance::High, true, now)
            .map(|marked| (marked.index, marked.at_ms))
            .collect::<Vec<_>>()
    };
    assert_eq!(marked(date + 20 * HOUR_MS), [(0, date + 12 * HOUR_MS)]);
    assert!(marked(date + DAY_MS).is_empty());
}

#[test]
fn only_the_releases_of_the_economies_asked_about_are_marked() {
    let now = 10 * DAY_MS;
    let release = |at_ms, country: &str| EconomicEvent {
        country: country.to_owned(),
        ..release_at(at_ms, true)
    };
    let held = [
        release(now - 1, "us"),
        release(now, "us"),
        release(now + 1, "jp"),
        release(now + 2, "eu"),
    ];
    let indices = |countries: &[&str], only_to_come| {
        marked(&held, countries, crate::Importance::High, only_to_come, now)
            .map(|marked| marked.index)
            .collect::<Vec<_>>()
    };
    assert_eq!(indices(&["eu", "us"], true), [1, 3]);
    assert_eq!(indices(&["eu", "us"], false), [0, 1, 3]);
    assert!(indices(&[], false).is_empty());
}

/// Bars of one `timeframe` round the clock, opening at each of `opens`, ending where a feed says:
/// a nominal length after the open.
fn stamped(opens: &[(i64, i64)], timeframe: Timeframe) -> (Vec<Kline>, Calendar) {
    let bars = opens
        .iter()
        .map(|&(month, date)| {
            let open_time = days_from_civil(2026, month, date) * DAY_MS;
            Kline {
                open_time,
                close_time: open_time + timeframe.nominal_ms() - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 0.0,
            }
        })
        .collect();
    let calendar = Calendar {
        grid: Grid::Utc,
        timeframe,
    };
    (bars, calendar)
}

#[test]
fn a_month_holds_every_day_of_it_and_none_of_the_next() {
    let noon = |month, date| days_from_civil(2026, month, date) * DAY_MS + 12 * HOUR_MS;
    let months = Timeframe::new(1, TimeUnit::Month).expect("a month");
    let (bars, calendar) = stamped(&[(9, 1), (10, 1)], months);
    let marked = |instant| bar_of_instant(instant, &bars, calendar, true);
    assert_eq!(marked(noon(9, 30)), Some(0));
    // Past thirty days from the open, still October; then the slot of November.
    assert_eq!(marked(noon(10, 31)), Some(1));
    assert_eq!(marked(noon(11, 1)), Some(2));

    // February is shorter than the nominal month: March is not on it.
    let opens = days_from_civil(2026, 2, 1) * DAY_MS;
    let february = [Kline {
        open_time: opens,
        close_time: opens + months.nominal_ms() - 1,
        ..bars[0]
    }];
    assert_eq!(
        bar_of_instant(noon(3, 1), &february, calendar, true),
        Some(1)
    );
}

#[test]
fn a_week_holds_its_weekend() {
    let week = Timeframe::new(1, TimeUnit::Week).expect("a week");
    let (bars, calendar) = stamped(&[(12, 7), (12, 14)], week);
    let at = |date| days_from_civil(2026, 12, date) * DAY_MS + 12 * HOUR_MS;
    assert_eq!(bar_of_instant(at(13), &bars, calendar, true), Some(0));
    assert_eq!(bar_of_instant(at(20), &bars, calendar, true), Some(1));
    assert_eq!(bar_of_instant(at(21), &bars, calendar, true), Some(2));
}

#[test]
fn a_sample_holds_until_the_next_one_is_due() {
    let (mut bars, hours) = coin_hours();
    for bar in &mut bars {
        bar.close_time = bar.open_time;
    }
    let start = bars[0].open_time;
    let at = |ms| bar_of_instant(ms, &bars, hours, true);
    assert_eq!(at(start + HOUR_MS / 2), Some(0));
    assert_eq!(at(start + HOUR_MS), Some(1));
}
