//! A Pine session string such as `"0930-1600"`, `"1800-0600"` (overnight),
//! `"0930-1130,1300-1600"` or `"0930-1600:23456"` (Monday to Friday; Sunday is 1). `"24x7"` is
//! always open. A port of `Builtins/PineSession.swift`.

use super::calendar::Components;
use crate::pine::compiler::program::SymbolInfo;
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::{self, Exchanges};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Window {
    start: u32,
    end: u32,
    days: BTreeSet<u32>,
}

impl Window {
    fn contains(&self, minute: u32, weekday: u32) -> bool {
        if self.start == self.end {
            return self.days.contains(&weekday);
        }
        if self.start < self.end {
            return minute >= self.start && minute < self.end && self.days.contains(&weekday);
        }
        if minute >= self.start {
            return self.days.contains(&weekday);
        }
        // The after-midnight part of an overnight window belongs to the day it opened on.
        minute < self.end
            && self
                .days
                .contains(&if weekday == 1 { 7 } else { weekday - 1 })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TradingSession {
    windows: Vec<Window>,
}

fn all_days() -> BTreeSet<u32> {
    (1..=7).collect()
}

impl TradingSession {
    /// None when the text is not a session.
    pub fn parse(text: &str) -> Option<Self> {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.eq_ignore_ascii_case("24x7") {
            return Some(Self {
                windows: vec![Window {
                    start: 0,
                    end: 0,
                    days: all_days(),
                }],
            });
        }
        let windows: Option<Vec<Window>> = compact.split(',').map(window).collect();
        windows
            .filter(|windows| !windows.is_empty())
            .map(|windows| Self { windows })
    }

    /// Whether the moment described by `components` falls inside the session.
    pub fn contains(&self, components: &Components) -> bool {
        self.window_at(components).is_some()
    }

    /// Which of the session's windows the moment falls in.
    fn window_at(&self, components: &Components) -> Option<usize> {
        let minute = (components.hour * 60 + components.minute) as u32;
        let weekday = components.weekday as u32;
        self.windows
            .iter()
            .position(|window| window.contains(minute, weekday))
    }
}

fn window(text: &str) -> Option<Window> {
    let sides: Vec<&str> = text.split(':').collect();
    if sides.len() > 2 {
        return None;
    }
    let (start, end) = sides[0].split_once('-')?;
    let (start, end) = (minute_of_day(start)?, minute_of_day(end)?);
    let mut days = all_days();
    if let Some(digits) = sides.get(1) {
        let parsed: Option<BTreeSet<u32>> = digits
            .chars()
            .map(|c| c.to_digit(10).filter(|d| (1..=7).contains(d)))
            .collect();
        days = parsed.filter(|set| !digits.is_empty() && !set.is_empty())?;
    }
    Some(Window { start, end, days })
}

fn minute_of_day(text: &str) -> Option<u32> {
    if text.len() != 4 || !text.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let value: u32 = text.parse().ok()?;
    let (hour, minute) = (value / 100, value % 100);
    (minute < 60 && hour <= 24 && (hour < 24 || minute == 0)).then_some(hour * 60 + minute)
}

/// The hours of a half day that differ from a full one's.
#[derive(Clone, Debug, Eq, PartialEq)]
struct HalfDay {
    regular: TradingSession,
    postmarket: Option<TradingSession>,
}

/// How a market's trading days are told apart.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DayClock {
    /// Midnight to midnight UTC.
    #[default]
    Utc,
    /// Midnight to midnight in a zone.
    Zone(&'static str),
    /// A stock's session day on its grid: one with a night begins the evening before
    /// ([`Grid::session_day`]).
    Session(Grid),
    /// The forex trading day, which rolls over at 17:00 New York.
    Forex,
}

impl DayClock {
    /// How the trading days of the market `symbol` names are told apart.
    pub fn of(symbol: &SymbolInfo) -> Self {
        let sessions = MarketSessions::of(symbol);
        if sessions.trading_day.is_none() && symbol.grid.is_us_session() {
            Self::Session(symbol.grid)
        } else {
            sessions.day_clock()
        }
    }

    /// The number of the trading day `millis` falls in.
    pub fn day(self, millis: i64) -> i64 {
        let zone = match self {
            Self::Forex => return session::forex::trading_day(millis),
            Self::Session(grid) => return grid.session_day(millis),
            Self::Zone(zone) => Some(zone),
            Self::Utc => None,
        };
        let offset = super::zone_offset_secs(zone, millis);
        (millis + offset * 1_000).div_euclid(86_400_000)
    }
}

/// When a market trades, which is what `session.*` reads: the regular session, the extended hours
/// around it and the zone they are kept in. Known for the kinds of symbol the app lists: crypto
/// trades round the clock on UTC, US stocks keep New York's hours, shorter on the exchanges' half
/// days, Toronto's the same hours on their own half days, and US indices keep the regular ones
/// alone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarketSessions {
    zone: &'static str,
    regular: TradingSession,
    premarket: Option<TradingSession>,
    postmarket: Option<TradingSession>,
    half_day: Option<HalfDay>,
    /// Whose half days those are.
    exchanges: Exchanges,
    /// A market of the forex trading day: its sessions are this grid's, in place of the hours
    /// above.
    trading_day: Option<Grid>,
}

impl MarketSessions {
    /// The sessions of a market: a dealer's or its grid's where those say hours of their own, else
    /// those of its `syminfo.type`.
    pub fn of(symbol: &SymbolInfo) -> Self {
        if let Some(grid) = symbol.trading_day_hours {
            return Self::of_trading_day(grid);
        }
        match symbol.grid {
            Grid::CboeFull => Self::cboe_full(),
            // A series that keeps the stock session without being a stock has no extended hours.
            Grid::UsEquities if symbol.hours_follow_grid => Self::for_kind("index"),
            // Around the clock, with its days in a zone of its own.
            Grid::Zoned(rules) => Self {
                zone: rules.name,
                ..Self::for_kind("")
            },
            Grid::Toronto => Self::toronto(),
            _ if symbol.hours_follow_grid => Self::for_kind(""),
            _ => Self::for_kind(&symbol.kind),
        }
    }

