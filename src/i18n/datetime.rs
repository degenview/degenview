//! Dates and times as the language in use writes them: month and weekday names, the order of day,
//! month and year, and the 12- or 24-hour clock, from CLDR through ICU4X (`icu_datetime`). Every
//! screen that writes a date calls these, so a language is never translated month by month.
//!
//! The callers hold civil fields (year, month, day, …) of the viewer's time zone, which is what
//! these take; the formatters are made once per language and kept.
//!
//! * English reads as it always did: `Oct 9, 2026`, `Oct 9, 14:03`, `Monday, October 9`.
//! * Times are on a 24-hour clock in every language ([`month_day_time`]), as a trading app shows
//!   them; [`month_day_clock`] is the one place that follows the language's own clock.
//! * ICU separates a time from its "PM" with U+202F, which fonts rarely have; it is written as a
//!   plain space.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use icu_calendar::{Date, Gregorian};
use icu_datetime::DateTimeFormatter;
use icu_datetime::fieldsets::{E, M, MD, MDE, MDT, YM, YMD, YMDE};
use icu_datetime::options::TimePrecision;
use icu_datetime::pattern::{DateTimePattern, FixedCalendarDateTimeNames, WeekdayNameLength};
use icu_locale_core::Locale as IcuLocale;
use icu_locale_core::extensions::unicode::{key, value};
use icu_time::{DateTime, Time};
use writeable::TryWriteable;

use super::{Locale, current};

/// Which clock a time is written on.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Clock {
    /// 00:00 to 23:59 in every language.
    Day24,
    /// What the language uses: 2:03 PM in English, 14:03 in German.
    Language,
}

/// A formatter for each language and clock, made on first use by the thread that needs it (ICU4X
/// formatters share their data with `Rc`, so they stay on one thread; the interface draws on one).
/// One cache per kind of field set, because ICU4X types a formatter by the fields it writes.
macro_rules! formatter {
    ($name:ident, $fields:ty, $build:expr) => {
        fn $name(clock: Clock) -> Rc<DateTimeFormatter<$fields>> {
            type Cache = RefCell<HashMap<(Locale, Clock), Rc<DateTimeFormatter<$fields>>>>;
            thread_local! {
                static CACHE: Cache = RefCell::new(HashMap::new());
            }
            let locale = current();
            CACHE.with(|cache| {
                Rc::clone(
                    cache
                        .borrow_mut()
                        .entry((locale, clock))
                        .or_insert_with(|| {
                            let fields: $fields = $build;
                            // The locale is one of the table's tags, which ICU4X has data for, and any it
                            // lacks falls back to the root locale, so this does not fail.
                            let formatter = DateTimeFormatter::try_new(
                                formatting_locale(locale.icu(), clock).into(),
                                fields,
                            )
                            .or_else(|_| {
                                DateTimeFormatter::try_new(IcuLocale::UNKNOWN.into(), $build)
                            })
                            .expect("ICU4X formats every date field set in the root locale");
                            Rc::new(formatter)
                        }),
                )
            })
        }
    };
}

formatter!(year_month_day_formatter, YMD, YMD::medium());
formatter!(month_day_formatter, MD, MD::medium());
formatter!(
    month_day_minutes_formatter,
    MDT,
    MDT::medium().with_time_precision(TimePrecision::Minute)
);
formatter!(
    month_day_seconds_formatter,
    MDT,
    MDT::medium().with_time_precision(TimePrecision::Second)
);
formatter!(weekday_month_day_formatter, MDE, MDE::long());
formatter!(weekday_month_day_year_formatter, YMDE, YMDE::long());
formatter!(month_year_formatter, YM, YM::long());
formatter!(month_year_short_formatter, YM, YM::medium());
formatter!(month_short_formatter, M, M::medium());
formatter!(weekday_long_formatter, E, E::long());
formatter!(weekday_short_formatter, E, E::short());

/// The locale ICU4X formats for: the language's, on the Gregorian calendar and, for [`Clock::Day24`],
/// the 24-hour clock. This is the one place either is chosen.
///
/// The calendar is Gregorian in every language because the app's dates are: the model, Pine, the
/// pickers' grids and what a click on one selects all count Gregorian days. Left to ICU, a language
/// writes its own calendar (Persian, Buddhist, Islamic), and a picker would head a February grid
/// "Bahman 1404". A language's own calendar is a decision for the first one that has it, because
/// the grids and the date parser have to follow.
fn formatting_locale(mut locale: IcuLocale, clock: Clock) -> IcuLocale {
    let keywords = &mut locale.extensions.unicode.keywords;
    keywords.set(key!("ca"), value!("gregory"));
    if clock == Clock::Day24 {
        keywords.set(key!("hc"), value!("h23"));
    }
    locale
}

