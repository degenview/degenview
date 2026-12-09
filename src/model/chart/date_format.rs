//! How a chart writes a date on the crosshair and the time tags.
//!
//! The marks along the time axis stay short: a time, a day number, a month name or a year. This is
//! the full date those tags name. The choices are TradingView's (Settings ▸ Scales and lines ▸
//! Date format), and so is the default.

use crate::i18n::datetime;
use serde::{Deserialize, Serialize};

/// How a chart writes a date on the crosshair and the time tags. The weekday before it is a choice
/// of its own, [`ChartAppearance::date_weekday`](crate::model::ChartAppearance::date_weekday).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// `Q4 '26`.
    QuarterShortYear,
    /// `Q4 2026`.
    QuarterYear,
    /// `04 Dec '26`. Chinese writes `2026-12-04`.
    #[default]
    DayMonthShortYear,
    /// `Dec '26`.
    MonthShortYear,
    /// `Dec 04, 2026`.
    MonthDayYear,
    /// `Dec 2026`.
    MonthYear,
    /// `Dec 04`.
    MonthDay,
    /// `04 Dec`.
    DayMonth,
    /// `2026-12-04`.
    YearMonthDayDash,
    /// `26-12-04`.
    ShortYearMonthDayDash,
    /// `26/12/04`.
    ShortYearMonthDaySlash,
    /// `2026/12/04`.
    YearMonthDaySlash,
    /// `04-12-2026`.
    DayMonthYearDash,
    /// `04-12-26`.
    DayMonthShortYearDash,
    /// `04/12/26`.
    DayMonthShortYearSlash,
    /// `04/12/2026`.
    DayMonthYearSlash,
    /// `12/04/26`.
    MonthDayShortYearSlash,
    /// `12/04/2026`.
    MonthDayYearSlash,
}

impl DateFormat {
    /// The order of the menu: TradingView's.
    pub const ALL: [Self; 18] = [
        Self::QuarterShortYear,
        Self::QuarterYear,
        Self::DayMonthShortYear,
        Self::MonthShortYear,
        Self::MonthDayYear,
        Self::MonthYear,
        Self::MonthDay,
        Self::DayMonth,
        Self::YearMonthDayDash,
        Self::ShortYearMonthDayDash,
        Self::ShortYearMonthDaySlash,
        Self::YearMonthDaySlash,
        Self::DayMonthYearDash,
        Self::DayMonthShortYearDash,
        Self::DayMonthShortYearSlash,
        Self::DayMonthYearSlash,
        Self::MonthDayShortYearSlash,
        Self::MonthDayYearSlash,
    ];

    /// Friday 4 December 2026, as this format writes it, in the language in use.
    pub fn example(self, weekday: bool) -> String {
        self.format(weekday, 2026, 12, 4)
    }

    /// `year`, `month` and `day` as this format writes them, with the short weekday before them
    /// when `weekday` is set and the day is on the calendar.
    pub fn format(self, weekday: bool, year: i64, month: i64, day: i64) -> String {
        let date = self.date(year, month, day);
        match weekday
            .then(|| datetime::axis_weekday(year, month, day))
            .flatten()
        {
            Some(name) => format!("{name} {date}"),
            None => date,
        }
    }

