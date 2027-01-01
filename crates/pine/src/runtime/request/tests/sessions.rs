//! Stocks: candles dated at midnight, sessions that open later.

use super::*;

/// The plots of a `strategy()` script over a stock's Range chart.
fn strategy_plots(source: &str, chart: &[Kline]) -> Vec<Vec<Option<f64>>> {
    let stock_range = SymbolInfo {
        kind: "stock".to_owned(),
        grid: Grid::UsEquities,
        chart: degenview_bars::ChartKind::Range,
        ..SymbolInfo::default()
    };
    loaded_script(
        stock_range,
        &format!("//@version=6\nstrategy(\"T\")\n{source}"),
        TestProvider::default(),
        chart,
        3_600.0,
        None,
    )
}

#[test]
fn a_stock_bar_reads_the_candles_that_end_inside_it_not_the_next_sessions() {
    // TradingView, probes R2 and S1: a "240" request on an AAPL 1D chart reads the last candle
    // of the day, whose predecessor is on the same day. The daily bar opens at 14:30 UTC and
    // the 4h candles are cut at 12, 16 and 20 UTC, so the next day's 12:00 candle opens before
    // the bar's nominal end but ends after the session.
    let hour = 3_600_000;
    let day = 24 * hour;
    let chart: Vec<Kline> = (0..3)
        .map(|d| bar(d * day + 14 * hour + hour / 2, 1.0))
        .collect();
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: String::new(),
            interval: 14_400.0,
            depth: SeriesDepth::Chart,
        },
        (0..4)
            .flat_map(|d| {
                [12, 16, 20].map(|h| Kline {
                    close_time: d * day + (h + 4) * hour - 1,
                    ..bar(d * day + h * hour, 1.0)
                })
            })
            .collect(),
    );
    let plots = loaded(
        "plot(request.security(syminfo.tickerid, \"240\", time))\n\
         plot(request.security(syminfo.tickerid, \"240\", timeframe.change(\"D\") ? 1.0 : 0.0))",
        provider,
        &chart,
        86_400.0,
        None,
    );
    let last_candle: Vec<_> = (0..3).map(|d| Some((d * day + 20 * hour) as f64)).collect();
    assert_eq!(plots[0], last_candle);
    assert_eq!(
        plots[1],
        [Some(0.0); 3],
        "the last candle of a day opens no day"
    );
}

#[test]
fn timeframe_change_in_a_request_cuts_periods_in_the_requested_markets_hours() {
    // TradingView, probe Q1: a request for AAPL counts the same from a crypto chart as from an
    // AAPL one. Two sessions of AAPL 30-minute bars, whose four-hour periods open at 09:30 and
    // 13:30 New York: three changes after the first run.
    struct Stock(Vec<Kline>);
    impl SecurityDataProvider for Stock {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(self.0.clone())
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::UsEquities
        }
    }
    const HALF_HOUR: i64 = 1_800_000;
    let open = time::calendar::make(2026, 11, 9, 14, 30, 0, 0).unwrap();
    let stock: Vec<Kline> = [0, 86_400_000]
        .into_iter()
        .flat_map(|day| (0..13).map(move |index| open + day + index * HALF_HOUR))
        .map(|open_time| bar(open_time, 1.0))
        .collect();
    // A crypto chart of the same two days, every half hour of them.
    let chart: Vec<Kline> = (0..96)
        .map(|index| bar(open + index * HALF_HOUR, 1.0))
        .collect();
    let plots = loaded(
        "plot(request.security(\"NASDAQ:AAPL\", \"30\", ta.cum(timeframe.change(\"240\") ? 1.0 : 0.0)))",
        Stock(stock),
        &chart,
        1_800.0,
        None,
    );
    assert_eq!(plots[0].last(), Some(&Some(3.0)));
}

