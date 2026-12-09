//! How a chart writes a date: on the crosshair, the time tags and the bar readouts.
//!
//! The marks along the time axis stay short: a time, a day number, a month name or a year. This is
//! the full date those tags name. The choices are TradingView's (Settings ▸ Scales and lines ▸
//! Date format), in its order, and so are the defaults. As there, every language writes a choice
//! the same way and translates only the names; which choice is the default is the language's.

use crate::i18n::{self, datetime};
use serde::{Deserialize, Serialize};

/// One way of writing a date. A variant with `MonthName` writes the month as a word, the others as
/// a number. The weekday before it is a choice of its own,
/// [`MomentFormat::weekday`](super::moment_format::MomentFormat::weekday).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// `Q4 '26`.
    QuarterShortYear,
    /// `Q4 2026`.
    QuarterYear,
    /// `04 Dec '26`.
    DayMonthNameShortYear,
    /// `Dec '26`.
    MonthNameShortYear,
    /// `Dec 04, 2026`.
    MonthNameDayYear,
    /// `Dec 2026`.
    MonthNameYear,
    /// `Dec 04`.
    MonthNameDay,
    /// `04 Dec`.
    DayMonthName,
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
        Self::DayMonthNameShortYear,
        Self::MonthNameShortYear,
        Self::MonthNameDayYear,
        Self::MonthNameYear,
        Self::MonthNameDay,
        Self::DayMonthName,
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

    /// What a user who has picked none reads: TradingView's default in the language in use.
    pub fn language_default() -> Self {
        if i18n::current().tag().starts_with("zh") {
            Self::YearMonthDayDash
        } else {
            Self::DayMonthNameShortYear
        }
    }

    /// `year`, `month` and `day` as this format writes them, without a weekday.
    pub fn format(self, year: i64, month: i64, day: i64) -> String {
        let short = year.rem_euclid(100);
        let quarter = (month - 1).div_euclid(3) + 1;
        let name = || datetime::month_short(month);
        match self {
            Self::QuarterShortYear => format!("Q{quarter} '{short:02}"),
            Self::QuarterYear => format!("Q{quarter} {year}"),
            Self::DayMonthNameShortYear => format!("{day:02} {} '{short:02}", name()),
            Self::MonthNameShortYear => format!("{} '{short:02}", name()),
            Self::MonthNameDayYear => format!("{} {day:02}, {year}", name()),
            Self::MonthNameYear => format!("{} {year}", name()),
            Self::MonthNameDay => format!("{} {day:02}", name()),
            Self::DayMonthName => format!("{day:02} {}", name()),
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

    fn written() -> Vec<String> {
        DateFormat::ALL
            .into_iter()
            .map(|format| format.format(2026, 12, 4))
            .collect()
    }

    #[test]
    fn every_choice_writes_its_own_date_in_tradingviews_order() {
        assert_eq!(
            written(),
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
    fn a_quarter_is_three_months() {
        let quarters: Vec<String> = (1..=12)
            .map(|month| DateFormat::QuarterYear.format(2026, month, 1))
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
    fn chinese_defaults_to_numbers_and_writes_every_choice_its_own_way() {
        assert_eq!(
            DateFormat::language_default(),
            DateFormat::DayMonthNameShortYear
        );
        let in_chinese = Locale::from_tag("zh").expect("a catalog");
        with_locale(in_chinese, || {
            assert_eq!(DateFormat::language_default(), DateFormat::YearMonthDayDash);
            // As TradingView's Chinese menu: month names are translated, the order is not.
            assert_eq!(
                DateFormat::MonthNameDayYear.format(2026, 12, 4),
                "12月 04, 2026"
            );
            let mut rows = written();
            rows.sort();
            rows.dedup();
            assert_eq!(rows.len(), DateFormat::ALL.len(), "no two rows read alike");
        });
    }
}