    fn date(self, year: i64, month: i64, day: i64) -> String {
        let short = year.rem_euclid(100);
        let quarter = (month - 1).div_euclid(3) + 1;
        let name = || datetime::month_short(month);
        match self {
            Self::QuarterShortYear => format!("Q{quarter} '{short:02}"),
            Self::QuarterYear => format!("Q{quarter} {year}"),
            Self::DayMonthShortYear => datetime::axis_day_month_year(year, month, day),
            Self::MonthShortYear => format!("{} '{short:02}", name()),
            Self::MonthDayYear => format!("{} {day:02}, {year}", name()),
            Self::MonthYear => format!("{} {year}", name()),
            Self::MonthDay => format!("{} {day:02}", name()),
            Self::DayMonth => format!("{day:02} {}", name()),
            Self::YearMonthDayDash => format!("{year:04}-{month:02}-{day:02}"),
            Self::ShortYearMonthDayDash => format!("{short:02}-{month:02}-{day:02}"),
            Self::ShortYearMonthDaySlash => format!("{short:02}/{month:02}/{day:02}"),
            Self::YearMonthDaySlash => format!("{year:04}/{month:02}/{day:02}"),
            Self::DayMonthYearDash => format!("{day:02}-{month:02}-{year:04}"),
            Self::DayMonthShortYearDash => format!("{day:02}-{month:02}-{short:02}"),
            Self::DayMonthShortYearSlash => format!("{day:02}/{month:02}/{short:02}"),
            Self::DayMonthYearSlash => format!("{day:02}/{month:02}/{year:04}"),
            Self::MonthDayShortYearSlash => format!("{month:02}/{day:02}/{short:02}"),
            Self::MonthDayYearSlash => format!("{month:02}/{day:02}/{year:04}"),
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
        let default = DateFormat::default();
        assert_eq!(default.format(true, 2026, 12, 4), "Fri 04 Dec '26");
        assert_eq!(default.format(true, 2005, 1, 1), "Sat 01 Jan '05");
        assert_eq!(default.format(false, 2026, 12, 4), "04 Dec '26");
    }

    #[test]
    fn every_choice_writes_its_own_date_in_tradingviews_order() {
        let written: Vec<String> = DateFormat::ALL
            .into_iter()
            .map(|format| format.example(false))
            .collect();
        assert_eq!(
            written,
            [
                "Q4 '26",
                "Q4 2026",
                "04 Dec '26",
                "Dec '26",
                "Dec 04, 2026",
                "Dec 2026",
                "Dec 04",
                "04 Dec",
                "2026-12-04",
                "26-12-04",
                "26/12/04",
                "2026/12/04",
                "04-12-2026",
                "04-12-26",
                "04/12/26",
                "04/12/2026",
                "12/04/26",
                "12/04/2026",
            ]
        );
    }

    #[test]
    fn the_weekday_goes_before_any_of_them() {
        for format in DateFormat::ALL {
            assert_eq!(
                format.example(true),
                format!("Fri {}", format.example(false)),
                "{format:?}"
            );
        }
    }

    #[test]
    fn a_quarter_is_three_months() {
        let quarters: Vec<String> = (1..=12)
            .map(|month| DateFormat::QuarterYear.format(false, 2026, month, 1))
            .collect();
        assert_eq!(
            quarters,
            [
                "Q1 2026", "Q1 2026", "Q1 2026", "Q2 2026", "Q2 2026", "Q2 2026", "Q3 2026",
                "Q3 2026", "Q3 2026", "Q4 2026", "Q4 2026", "Q4 2026",
            ]
        );
    }

    #[test]
    fn a_day_off_the_calendar_has_no_weekday() {
        assert_eq!(
            DateFormat::YearMonthDayDash.format(true, 2026, 2, 31),
            "2026-02-31"
        );
    }

    #[test]
    fn chinese_keeps_its_default_date_and_names_its_weekday() {
        let in_chinese = Locale::from_tag("zh").expect("a catalog");
        with_locale(in_chinese, || {
            assert_eq!(
                DateFormat::default().format(true, 2026, 12, 4),
                "周五 2026-12-04"
            );
        });
    }

    #[test]
    fn an_old_row_and_a_round_trip_keep_the_format() {
        let old: ChartAppearance = serde_json::from_str(r#"{"bullish":[1,2,3]}"#).unwrap();
        assert_eq!(old.date_format, DateFormat::default());
        assert!(old.date_weekday, "an old chart keeps the weekday");
        let appearance = ChartAppearance {
            date_format: DateFormat::DayMonthYearDash,
            date_weekday: false,
            ..ChartAppearance::default()
        };
        let json = serde_json::to_string(&appearance).unwrap();
        assert!(
            json.contains(r#""date_format":"day_month_year_dash""#),
            "{json}"
        );
        assert!(json.contains(r#""date_weekday":false"#), "{json}");
        let back: ChartAppearance = serde_json::from_str(&json).unwrap();
        assert_eq!(back.date_format, DateFormat::DayMonthYearDash);
        assert!(!back.date_weekday);
    }
}
