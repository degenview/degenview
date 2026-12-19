use super::*;
use degenview_market_core::Timeframe;
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::market::bucket::Grid;

const HOUR_MS: i64 = 3_600_000;

fn day(text: &str) -> Day {
    text.parse().expect(text)
}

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

#[test]
fn a_daily_bar_takes_its_own_date_and_a_closed_day_moves_to_the_next_session() {
    let bars = daily();
    let days = calendar(Timeframe::DAY_1);
    assert_eq!(bar_of(day("2024-08-09"), &bars, days, true), Some(2));
    assert_eq!(bar_of(day("2024-08-10"), &bars, days, true), Some(3));
    assert_eq!(bar_of(day("2024-08-12"), &bars, days, true), Some(3));
}

#[test]
fn a_date_before_the_oldest_bar_is_nowhere() {
    let bars = daily();
    let days = calendar(Timeframe::DAY_1);
    assert_eq!(bar_of(day("2024-08-06"), &bars, days, true), None);
}

#[test]
fn a_later_date_gets_the_slot_its_bar_will_open_in_past_the_weekend() {
    let bars = daily();
    let days = calendar(Timeframe::DAY_1);
    // Tue 13 is one bar after Mon 12; Mon 19 is five (13, 14, 15, 16, 19).
    assert_eq!(bar_of(day("2024-08-13"), &bars, days, true), Some(4));
    assert_eq!(bar_of(day("2024-08-19"), &bars, days, true), Some(8));
    assert_eq!(bar_of(day("2024-08-17"), &bars, days, true), Some(8));
    assert_eq!(bar_of(day("2024-08-13"), &bars, days, false), None);
}

#[test]
fn an_intraday_date_takes_the_first_bar_of_its_session() {
    let open = 9 * HOUR_MS + HOUR_MS / 2;
    let bars = vec![
        candle((2024, 8, 8), open),
        candle((2024, 8, 8), open + HOUR_MS),
        candle((2024, 8, 9), open),
        candle((2024, 8, 9), open + HOUR_MS),
    ];
    let hours = calendar(Timeframe::HOUR_1);
    assert_eq!(bar_of(day("2024-08-09"), &bars, hours, true), Some(2));
    assert_eq!(bar_of(day("2024-08-08"), &bars, hours, true), Some(0));
    // Mon 12 opens after the five bars left of Fri 9.
    assert_eq!(bar_of(day("2024-08-12"), &bars, hours, true), Some(9));
}

#[test]
fn a_weekly_bar_takes_every_date_of_its_week() {
    let bars = vec![candle((2024, 7, 29), 0), candle((2024, 8, 5), 0)];
    let weeks = calendar(Timeframe::WEEK_1);
    assert_eq!(bar_of(day("2024-08-01"), &bars, weeks, true), Some(0));
    assert_eq!(bar_of(day("2024-08-09"), &bars, weeks, true), Some(1));
    assert_eq!(bar_of(day("2024-08-12"), &bars, weeks, true), Some(2));
    assert_eq!(bar_of(day("2024-07-26"), &bars, weeks, true), None);
}

fn event(kind: EventKind, day_number: i32, index: usize) -> EventRef {
    EventRef {
        kind,
        day: Day::from_epoch_days(day_number),
        public_ms: None,
        index,
    }
}

#[test]
fn close_events_of_a_kind_share_a_marker_and_other_kinds_stack_over_it() {
    use EventKind::{Dividend, Split};
    let markers = arrange(
        vec![
            (100.0, event(Split, 2, 0)),
            (100.0, event(Dividend, 1, 0)),
            (106.0, event(Dividend, 2, 1)),
            (300.0, event(Dividend, 3, 2)),
        ],
        16.0,
    );
    let shape: Vec<(EventKind, f32, usize, usize)> = markers
        .iter()
        .map(|m| (m.kind, m.x, m.row, m.events.len()))
        .collect();
    assert_eq!(
        shape,
        [
            (Dividend, 106.0, 0, 2),
            (Dividend, 300.0, 0, 1),
            (Split, 100.0, 1, 1),
        ]
    );
}

#[test]
fn a_run_of_close_events_still_yields_a_marker_every_width() {
    let placed = (0..10)
        .map(|n| (n as f32 * 5.0, event(EventKind::Dividend, n, n as usize)))
        .collect();
    let markers = arrange(placed, 16.0);
    assert_eq!(markers.len(), 3);
    assert_eq!(markers.iter().map(|m| m.events.len()).sum::<usize>(), 10);
}

#[test]
fn the_setting_picks_which_kinds_are_marked() {
    use degenview_fundamentals::{Dividend, Payment, Split};
    let actions = CorporateActions {
        dividends: vec![Dividend {
            id: "d".into(),
            ex_date: day("2024-08-09"),
            record_date: None,
            payable_date: None,
            payment: Payment::Stock {
                shares_per_share: 0.1,
            },
        }],
        splits: vec![Split {
            id: "s".into(),
            ex_date: day("2024-08-12"),
            record_date: None,
            payable_date: None,
            old_shares: 1.0,
            new_shares: 4.0,
        }],
    };
    let only_splits = EventMarkers {
        dividends: false,
        splits: true,
        earnings: false,
        ..EventMarkers::default()
    };
    let kinds: Vec<EventKind> = events(Some(&actions), &[], only_splits)
        .iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, [EventKind::Split]);
    assert_eq!(
        events(Some(&actions), &[], EventMarkers::default()).len(),
        2
    );
}

