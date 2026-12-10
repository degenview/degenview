use super::*;
use crate::market::bucket::Grid;

fn tf(text: &str) -> Timeframe {
    Timeframe::parse(text).unwrap()
}

/// Lengths a user may pick, short to long, odd ones among them.
const TABLE: [&str; 24] = [
    "1m", "2m", "3m", "5m", "7m", "13m", "22m", "30m", "45m", "1h", "3h", "10h", "24h", "1D", "2D",
    "3D", "5D", "1W", "2W", "1M", "2M", "3M", "6M", "1Y",
];

const CANDLE_SOURCES: [DataSource; 12] = [
    DataSource::Binance,
    DataSource::Coinbase,
    DataSource::Okx,
    DataSource::Kraken,
    DataSource::Bybit,
    DataSource::Gate,
    DataSource::Mexc,
    DataSource::Alpaca,
    DataSource::DexScreener,
    DataSource::Oanda,
    DataSource::Tiingo,
    DataSource::CTrader,
];

#[test]
fn every_native_is_its_own_base_and_lists_are_shortest_first() {
    for source in CANDLE_SOURCES {
        let natives = source.natives();
        assert!(
            natives.windows(2).all(|pair| pair[0] < pair[1]),
            "{source:?}"
        );
        for native in natives {
            assert_eq!(
                Grid::Utc.fold_base(*native, natives),
                Some(*native),
                "{source:?} {native}"
            );
        }
    }
}

#[test]
fn okx_folds_what_it_cuts_off_the_utc_grid_and_the_year() {
    let base = |text: &str| {
        DataSource::Okx
            .plan(tf(text))
            .map(|plan| plan.base().label())
    };
    // Its own 2D and 3D are counted from days that are not ours, so days are folded.
    assert_eq!(base("2D").as_deref(), Some("1D"));
    assert_eq!(base("3D").as_deref(), Some("1D"));
    // It has no 8-hour bar, and no year.
    assert_eq!(base("8h").as_deref(), Some("4h"));
    assert_eq!(base("1Y").as_deref(), Some("3M"));
    assert_eq!(base("22m").as_deref(), Some("1m"));
    for text in TABLE {
        assert!(DataSource::Okx.serves(tf(text)), "{text}");
    }
}

#[test]
fn bybit_has_every_bar_on_our_grid_and_folds_quarters_and_years_from_months() {
    let base = |text: &str| {
        DataSource::Bybit
            .plan(tf(text))
            .map(|plan| plan.base().label())
    };
    for text in ["3M", "1Y", "2M", "6M"] {
        assert_eq!(base(text).as_deref(), Some("1M"), "{text}");
    }
    assert_eq!(base("12h").as_deref(), Some("12h"));
    assert_eq!(base("8h").as_deref(), Some("4h"));
    assert_eq!(base("3D").as_deref(), Some("1D"));
    assert_eq!(base("2W").as_deref(), Some("1W"));
    for text in TABLE {
        assert!(DataSource::Bybit.serves(tf(text)), "{text}");
    }
}

#[test]
fn kraken_folds_its_thursday_weeks_and_everything_above_a_day_from_days() {
    let base = |text: &str| {
        DataSource::Kraken
            .plan(tf(text))
            .map(|plan| plan.base().label())
    };
    for text in ["1W", "2W", "1M", "3M", "1Y", "3D"] {
        assert_eq!(base(text).as_deref(), Some("1D"), "{text}");
    }
    assert_eq!(base("3m").as_deref(), Some("1m"));
    assert_eq!(base("2h").as_deref(), Some("1h"));
    assert_eq!(base("6h").as_deref(), Some("1h"));
    assert_eq!(base("8h").as_deref(), Some("4h"));
    assert_eq!(base("12h").as_deref(), Some("4h"));
    for text in TABLE {
        assert!(DataSource::Kraken.serves(tf(text)), "{text}");
    }
}

