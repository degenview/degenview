//! How every chart writes a moment: the date, the weekday before it and the clock. One choice for
//! the whole app, as in TradingView, where the chart's settings change it for every chart.
//!
//! The choice in use is kept here, like the time zone (`model::timezone`), so any chart can read it
//! while it draws. The store keeps it (`store::moment_format`).

use super::date_format::DateFormat;
use super::time_format::TimeFormat;
use degenview_market_core::lock::{read, write};
use serde::{Deserialize, Serialize};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The date, the weekday and the clock of a chart's time tags.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct MomentFormat {
    /// The date the user picked; `None` follows the language ([`DateFormat::language_default`]).
    pub date: Option<DateFormat>,
    /// Whether the short weekday goes before the date.
    pub weekday: bool,
    pub time: TimeFormat,
}

impl MomentFormat {
    /// TradingView's: `Fri 04 Dec '26   21:56` in English.
    pub const DEFAULT: Self = Self {
        date: None,
        weekday: true,
        time: TimeFormat::Hour24,
    };

    /// The date format in use: the picked one, or the language's.
    pub fn date_format(self) -> DateFormat {
        self.date.unwrap_or_else(DateFormat::language_default)
    }

    /// `year`, `month` and `day` as a chart writes a date.
    pub fn date_text(self, year: i64, month: i64, day: i64) -> String {
        let date = self.date_format().format(year, month, day);
        match self
            .weekday
            .then(|| crate::i18n::datetime::weekday_short_of(year, month, day))
            .flatten()
        {
            Some(weekday) => format!("{weekday} {date}"),
            None => date,
        }
    }

    /// `hour` (0–23), `minute` and, when the bar is under a minute, `second` as a chart writes a
    /// clock.
    pub fn time_text(self, hour: u32, minute: u32, second: Option<u32>) -> String {
        self.time.format(hour, minute, second)
    }

    /// Friday 4 December 2026, for the settings.
    pub fn date_example(self) -> String {
        self.date_text(2026, 12, 4)
    }

    /// 22:13, for the settings.
    pub fn time_example(self) -> String {
        self.time_text(22, 13, None)
    }
}

impl Default for MomentFormat {
    fn default() -> Self {
        Self::DEFAULT
    }
}

static ACTIVE: RwLock<MomentFormat> = RwLock::new(MomentFormat::DEFAULT);
static REVISION: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// A format one test thread asks for, so tests do not change what other threads see.
    static OVERRIDE: std::cell::Cell<Option<MomentFormat>> = const { std::cell::Cell::new(None) };
}

/// The format every chart writes with now.
pub fn active() -> MomentFormat {
    #[cfg(test)]
    if let Some(format) = OVERRIDE.get() {
        return format;
    }
    *read(&ACTIVE)
}

/// Switches every chart to `format`, bumping [`revision`] when it actually changed.
pub fn set_active(format: MomentFormat) {
    let mut active = write(&ACTIVE);
    if *active != format {
        *active = format;
        REVISION.fetch_add(1, Ordering::AcqRel);
    }
}

/// Changes whenever the format does, so the other windows know to repaint.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

/// Runs `body` with `format` active on this thread only, restoring the previous one afterwards.
#[cfg(test)]
pub fn with_format<R>(format: MomentFormat, body: impl FnOnce() -> R) -> R {
    struct Reset(Option<MomentFormat>);
    impl Drop for Reset {
        fn drop(&mut self) {
            OVERRIDE.set(self.0);
        }
    }
    let _reset = Reset(OVERRIDE.get());
    OVERRIDE.set(Some(format));
    body()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};

    #[test]
    fn the_default_is_tradingviews() {
        let format = MomentFormat::default();
        assert_eq!(format.date_text(2026, 12, 4), "Fri 04 Dec '26");
        assert_eq!(format.time_text(21, 56, None), "21:56");
        let in_chinese = Locale::from_tag("zh").expect("a catalog");
        with_locale(in_chinese, || {
            assert_eq!(format.date_text(2026, 12, 4), "周五 2026-12-04");
        });
    }

    #[test]
    fn each_part_is_the_chosen_one() {
        let format = MomentFormat {
            date: Some(DateFormat::MonthDayYearSlash),
            weekday: false,
            time: TimeFormat::Hour12,
        };
        assert_eq!(format.date_text(2026, 12, 4), "12/04/2026");
        assert_eq!(format.time_text(21, 56, Some(7)), "9:56:07 PM");
    }

    #[test]
    fn the_weekday_goes_before_any_date() {
        for date in DateFormat::ALL {
            let format = MomentFormat {
                date: Some(date),
                ..MomentFormat::DEFAULT
            };
            assert_eq!(
                format.date_text(2026, 12, 4),
                format!("Fri {}", date.format(2026, 12, 4)),
                "{date:?}"
            );
        }
    }

    #[test]
    fn a_day_off_the_calendar_has_no_weekday() {
        let format = MomentFormat {
            date: Some(DateFormat::YearMonthDayDash),
            ..MomentFormat::DEFAULT
        };
        assert_eq!(format.date_text(2026, 2, 31), "2026-02-31");
    }
}