    /// A Toronto listing: New York's regular hours, no extended ones and its own half days.
    pub fn toronto() -> Self {
        Self {
            zone: "America/Toronto",
            exchanges: Exchanges::Toronto,
            // An index's hours are the regular session's and the half day's, with nothing around.
            ..Self::for_kind("index")
        }
    }

    /// The sessions of `grid`'s forex trading day, on New York's clock, TradingView's zone for
    /// `OANDA:EURUSD`: one a trading day, so the first and last bars are those that open and end
    /// it, and none at the weekend.
    fn of_trading_day(grid: Grid) -> Self {
        Self {
            zone: "America/New_York",
            regular: TradingSession::parse("24x7").expect("a constant session parses"),
            premarket: None,
            postmarket: None,
            half_day: None,
            exchanges: Exchanges::UnitedStates,
            trading_day: Some(grid),
        }
    }

    /// `^VIX`'s day on Chicago's clock, TradingView's zone for `CBOE:VIX`: two windows, each with
    /// a first and a last bar (measured 2026-12-04). TradingView ends the second at 15:16, a
    /// minute after the day's closing value, which it draws as a candle of its own below 30
    /// minutes. Here the value closes the last candle (see the provider), so the window ends where
    /// the candles do: a window a minute longer would leave a 15 minute day without a last bar.
    fn cboe_full() -> Self {
        let parse = |text: &str| TradingSession::parse(text).expect("a constant session parses");
        Self {
            zone: "America/Chicago",
            regular: parse("0215-0826:23456,0830-1515:23456"),
            premarket: None,
            postmarket: None,
            half_day: Some(HalfDay {
                regular: parse("0215-0826:23456,0830-1215:23456"),
                postmarket: None,
            }),
            exchanges: Exchanges::UnitedStates,
            trading_day: None,
        }
    }

