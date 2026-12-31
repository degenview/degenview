//! How a time of the bars a script ran on is written, wherever one is shown or copied: a trade's
//! entry and exit, an alert, a message of the logs, the bar the debugger stands on, the bars a
//! report is of.
//!
//! A bar of a day or longer is told by its trading date ([`Calendar::trading_date`]), whatever
//! the viewer's zone. A shorter bar is told by the moment it opens, in the chart's time zone.
//! Every function takes the bar's stamp or the `time` a script reads alike, but [`log_text`]: a
//! log message has an instant of its own, written in full.

use crate::i18n::datetime;
use crate::model::pine::logs_view::iso_zoned;
use crate::model::timezone::{effective_offset_secs, moment_local_ms};
use crate::ui::kit::time_text;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::Calendar;

/// The trading date of a bar that is told by one, as year, month and day.
fn trading_date(calendar: Option<Calendar>, at_ms: i64) -> Option<(i64, i64, i64)> {
    calendar?.trading_date(at_ms).map(civil_from_days)
}

/// "Dec 22, 2026" for a bar told by its date, else "Dec 22, 3:07 PM" in the chart's time zone, on
/// the language's own clock.
pub fn moment_text(calendar: Option<Calendar>, at_ms: i64) -> String {
    if let Some((year, month, day)) = trading_date(calendar, at_ms) {
        return datetime::date(year, month, day);
    }
    let seconds = moment_local_ms(at_ms).div_euclid(1_000);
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

/// "Dec 22, 2026": the date of a bar, a shorter one's in the chart's time zone.
pub fn date_text(calendar: Option<Calendar>, at_ms: i64) -> String {
    match trading_date(calendar, at_ms) {
        Some((year, month, day)) => datetime::date(year, month, day),
        None => time_text::date_text(moment_local_ms(at_ms)),
    }
}

/// `2026-12-22` for a bar told by its date, `None` for one told by its moment.
pub fn iso_date(calendar: Option<Calendar>, at_ms: i64) -> Option<String> {
    trading_date(calendar, at_ms).map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
}

/// The instant `at_ms` of a log message, to the millisecond, in the app's time zone with the offset
/// it has then, as TradingView's logs are. A stock's day or longer is no exception: the message is
/// stamped with the open of its session, not with a midnight.
pub fn log_text(at_ms: i64) -> String {
    iso_zoned(at_ms, effective_offset_secs(at_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;
    use degenview_market_core::calendar::parse_iso8601;
    use degenview_market_core::market::bucket::Grid;

    fn at(text: &str) -> i64 {
        parse_iso8601(text).unwrap()
    }

    fn stock(timeframe: Timeframe) -> Option<Calendar> {
        Some(Calendar {
            grid: Grid::UsEquities,
            timeframe,
        })
    }

    fn crypto_day() -> Option<Calendar> {
        Some(Calendar {
            grid: Grid::Utc,
            timeframe: Timeframe::DAY_1,
        })
    }

    #[test]
    fn a_day_or_week_is_its_trading_date() {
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
            assert_eq!(moment_text(calendar, at(stamp)), date, "{stamp}");
            assert_eq!(compact_text(calendar, at(stamp)), date, "{stamp}");
            assert_eq!(date_text(calendar, at(stamp)), date, "{stamp}");
            assert_eq!(
                iso_date(calendar, at(stamp)).as_deref(),
                Some(iso),
                "{stamp}"
            );
        }
    }

    #[test]
    fn another_markets_day_is_its_date_in_every_time_zone() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        with_timezone(ChartTimezone::LosAngeles, || {
            // UTC midnight of March 9 is still March 8 in Los Angeles.
            let day = at("2024-03-09T00:00:00Z");
            assert_eq!(moment_text(crypto_day(), day), "Mar 9, 2024");
            // A currency day opens the evening before, here Sunday March 3.
            let currency = Some(Calendar {
                grid: Grid::Forex,
                timeframe: Timeframe::DAY_1,
            });
            assert_eq!(
                moment_text(currency, at("2024-03-03T22:00:00Z")),
                "Mar 4, 2024"
            );
            // A shorter bar is told in the chart's zone.
            assert_eq!(moment_text(None, day), "Mar 8, 4:00 PM");
        });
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
                None,
                "2026-12-22T00:00:00Z",
                "Dec 22, 12:00 AM",
                "Dec 22, 00:00",
                "Dec 22, 2026",
            ),
        ] {
            assert_eq!(moment_text(calendar, at(stamp)), moment);
            assert_eq!(compact_text(calendar, at(stamp)), compact);
            assert_eq!(date_text(calendar, at(stamp)), date);
            assert_eq!(iso_date(calendar, at(stamp)), None);
        }
    }

    #[test]
    fn a_log_message_is_written_in_the_apps_time_zone() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        // The open of a stock's day, then an instant on each side of New York's clock change.
        for (zone, instant, text) in [
            (
                ChartTimezone::Utc,
                "2026-12-22T14:30:00Z",
                "2026-12-22T14:30:00.000Z",
            ),
            (
                ChartTimezone::Singapore,
                "2026-12-22T14:30:00Z",
                "2026-12-22T22:30:00.000+08:00",
            ),
            (
                ChartTimezone::NewYork,
                "2026-11-01T05:59:00Z",
                "2026-11-01T01:59:00.000-04:00",
            ),
            (
                ChartTimezone::NewYork,
                "2026-11-01T06:01:00Z",
                "2026-11-01T01:01:00.000-05:00",
            ),
        ] {
            assert_eq!(with_timezone(zone, || log_text(at(instant))), text);
        }
    }
}
