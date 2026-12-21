use super::*;
use degenview_data_core::{DataKind, SessionCalendar};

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

#[test]
fn codes_are_made_from_broker_names() {
    for (name, code) in [
        ("EURUSD", "MT5_EURUSD"),
        ("EURUSD.r", "MT5_EURUSD_R"),
        ("#AAPL", "MT5_AAPL"),
        ("US30.cash", "MT5_US30_CASH"),
        ("Volatility 75 Index", "MT5_VOLATILITY_75_INDEX"),
    ] {
        assert_eq!(code_for(name).unwrap().as_str(), code, "{name}");
    }
    let long = "A".repeat(29);
    for name in ["", "...", "ÄÖÜ", long.as_str()] {
        assert_eq!(code_for(name), None, "{name}");
    }
}

#[test]
fn the_top_of_the_path_names_the_group() {
    for (path, group) in [
        ("Forex\\Majors\\EURUSD", Group::Forex),
        ("Stocks/NASDAQ/US", Group::Stocks),
        ("Metals", Group::Commodities),
        ("Energy", Group::Commodities),
        ("Cryptocurrency", Group::Crypto),
        ("Index", Group::Indices),
        ("", Group::Other),
        ("Options", Group::Named("Options".to_owned())),
    ] {
        assert_eq!(group_of(path), group, "{path}");
    }
    let mut groups = [
        Group::Named("Options".to_owned()),
        Group::Other,
        Group::Crypto,
        Group::Forex,
    ];
    groups.sort();
    assert_eq!(groups[0], Group::Forex);
    assert_eq!(groups[2], Group::Other);
}

fn symbol() -> TerminalSymbol {
    TerminalSymbol {
        name: "EURUSD.r".to_owned(),
        description: "Euro vs US Dollar".to_owned(),
        path: "Forex\\Majors\\EURUSD.r".to_owned(),
        digits: 5,
        tick_size: 0.00001,
        currency: "USD".to_owned(),
        in_market_watch: true,
    }
}

#[test]
fn a_symbol_becomes_a_series_of_minute_candles() {
    let code = code_for("EURUSD.r").unwrap();
    let series = definition(code.clone(), "mt5-1", &symbol(), "EURUSD.r".to_owned());
    assert_eq!(series.kind, DataKind::Candles);
    assert_eq!(series.name, "Euro vs US Dollar");
    assert_eq!(series.calendar, SessionCalendar::Forex);
    assert_eq!(series.decimals, Some(5));
    assert_eq!(series.min_tick, Some(0.00001));
    assert_eq!(series.currency.as_deref(), Some("USD"));
    assert!(series.has_volume);
    assert_eq!(series.problems(), []);

    let bare = TerminalSymbol {
        description: String::new(),
        path: String::new(),
        tick_size: 0.0,
        currency: String::new(),
        digits: 40,
        ..symbol()
    };
    let series = definition(code, "mt5-1", &bare, String::new());
    assert_eq!(series.name, "EURUSD.r");
    assert_eq!(series.calendar, SessionCalendar::Continuous);
    assert_eq!(
        (series.decimals, series.min_tick, series.currency),
        (None, None, None)
    );
}

#[test]
fn a_bar_is_moved_to_utc_and_carries_the_volume_asked_for() {
    let mut settings = MetaTraderSettings {
        clock: ServerClock::NEW_YORK_CLOSE,
        history_bars: None,
        real_volume: false,
        terminal: String::new(),
    };
    let bar = TerminalBar {
        time: utc("2026-01-15T12:00:00Z"),
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        tick_volume: 10,
        real_volume: 3,
    };
    let seen = settings.observation(&bar, true);
    assert_eq!(seen.event_ms, utc("2026-01-15T10:00:00Z") * 1_000);
    assert_eq!(seen.values.check(DataKind::Candles), Ok(()));
    assert!(matches!(seen.values, Values::Bar { volume: Some(v), .. } if v == 10.0));
    settings.real_volume = true;
    assert!(matches!(
        settings.observation(&bar, true).values,
        Values::Bar { volume: Some(v), .. } if v == 3.0
    ));
    // A symbol with no traded volume at all.
    assert!(matches!(
        settings.observation(&bar, false).values,
        Values::Bar { volume: Some(v), .. } if v == 10.0
    ));
}