#[test]
fn mexc_has_its_ten_bars_and_folds_the_rest() {
    let base = |text: &str| {
        DataSource::Mexc
            .plan(tf(text))
            .map(|plan| plan.base().label())
    };
    // It has no 3-minute, 2-hour, 6-hour or 12-hour bar.
    assert_eq!(base("3m").as_deref(), Some("1m"));
    assert_eq!(base("2h").as_deref(), Some("1h"));
    assert_eq!(base("6h").as_deref(), Some("1h"));
    assert_eq!(base("12h").as_deref(), Some("4h"));
    assert_eq!(base("8h").as_deref(), Some("8h"));
    for text in ["3M", "1Y", "6M"] {
        assert_eq!(base(text).as_deref(), Some("1M"), "{text}");
    }
    for text in TABLE {
        assert!(DataSource::Mexc.serves(tf(text)), "{text}");
    }
}

#[test]
fn gate_has_every_documented_bar_on_our_grid_and_folds_the_rest() {
    let base = |text: &str| {
        DataSource::Gate
            .plan(tf(text))
            .map(|plan| plan.base().label())
    };
    // It answers 3m, 2h, 6h and 12h as well, but does not document them.
    assert_eq!(base("3m").as_deref(), Some("1m"));
    assert_eq!(base("2h").as_deref(), Some("1h"));
    assert_eq!(base("6h").as_deref(), Some("1h"));
    assert_eq!(base("12h").as_deref(), Some("4h"));
    for text in ["3M", "1Y", "6M"] {
        assert_eq!(base(text).as_deref(), Some("1M"), "{text}");
    }
    assert_eq!(base("8h").as_deref(), Some("8h"));
    for text in TABLE {
        assert!(DataSource::Gate.serves(tf(text)), "{text}");
    }
}

#[test]
fn a_source_without_candles_has_no_natives() {
    for source in [
        DataSource::CoinGecko,
        DataSource::Polymarket,
        DataSource::Kalshi,
        DataSource::CoinMarketCap,
    ] {
        assert!(source.natives().is_empty(), "{source:?}");
        assert_eq!(source.plan(Timeframe::HOUR_1), None, "{source:?}");
    }
}

#[test]
fn binance_has_the_documented_intervals_without_its_own_three_days() {
    let labels: Vec<String> = DataSource::Binance
        .natives()
        .iter()
        .map(|t| t.label())
        .collect();
    assert_eq!(
        labels,
        [
            "1s", "1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1D", "1W",
            "1M"
        ]
    );
    // Its 3d bars start on a day that is not a multiple of three since 1970, so 3D is a fold of 1D.
    assert_eq!(
        DataSource::Binance.plan(tf("3D")).unwrap().base(),
        Timeframe::DAY_1
    );
}

#[test]
fn coinbase_has_its_six_granularities() {
    let seconds: Vec<i64> = DataSource::Coinbase
        .natives()
        .iter()
        .map(|t| t.nominal_ms() / 1_000)
        .collect();
    assert_eq!(seconds, [60, 300, 900, 3_600, 21_600, 86_400]);
}

#[test]
fn alpaca_serves_only_what_divides_the_hour_and_the_day_week_and_month() {
    let labels: Vec<String> = DataSource::Alpaca
        .natives()
        .iter()
        .map(|t| t.label())
        .collect();
    assert_eq!(labels, ["1m", "5m", "15m", "30m", "1h", "1D", "1W", "1M"]);
    // Alpaca has 3Hour and 4Min bars; those are not on our grid, so they are folded. A stock's
    // hours are cut from the 09:30 open, which its clock-hour bars are not: they fold from the
    // half hours.
    assert_eq!(
        DataSource::Alpaca.plan(tf("3h")).unwrap().base(),
        Timeframe::new(30, TimeUnit::Minute).unwrap()
    );
    assert_eq!(
        DataSource::Alpaca.plan(tf("4m")).unwrap().base(),
        Timeframe::MINUTE_1
    );
}

