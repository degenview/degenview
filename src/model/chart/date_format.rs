//! How a chart writes a date on the crosshair and the time tags.
//!
//! The marks along the time axis stay short: a time, a day number, a month name or a year. This is
//! the full date those tags name. The default is TradingView's weekday date.

use crate::i18n::{datetime, tr};
use serde::{Deserialize, Serialize};

/// How a chart writes a date on the crosshair and the time tags.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// `Fri 04 Dec '26`. Chinese keeps `周五 2026-12-04`.
    #[default]
    Weekday,
    /// `2026-12-04`.
    YearMonthDay,
    /// `04-12-2026`.
    DayMonthYear,
    /// `12-04-2026`.
    MonthDayYear,
    /// `Dec 04, 2026`. The month name follows the language.
    MonthDayYearWords,
}

impl DateFormat {
    /// The order of the menu.
    pub const ALL: [Self; 5] = [
        Self::Weekday,
        Self::YearMonthDay,
        Self::DayMonthYear,
        Self::MonthDayYear,
        Self::MonthDayYearWords,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Weekday => tr!("With the weekday"),
            Self::YearMonthDay => tr!("Year first"),
            Self::DayMonthYear => tr!("Day first"),
            Self::MonthDayYear => tr!("Month first"),
            Self::MonthDayYearWords => tr!("Month name"),
        }
    }

    /// Friday 4 December 2026, as this format writes it, in the language in use.
    pub fn example(self) -> String {
        self.format(2026, 12, 4)
    }

    /// `year`, `month` and `day` as this format writes them.
    pub fn format(self, year: i64, month: i64, day: i64) -> String {
        match self {
            Self::Weekday => datetime::axis_date(year, month, day),
            Self::YearMonthDay => format!("{year:04}-{month:02}-{day:02}"),
            Self::DayMonthYear => format!("{day:02}-{month:02}-{year:04}"),
            Self::MonthDayYear => format!("{month:02}-{day:02}-{year:04}"),
            Self::MonthDayYearWords => {
                format!("{} {day:02}, {year}", datetime::month_short(month))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use crate::model::ChartAppearance;

    #[test]
    fn the_default_is_the_weekday_date() {
        assert_eq!(DateFormat::default().format(2026, 12, 4), "Fri 04 Dec '26");
        assert_eq!(DateFormat::Weekday.format(2005, 1, 1), "Sat 01 Jan '05");
        assert_eq!(DateFormat::Weekday.format(2026, 2, 31), "2026-02-31");
    }

    #[test]
    fn the_other_formats_keep_one_order() {
        assert_eq!(DateFormat::YearMonthDay.format(2026, 12, 4), "2026-12-04");
        assert_eq!(DateFormat::DayMonthYear.format(2026, 12, 4), "04-12-2026");
        assert_eq!(DateFormat::MonthDayYear.format(2026, 12, 4), "12-04-2026");
        assert_eq!(
            DateFormat::MonthDayYearWords.format(2026, 12, 4),
            "Dec 04, 2026"
        );
        assert_eq!(DateFormat::YearMonthDay.example(), "2026-12-04");
    }

    #[test]
    fn chinese_keeps_its_weekday_date() {
        let in_chinese = Locale::from_tag("zh").expect("a catalog");
        with_locale(in_chinese, || {
            assert_eq!(DateFormat::Weekday.format(2026, 12, 4), "周五 2026-12-04");
        });
    }

    #[test]
    fn an_old_row_and_a_round_trip_keep_the_format() {
        let old: ChartAppearance = serde_json::from_str(r#"{"bullish":[1,2,3]}"#).unwrap();
        assert_eq!(old.date_format, DateFormat::Weekday);
        let appearance = ChartAppearance {
            date_format: DateFormat::DayMonthYear,
            ..ChartAppearance::default()
        };
        let json = serde_json::to_string(&appearance).unwrap();
        assert!(json.contains(r#""date_format":"day_month_year""#), "{json}");
        let back: ChartAppearance = serde_json::from_str(&json).unwrap();
        assert_eq!(back.date_format, DateFormat::DayMonthYear);
    }
}
