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

const CANDLE_SOURCES: [DataSource; 13] = [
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
    DataSource::Deriv,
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
fn a_future_or_pair_on_an_all_day_grid_folds_its_hours_from_yahoos_hour() {
    use crate::VenueSymbol;
    for text in [
        "NQ=F", "ES=F", "GC=F", "CL=F", "ZN=F", "EURUSD=X", "GBPJPY=X",
    ] {
        let symbol = VenueSymbol::new(DataSource::Yahoo, text);
        for length in ["1h", "2h", "3h", "4h", "6h", "12h"] {
            let plan = symbol.plan(tf(length)).unwrap();
            assert_eq!(plan.base(), tf("1h"), "{text} {length}");
        }
        // A length no hour nests in still folds from the half hours, and the minutes from
        // themselves.
        assert_eq!(symbol.plan(tf("90m")).unwrap().base(), tf("30m"), "{text}");
        assert_eq!(symbol.plan(tf("30m")).unwrap().base(), tf("30m"), "{text}");
        assert_eq!(symbol.plan(tf("1D")).unwrap().base(), tf("1D"), "{text}");
    }
}

/// The hour is Yahoo's for a share on the regular session (its hours run from 09:30, as the
/// session grid cuts them, measured 2026-12-14) and for a future or pair (the whole hour). The
/// grains' shut at quarter hours: their hours and 4h stay folded from half hours.
#[test]
fn a_share_on_the_regular_session_folds_its_hours_from_yahoos_hour() {
    use crate::VenueSymbol;
    for text in ["AAPL", "SPY", "BRK-B", "GLDM"] {
        let symbol = VenueSymbol::new(DataSource::Yahoo, text);
        for length in ["1h", "2h", "3h", "4h"] {
            let plan = symbol.plan(tf(length)).unwrap();
            assert_eq!(plan.base(), tf("1h"), "{text} {length}");
            assert_eq!(plan.grid(), Grid::UsEquities, "{text}");
        }
        // What no hour nests in, and the minutes, come from the half hours and themselves.
        assert_eq!(symbol.plan(tf("90m")).unwrap().base(), tf("30m"), "{text}");
        assert_eq!(symbol.plan(tf("30m")).unwrap().base(), tf("30m"), "{text}");
        assert_eq!(symbol.plan(tf("1D")).unwrap().base(), tf("1D"), "{text}");
    }
}

/// Every market whose hours Yahoo cuts otherwise, or was not measured, keeps folding them from
/// half hours: the extended hours (its hour is the clock's before the open and after the close, and
/// the 09:30 one between), the grains, an index, a Toronto or European listing and a contract.
#[test]
fn every_other_hour_still_folds_from_half_hours() {
    use crate::VenueSymbol;
    use crate::market::session::SessionMode;
    for text in [
        "ZC=F", "ZS=F", "ZW=F", "^GSPC", "^VIX", "RY.TO", "VWCE.DE", "IWDA.AS",
    ] {
        let symbol = VenueSymbol::new(DataSource::Yahoo, text);
        for length in ["1h", "4h"] {
            let base = symbol.plan(tf(length)).unwrap().base();
            assert!(base < tf("1h"), "{text} {length}: {base}");
        }
    }
    // A share's extended hours (04:00 to 20:00) put a whole hour on the grid, but Yahoo's own
    // hour there is not that grid's: Yahoo has none of the night, so the sessions it lacks show
    // the regular grid and the extended one folds.
    for mode in [
        SessionMode::Regular,
        SessionMode::Extended,
        SessionMode::Hours24,
        SessionMode::Hours23,
    ] {
        let symbol = VenueSymbol::new(DataSource::Yahoo, "AAPL").in_session(mode);
        let plan = symbol.plan(tf("4h")).unwrap();
        let wanted = if symbol.grid() == Grid::UsEquities {
            tf("1h")
        } else {
            tf("30m")
        };
        assert_eq!(plan.base(), wanted, "{mode:?} {:?}", symbol.grid());
    }
    assert_eq!(
        VenueSymbol::new(DataSource::Yahoo, "AAPL")
            .in_session(SessionMode::Extended)
            .plan(tf("1h"))
            .unwrap()
            .base(),
        tf("30m")
    );
    // Alpaca's hour is cut on the clock, which is not where the regular session's hours are
    // (09:30): they fold from its half hours. Its extended grids open on the hour, so it nests there.
    let regular = VenueSymbol::new(DataSource::Alpaca, "AAPL");
    for length in ["1h", "4h"] {
        assert_eq!(
            regular.plan(tf(length)).unwrap().base(),
            tf("30m"),
            "{length}"
        );
    }
    let extended = regular.in_session(SessionMode::Extended);
    assert_eq!(extended.plan(tf("4h")).unwrap().base(), tf("1h"));
    // An option contract has no hour either.
    let option = VenueSymbol::new(DataSource::Yahoo, "AAPL261218C00200000");
    assert_eq!(option.plan(tf("4h")).unwrap().base(), tf("1m"));
}

#[test]
fn a_deriv_basket_shuts_at_weekends_and_every_other_synthetic_index_never_does() {
    let deriv = DataSource::Deriv;
    for market in crate::market::deriv::SYNTHETIC_INDICES {
        let basket = market.code.starts_with("WLD");
        assert_eq!(market.shuts_weekends, basket, "{}", market.code);
        assert_eq!(
            deriv.counts_down_bars_of(market.code),
            !basket,
            "{}",
            market.code
        );
        assert_eq!(deriv.bar_clock(market.code).is_none(), basket);
    }
    let formula = DataSource::Formula;
    assert!(formula.counts_down_bars_of("DERIV:R_75*DERIV:R_10"));
    assert!(!formula.counts_down_bars_of("DERIV:R_75*DERIV:WLDAUD"));
}

#[test]
fn ctrader_shuts_its_currencies_for_the_weekend_but_not_its_crypto() {
    use crate::market::session::SessionMode;
    // Saturday noon UTC, 2026-11-14.
    let saturday = 1_794_657_600_000;
    assert!(!DataSource::CTrader.trades_at("EURUSD", SessionMode::Regular, saturday));
    assert!(!DataSource::CTrader.trades_at("US500", SessionMode::Regular, saturday));
    assert!(DataSource::CTrader.trades_at("BTCUSD", SessionMode::Regular, saturday));
}

/// A broker's crypto trades the weekend: its bars must not go the way of its currencies', which
/// the forex grid drops. Both are cut at 17:00 New York.
#[test]
fn ctrader_keeps_the_weekend_of_what_does_not_shut_for_it() {
    use crate::{Kline, VenueSymbol};
    const HOUR: i64 = 3_600_000;
    // Saturday noon UTC, 2026-11-14.
    let saturday = 1_794_657_600_000;
    let bar = Kline {
        open_time: saturday,
        close_time: saturday + HOUR - 1,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 0.0,
    };
    let kept = |name: &str, timeframe: &str| {
        VenueSymbol::new(DataSource::CTrader, name)
            .plan(tf(timeframe))
            .expect(timeframe)
            .fold(vec![bar.clone()], false)
    };
    for name in ["BTCUSD", "US500", "PEPEUSD.a"] {
        for timeframe in ["1h", "4h", "1D", "1W"] {
            assert_eq!(kept(name, timeframe).len(), 1, "{name} {timeframe}");
        }
        // The 4h bucket counted from 17:00 New York, 22:00 UTC in November.
        assert_eq!(kept(name, "4h")[0].open_time, saturday - 2 * HOUR, "{name}");
    }
    for name in ["EURUSD", "XAUUSD"] {
        assert!(kept(name, "1h").is_empty(), "{name}");
    }
}