#[test]
fn geckoterminal_has_its_seven_aggregates() {
    let labels: Vec<String> = DataSource::DexScreener
        .natives()
        .iter()
        .map(|t| t.label())
        .collect();
    assert_eq!(labels, ["1m", "5m", "15m", "1h", "4h", "12h", "1D"]);
}

#[test]
fn a_candle_source_serves_every_length_it_can_fold_from_its_candles() {
    for source in CANDLE_SOURCES {
        for text in TABLE {
            let timeframe = tf(text);
            assert_eq!(
                source.serves(timeframe),
                source.plan(timeframe).is_some(),
                "{source:?} {text}"
            );
            // A source with minute candles folds every one of these from them.
            if source.natives().contains(&Timeframe::MINUTE_1) {
                assert!(source.serves(timeframe), "{source:?} {text}");
            }
        }
    }
}

#[test]
fn tiingo_charts_half_hours_and_everything_they_fold_into_on_the_forex_day() {
    let tiingo = DataSource::Tiingo;
    assert_eq!(tiingo.grid(), Grid::Forex);
    for text in ["30m", "1h", "4h", "1D", "1W", "1M"] {
        let plan = tiingo.plan(tf(text)).expect(text);
        assert_eq!(plan.base(), Timeframe::MINUTE_30, "{text}");
        assert_eq!(plan.grid(), Grid::Forex, "{text}");
    }
    for text in ["1m", "5m", "15m", "45m"] {
        assert!(!tiingo.serves(tf(text)), "{text}");
    }
}

#[test]
fn ctrader_charts_intraday_and_daily_bars_on_the_forex_day() {
    let ctrader = DataSource::CTrader;
    assert_eq!(ctrader.grid(), Grid::Forex);
    for text in ["1m", "5m", "15m", "30m", "1h", "1D"] {
        let plan = ctrader.plan(tf(text)).expect(text);
        assert_eq!(plan.base(), tf(text), "{text}");
        assert_eq!(plan.grid(), Grid::Forex, "{text}");
    }
    assert_eq!(ctrader.plan(tf("4h")).unwrap().base(), tf("1h"));
    assert_eq!(ctrader.plan(tf("1W")).unwrap().base(), tf("1D"));
    assert_eq!(ctrader.plan(tf("1M")).unwrap().base(), tf("1D"));
    assert_eq!(ctrader.plan(tf("1Y")).unwrap().base(), tf("1D"));
    for text in TABLE {
        assert!(ctrader.serves(tf(text)), "{text}");
    }
    assert!(ctrader.counts_down_bars_of("EURUSD"));
}

#[test]
fn coingecko_serves_what_its_samples_can_build() {
    for (text, served) in [
        ("1m", false),
        ("2m", false),
        ("7m", false),
        ("22m", false),
        ("5m", true),
        ("10m", true),
        ("30m", true),
        ("1h", true),
        ("3h", true),
        ("1D", true),
        ("1W", true),
        ("1M", true),
        ("1Y", true),
    ] {
        assert_eq!(DataSource::CoinGecko.serves(tf(text)), served, "{text}");
    }
}

#[test]
fn lines_follow_any_timeframe() {
    for source in [
        DataSource::Polymarket,
        DataSource::Kalshi,
        DataSource::CoinMarketCap,
    ] {
        for text in TABLE {
            assert!(source.serves(tf(text)), "{source:?} {text}");
        }
    }
}

#[test]
fn only_geckoterminals_and_biquotes_history_can_end_within_a_page() {
    for source in DataSource::ALL {
        if matches!(source, DataSource::DexScreener | DataSource::Biquote) {
            continue;
        }
        for text in TABLE {
            assert!(
                source.history_outlasts_a_page(tf(text)),
                "{source:?} {text}"
            );
        }
    }
}

#[test]
fn geckoterminal_pages_back_while_a_page_of_its_base_candles_is_short_of_180_days() {
    // A page is a thousand base candles: 41 days of hours, 166 of four hours, 500 of twelve.
    for (text, pages) in [
        ("1m", true),
        ("5m", true),
        ("15m", true),
        ("22m", true),
        ("1h", true),
        ("3h", true),
        ("4h", true),
        ("8h", true),
        ("12h", false),
        ("24h", false),
        ("1D", false),
        ("1W", false),
        ("1M", false),
    ] {
        assert_eq!(
            DataSource::DexScreener.history_outlasts_a_page(tf(text)),
            pages,
            "{text}"
        );
    }
}

