use super::*;

fn utc(year: i64, month: i64, date: i64, hour: i64, minute: i64) -> i64 {
    days_from_civil(year, month, date) * DAY_MS + hour * HOUR_MS + minute * 60_000
}

#[test]
fn the_offset_follows_the_us_clock_changes() {
    // 2024: the second Sunday of March is the 10th, the first of November the 3rd.
    assert_eq!(
        nth_sunday(2024, 3, 2),
        days_from_civil(2024, 3, 10),
        "spring"
    );
    assert_eq!(
        nth_sunday(2024, 11, 1),
        days_from_civil(2024, 11, 3),
        "autumn"
    );
    assert_eq!(eastern_offset_ms(utc(2024, 3, 10, 6, 59)), -5 * HOUR_MS);
    assert_eq!(eastern_offset_ms(utc(2024, 3, 10, 7, 0)), -4 * HOUR_MS);
    assert_eq!(eastern_offset_ms(utc(2024, 11, 3, 5, 59)), -4 * HOUR_MS);
    assert_eq!(eastern_offset_ms(utc(2024, 11, 3, 6, 0)), -5 * HOUR_MS);
}

#[test]
fn years_before_2007_change_on_their_own_dates() {
    // TradingView, `NASDAQ:AAPL`: Friday 30 March 1990 closes at 21:00 UTC and Monday 1 April 1991
    // opens at 14:30, standard time until the first Sunday of April.
    assert_eq!(
        close_ms(days_from_civil(1990, 3, 30)),
        utc(1990, 3, 30, 21, 0)
    );
    assert_eq!(
        open_ms(days_from_civil(1991, 4, 1)),
        utc(1991, 4, 1, 14, 30)
    );
    // Daylight time ran to the last Sunday of October, so 1 November 2006 was standard time and
    // 30 October 2005 changed that morning.
    assert_eq!(eastern_offset_ms(utc(2005, 10, 30, 5, 59)), -4 * HOUR_MS);
    assert_eq!(eastern_offset_ms(utc(2005, 10, 30, 6, 0)), -5 * HOUR_MS);
}

#[test]
fn the_session_opens_at_half_past_nine_new_york_time() {
    // 24 Nov 2026 is in standard time (13:30 UTC would be 08:30), 14:30 UTC is 09:30.
    let winter = local_day(utc(2026, 11, 24, 15, 0));
    assert_eq!(open_ms(winter), utc(2026, 11, 24, 14, 30));
    assert_eq!(close_ms(winter), utc(2026, 11, 24, 21, 0));
    // 9 Jul 2026 is in daylight time: 13:30 UTC.
    let summer = local_day(utc(2026, 7, 9, 15, 0));
    assert_eq!(open_ms(summer), utc(2026, 7, 9, 13, 30));
    assert_eq!(close_ms(summer), utc(2026, 7, 9, 20, 0));
}

#[test]
fn the_session_is_open_on_weekdays_from_the_open_to_the_close() {
    let open = utc(2026, 11, 24, 14, 30);
    assert!(!is_open(open - 1));
    assert!(is_open(open));
    assert!(is_open(utc(2026, 11, 24, 20, 59)));
    assert!(!is_open(utc(2026, 11, 24, 21, 0)));
    // Saturday 28 November 2026.
    assert!(!is_open(utc(2026, 11, 28, 16, 0)));
}

#[test]
fn the_new_york_day_is_not_the_utc_day() {
    // 02:00 UTC on the 25th is 21:00 on the 24th in New York.
    assert_eq!(
        local_day(utc(2026, 11, 25, 2, 0)),
        days_from_civil(2026, 11, 24)
    );
    assert_eq!(
        local_day(utc(2026, 11, 25, 5, 0)),
        days_from_civil(2026, 11, 25)
    );
}

#[test]
fn a_bar_stamped_at_either_midnight_or_in_its_session_keeps_its_date() {
    let april = days_from_civil(2026, 4, 1);
    // Folded (UTC midnight), Alpaca's own (New York midnight), and the session's open.
    for stamp in [april * DAY_MS, april * DAY_MS + 4 * HOUR_MS, open_ms(april)] {
        assert_eq!(bar_day(stamp), april);
    }
    assert_eq!(local_day(april * DAY_MS), april - 1);
}

#[test]
fn a_bar_stops_trading_with_its_last_session_whatever_its_stamp_says() {
    let day = |month, date| days_from_civil(2026, month, date);
    // Friday 6 March 2026: a daily bar stamped at New York midnight ends at the next one.
    let friday = day(3, 6);
    let daily_end = (friday + 1) * DAY_MS + 5 * HOUR_MS - 1;
    assert_eq!(traded_until(daily_end), close_ms(friday));
    // The week of the 2nd, stamped 05:00 UTC, ends 04:59 UTC on Monday the 9th: past New York
    // midnight, as the clocks went forward in between.
    let weekly_end = day(3, 9) * DAY_MS + 5 * HOUR_MS - 1;
    assert_eq!(local_day(weekly_end), day(3, 9));
    assert_eq!(traded_until(weekly_end), close_ms(friday));
    // Within a session, the bar's own end.
    let noon = open_ms(friday) + 2 * HOUR_MS;
    assert_eq!(traded_until(noon), noon);
    // A half day, the day after Thanksgiving: its bar stopped at 13:00, 18:00 UTC.
    let half = day(11, 27);
    let half_end = (half + 1) * DAY_MS + 5 * HOUR_MS - 1;
    assert_eq!(traded_until(half_end), utc(2026, 11, 27, 18, 0));
}