fn iso(year: i64, month: i64, day: i64) -> Option<Date<icu_calendar::Iso>> {
    Date::try_new_iso(
        i32::try_from(year).ok()?,
        u8::try_from(month).ok()?,
        u8::try_from(day).ok()?,
    )
    .ok()
}

fn date_and_time(
    (year, month, day): (i64, i64, i64),
    (hour, minute, second): (i64, i64, i64),
) -> Option<DateTime<icu_calendar::Iso>> {
    Some(DateTime {
        date: iso(year, month, day)?,
        time: Time::try_new(
            u8::try_from(hour).ok()?,
            u8::try_from(minute).ok()?,
            u8::try_from(second).ok()?,
            0,
        )
        .ok()?,
    })
}

/// The date as numbers, for a field ICU4X cannot be given (a day that does not exist).
fn numbers(year: i64, month: i64, day: i64) -> String {
    format!("{year}-{month:02}-{day:02}")
}

fn plain_spaces(text: String) -> String {
    text.replace('\u{202f}', " ")
}

/// "Oct 9, 2026"
pub fn date(year: i64, month: i64, day: i64) -> String {
    iso(year, month, day).map_or_else(
        || numbers(year, month, day),
        |date| {
            plain_spaces(
                year_month_day_formatter(Clock::Day24)
                    .format(&date)
                    .to_string(),
            )
        },
    )
}

/// "Sep 27" (the year only picks the calendar day; it is not written)
pub fn month_day(year: i64, month: i64, day: i64) -> String {
    iso(year, month, day).map_or_else(
        || numbers(year, month, day),
        |date| plain_spaces(month_day_formatter(Clock::Day24).format(&date).to_string()),
    )
}

/// "Oct 9, 14:03", or "Oct 9, 14:03:07" with `seconds`, on a 24-hour clock.
pub fn month_day_time(date: (i64, i64, i64), time: (i64, i64, i64), seconds: bool) -> String {
    let Some(moment) = date_and_time(date, time) else {
        return numbers(date.0, date.1, date.2);
    };
    let formatter = if seconds {
        month_day_seconds_formatter(Clock::Day24)
    } else {
        month_day_minutes_formatter(Clock::Day24)
    };
    plain_spaces(formatter.format(&moment).to_string())
}

/// "Oct 9, 2:03 PM" in English, "9. Okt., 14:03" in German: the language's own clock.
pub fn month_day_clock(date: (i64, i64, i64), (hour, minute): (i64, i64)) -> String {
    let Some(moment) = date_and_time(date, (hour, minute, 0)) else {
        return numbers(date.0, date.1, date.2);
    };
    plain_spaces(
        month_day_minutes_formatter(Clock::Language)
            .format(&moment)
            .to_string(),
    )
}

/// "Monday, October 9", or "Monday, October 9, 2025" with `year`. The weekday is the date's own.
pub fn weekday_month_day(date: (i64, i64, i64), year: bool) -> String {
    let (y, m, d) = date;
    let Some(day) = iso(y, m, d) else {
        return numbers(y, m, d);
    };
    plain_spaces(if year {
        weekday_month_day_year_formatter(Clock::Day24)
            .format(&day)
            .to_string()
    } else {
        weekday_month_day_formatter(Clock::Day24)
            .format(&day)
            .to_string()
    })
}

/// "Fri": the short weekday of a date, which a chart's time tags put before it. `None` for a day
/// that is not on the calendar.
pub fn axis_weekday(year: i64, month: i64, day: i64) -> Option<String> {
    let date = iso(year, month, day)?;
    Some(plain_spaces(
        weekday_short_formatter(Clock::Day24)
            .format(&date)
            .to_string(),
    ))
}

/// "04 Dec '26": the date a chart's time tags name by default. This is TradingView's default,
/// which keeps one order in every language and translates the month name, except in Chinese, which
/// writes "2026-12-04".
pub fn axis_day_month_year(year: i64, month: i64, day: i64) -> String {
    if current().tag().starts_with("zh") {
        numbers(year, month, day)
    } else {
        format!(
            "{day:02} {} '{:02}",
            month_short(month),
            year.rem_euclid(100)
        )
    }
}

