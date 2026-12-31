use super::*;

fn utc(text: &str) -> i64 {
    text.parse::<jiff::Timestamp>().unwrap().as_second()
}

/// The UTC moment of a server time written as `text`.
fn converted(clock: &str, text: &str) -> i64 {
    ServerClock::parse(clock).unwrap().to_utc(utc(text))
}

#[test]
fn a_new_york_close_follows_us_daylight_saving() {
    for (server, expected) in [
        ("2026-01-15T12:00:00Z", "2026-01-15T10:00:00Z"),
        ("2026-07-15T12:00:00Z", "2026-07-15T09:00:00Z"),
        // Before 2007 the US changed in April, not March.
        ("2006-03-20T12:00:00Z", "2006-03-20T10:00:00Z"),
    ] {
        assert_eq!(converted("ny-close", server), utc(expected), "{server}");
    }
}

#[test]
fn the_weeks_between_the_us_and_european_changes_differ() {
    // In 2026 the US changes on 8 March and 1 November, Europe on 29 March and 25 October.
    for server in ["2026-03-15T12:00:00Z", "2026-10-28T12:00:00Z"] {
        assert_eq!(converted("ny-close", server), utc(server) - 3 * 3_600);
        assert_eq!(converted("eu", server), utc(server) - 2 * 3_600);
    }
}

#[test]
fn fixed_and_other_clocks() {
    for (clock, server, expected) in [
        ("utc", "2026-07-15T12:00:00Z", "2026-07-15T12:00:00Z"),
        ("+3", "2026-01-15T12:00:00Z", "2026-01-15T09:00:00Z"),
        ("-5", "2026-01-15T12:00:00Z", "2026-01-15T17:00:00Z"),
        ("+5.5", "2026-01-15T12:00:00Z", "2026-01-15T06:30:00Z"),
        ("eu:+0", "2026-07-15T12:00:00Z", "2026-07-15T11:00:00Z"),
        ("us:+2", "2026-07-15T12:00:00Z", "2026-07-15T09:00:00Z"),
    ] {
        assert_eq!(converted(clock, server), utc(expected), "{clock}");
    }
}

#[test]
fn a_clock_round_trips_all_year_and_is_written_as_it_was_read() {
    for spec in [
        "ny-close", "eu", "utc", "+3", "-5", "+5.5", "eu:+0", "us:-1",
    ] {
        let clock = ServerClock::parse(spec).unwrap();
        assert_eq!(clock.to_string(), spec);
        for day in 0..366 {
            // Noon UTC: no repeated or skipped hour is involved.
            let moment = utc("2026-01-01T12:00:00Z") + day * 86_400;
            assert_eq!(
                clock.to_utc(clock.to_server(moment)),
                moment,
                "{spec} {day}"
            );
        }
    }
    assert_eq!(
        ServerClock::parse(" US:+2 "),
        Ok(ServerClock::NEW_YORK_CLOSE)
    );
    for bad in ["", "new-york", "us:", "3h", "gmt+2", "+15", "nan"] {
        assert!(ServerClock::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_live_tick_tells_the_clock() {
    let fits = |now: &str, hours: i64| detect(&[utc(now) + hours * 3_600], utc(now));
    let both = vec![ServerClock::NEW_YORK_CLOSE, ServerClock::EUROPE];
    assert_eq!(fits("2026-01-15T12:00:00Z", 2), both);
    // Europe still on winter time, the US already on summer time.
    assert_eq!(
        fits("2026-03-20T12:00:00Z", 3),
        vec![ServerClock::NEW_YORK_CLOSE]
    );
    assert_eq!(fits("2026-03-20T12:00:00Z", 2), vec![ServerClock::EUROPE]);
    assert_eq!(fits("2026-01-15T12:00:00Z", 0), vec![ServerClock::UTC]);
    // A day-old tick is a closed market, not a clock.
    assert!(fits("2026-01-17T12:00:00Z", -18).is_empty());
    assert!(detect(&[], 0).is_empty());
    // The newest tick counts.
    let now = utc("2026-01-15T12:00:00Z");
    assert_eq!(detect(&[now + 7_200 - 36_000, now + 7_200], now), both);
}

/// The one-hour bars a terminal keeping `clock` holds of a currency pair, which trades from 17:00
/// New York on Sunday to 17:00 on Friday.
fn hours(clock: ServerClock, from: &str, weeks: i64) -> Vec<i64> {
    let new_york = degenview_data_core::zone_rules("America/New_York").unwrap();
    let sunday = utc(from);
    (0..weeks)
        .flat_map(|week| {
            let day = sunday + week * 7 * 86_400;
            let offset = new_york.offset_ms((day + 21 * 3_600) * 1_000) / 1_000;
            let open = day + 17 * 3_600 - offset;
            (0..5 * 24).map(move |hour| clock.to_server(open + hour * 3_600))
        })
        .collect()
}

#[test]
fn the_ends_of_the_weeks_tell_the_clock_with_the_market_shut() {
    for spec in [
        "ny-close", "eu", "utc", "+3", "-5", "eu:+0", "us:-1", "eu:+1",
    ] {
        let clock = ServerClock::parse(spec).unwrap();
        // A year of weeks from a Sunday, so both daylight saving times are in it.
        let bars = hours(clock, "2026-01-04T00:00:00Z", 52);
        assert_eq!(ServerClock::from_weeks(&bars), Some(clock), "{spec}");
    }
}

#[test]
fn weeks_without_a_clock_change_read_as_new_york_and_too_few_as_nothing() {
    let june = |weeks| hours(ServerClock::EUROPE, "2026-06-07T00:00:00Z", weeks);
    assert_eq!(
        ServerClock::from_weeks(&june(8)),
        Some(ServerClock::NEW_YORK_CLOSE)
    );
    // Four weekends lie between five weeks.
    assert!(ServerClock::from_weeks(&june(5)).is_some());
    assert_eq!(ServerClock::from_weeks(&june(4)), None);
    assert_eq!(ServerClock::from_weeks(&[]), None);
}

#[test]
fn an_early_close_does_not_change_the_clock() {
    let mut bars = hours(ServerClock::EUROPE, "2026-01-04T00:00:00Z", 30);
    // Three Fridays that stop four hours early.
    for week in [3, 9, 20] {
        let end = (week + 1) * 120;
        bars.drain(end - 4..end);
    }
    assert_eq!(ServerClock::from_weeks(&bars), Some(ServerClock::EUROPE));
}

#[test]
fn a_clocks_rules_keep_its_offsets_and_open_weeks_on_sunday() {
    for spec in ["ny-close", "eu", "utc", "+5.5", "us:-1"] {
        let clock = ServerClock::parse(spec).unwrap();
        let rules = clock.rules();
        assert!(rules.week_starts_sunday);
        for day in 0..366 {
            let moment = utc("2026-01-01T12:00:00Z") + day * 86_400;
            assert_eq!(
                rules.offset_ms(moment * 1_000),
                clock.offset_at_utc(moment) * 1_000,
                "{spec} {day}"
            );
        }
        assert!(std::ptr::eq(rules, clock.rules()), "{spec}");
    }
}