#[test]
fn a_stocks_day_and_week_are_timed_at_their_sessions() {
    // TradingView dates a US stock's daily and weekly bars at the session open, 09:30 New York,
    // and closes them with their last session; the providers date them at a midnight (#1714).
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
    let candle = |day: i64, days: i64| Kline {
        close_time: dated(day) + days * DAY - 1,
        ..bar(dated(day), 1.0)
    };
    struct Stock(Vec<Kline>, Vec<Kline>);
    impl SecurityDataProvider for Stock {
        fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(if key.interval > 86_400.0 {
                self.1.clone()
            } else {
                self.0.clone()
            })
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::UsEquities
        }
    }
    let stock = Stock(
        vec![candle(22, 1), candle(23, 1), candle(24, 1)],
        vec![candle(14, 7), candle(21, 7)],
    );
    // A crypto chart's hourly bars, asking for a stock: the times are the stock's.
    let at = |day: i64, hour: i64| dated(day) + hour * HOUR;
    let chart: Vec<Kline> = [at(23, 20), at(24, 15)]
        .into_iter()
        .map(|open| Kline {
            close_time: open + HOUR - 1,
            ..bar(open, 1.0)
        })
        .collect();
    let plots = loaded(
        "[d, dc] = request.security(\"NASDAQ:MSFT\", \"1D\", [time, time_close], lookahead = barmerge.lookahead_on)\n\
         [w, wc] = request.security(\"NASDAQ:MSFT\", \"1W\", [time, time_close], lookahead = barmerge.lookahead_on)\n\
         plot(d)\nplot(dc)\nplot(w)\nplot(wc)",
        stock,
        &chart,
        3_600.0,
        None,
    );
    let both = |a: i64, b: i64| vec![Some(a as f64), Some(b as f64)];
    let open = |day: i64| at(day, 14) + HOUR / 2;
    assert_eq!(plots[0], both(open(23), open(24)));
    // Christmas Eve is a half day: 13:00 New York, and it ends the week.
    assert_eq!(plots[1], both(at(23, 21), at(24, 18)));
    assert_eq!(plots[2], both(open(21), open(21)));
    assert_eq!(plots[3], both(at(24, 18), at(24, 18)));

    // The stock's own daily chart reads the same times for its bars, and for a fill on one.
    let symbol = SymbolInfo {
        kind: "stock".to_owned(),
        grid: Grid::UsEquities,
        ..SymbolInfo::default()
    };
    let days = [candle(22, 1), candle(23, 1)];
    let plots = loaded_as(
        symbol,
        "plot(time)\nplot(time_close)\nplot(time(\"D\"))\nplot(time(\"W\"))\nplot(time_close(\"W\"))\n\
         plot(request.security(syminfo.tickerid, \"D\", time))\n\
         plot(chart.point.now(close).time)\nplot(hour())\nplot(minute())",
        TestProvider::default(),
        &days,
        86_400.0,
        None,
    );
    assert_eq!(plots[0], both(open(22), open(23)));
    assert_eq!(plots[1], both(at(22, 21), at(23, 21)));
    assert_eq!(plots[2], plots[0]);
    assert_eq!(plots[3], both(open(21), open(21)));
    assert_eq!(plots[4], both(at(24, 18), at(24, 18)));
    assert_eq!(plots[5], plots[0]);
    assert_eq!(plots[6], plots[0]);
    assert_eq!(plots[7], vec![Some(14.0); 2]);
    assert_eq!(plots[8], vec![Some(30.0); 2]);
}

/// Hourly crypto candles for any symbol but the stock the chart shows.
struct Crypto(Vec<Kline>);

impl SecurityDataProvider for Crypto {
    fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
        Some(self.0.clone())
    }
    fn grid(&self, _symbol: &str) -> Grid {
        Grid::Utc
    }
}

#[test]
fn a_stocks_daily_bar_takes_the_intrabars_of_its_session_only() {
    // TradingView, `NASDAQ:AAPL` 1D reading `BINANCE:BTCUSDT` 60 (2026-12-24): seven
    // intrabars, 14:00 to 20:00 UTC, none from before the open.
    const HOUR: i64 = 3_600_000;
    let day = time::calendar::make(2026, 12, 22, 0, 0, 0, 0).unwrap();
    let hours = (0..24)
        .map(|hour| Kline {
            close_time: day + (hour + 1) * HOUR - 1,
            ..bar(day + hour * HOUR, 1.0)
        })
        .collect();
    let symbol = SymbolInfo {
        kind: "stock".to_owned(),
        grid: Grid::UsEquities,
        ..SymbolInfo::default()
    };
    let chart = [Kline {
        close_time: day + 24 * HOUR - 1,
        ..bar(day, 1.0)
    }];
    let plots = loaded_as(
        symbol,
        "t = request.security_lower_tf(\"BINANCE:BTCUSDT\", \"60\", time)\n\
         plot(array.size(t))\nplot(array.first(t))",
        Crypto(hours),
        &chart,
        86_400.0,
        None,
    );
    assert_eq!(plots[0], vec![Some(7.0)]);
    assert_eq!(plots[1], vec![Some((day + 14 * HOUR) as f64)]);
}