#[test]
fn a_release_after_the_close_marks_the_next_session_only_on_bars_shorter_than_a_day() {
    let release = |utc_hour: i64| degenview_fundamentals::ResultsRelease {
        announcement: Some(degenview_fundamentals::Filing {
            accession: "a".into(),
            form: "8-K".into(),
            filed: day("2024-08-08"),
            period: None,
            accepted_ms: day("2024-08-08").midnight_utc_ms() + utc_hour * HOUR_MS,
            document: String::new(),
            description: String::new(),
            items: vec!["2.02".into()],
        }),
        report: None,
    };
    // 20:30 UTC is 16:30 in New York in August; 11:00 UTC is before the open.
    for (utc_hour, after_close, intraday) in [(21, true, "2024-08-09"), (11, false, "2024-08-08")] {
        let events = events(None, &[release(utc_hour)], EventMarkers::default());
        assert_eq!(events[0].day, day("2024-08-08"));
        assert_eq!(
            new_york(events[0].public_ms.expect("released")).1,
            after_close
        );
        assert_eq!(
            marked_day(&events[0], calendar(Timeframe::HOUR_1)),
            day(intraday)
        );
        assert_eq!(
            marked_day(&events[0], calendar(Timeframe::DAY_1)),
            day("2024-08-08")
        );
    }
}

/// A folded length opens its bars at UTC midnight, which is the evening before in New York.
#[test]
fn a_quarter_end_event_stays_in_its_quarter_on_folded_bars() {
    let bar = |month| {
        let open_time = days_from_civil(2026, month, 1) * DAY_MS;
        Kline {
            open_time,
            ..candle((2026, month, 1), 0)
        }
    };
    let bars = [bar(1), bar(4)];
    let quarters = calendar(Timeframe::MONTH_3);
    assert_eq!(bar_of(day("2026-03-31"), &bars, quarters, true), Some(0));
    assert_eq!(bar_of(day("2026-04-01"), &bars, quarters, true), Some(1));
    // The same on the date the newest bar's period ends, and the day after.
    assert_eq!(bar_of(day("2026-06-30"), &bars, quarters, true), Some(1));
    assert_eq!(bar_of(day("2026-07-01"), &bars, quarters, true), Some(2));
}

#[test]
fn a_release_during_the_session_is_marked_on_the_bar_it_happened_in() {
    let open = 9 * HOUR_MS + HOUR_MS / 2;
    // Four hourly bars of Thursday 8 and two of Friday 9 August 2024.
    let bars: Vec<Kline> = [(8, 0), (8, 1), (8, 2), (8, 3), (9, 0), (9, 1)]
        .map(|(date, hour)| candle((2024, 8, date), open + hour * HOUR_MS))
        .to_vec();
    let hours = calendar(Timeframe::HOUR_1);
    // New York wall time on 8 August, as UTC milliseconds.
    let at = |ms_of_day: i64| days_from_civil(2024, 8, 8) * DAY_MS + 4 * HOUR_MS + ms_of_day;
    let released = |public_ms: i64| EventRef {
        public_ms: Some(public_ms),
        ..event(EventKind::Earnings, day("2024-08-08").epoch_days(), 0)
    };
    let placed =
        |public_ms, bars: &[Kline], future| bar_of_event(&released(public_ms), bars, hours, future);
    // 07:00, before the open: the session's first bar.
    assert_eq!(placed(at(7 * HOUR_MS), &bars, true), Some(0));
    // 12:30: the third bar, 11:30 to 12:30, ends as it is made public; the fourth holds it.
    assert_eq!(placed(at(12 * HOUR_MS + HOUR_MS / 2), &bars, true), Some(3));
    // 17:00, after the close: the next session.
    assert_eq!(placed(at(17 * HOUR_MS), &bars, true), Some(4));
    // Made public past every bar drawn: the slot to come, and nowhere without one.
    let noon = at(12 * HOUR_MS);
    assert_eq!(placed(noon, &bars[..2], true), Some(2));
    assert_eq!(placed(noon, &bars[..2], false), None);
    // A daily bar keeps the date.
    let days = calendar(Timeframe::DAY_1);
    let daily_bars = daily();
    assert_eq!(
        bar_of_event(&released(at(12 * HOUR_MS)), &daily_bars, days, true),
        Some(1)
    );
}