    /// The sessions of a `syminfo.type`: `"stock"` is a US stock, `"index"` a US index and
    /// `"option"` an option on a US stock, neither of which has extended hours; `"forex"` keeps
    /// the forex trading day; anything else is taken to trade all day on UTC like the crypto the
    /// app mostly lists.
    pub fn for_kind(kind: &str) -> Self {
        if kind == "forex" {
            return Self::of_trading_day(Grid::Forex);
        }
        let parse = |text: &str| TradingSession::parse(text).expect("a constant session parses");
        if matches!(kind, "stock" | "index" | "option") {
            let extended = kind == "stock";
            Self {
                zone: "America/New_York",
                regular: parse("0930-1600:23456"),
                premarket: extended.then(|| parse("0400-0930:23456")),
                postmarket: extended.then(|| parse("1600-2000:23456")),
                half_day: Some(HalfDay {
                    regular: parse("0930-1300:23456"),
                    postmarket: extended.then(|| parse("1300-1700:23456")),
                }),
                exchanges: Exchanges::UnitedStates,
                trading_day: None,
            }
        } else {
            Self {
                zone: "Etc/UTC",
                regular: parse("24x7"),
                premarket: None,
                postmarket: None,
                half_day: None,
                exchanges: Exchanges::UnitedStates,
                trading_day: None,
            }
        }
    }

    /// How the market's trading days are told apart.
    pub fn day_clock(&self) -> DayClock {
        match self.trading_day {
            Some(_) => DayClock::Forex,
            None => DayClock::Zone(self.zone),
        }
    }

    /// The zone the sessions are kept in, as `syminfo.timezone` names it.
    pub fn zone(&self) -> &'static str {
        self.zone
    }

    fn local(&self, millis: i64) -> Components {
        super::components(millis, super::zone_offset_secs(Some(self.zone), millis))
    }

    /// The half day's hours, when `millis` falls on one.
    fn half_day(&self, millis: i64) -> Option<&HalfDay> {
        self.half_day
            .as_ref()
            .filter(|_| self.exchanges.is_early_close(session::local_day(millis)))
    }

    /// Whether the bar that opens at `millis` is part of the regular session.
    pub fn is_regular(&self, millis: i64) -> bool {
        self.regular_run(millis).is_some()
    }

    pub fn is_premarket(&self, millis: i64) -> bool {
        self.premarket
            .as_ref()
            .is_some_and(|session| session.contains(&self.local(millis)))
    }

    pub fn is_postmarket(&self, millis: i64) -> bool {
        self.half_day(millis)
            .map_or(self.postmarket.as_ref(), |half| half.postmarket.as_ref())
            .is_some_and(|session| session.contains(&self.local(millis)))
    }

    /// Which run of a regular session the bar opening at `millis` is in: its day (the local date,
    /// or the trading day) and the window of that day's hours.
    fn regular_run(&self, millis: i64) -> Option<(i64, usize)> {
        if let Some(grid) = self.trading_day {
            return grid.trading_day_at(millis).map(|day| (day, 0));
        }
        let local = self.local(millis);
        let hours = self
            .half_day(millis)
            .map_or(&self.regular, |half| &half.regular);
        let window = hours.window_at(&local)?;
        let day = days_from_civil(local.year, local.month, local.day);
        Some((day, window))
    }

    /// Whether the bar opening at `millis` starts a regular session: it is in one and the bar
    /// before it (`previous`, when there is one) was not in the same window of the same day.
    pub fn starts_regular_session(&self, millis: i64, previous: Option<i64>) -> bool {
        let run = self.regular_run(millis);
        run.is_some() && previous.and_then(|before| self.regular_run(before)) != run
    }