#[test]
fn an_intraday_bar_reads_a_stocks_day_once_its_session_has_opened() {
    // TradingView, `BINANCE:BTCUSDT` reading `NASDAQ:MSFT` with lookahead_on (2026-12-24): on a
    // 1h chart the 14:00 UTC bar reads the day before and the 15:00 bar the day; a daily bar
    // reads by date.
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    struct Stock(Vec<Kline>);
    impl SecurityDataProvider for Stock {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(self.0.clone())
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::UsEquities
        }
    }
    let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
    let stock = || {
        Stock(
            [18, 21]
                .map(|day| Kline {
                    close_time: dated(day) + DAY - 1,
                    ..bar(dated(day), day as f64)
                })
                .to_vec(),
        )
    };
    let read = |options: &str, chart: &[i64], seconds: f64| {
        let chart: Vec<Kline> = chart
            .iter()
            .map(|&open| Kline {
                close_time: open + (seconds as i64) * 1_000 - 1,
                ..bar(open, 1.0)
            })
            .collect();
        loaded(
            &format!(
                "plot(request.security(\"NASDAQ:MSFT\", \"1D\", close, \
                 lookahead = barmerge.lookahead_on{options}))"
            ),
            stock(),
            &chart,
            seconds,
            None,
        )
        .remove(0)
    };
    let hours = [dated(21), dated(21) + 14 * HOUR, dated(21) + 15 * HOUR];
    assert_eq!(
        read("", &hours, 3_600.0),
        [Some(18.0), Some(18.0), Some(21.0)]
    );
    assert_eq!(
        read("", &[dated(20), dated(21)], 86_400.0),
        [Some(18.0), Some(21.0)]
    );
    // With only the newest candle counted there is nothing to read before its session, and
    // `gaps_on` gives it on the first bar after the open.
    for gaps in ["", ", gaps = barmerge.gaps_on"] {
        let counted = read(&format!(", calc_bars_count = 1{gaps}"), &hours, 3_600.0);
        assert_eq!(counted, [None, None, Some(21.0)], "{gaps}");
    }
}

#[test]
fn a_live_bar_the_session_opens_inside_reads_the_new_day_without_lookahead() {
    // TradingView, BTC 1h reading MSFT's day, the 14:00 UTC bar forming at 14:30 (2026-12-24):
    // without lookahead it turns to the new day, with it the bar keeps the day before.
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    struct Stock(Vec<Kline>);
    impl SecurityDataProvider for Stock {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(self.0.clone())
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::UsEquities
        }
    }
    let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
    let read = |options: &str, minute: i64| {
        let stock = Stock(
            [23, 24]
                .map(|day| Kline {
                    close_time: dated(day) + DAY - 1,
                    ..bar(dated(day), day as f64)
                })
                .to_vec(),
        );
        let hour = |hour: i64| Kline {
            close_time: dated(24) + (hour + 1) * HOUR - 1,
            ..bar(dated(24) + hour * HOUR, 1.0)
        };
        let plots = loaded(
            &format!("plot(request.security(\"NASDAQ:MSFT\", \"1D\", close{options}))"),
            stock,
            &[hour(13)],
            3_600.0,
            Some((hour(14), dated(24) + 14 * HOUR + minute * 60_000)),
        );
        plots[0].last().copied().flatten()
    };
    let ahead = ", lookahead = barmerge.lookahead_on";
    assert_eq!(read("", 10), Some(23.0));
    assert_eq!(read("", 40), Some(24.0));
    // With gaps, the day is not over: nothing yet.
    assert_eq!(read(", gaps = barmerge.gaps_on", 40), None);
    assert_eq!(read(", calc_bars_count = 1", 10), None);
    assert_eq!(read(", calc_bars_count = 1", 40), Some(24.0));
    assert_eq!(read(ahead, 40), Some(23.0));
}

#[test]
fn a_fill_is_dated_at_its_bars_time_whatever_the_candles_length() {
    // A price-based chart's live bar has no close yet: it is not a day for all that.
    const HOUR: i64 = 3_600_000;
    let open = time::calendar::make(2026, 12, 22, 17, 0, 0, 0).unwrap();
    let chart = [open, open + HOUR].map(|open| Kline {
        close_time: i64::MAX,
        ..bar(open, 1.0)
    });
    let plots = strategy_plots(
        "if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
         plot(strategy.opentrades.entry_time(0))",
        &chart,
    );
    assert_eq!(plots[0][1], Some((open + HOUR) as f64));
}