#[test]
fn a_half_day_closes_at_one_new_york_time() {
    // The day after Thanksgiving 2026, in standard time: 13:00 is 18:00 UTC.
    let day = days_from_civil(2026, 11, 27);
    assert_eq!(close_ms(day), utc(2026, 11, 27, 18, 0));
    assert!(is_open(utc(2026, 11, 27, 17, 59)));
    assert!(!is_open(utc(2026, 11, 27, 18, 0)));
    // 3 July 2025, in daylight time.
    assert_eq!(
        close_ms(days_from_civil(2025, 7, 3)),
        utc(2025, 7, 3, 17, 0)
    );
}

#[test]
fn the_half_days_are_the_exchanges() {
    // 2019 to 2028: NYSE's calendar, and TradingView's corrections for NASDAQ:AAPL (read
    // 2026-11-30), which leave out the two of 2020 and add 23 December 2027, which NYSE does not.
    let expected = [
        (2019, vec![(7, 3), (11, 29), (12, 24)]),
        (2020, vec![(11, 27), (12, 24)]),
        (2021, vec![(11, 26)]),
        (2022, vec![(11, 25)]),
        (2023, vec![(7, 3), (11, 24)]),
        (2024, vec![(7, 3), (11, 29), (12, 24)]),
        (2025, vec![(7, 3), (11, 28), (12, 24)]),
        (2026, vec![(11, 27), (12, 24)]),
        (2027, vec![(11, 26)]),
        (2028, vec![(7, 3), (11, 24)]),
    ];
    for (year, dates) in expected {
        let found: Vec<(i64, i64)> = (days_from_civil(year, 1, 1)..days_from_civil(year + 1, 1, 1))
            .filter(|day| is_early_close(*day))
            .map(|day| {
                let (_, month, date) = civil_from_days(day);
                (month, date)
            })
            .collect();
        assert_eq!(found, dates, "{year}");
    }
}

#[test]
fn a_week_cut_short_by_a_holiday_stops_trading_the_day_before_it() {
    // Good Friday, 3 April 2026: the week's bar ends on Monday's stamp, its trades on Thursday.
    let weekly_end = days_from_civil(2026, 4, 6) * DAY_MS + 4 * HOUR_MS - 1;
    assert_eq!(
        traded_until(weekly_end),
        close_ms(days_from_civil(2026, 4, 2))
    );
}

#[test]
fn a_holiday_is_one_only_in_the_years_the_exchange_kept_it() {
    let day = days_from_civil;
    // Martin Luther King Jr. Day closed the exchange from 1998 on.
    assert!(!is_holiday(day(1997, 1, 20)));
    assert!(is_holiday(day(1998, 1, 19)));
    // Before 1971 Washington's Birthday and Memorial Day stood on their dates.
    assert!(is_holiday(day(1968, 2, 22)));
    assert!(!is_holiday(day(1968, 2, 19)));
    assert!(is_holiday(day(1968, 5, 30)));
    assert!(!is_holiday(day(1968, 5, 27)));
    assert!(is_holiday(day(1971, 2, 15)));
    assert!(is_holiday(day(1971, 5, 31)));
}

#[test]
fn the_listed_holidays_are_weekdays_in_order() {
    let all = holidays();
    assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(all.iter().all(|&day| is_weekday(day)));
}

#[test]
fn the_holidays_are_the_exchanges() {
    // 2026 to 2028 as nyse.com/trade/hours-calendars lists them, read 2026-11-30.
    let expected = [
        (
            2026,
            vec![
                (1, 1),
                (1, 19),
                (2, 16),
                (4, 3),
                (5, 25),
                (6, 19),
                (7, 3),
                (9, 7),
                (11, 26),
                (12, 25),
            ],
        ),
        (
            2027,
            vec![
                (1, 1),
                (1, 18),
                (2, 15),
                (3, 26),
                (5, 31),
                (6, 18),
                (7, 5),
                (9, 6),
                (11, 25),
                (12, 24),
            ],
        ),
        // New Year's Day 2028 falls on a Saturday and is not taken.
        (
            2028,
            vec![
                (1, 17),
                (2, 21),
                (4, 14),
                (5, 29),
                (6, 19),
                (7, 4),
                (9, 4),
                (11, 23),
                (12, 25),
            ],
        ),
    ];
    for (year, dates) in expected {
        let found: Vec<(i64, i64)> = (days_from_civil(year, 1, 1)..days_from_civil(year + 1, 1, 1))
            .filter(|day| is_holiday(*day))
            .map(|day| {
                let (_, month, date) = civil_from_days(day);
                (month, date)
            })
            .collect();
        assert_eq!(found, dates, "{year}");
    }
    // Juneteenth was not yet a holiday in 2021.
    assert!(!is_holiday(days_from_civil(2021, 6, 18)));
}

