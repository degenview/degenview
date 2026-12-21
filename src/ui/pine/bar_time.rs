//! How a time of the bars a script ran on is written, wherever one is shown or copied: a trade's
//! entry and exit, an alert, a message of the logs, the bar the debugger stands on, the bars a
//! report is of.
//!
//! A US or Canadian stock's day, week or month is stamped at a midnight that is not when it
//! trades, and in another time zone not even its date. It is told by its trading date
//! ([`Calendar::trading_date`]), whatever the viewer's zone. Where a trade, an alert or a report
//! names a day or longer bar of any other market, that is its date too ([`BarDates::daily`]); a
//! shorter bar is the moment it opens, in the app's time zone. Every function takes the bar's
//! stamp or the `time` a script reads alike.

use crate::i18n::datetime;
use crate::model::pine::logs_view::{iso_utc, iso_zoned};
use crate::model::timezone::{bar_local_ms, effective_offset_secs};
use crate::ui::kit::time_text;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::{Calendar, Grid};
use degenview_market_core::market::session::eastern_offset_ms;

/// The trading date of a bar that is told by one, as year, month and day.
fn trading_date(calendar: Option<Calendar>, at_ms: i64) -> Option<(i64, i64, i64)> {
    calendar?.trading_date(at_ms).map(civil_from_days)
}

/// How the bars of a run are dated.
#[derive(Clone, Copy, Debug, Default)]
pub struct BarDates {
    /// The run's calendar: it dates a US or Canadian stock's days, weeks and months by their
    /// first session.
    pub calendar: Option<Calendar>,
    /// The market's grid where the chart's bars are days or longer, whatever the script's own
    /// calendar says: each is then told by its date.
    pub daily: Option<Grid>,
}

/// "Dec 22, 2026" for a bar told by its date, else "Dec 22, 3:07 PM" in the app's time zone, on
/// the language's own clock.
pub fn moment_text(dates: BarDates, at_ms: i64) -> String {
    if dates.daily.is_some() || trading_date(dates.calendar, at_ms).is_some() {
        return date_text(dates, at_ms);
    }
    let seconds = bar_local_ms(at_ms, None).div_euclid(1_000);
    let of_day = seconds.rem_euclid(86_400);
    datetime::month_day_clock(
        civil_from_days(seconds.div_euclid(86_400)),
        (of_day / 3_600, of_day % 3_600 / 60),
    )
}

/// The same with "Dec 22, 15:07" for a moment, on a 24-hour clock: a chart's bar in few words.
pub fn compact_text(calendar: Option<Calendar>, at_ms: i64) -> String {
    match trading_date(calendar, at_ms) {
        Some((year, month, day)) => datetime::date(year, month, day),
        None => time_text::compact_text(at_ms),
    }
}

/// "Dec 22, 2026": the date of a bar, a shorter one's in the app's time zone.
pub fn date_text(dates: BarDates, at_ms: i64) -> String {
    match trading_date(dates.calendar, at_ms) {
        Some((year, month, day)) => datetime::date(year, month, day),
        None => time_text::date_text(bar_local_ms(at_ms, dates.daily)),
    }
}

/// `2026-12-22` for a bar told by its date, `None` for one told by its moment.
pub fn iso_date(calendar: Option<Calendar>, at_ms: i64) -> Option<String> {
    trading_date(calendar, at_ms).map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
}