#[test]
fn the_charts_times_inside_a_stocks_request_stay_the_charts() {
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    let day = time::calendar::make(2026, 12, 22, 0, 0, 0, 0).unwrap();
    let chart = [13, 14].map(|hour| Kline {
        close_time: day + (hour + 1) * HOUR - 1,
        ..bar(day + hour * HOUR, 1.0)
    });
    struct Stock(Kline);
    impl SecurityDataProvider for Stock {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(vec![self.0.clone()])
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::UsEquities
        }
    }
    let daily = Kline {
        close_time: day - 1,
        ..bar(day - DAY, 1.0)
    };
    let plots = loaded(
        "[l, f, r] = request.security(\"NASDAQ:MSFT\", \"1D\", [chart.left_visible_bar_time, \
         last_bar_time, chart.right_visible_bar_time], lookahead = barmerge.lookahead_on)\n\
         plot(l)\nplot(f)\nplot(r)",
        Stock(daily),
        &chart,
        3_600.0,
        None,
    );
    let last = |plot: &Vec<Option<f64>>| plot[1];
    assert_eq!(last(&plots[0]), Some((day + 13 * HOUR) as f64));
    assert_eq!(last(&plots[1]), Some((day + 14 * HOUR) as f64));
    assert_eq!(last(&plots[2]), Some((day + 14 * HOUR) as f64));
}

#[test]
fn a_daily_bar_reads_a_stocks_week_dated_at_new_york_midnight() {
    // Alpaca dates its candles at New York's midnight, five hours after a UTC day begins.
    const DAY: i64 = 86_400_000;
    struct Stock(Vec<Kline>);
    impl SecurityDataProvider for Stock {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(self.0.clone())
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::UsEquities
        }
    }
    let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
    let weeks = [14, 21]
        .map(|day| bar(dated(day) + 5 * 3_600_000, day as f64))
        .to_vec();
    let chart = [20, 21].map(|day| Kline {
        close_time: dated(day) + DAY - 1,
        ..bar(dated(day), 1.0)
    });
    let plots = loaded(
        "plot(request.security(\"NASDAQ:MSFT\", \"1W\", close, lookahead = barmerge.lookahead_on))",
        Stock(weeks),
        &chart,
        86_400.0,
        None,
    );
    assert_eq!(plots[0], [Some(14.0), Some(21.0)]);
}

#[test]
fn a_stocks_last_closed_week_is_the_requests_last_confirmed_history_candle() {
    // A stock's week stops trading at Friday's close, inside its calendar week: the candle after
    // it is next week's, not the rest of this one (TradingView, probe R3 on AAPL 1D, 2026-11-26:
    // the earlier completed week reads islastconfirmedhistory on each of its chart bars).
    const DAY_MS: i64 = 86_400_000;
    // Daily bars of Mon 9 to Fri 13 Nov 2026 and Mon 16 to Wed 18 Nov.
    let monday = time::calendar::make(2026, 11, 9, 0, 0, 0, 0).unwrap();
    let chart: Vec<Kline> = [0, 1, 2, 3, 4, 7, 8, 9]
        .into_iter()
        .map(|day| bar(monday + day * DAY_MS, 1.0))
        .collect();
    let stock = SymbolInfo {
        kind: "stock".to_owned(),
        grid: Grid::UsEquities,
        ..SymbolInfo::default()
    };
    let flags = |bars: usize| -> Vec<f64> {
        loaded_as(
            stock.clone(),
            "plot(request.security(syminfo.tickerid, \"W\", barstate.islastconfirmedhistory ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))",
            TestProvider::default(),
            &chart[..bars],
            86_400.0,
            None,
        )[0]
        .iter()
        .map(|value| value.unwrap())
        .collect()
    };
    assert_eq!(flags(8), [1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    // A history that ends on a Friday's close has that week last.
    assert_eq!(flags(5), [1.0; 5]);
}

#[test]
fn a_years_short_last_period_closes_where_the_next_years_first_opens() {
    // TradingView, BTCUSDT 1D (probe R13, 2026-11-26): the three-week period that opens on
    // 29 December 2025 reads time_close 5 January, and the next one 26 January.
    const DAY_MS: i64 = 86_400_000;
    let first = time::calendar::make(2025, 12, 22, 0, 0, 0, 0).unwrap();
    // Daily bars from 22 December to 11 January, each closing at its day of the run.
    let chart: Vec<Kline> = (0..21)
        .map(|day| bar(first + day * DAY_MS, day as f64))
        .collect();
    let plots = loaded(
        "plot(request.security(syminfo.tickerid, \"3W\", close))\n\
         plot(request.security(syminfo.tickerid, \"3W\", time_close, lookahead = barmerge.lookahead_on))",
        TestProvider::default(),
        &chart,
        86_400.0,
        None,
    );
    // The short period (29 December to 4 January) is read from the bar that closes it.
    assert_eq!(
        plots[0][12],
        Some(6.0),
        "3 January still reads the period before"
    );
    assert_eq!(plots[0][13], Some(13.0), "4 January closes the short one");
    let close = |month, date| time::calendar::make(2026, month, date, 0, 0, 0, 0).unwrap() as f64;
    assert_eq!(plots[1][9], Some(close(1, 5)), "31 December");
    assert_eq!(plots[1][16], Some(close(1, 26)), "7 January");
}