/// "October 2026"
pub fn month_year(year: i64, month: i64) -> String {
    iso(year, month, 1).map_or_else(
        || format!("{year}-{month:02}"),
        |date| plain_spaces(month_year_formatter(Clock::Day24).format(&date).to_string()),
    )
}

/// "Oct 2026": the month abbreviated, for an axis that has little room.
pub fn month_year_short(year: i64, month: i64) -> String {
    iso(year, month, 1).map_or_else(
        || format!("{year}-{month:02}"),
        |date| {
            plain_spaces(
                month_year_short_formatter(Clock::Day24)
                    .format(&date)
                    .to_string(),
            )
        },
    )
}

/// "Oct": the month alone, abbreviated, for an axis that has little room. `month` counts from 1.
pub fn month_short(month: i64) -> String {
    iso(2026, month, 1).map_or_else(
        || month.to_string(),
        |date| {
            plain_spaces(
                month_short_formatter(Clock::Day24)
                    .format(&date)
                    .to_string(),
            )
        },
    )
}

/// A day of a week counted from Monday, the way the pickers lay it out: any Monday and the days
/// after it. 1 January 2024 was a Monday.
fn weekday_date(day: usize) -> Option<Date<icu_calendar::Iso>> {
    Date::try_new_iso(2024, 1, 1 + u8::try_from(day.min(6)).ok()?).ok()
}

/// "Monday" for 0 … "Sunday" for 6; a day past 6 is Sunday.
pub fn weekday_name(day: usize) -> String {
    weekday_date(day).map_or_else(String::new, |date| {
        plain_spaces(
            weekday_long_formatter(Clock::Day24)
                .format(&date)
                .to_string(),
        )
    })
}

/// "Mon" for 0 … "Sun" for 6; a day past 6 is Sunday.
pub fn weekday_short(day: usize) -> String {
    weekday_date(day).map_or_else(String::new, |date| {
        plain_spaces(
            weekday_short_formatter(Clock::Day24)
                .format(&date)
                .to_string(),
        )
    })
}