#[test]
fn only_binance_okx_gate_and_oanda_serve_seconds_and_gate_only_those_of_ten() {
    let serving = |text: &str| -> Vec<DataSource> {
        CANDLE_SOURCES
            .into_iter()
            .filter(|source| source.serves(tf(text)))
            .collect()
    };
    // No one has a one-second bar.
    assert_eq!(serving("1s"), [DataSource::Binance, DataSource::Okx]);
    // Oanda cuts five-second bars, so it also folds the 45s from them.
    for text in ["5s", "15s", "45s"] {
        assert_eq!(
            serving(text),
            [DataSource::Binance, DataSource::Okx, DataSource::Oanda],
            "{text}"
        );
    }
    for text in ["10s", "30s"] {
        assert_eq!(
            serving(text),
            [
                DataSource::Binance,
                DataSource::Okx,
                DataSource::Gate,
                DataSource::Oanda
            ],
            "{text}"
        );
    }
    // Gate's candle is ten seconds: nothing shorter, nothing that is not a multiple of it.
    assert_eq!(DataSource::Gate.plan(tf("30s")).unwrap().base(), tf("10s"));
    assert_eq!(
        DataSource::Binance.plan(tf("45s")).unwrap().base(),
        tf("1s")
    );
    for source in [
        DataSource::CoinGecko,
        DataSource::Polymarket,
        DataSource::Kalshi,
    ] {
        assert!(!source.serves(tf("30s")), "{source:?}");
    }
    assert!(DataSource::Polymarket.serves(tf("1m")));
}

#[test]
fn a_session_a_stocks_provider_lacks_is_alpacas() {
    use crate::market::session::SessionMode;
    let own = DataSource::Yahoo.session_market("AAPL", SessionMode::Extended);
    assert_eq!(own, Some((DataSource::Yahoo, "AAPL".to_owned())));
    let night = DataSource::Yahoo.session_market("BRK-B", SessionMode::Hours24);
    assert_eq!(night, Some((DataSource::Alpaca, "BRK.B".to_owned())));
    assert_eq!(DataSource::Yahoo.session_choices("AAPL").len(), 4);
    assert!(DataSource::Binance.session_choices("BTCUSDT").is_empty());
    // A preferred share has no known name at Alpaca, so no night.
    assert_eq!(DataSource::Yahoo.session_choices("BAC-PL").len(), 2);
}

#[test]
fn a_night_a_stocks_provider_lacks_still_shows_its_extended_hours() {
    use crate::market::session::SessionMode;
    let yahoo = DataSource::Yahoo;
    for night in [SessionMode::Hours24, SessionMode::Hours23] {
        let shown = yahoo.session_shown("AAPL", tf("1h"), night);
        assert_eq!(shown, SessionMode::Extended, "{night:?}");
        assert_eq!(
            yahoo.session_shown("AAPL", tf("1d"), night),
            SessionMode::Regular
        );
        // A market with no hours to choose between keeps the ones it has.
        assert_eq!(
            DataSource::Binance.session_held("BTCUSDT", night),
            SessionMode::Regular
        );
    }
    assert_eq!(
        yahoo.session_held("AAPL", SessionMode::Regular),
        SessionMode::Regular
    );
}

#[test]
fn ctrader_shuts_its_currencies_for_the_weekend_but_not_its_crypto() {
    // Saturday noon UTC, 2026-11-14.
    let saturday = 1_794_657_600_000;
    assert!(!DataSource::CTrader.trades_at("EURUSD", saturday));
    assert!(!DataSource::CTrader.trades_at("US500", saturday));
    assert!(DataSource::CTrader.trades_at("BTCUSD", saturday));
}