/// The instant `at_ms` of a message written on such a bar, to the millisecond. On a stock's day or
/// longer it is on the exchange's clock, the default of TradingView's logs, where a day opens at
/// 09:30; else in the app's time zone (`Z` on UTC).
pub fn log_text(calendar: Option<Calendar>, at_ms: i64) -> String {
    if calendar.is_some_and(Calendar::holds_sessions) {
        iso_zoned(at_ms, eastern_offset_ms(at_ms))
    } else {
        match effective_offset_secs(at_ms) {
            0 => iso_utc(at_ms),
            offset => iso_zoned(at_ms, offset * 1_000),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;
    use degenview_market_core::calendar::parse_iso8601;

    fn at(text: &str) -> i64 {
        parse_iso8601(text).unwrap()
    }

    fn stock(timeframe: Timeframe) -> Option<Calendar> {
        Some(Calendar {
            grid: Grid::UsEquities,
            timeframe,
        })
    }

    fn run(calendar: Option<Calendar>) -> BarDates {
        BarDates {
            calendar,
            daily: None,
        }
    }

    fn crypto_day() -> Option<Calendar> {
        Some(Calendar {
            grid: Grid::Utc,
            timeframe: Timeframe::DAY_1,
        })
    }

    #[test]
    fn a_stocks_day_or_week_is_its_trading_date() {
        // A day stamped at UTC midnight, at New York midnight and at its open; a week whose
        // Monday is Labor Day.
        for (timeframe, stamp, date, iso) in [
            (
                Timeframe::DAY_1,
                "2026-12-22T00:00:00Z",
                "Dec 22, 2026",
                "2026-12-22",
            ),
            (
                Timeframe::DAY_1,
                "2026-12-22T05:00:00Z",
                "Dec 22, 2026",
                "2026-12-22",
            ),
            (
                Timeframe::DAY_1,
                "2026-12-22T14:30:00Z",
                "Dec 22, 2026",
                "2026-12-22",
            ),
            (
                Timeframe::WEEK_1,
                "2026-09-07T04:00:00Z",
                "Sep 8, 2026",
                "2026-09-08",
            ),
        ] {
            let calendar = stock(timeframe);
            assert_eq!(moment_text(run(calendar), at(stamp)), date, "{stamp}");
            assert_eq!(compact_text(calendar, at(stamp)), date, "{stamp}");
            assert_eq!(date_text(run(calendar), at(stamp)), date, "{stamp}");
            assert_eq!(
                iso_date(calendar, at(stamp)).as_deref(),
                Some(iso),
                "{stamp}"
            );
        }
    }

    #[test]
    fn any_other_bar_is_the_moment_it_opens() {
        for (calendar, stamp, moment, compact, date) in [
            (
                stock(Timeframe::HOUR_1),
                "2026-12-22T14:30:00Z",
                "Dec 22, 2:30 PM",
                "Dec 22, 14:30",
                "Dec 22, 2026",
            ),
            (
                crypto_day(),
                "2026-12-22T00:00:00Z",
                "Dec 22, 12:00 AM",
                "Dec 22, 00:00",
                "Dec 22, 2026",
            ),
            (
                None,
                "2026-12-22T00:00:00Z",
                "Dec 22, 12:00 AM",
                "Dec 22, 00:00",
                "Dec 22, 2026",
            ),
        ] {
            assert_eq!(moment_text(run(calendar), at(stamp)), moment);
            assert_eq!(compact_text(calendar, at(stamp)), compact);
            assert_eq!(date_text(run(calendar), at(stamp)), date);
            assert_eq!(iso_date(calendar, at(stamp)), None);
        }
    }

    #[test]
    fn a_daily_bar_of_any_market_is_named_by_its_trading_date() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        let daily = |grid| BarDates {
            calendar: None,
            daily: Some(grid),
        };
        with_timezone(ChartTimezone::LosAngeles, || {
            // UTC midnight of March 9, still March 8 in Los Angeles.
            assert_eq!(
                moment_text(daily(Grid::Utc), 1_709_942_400_000),
                "Mar 9, 2024"
            );
            // A currency day opens the evening before, here Sunday March 3.
            assert_eq!(
                moment_text(daily(Grid::Forex), 1_709_503_200_000),
                "Mar 4, 2024"
            );
            // A shorter bar follows the app's zone.
            assert_eq!(
                moment_text(BarDates::default(), 1_709_942_400_000),
                "Mar 8, 4:00 PM"
            );
            assert_eq!(
                date_text(BarDates::default(), 1_709_942_400_000),
                "Mar 8, 2024"
            );
        });
    }

    #[test]
    fn a_message_on_a_stocks_day_is_on_the_exchanges_clock() {
        let open = at("2026-12-22T14:30:00Z");
        assert_eq!(
            log_text(stock(Timeframe::DAY_1), open),
            "2026-12-22T09:30:00.000-05:00"
        );
        assert_eq!(
            log_text(stock(Timeframe::WEEK_1), at("2026-09-08T13:30:00Z")),
            "2026-09-08T09:30:00.000-04:00"
        );
        let midnight = at("2026-12-22T00:00:00Z");
        use crate::model::timezone::{ChartTimezone, with_timezone};
        assert_eq!(
            with_timezone(ChartTimezone::Singapore, || log_text(None, midnight)),
            "2026-12-22T08:00:00.000+08:00"
        );
        for (calendar, at_ms, text) in [
            (stock(Timeframe::HOUR_1), open, "2026-12-22T14:30:00.000Z"),
            (crypto_day(), midnight, "2026-12-22T00:00:00.000Z"),
            (None, midnight, "2026-12-22T00:00:00.000Z"),
        ] {
            assert_eq!(log_text(calendar, at_ms), text);
        }
    }
}