/// Candles may lag a session behind a release; its marker must still wait for the release.
#[test]
fn a_release_past_lagging_candles_waits_for_its_own_slot() {
    let hours = calendar(Timeframe::HOUR_1);
    // Thursday 8 August 2024, the newest bar opening 14:30 New York.
    let bars = [
        candle((2024, 8, 8), 13 * HOUR_MS + HOUR_MS / 2),
        candle((2024, 8, 8), 14 * HOUR_MS + HOUR_MS / 2),
    ];
    // Friday 12:30 New York.
    let public = days_from_civil(2024, 8, 9) * DAY_MS + (16 * HOUR_MS + HOUR_MS / 2);
    let event = EventRef {
        kind: EventKind::Earnings,
        day: day("2024-08-09"),
        public_ms: Some(public),
        index: 0,
    };
    // Past the newest: 15:30, then Friday's 9:30, 10:30, 11:30 and 12:30.
    assert_eq!(
        bar_of_event(&event, &bars, hours, true),
        Some(bars.len() + 4)
    );
}

#[test]
fn a_chart_with_the_extended_hours_marks_the_hours_it_draws() {
    let hours = Calendar {
        grid: Grid::Us24h,
        timeframe: Timeframe::HOUR_1,
    };
    // Thu 8 16:00 and 19:00, the night that counts for Fri 9 (20:00 on Thu), Fri 07:00.
    let bars = vec![
        candle((2024, 8, 8), 16 * HOUR_MS),
        candle((2024, 8, 8), 19 * HOUR_MS),
        candle((2024, 8, 8), 20 * HOUR_MS),
        candle((2024, 8, 9), 7 * HOUR_MS),
    ];
    // A date starts with its night, not with the first bar of its date in UTC.
    assert_eq!(bar_of(day("2024-08-09"), &bars, hours, true), Some(2));
    let released = |bar: &Kline| {
        let public_ms = bar.open_time + HOUR_MS / 12;
        EventRef {
            kind: EventKind::Earnings,
            day: new_york(public_ms).0,
            public_ms: Some(public_ms),
            index: 0,
        }
    };
    for (at, bar) in bars.iter().enumerate() {
        assert_eq!(
            bar_of_event(&released(bar), &bars, hours, true),
            Some(at),
            "a release inside bar {at}"
        );
    }
    // Without the night, a release after 20:00 waits for the next pre market.
    let extended = Calendar {
        grid: Grid::UsExtended,
        ..hours
    };
    let drawn = vec![bars[0].clone(), bars[1].clone(), bars[3].clone()];
    assert_eq!(
        bar_of_event(&released(&bars[2]), &drawn, extended, true),
        Some(2)
    );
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

#[test]
fn a_chart_marks_the_releases_of_its_economies_and_only_those_to_come_when_asked() {
    let release = |at_ms, country: &str| EconomicEvent {
        at_ms,
        country: country.to_owned(),
        name: "CPI".to_owned(),
        actual: None,
        forecast: None,
        prior: None,
        unit: Default::default(),
        digits: 1,
        exact_time: true,
        importance: Default::default(),
        sector: None,
    };
    let now = 10 * DAY_MS;
    let held = [
        release(now - 1, "us"),
        release(now + 1, "us"),
        release(now + 1, "jp"),
        release(now + 2, "eu"),
    ];
    let marked = |shown| {
        releases(&held, &["eu", "us"], shown, now)
            .iter()
            .map(|event| event.index)
            .collect::<Vec<_>>()
    };
    let all = EventMarkers {
        economic_only_future: false,
        ..EventMarkers::default()
    };
    assert_eq!(marked(EventMarkers::default()), [1, 3]);
    assert_eq!(marked(all), [0, 1, 3]);
    let off = EventMarkers {
        economic: false,
        ..all
    };
    assert!(marked(off).is_empty());
    assert!(releases(&held, &[], all, now).is_empty());
}

#[test]
fn a_run_of_releases_stays_in_one_row() {
    let placed = (0..12)
        .map(|at| (at as f32 * 9.0, event(EventKind::Economic, at, at as usize)))
        .collect();
    let markers = arrange(placed, 17.0);
    assert!(markers.len() > 1);
    assert!(markers.iter().all(|marker| marker.row == 0));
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
        importance: crate::model::calendar::Importance::High,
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
fn a_release_of_an_unknown_time_stays_to_the_end_of_its_date() {
    let date = days_from_civil(2024, 8, 9) * DAY_MS;
    let held = [release_at(date, false), release_at(date, true)];
    let marked = |now| {
        releases(&held, &["us"], EventMarkers::default(), now)
            .iter()
            .map(|event| (event.index, event.public_ms))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        marked(date + 20 * HOUR_MS),
        [(0, Some(date + 12 * HOUR_MS))]
    );
    assert!(marked(date + DAY_MS).is_empty());
}

#[test]
fn a_market_without_a_session_trades_to_the_end_of_its_bar() {
    let (bars, hours) = coin_hours();
    // 22:00 New York is past a stock's close, which a coin has none of.
    let late = Kline {
        open_time: days_from_civil(2024, 8, 9) * DAY_MS + 2 * HOUR_MS,
        close_time: days_from_civil(2024, 8, 9) * DAY_MS + 3 * HOUR_MS - 1,
        ..bars[0]
    };
    assert_eq!(traded_until(&late, hours), late.close_time);
}