#[test]
fn a_trade_before_the_open_is_pre_market_and_one_from_the_close_on_post_market() {
    use crate::calendar::parse_iso8601;
    use crate::market::quote::ExtendedSession;
    let at = |text: &str| extended_session(parse_iso8601(text).unwrap());
    // Monday 30 November 2026: 09:30 and 16:00 New York are 14:30 and 21:00 UTC.
    assert_eq!(at("2026-11-30T14:29:59Z"), Some(ExtendedSession::Pre));
    assert_eq!(at("2026-11-30T14:30:00Z"), None);
    assert_eq!(at("2026-11-30T20:59:59Z"), None);
    assert_eq!(at("2026-11-30T21:00:00Z"), Some(ExtendedSession::Post));
    // The half day after Thanksgiving closes at 13:00 New York.
    assert_eq!(at("2026-11-27T18:00:00Z"), Some(ExtendedSession::Post));
    // A Saturday and a holiday have no session to be before or after.
    assert_eq!(at("2026-11-28T12:00:00Z"), None);
    assert_eq!(at("2026-11-26T12:00:00Z"), None);
    assert!(!is_trading(parse_iso8601("2026-11-26T16:00:00Z").unwrap()));
}

#[test]
fn a_night_trade_belongs_to_the_day_it_leads_into() {
    use crate::calendar::{days_from_civil, parse_iso8601};
    use crate::market::quote::ExtendedSession::{Overnight, Post, Pre};
    let at = |text: &str| parse_iso8601(text).unwrap();
    let session = |text: &str| extended_session(at(text));
    let tag = |text: &str| {
        let time = at(text);
        crate::market::quote::ExtendedTrade::outside_regular(100.0, time, time)
            .map(|trade| trade.session)
    };
    assert_eq!(tag("2026-12-08T01:00:00Z"), Some(Post));
    assert_eq!(tag("2026-12-08T01:00:01Z"), Some(Overnight));
    assert_eq!(tag("2026-12-12T01:00:01Z"), Some(Post));
    assert_eq!(tag("2026-12-12T01:01:01Z"), None);
    assert_eq!(tag("2026-11-27T22:00:00Z"), Some(Post));
    assert_eq!(tag("2026-11-27T22:00:01Z"), None);
    // Monday 7 December 2026: New York is five hours behind UTC.
    assert_eq!(session("2026-12-08T01:00:00Z"), Some(Post), "20:00");
    assert_eq!(session("2026-12-08T01:00:01Z"), Some(Overnight));
    assert_eq!(session("2026-12-08T08:59:59Z"), Some(Overnight), "03:59");
    assert_eq!(session("2026-12-08T09:00:00Z"), Some(Pre), "04:00");
    assert_eq!(
        trade_date(at("2026-12-08T03:00:00Z")),
        days_from_civil(2026, 12, 8),
        "Monday 22:00 counts for Tuesday"
    );
    // The week starts on Sunday evening and ends with Friday's post market.
    assert_eq!(session("2026-12-07T02:30:00Z"), Some(Overnight), "Sunday");
    assert_eq!(session("2026-12-12T02:00:00Z"), None, "Friday 21:00");
    // No night follows a Friday: what is stamped in the minute after 20:00 is still its post
    // market's. On a Monday that minute is the night's.
    assert_eq!(
        session("2026-12-12T01:00:01Z"),
        Some(Post),
        "Friday 20:00:01"
    );
    assert_eq!(session("2026-12-12T01:01:01Z"), None, "Friday 20:01:01");
    assert_eq!(session("2026-12-12T06:00:00Z"), None, "Saturday 01:00");
    // No night leads into a holiday; the one after it leads into the half day.
    assert_eq!(session("2026-11-26T03:00:00Z"), None, "Thanksgiving's eve");
    assert_eq!(session("2026-11-27T03:00:00Z"), Some(Overnight));
    // In summer 20:00 New York is midnight UTC.
    assert_eq!(session("2027-07-13T00:00:01Z"), Some(Overnight));
}

#[test]
fn an_extended_price_holds_until_the_next_session_opens() {
    use crate::calendar::parse_iso8601;
    use crate::market::quote::{ExtendedQuote, ExtendedSession};
    let at = |text: &str| parse_iso8601(text).unwrap();
    // The close of Wednesday 25 November 2026; Thursday is a holiday.
    let quote = ExtendedQuote {
        session: ExtendedSession::Post,
        price: 1.0,
        timestamp_ms: 0,
        regular_close: 1.0,
        previous_close: None,
        regular_close_ms: at("2026-11-25T21:00:00Z"),
    };
    assert!(
        quote.holds_at(at("2026-11-26T15:00:00Z")),
        "through the holiday"
    );
    assert!(quote.holds_at(at("2026-11-27T14:29:59Z")));
    assert!(!quote.holds_at(at("2026-11-27T14:30:00Z")), "the next open");
}
