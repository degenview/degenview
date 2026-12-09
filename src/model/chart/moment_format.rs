//! How a chart writes a moment on the crosshair, the time tags and the time axis: the date, the
//! weekday before it and the clock. A chart keeps the three apart in its appearance; this is the
//! whole of them, so a tag asks for one thing.

use super::date_format::DateFormat;
use super::time_format::TimeFormat;

/// The date, the weekday and the clock of a chart's time tags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MomentFormat {
    pub date: DateFormat,
    /// Whether the short weekday goes before the date.
    pub weekday: bool,
    pub time: TimeFormat,
}

impl Default for MomentFormat {
    /// TradingView's: `Fri 04 Dec '26   21:56`.
    fn default() -> Self {
        Self {
            date: DateFormat::default(),
            weekday: true,
            time: TimeFormat::default(),
        }
    }
}

impl MomentFormat {
    /// `year`, `month` and `day` as the chart writes a date.
    pub fn date_text(self, year: i64, month: i64, day: i64) -> String {
        self.date.format(self.weekday, year, month, day)
    }

    /// `hour` (0–23), `minute` and, when the bar is under a minute, `second` as the chart writes a
    /// clock.
    pub fn clock_text(self, hour: i64, minute: i64, second: Option<i64>) -> String {
        self.time.format(hour, minute, second)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_tradingviews() {
        let format = MomentFormat::default();
        assert_eq!(format.date_text(2026, 12, 4), "Fri 04 Dec '26");
        assert_eq!(format.clock_text(21, 56, None), "21:56");
    }

    #[test]
    fn each_part_is_the_chosen_one() {
        let format = MomentFormat {
            date: DateFormat::MonthDayYearSlash,
            weekday: false,
            time: TimeFormat::Hour12,
        };
        assert_eq!(format.date_text(2026, 12, 4), "12/04/2026");
        assert_eq!(format.clock_text(21, 56, Some(7)), "9:56:07 PM");
    }
}
