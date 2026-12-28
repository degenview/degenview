use super::*;

/// Monday 2026-12-14 at 00:00 UTC.
const MONDAY: i64 = 1_797_206_400_000;

/// Monday 2026-12-14 at `hour:minute` on a clock `offset` hours ahead of UTC.
fn monday(offset: i64, hour: i64, minute: i64) -> i64 {
    MONDAY - offset * HOUR_MS + at(hour, minute)
}

#[test]
fn central_european_exchanges_trade_from_nine_to_half_past_five() {
    let day = days_from_civil;
    let utc = |date: i64, hour: i64, minute: i64| date * DAY_MS + at(hour, minute);
    // Wednesday 2 December 2026, winter time: 09:00 local is 08:00 UTC.
    let winter = day(2026, 12, 2);
    assert!(!CENTRAL_EUROPE.is_open(utc(winter, 7, 59)));
    assert!(CENTRAL_EUROPE.is_open(utc(winter, 8, 0)));
    assert!(CENTRAL_EUROPE.is_open(utc(winter, 16, 29)));
    assert!(!CENTRAL_EUROPE.is_open(utc(winter, 16, 30)));
    // Wednesday 1 July 2026, summer time: 09:00 local is 07:00 UTC.
    let summer = day(2026, 7, 1);
    assert!(!CENTRAL_EUROPE.is_open(utc(summer, 6, 59)));
    assert!(CENTRAL_EUROPE.is_open(utc(summer, 7, 0)));
    assert!(!CENTRAL_EUROPE.is_open(utc(summer, 15, 30)));
    // Not at the weekend.
    assert!(!CENTRAL_EUROPE.is_open(utc(day(2026, 12, 5), 12, 0)));
}

#[test]
fn tadawul_trades_from_ten_to_three_sunday_to_thursday() {
    let sunday = |hour: i64, minute: i64| monday(3, hour, minute) - DAY_MS;
    assert!(!TADAWUL.is_open(sunday(9, 59)));
    assert!(TADAWUL.is_open(sunday(10, 0)));
    assert!(TADAWUL.is_open(sunday(14, 59)));
    assert!(!TADAWUL.is_open(sunday(15, 0)));
    assert!(!TADAWUL.is_open(sunday(20, 0)));
    let week: Vec<bool> = (0..7)
        .map(|day| TADAWUL.is_open(sunday(11, 0) + day * DAY_MS))
        .collect();
    assert_eq!(week, [true, true, true, true, true, false, false]);
}

#[test]
fn a_close_is_the_moment_a_session_shuts_on_a_day_that_has_one() {
    let sunday = monday(3, 15, 0) - DAY_MS;
    assert!(TADAWUL.is_close(sunday));
    assert!(!TADAWUL.is_close(sunday - 5 * MINUTE_MS));
    assert!(!TADAWUL.is_close(sunday + 5 * MINUTE_MS));
    // Nor on a Friday.
    assert!(!TADAWUL.is_close(sunday + 5 * DAY_MS));
}

#[test]
fn vietnam_trades_in_two_sessions_and_not_at_lunch_or_the_weekend() {
    let clock = |hour: i64, minute: i64| monday(7, hour, minute);
    assert!(!VIETNAM.is_open(clock(8, 59)));
    assert!(VIETNAM.is_open(clock(9, 0)));
    assert!(VIETNAM.is_open(clock(11, 29)));
    assert!(!VIETNAM.is_open(clock(11, 30)));
    assert!(!VIETNAM.is_open(clock(12, 59)));
    assert!(VIETNAM.is_open(clock(13, 0)));
    assert!(VIETNAM.is_open(clock(14, 44)));
    assert!(!VIETNAM.is_open(clock(14, 45)));
    assert!(!VIETNAM.is_open(clock(21, 0)));
    let saturday = clock(10, 0) + 5 * DAY_MS;
    assert!(!VIETNAM.is_open(saturday));
    assert!(!VIETNAM.is_open(saturday + DAY_MS));
    assert!(VIETNAM.is_open(saturday + 2 * DAY_MS));
}

#[test]
fn moscow_trades_three_sessions_on_a_weekday_and_one_at_the_weekend() {
    let clock = |hour: i64, minute: i64| monday(3, hour, minute);
    assert!(!MOEX.is_open(clock(3, 0)));
    assert!(!MOEX.is_open(clock(6, 49)));
    assert!(MOEX.is_open(clock(6, 50)));
    assert!(MOEX.is_open(clock(9, 49)));
    assert!(MOEX.is_open(clock(9, 50)));
    assert!(MOEX.is_open(clock(18, 49)));
    assert!(!MOEX.is_open(clock(18, 50)));
    assert!(!MOEX.is_open(clock(19, 4)));
    assert!(MOEX.is_open(clock(19, 5)));
    assert!(MOEX.is_open(clock(23, 49)));
    assert!(!MOEX.is_open(clock(23, 50)));
    let saturday = clock(0, 0) + 5 * DAY_MS;
    assert!(!MOEX.is_open(saturday + at(9, 49)));
    assert!(MOEX.is_open(saturday + at(9, 50)));
    assert!(MOEX.is_open(saturday + at(18, 59)));
    assert!(!MOEX.is_open(saturday + at(19, 0)));
    assert!(!MOEX.is_open(saturday + at(21, 0)));
    let sunday = saturday + DAY_MS;
    assert!(MOEX.is_open(sunday + at(12, 0)));
    assert!(!MOEX.is_open(sunday + at(7, 0)));
    // The next Monday's morning is a weekday's.
    assert!(MOEX.is_open(sunday + DAY_MS + at(7, 0)));
}