    /// Whether the bar opening at `millis` and lasting `length` ends a regular session: it is in
    /// one and the bar after it is not in the same window of the same day.
    pub fn ends_regular_session(&self, millis: i64, length: i64) -> bool {
        let run = self.regular_run(millis);
        run.is_some() && self.regular_run(millis + length) != run
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::market::bucket::ZoneRules;
    use degenview_market_core::{TimeUnit, Timeframe};

    fn at(hour: i64, minute: i64, weekday: i64) -> Components {
        Components {
            year: 2024,
            month: 3,
            day: 5,
            hour,
            minute,
            second: 0,
            weekday,
        }
    }

    fn session(text: &str) -> TradingSession {
        TradingSession::parse(text).unwrap_or_else(|| panic!("{text} should parse"))
    }

    #[test]
    fn a_plain_window_is_half_open() {
        let regular = session("0930-1600");
        assert!(!regular.contains(&at(9, 29, 3)));
        assert!(regular.contains(&at(9, 30, 3)));
        assert!(regular.contains(&at(15, 59, 3)));
        assert!(
            !regular.contains(&at(16, 0, 3)),
            "the end minute is outside"
        );
        assert!(
            regular.contains(&at(12, 0, 1)),
            "every day unless restricted"
        );
    }

    #[test]
    fn days_restrict_a_window() {
        let weekdays = session("0930-1600:23456");
        assert!(weekdays.contains(&at(10, 0, 2)), "Monday");
        assert!(weekdays.contains(&at(10, 0, 6)), "Friday");
        assert!(!weekdays.contains(&at(10, 0, 1)), "Sunday is 1");
        assert!(!weekdays.contains(&at(10, 0, 7)), "Saturday");
    }

    #[test]
    fn an_option_keeps_new_yorks_regular_hours_and_no_others() {
        let option = MarketSessions::for_kind("option");
        assert_eq!(option.zone(), "America/New_York");
        // Monday 2026-12-07 at 10:00 and 17:00 New York.
        let day = 20_794 * 86_400_000;
        assert!(option.is_regular(day + 15 * 3_600_000));
        assert!(!option.is_regular(day + 22 * 3_600_000));
        assert!(!option.is_postmarket(day + 22 * 3_600_000));
    }

    #[test]
    fn an_overnight_window_spills_into_the_next_day() {
        let overnight = session("1800-0600:23456");
        assert!(overnight.contains(&at(20, 0, 2)), "Monday evening");
        assert!(
            overnight.contains(&at(3, 0, 3)),
            "Tuesday 03:00 belongs to Monday's window"
        );
        assert!(
            !overnight.contains(&at(3, 0, 2)),
            "Monday 03:00 would need Sunday's window"
        );
        assert!(
            overnight.contains(&at(3, 0, 7)),
            "Saturday 03:00 belongs to Friday's window"
        );
        assert!(!overnight.contains(&at(12, 0, 3)));
        let sunday_wraps = session("2200-0200:7");
        assert!(
            sunday_wraps.contains(&at(1, 0, 1)),
            "Sunday 01:00 belongs to Saturday's window"
        );
    }

    #[test]
    fn several_windows_and_the_always_open_session() {
        let split = session("0930-1130,1300-1600");
        assert!(split.contains(&at(10, 0, 3)) && split.contains(&at(14, 0, 3)));
        assert!(!split.contains(&at(12, 0, 3)));
        let always = session("24x7");
        assert!(always.contains(&at(0, 0, 1)) && always.contains(&at(23, 59, 7)));
        assert!(
            session(" 24X7 ").contains(&at(5, 0, 4)),
            "case and spaces are ignored"
        );
        let midnight = session("0000-2400");
        assert!(midnight.contains(&at(23, 59, 4)));
        let all_day = session("0900-0900");
        assert!(all_day.contains(&at(3, 0, 4)), "equal ends mean all day");
    }

    #[test]
    fn malformed_sessions_are_rejected() {
        for bad in [
            "",
            "0930",
            "0930-",
            "09:30-16:00",
            "0930-1600:",
            "0930-1600:8",
            "0930-1600:0",
            "0930-1600:12a",
            "2500-0100",
            "0960-1000",
            "2401-2402",
            "930-1600",
            "0930-1600:1:2",
            "0930-1130,",
            "abcd-efgh",
        ] {
            assert!(TradingSession::parse(bad).is_none(), "{bad:?}");
        }
    }

    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;

    /// A New York wall-clock time on Tuesday 2024-03-05 (UTC-5 before the March change), in UTC ms.
    fn new_york(hour: i64, minute: i64) -> i64 {
        crate::pine::time::calendar::make(2024, 3, 5, hour + 5, minute, 0, 0).unwrap()
    }

    #[test]
    fn a_us_stock_trades_9_30_to_16_00_new_york_time_with_extended_hours_around_it() {
        let stock = MarketSessions::for_kind("stock");
        assert_eq!(stock.zone(), "America/New_York");
        assert!(stock.is_premarket(new_york(4, 0)) && stock.is_premarket(new_york(9, 29)));
        assert!(!stock.is_premarket(new_york(9, 30)) && !stock.is_premarket(new_york(3, 59)));
        assert!(stock.is_regular(new_york(9, 30)) && stock.is_regular(new_york(15, 59)));
        assert!(!stock.is_regular(new_york(16, 0)) && !stock.is_regular(new_york(9, 29)));
        assert!(stock.is_postmarket(new_york(16, 0)) && stock.is_postmarket(new_york(19, 59)));
        assert!(!stock.is_postmarket(new_york(20, 0)));
        // Saturday: nothing trades.
        let saturday = crate::pine::time::calendar::make(2024, 3, 9, 15, 0, 0, 0).unwrap();
        assert!(!stock.is_regular(saturday) && !stock.is_premarket(saturday));
    }

    /// A New York wall-clock time of December 2026 (UTC-5), in UTC ms.
    fn december(date: i64, hour: i64) -> i64 {
        crate::pine::time::calendar::make(2026, 12, date, hour + 5, 0, 0, 0).unwrap()
    }

    /// TradingView, `OANDA:EURUSD` on 60 minutes (2026-12-07): every day's first bar opens 17:00
    /// New York and its last 16:00, the week's from Sunday evening to Friday.
    #[test]
    fn a_currency_pairs_sessions_roll_over_at_five_new_york_time() {
        let pair = MarketSessions::for_kind("forex");
        assert_eq!(pair.zone(), "America/New_York");
        // Thursday 3 December rolls into Friday's session.
        assert!(pair.ends_regular_session(december(3, 16), HOUR));
        assert!(pair.starts_regular_session(december(3, 17), Some(december(3, 16))));
        // Not at midnight, though the date changes.
        assert!(!pair.ends_regular_session(december(3, 23), HOUR));
        assert!(!pair.starts_regular_session(december(4, 0), Some(december(3, 23))));
        // Friday's close ends the week; Sunday evening opens Monday's.
        assert!(pair.ends_regular_session(december(4, 16), HOUR));
        assert!(!pair.is_regular(december(4, 17)) && !pair.is_regular(december(5, 12)));
        assert!(pair.starts_regular_session(december(6, 17), Some(december(4, 16))));
        // A strategy's days are the same ones.
        let days = pair.day_clock();
        assert_ne!(days.day(december(3, 16)), days.day(december(3, 17)));
        assert_eq!(days.day(december(3, 17)), days.day(december(4, 16)));
    }

    /// TradingView, `OANDA:XAUUSD` and `OANDA:SPX500USD` (2026-12-07): first bar 18:00, last 16:00.
    #[test]
    fn a_dealers_metal_rests_for_an_hour_after_five() {
        let metal = MarketSessions::of(&SymbolInfo {
            kind: "cfd".to_owned(),
            trading_day_hours: Some(Grid::Globex),
            ..SymbolInfo::default()
        });
        assert_eq!(metal.zone(), "America/New_York");
        assert!(metal.ends_regular_session(december(3, 16), HOUR));
        assert!(!metal.is_regular(december(3, 17)));
        assert!(metal.starts_regular_session(december(3, 18), Some(december(3, 16))));
        assert!(!metal.ends_regular_session(december(3, 23), HOUR));
    }

    /// How a strategy's trading days are told apart on each kind of market.
    #[test]
    fn a_markets_trading_days_follow_its_hours() {
        let of = |kind: &str, grid: Grid, hours: Option<Grid>| {
            DayClock::of(&SymbolInfo {
                kind: kind.to_owned(),
                grid,
                trading_day_hours: hours,
                ..SymbolInfo::default()
            })
        };
        assert_eq!(of("forex", Grid::Utc, Some(Grid::Forex)), DayClock::Forex);
        assert_eq!(of("cfd", Grid::Utc, Some(Grid::Globex)), DayClock::Forex);
        assert_eq!(of("crypto", Grid::Utc, None), DayClock::Zone("Etc/UTC"));
        assert_eq!(
            of("stock", Grid::UsEquities, None),
            DayClock::Session(Grid::UsEquities)
        );
        // A stock's night belongs to the day it leads into.
        let night = of("stock", Grid::Us24h, None);
        assert_eq!(night.day(december(2, 21)), night.day(december(3, 10)));
        assert_ne!(night.day(december(2, 19)), night.day(december(2, 21)));
    }

    #[test]
    fn daylight_saving_moves_the_session_in_utc() {
        let stock = MarketSessions::for_kind("stock");
        // 2024-07-02 13:30 UTC is 09:30 in New York (UTC-4).
        let summer = crate::pine::time::calendar::make(2024, 7, 2, 13, 30, 0, 0).unwrap();
        assert!(stock.is_regular(summer));
        assert!(!stock.is_regular(summer - MINUTE));
    }

    #[test]
    fn the_first_and_last_bars_of_a_regular_session_are_found_from_their_neighbours() {
        let stock = MarketSessions::for_kind("stock");
        let open = new_york(9, 30);
        // Hourly bars: 09:30 starts the session (the one before is premarket), 10:30 does not.
        assert!(stock.starts_regular_session(open, Some(open - 30 * MINUTE)));
        assert!(!stock.starts_regular_session(open + HOUR, Some(open)));
        assert!(
            stock.starts_regular_session(open, None),
            "the first bar of the data"
        );
        // Yesterday's last bar is in a regular session too, but on another day.
        let yesterday = new_york(15, 30) - 24 * HOUR;
        assert!(stock.starts_regular_session(open, Some(yesterday)));
        // 15:30 + 30 minutes is 16:00, past the close; 14:30 is followed by 15:30.
        assert!(stock.ends_regular_session(new_york(15, 30), 30 * MINUTE));
        assert!(!stock.ends_regular_session(new_york(14, 30), 30 * MINUTE));
        assert!(
            !stock.ends_regular_session(new_york(17, 0), HOUR),
            "after hours is not regular"
        );
    }

    #[test]
    fn a_us_index_keeps_the_regular_session_and_no_extended_hours() {
        let index = MarketSessions::for_kind("index");
        let stock = MarketSessions::for_kind("stock");
        assert_eq!(index.zone(), stock.zone());
        assert_eq!(index.regular, stock.regular);
        assert!(index.premarket.is_none() && index.postmarket.is_none());
    }

    #[test]
    fn a_users_series_keeps_the_hours_of_its_calendar_not_of_its_kind() {
        let of = |grid, kind: &str| {
            MarketSessions::of(&SymbolInfo {
                kind: kind.to_owned(),
                grid,
                hours_follow_grid: true,
                ..SymbolInfo::default()
            })
        };
        // An index of the user's own that trades round the clock has no New York session.
        let continuous = of(Grid::Utc, "index");
        assert_eq!(continuous.zone(), "Etc/UTC");
        assert_eq!(
            continuous.regular,
            MarketSessions::for_kind("crypto").regular
        );

        let stock_hours = of(Grid::UsEquities, "custom");
        assert_eq!(stock_hours.zone(), "America/New_York");
        assert!(stock_hours.premarket.is_none() && stock_hours.postmarket.is_none());

        static BERLIN: ZoneRules = ZoneRules {
            name: "Europe/Berlin",
            first_offset_ms: 3_600_000,
            changes: &[],
        };
        let zoned = of(Grid::Zoned(&BERLIN), "custom");
        assert_eq!(zoned.zone(), "Europe/Berlin");
        assert_eq!(zoned.regular, continuous.regular);
    }

    #[test]
    fn vix_trades_from_03_15_to_16_15_new_york_on_chicagos_clock() {
        let sessions = MarketSessions::of(&SymbolInfo {
            kind: "index".to_owned(),
            grid: Grid::CboeFull,
            ..SymbolInfo::default()
        });
        assert_eq!(sessions.zone(), "America/Chicago");
        // 2 December 2026, UTC: New York is five hours behind.
        let at = |hour, minute| {
            crate::pine::time::calendar::make(2026, 12, 2, hour, minute, 0, 0).expect("a time")
        };
        assert!(!sessions.is_regular(at(8, 14)));
        assert!(sessions.is_regular(at(8, 15)));
        assert!(sessions.is_regular(at(14, 30)));
        assert!(sessions.is_regular(at(21, 14)));
        assert!(!sessions.is_regular(at(21, 15)));
    }

    /// TradingView's flags on `CBOE:VIX` (2026-12-04, 2 December and the half day of 27
    /// November): the run before 09:30 New York and the run from it each have a first and a last
    /// bar, at every length.
    #[test]
    fn each_of_vix_days_two_runs_has_a_first_and_a_last_bar() {
        let sessions = MarketSessions::of(&SymbolInfo {
            kind: "index".to_owned(),
            grid: Grid::CboeFull,
            ..SymbolInfo::default()
        });
        // New York is five hours behind UTC; 27 November 2026 is a half day.
        let at = |month: i64, date: i64, hour: i64, minute: i64| {
            crate::pine::time::calendar::make(2026, month, date, hour + 5, minute, 0, 0)
                .expect("a time")
        };
        for (month, date, close) in [(12, 2, (16, 15)), (11, 27, (13, 15))] {
            let (open, second) = (at(month, date, 3, 15), at(month, date, 9, 30));
            let close = at(month, date, close.0, close.1);
            // The last minute the first run has prices for, and the day's close.
            let runs = [(open, at(month, date, 9, 26)), (second, close)];
            for minutes in [1, 3, 5, 15, 30, 45, 60, 120, 240] {
                let timeframe = Timeframe::new(minutes, TimeUnit::Minute).expect("a length");
                let length = i64::from(minutes) * 60_000;
                let bucket = |t| Grid::CboeFull.bucket_start_ms(timeframe, t);
                for (start, end) in runs {
                    let last = bucket(end - 1);
                    let what = format!("{date}: {minutes}m, the run to {end}");
                    assert!(sessions.ends_regular_session(last, length), "{what}");
                    if last > start {
                        let before = bucket(last - 1);
                        assert!(!sessions.ends_regular_session(before, length), "{what}");
                    }
                    let previous = (start == second).then(|| bucket(second - 5 * 60_000));
                    assert!(sessions.starts_regular_session(start, previous), "{what}");
                    let next = Grid::CboeFull.next_bucket_start_ms(timeframe, start);
                    if next < end {
                        assert!(
                            !sessions.starts_regular_session(next, Some(start)),
                            "{what}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_us_half_day_ends_its_session_at_one() {
        let stock = MarketSessions::for_kind("stock");
        // 2024-11-29, the day after Thanksgiving, UTC-5.
        let at = |hour: i64, minute: i64| {
            crate::pine::time::calendar::make(2024, 11, 29, hour + 5, minute, 0, 0).unwrap()
        };
        assert!(stock.is_regular(at(12, 59)) && !stock.is_regular(at(13, 0)));
        assert!(stock.is_postmarket(at(13, 0)) && stock.is_postmarket(at(16, 59)));
        assert!(!stock.is_postmarket(at(17, 0)));
        assert!(stock.ends_regular_session(at(12, 45), 15 * MINUTE));
        assert!(!stock.ends_regular_session(at(12, 30), 15 * MINUTE));
        assert!(stock.is_premarket(at(4, 0)));
    }

    #[test]
    fn crypto_trades_all_day_and_a_session_is_a_utc_day() {
        let crypto = MarketSessions::for_kind("crypto");
        assert_eq!(crypto.zone(), "Etc/UTC");
        let midnight = crate::pine::time::calendar::make(2024, 3, 5, 0, 0, 0, 0).unwrap();
        assert!(crypto.is_regular(midnight) && !crypto.is_premarket(midnight));
        assert!(!crypto.is_postmarket(midnight));
        assert!(crypto.starts_regular_session(midnight, Some(midnight - HOUR)));
        assert!(!crypto.starts_regular_session(midnight + HOUR, Some(midnight)));
        assert!(
            crypto.ends_regular_session(midnight - HOUR, HOUR),
            "23:00 closes the day"
        );
        assert!(!crypto.ends_regular_session(midnight, HOUR));
        assert_eq!(MarketSessions::for_kind("anything else"), crypto);
    }

    /// 27 November 2026 closes New York at 13:00 and not Toronto.
    #[test]
    fn toronto_keeps_its_own_half_days_and_no_extended_hours() {
        use degenview_market_core::calendar::days_from_civil;
        use degenview_market_core::market::session::local_instant;
        let at = |month, day, hour: i64| {
            local_instant(days_from_civil(2026, month, day), hour * 3_600_000)
        };
        let toronto = MarketSessions::toronto();
        assert_eq!(toronto.zone(), "America/Toronto");
        assert!(toronto.is_regular(at(11, 27, 14)));
        assert!(!MarketSessions::for_kind("stock").is_regular(at(11, 27, 14)));
        assert!(!toronto.is_regular(at(12, 24, 14)));
        assert!(!toronto.is_premarket(at(11, 27, 8)));
        assert!(!toronto.is_postmarket(at(11, 27, 17)));
    }
}