/// "M" for Monday … "S" for Sunday: the column heads of a calendar. CLDR's narrow stand-alone name:
/// the first letter of a longer name is not one ("周一" … "周日" all start alike, and a Devanagari
/// name loses its vowel sign).
pub fn weekday_initial(day: usize) -> String {
    let Some(date) = weekday_date(day) else {
        return String::new();
    };
    let locale = formatting_locale(current().icu(), Clock::Day24);
    let Ok(mut names) = FixedCalendarDateTimeNames::<Gregorian, E>::try_new((&locale).into())
    else {
        return String::new();
    };
    let (Ok(_), Ok(pattern)) = (
        names.include_weekday_names(WeekdayNameLength::StandaloneNarrow),
        "ccccc".parse::<DateTimePattern>(),
    ) else {
        return String::new();
    };
    names
        .with_pattern_unchecked(&pattern)
        .format(&date.to_calendar(Gregorian))
        .try_write_to_string()
        .map_or_else(|_| String::new(), |name| name.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::with_locale;

    /// The English the app showed before dates went through ICU4X; these are what it keeps.
    #[test]
    fn english_dates_read_as_they_always_did() {
        assert_eq!(date(2026, 10, 9), "Oct 9, 2026");
        assert_eq!(month_day(2026, 9, 27), "Sep 27");
        assert_eq!(
            month_day_time((2026, 10, 9), (14, 3, 7), false),
            "Oct 9, 14:03"
        );
        assert_eq!(
            month_day_time((2026, 10, 9), (14, 3, 7), true),
            "Oct 9, 14:03:07"
        );
        assert_eq!(
            month_day_time((2026, 1, 2), (0, 5, 0), false),
            "Jan 2, 00:05"
        );
        assert_eq!(weekday_month_day((2026, 10, 9), false), "Friday, October 9");
        assert_eq!(
            weekday_month_day((2025, 10, 9), true),
            "Thursday, October 9, 2025"
        );
        assert_eq!(month_year(2026, 10), "October 2026");
        assert_eq!(month_year(2026, 5), "May 2026");
        assert_eq!(month_year_short(2026, 10), "Oct 2026");
        assert_eq!(month_year_short(2026, 5), "May 2026");
        assert_eq!(month_short(10), "Oct");
        assert_eq!(month_short(5), "May");
        assert_eq!(month_short(13), "13");
    }

    #[test]
    fn the_axis_date_has_a_two_digit_year_and_a_weekday_of_its_own() {
        assert_eq!(axis_day_month_year(2026, 12, 4), "04 Dec '26");
        assert_eq!(axis_day_month_year(2005, 1, 1), "01 Jan '05");
        assert_eq!(axis_weekday(2026, 12, 4).as_deref(), Some("Fri"));
        assert_eq!(axis_weekday(2005, 1, 1).as_deref(), Some("Sat"));
        assert_eq!(axis_weekday(2026, 2, 31), None);
        let in_chinese = Locale::from_tag("zh").expect("a catalog");
        with_locale(in_chinese, || {
            assert_eq!(axis_day_month_year(2026, 12, 4), "2026-12-04");
            assert_eq!(axis_weekday(2026, 12, 4).as_deref(), Some("周五"));
        });
    }

    #[test]
    fn english_weeks_run_from_monday() {
        let names: Vec<String> = (0..7).map(weekday_name).collect();
        assert_eq!(
            names,
            [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday"
            ]
        );
        let initials: String = (0..7).map(weekday_initial).collect();
        assert_eq!(initials, "MTWTFSS");
        assert_eq!(
            (0..7).map(weekday_short).collect::<Vec<_>>().join(" "),
            "Mon Tue Wed Thu Fri Sat Sun"
        );
        assert_eq!(weekday_name(9), "Sunday");
    }

    #[test]
    fn calendar_heads_tell_the_days_apart_in_every_script() {
        let heads = |tag: &str| {
            with_locale(Locale::from_tag(tag).expect("a catalog"), || {
                (0..7).map(weekday_initial).collect::<Vec<_>>()
            })
        };
        assert_eq!(heads("zh"), ["一", "二", "三", "四", "五", "六", "日"]);
        assert_eq!(heads("hi"), ["सो", "मं", "बु", "गु", "शु", "श", "र"]);
    }

    #[test]
    fn the_language_clock_is_twelve_hours_in_english_with_plain_spaces() {
        assert_eq!(month_day_clock((2026, 10, 9), (14, 3)), "Oct 9, 2:03 PM");
        assert_eq!(month_day_clock((2026, 10, 9), (0, 5)), "Oct 9, 12:05 AM");
        assert_eq!(month_day_clock((2026, 10, 9), (12, 0)), "Oct 9, 12:00 PM");
    }

    #[test]
    fn a_date_that_does_not_exist_is_written_as_numbers() {
        assert_eq!(date(2026, 2, 31), "2026-02-31");
        assert_eq!(month_day(2026, 13, 1), "2026-13-01");
        assert_eq!(month_year(2026, 0), "2026-00");
        assert_eq!(month_year_short(2026, 0), "2026-00");
    }

    #[test]
    fn the_pseudo_locale_writes_dates_as_english() {
        with_locale(Locale::PSEUDO, || {
            assert_eq!(date(2026, 10, 9), "Oct 9, 2026");
        });
    }

    /// February 2026 as a header of the year and month, in `tag` with Latin digits so the year can be
    /// read; `pinned` is how the app formats, and not pinned is ICU's own choice of calendar.
    fn february_2026(tag: &str, pinned: bool) -> String {
        let locale: IcuLocale = format!("{tag}-u-nu-latn").parse().expect("tag");
        let locale = if pinned {
            formatting_locale(locale, Clock::Day24)
        } else {
            locale
        };
        DateTimeFormatter::try_new((&locale).into(), YM::long())
            .expect("a formatter")
            .format(&iso(2026, 2, 1).expect("date"))
            .to_string()
    }

    #[test]
    fn every_language_counts_the_gregorian_year_the_grids_count() {
        // Left alone, ICU writes Persian and Thai dates in the Persian and Buddhist calendars, which
        // a Gregorian grid under the header contradicts.
        for (tag, own_year) in [("fa", "1404"), ("th", "2569")] {
            let own = february_2026(tag, false);
            assert!(own.contains(own_year), "{tag} without the pin: {own}");
            let pinned = february_2026(tag, true);
            assert!(pinned.contains("2026"), "{tag} with the pin: {pinned}");
            assert!(!pinned.contains(own_year), "{tag} with the pin: {pinned}");
        }
    }

    #[test]
    fn a_language_writes_dates_its_own_way() {
        // The formatters are made for the language in use; any CLDR locale shows the difference
        // the table's languages will.
        let german = |year, month, day| -> String {
            let formatter = DateTimeFormatter::try_new(
                "de".parse::<IcuLocale>().expect("tag").into(),
                YMD::medium(),
            )
            .expect("german");
            formatter
                .format(&iso(year, month, day).expect("date"))
                .to_string()
        };
        assert_eq!(german(2026, 10, 9), "09.10.2026");
    }
}