#[test]
fn an_exchanges_open_week_counts_every_session_on_each_of_its_days() {
    let week = |minutes: i64, days| OpenWeek {
        ms: minutes * MINUTE_MS,
        days,
    };
    assert_eq!(CENTRAL_EUROPE.open_week(), week(5 * 510, 5));
    assert_eq!(TADAWUL.open_week(), week(5 * 300, 5));
    assert_eq!(VIETNAM.open_week(), week(5 * 255, 5));
    assert_eq!(BVC.open_week(), week(5 * 390, 5));
    assert_eq!(BIST.open_week(), week(5 * 480, 5));
    assert_eq!(MOEX.open_week(), week(5 * 1005 + 2 * 550, 7));
}

/// Bogotá keeps UTC-5 all year, and its exchange New York's hours.
#[test]
fn colombia_trades_new_yorks_hours_winter_and_summer() {
    let utc = |date: i64, hour: i64, minute: i64| date * DAY_MS + at(hour, minute);
    // Wednesday 2 December 2026: 09:30 in New York is 14:30 UTC.
    let winter = days_from_civil(2026, 12, 2);
    assert!(!BVC.is_open(utc(winter, 14, 29)));
    assert!(BVC.is_open(utc(winter, 14, 30)));
    assert!(BVC.is_open(utc(winter, 20, 59)));
    assert!(!BVC.is_open(utc(winter, 21, 0)));
    // Wednesday 15 July 2026: an hour earlier, 08:30 in Bogotá.
    let summer = days_from_civil(2026, 7, 15);
    assert!(!BVC.is_open(utc(summer, 13, 29)));
    assert!(BVC.is_open(utc(summer, 13, 30)));
    assert!(BVC.is_open(utc(summer, 19, 59)));
    assert!(!BVC.is_open(utc(summer, 20, 0)));
}

/// Istanbul keeps UTC+3 all year: the session is 07:00 to 15:00 UTC, in winter and in summer.
#[test]
fn istanbul_trades_ten_to_six_on_a_clock_with_no_summer_time() {
    let utc = |date: i64, hour: i64, minute: i64| date * DAY_MS + at(hour, minute);
    for date in [days_from_civil(2026, 12, 2), days_from_civil(2026, 7, 14)] {
        assert!(!BIST.is_open(utc(date, 6, 59)));
        assert!(BIST.is_open(utc(date, 7, 0)));
        assert!(BIST.is_open(utc(date, 14, 59)));
        assert!(!BIST.is_open(utc(date, 15, 0)));
        assert!(BIST.is_close(utc(date, 15, 0)));
    }
    // Saturday 5 December holds nothing.
    assert!(!BIST.is_open(utc(days_from_civil(2026, 12, 5), 10, 0)));
}

/// A holiday shuts Borsa Istanbul all day, and a half day ends its session at 13:00. Istanbul keeps
/// UTC+3, so 10:00 is 07:00 UTC.
#[test]
fn borsa_istanbul_is_shut_on_a_holiday_and_closes_at_one_on_a_half_day() {
    let utc = |year, month, date, hour: i64, minute: i64| {
        days_from_civil(year, month, date) * DAY_MS + at(hour, minute)
    };
    // Thursday 19 March 2026, the eve of the Ramadan Feast: 07:00 to 10:00 UTC.
    assert!(!BIST.is_open(utc(2026, 3, 19, 6, 59)));
    assert!(BIST.is_open(utc(2026, 3, 19, 7, 0)));
    assert!(BIST.is_open(utc(2026, 3, 19, 9, 59)));
    assert!(!BIST.is_open(utc(2026, 3, 19, 10, 0)));
    assert!(BIST.is_close(utc(2026, 3, 19, 10, 0)));
    assert!(!BIST.is_close(utc(2026, 3, 19, 15, 0)));
    // Friday 20 March and Thursday 23 April: shut all day. Wednesday 18 March trades.
    for (month, date) in [(3, 20), (4, 23)] {
        assert!(
            !BIST.is_open(utc(2026, month, date, 10, 0)),
            "{month}-{date}"
        );
        assert!(
            !BIST.is_close(utc(2026, month, date, 15, 0)),
            "{month}-{date}"
        );
    }
    assert!(BIST.is_open(utc(2026, 3, 18, 10, 0)));
    assert!(BIST.is_close(utc(2026, 3, 18, 15, 0)));
    // The holiday is the day on Istanbul's clock: the evening before it is a trading day's.
    assert!(!BIST.is_open(utc(2026, 4, 22, 21, 0)));
    // Exchanges with no calendar are open on a holiday.
    assert!(TADAWUL.is_open(utc(2026, 4, 23, 8, 0)));
}
