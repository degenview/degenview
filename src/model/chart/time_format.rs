//! How a chart writes the time of day on the crosshair, the time tags, the bar readouts and the
//! time axis.
//!
//! The date marks along the axis stay short. The clock marks use this format. The default is the
//! 24-hour clock.

use crate::i18n::tr;
use degenview_chart_core::axis::time::hour24;
use serde::{Deserialize, Serialize};

/// How a chart writes the time of day on the crosshair, the time tags and the time axis.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeFormat {
    /// `22:13`, and `22:13:42` when the bar is under a minute.
    #[default]
    Hour24,
    /// `10:13 PM`, and `10:13:42 PM` when the bar is under a minute.
    Hour12,
}

impl TimeFormat {
    /// The order of the menu.
    pub const ALL: [Self; 2] = [Self::Hour24, Self::Hour12];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hour24 => tr!("24-hour"),
            Self::Hour12 => tr!("12-hour"),
        }
    }

    /// 22:13 as this format writes it, in the language in use.
    pub fn example(self) -> String {
        self.format(22, 13, None)
    }

    /// `hour` (0–23), `minute` and, when the bar is under a minute, `second`.
    pub fn format(self, hour: u32, minute: u32, second: Option<u32>) -> String {
        match self {
            Self::Hour24 => hour24(hour, minute, second),
            Self::Hour12 => {
                let hour12 = match hour % 12 {
                    0 => 12,
                    hour => hour,
                };
                let clock = match second {
                    Some(second) => format!("{hour12}:{minute:02}:{second:02}"),
                    None => format!("{hour12}:{minute:02}"),
                };
                if hour % 24 < 12 {
                    tr!("{clock} AM", clock = clock)
                } else {
                    tr!("{clock} PM", clock = clock)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_24_hour_clock() {
        assert_eq!(TimeFormat::default().format(22, 13, None), "22:13");
        assert_eq!(TimeFormat::Hour24.format(0, 5, Some(9)), "00:05:09");
        assert_eq!(TimeFormat::Hour24.example(), "22:13");
    }

    #[test]
    fn the_12_hour_clock_names_midnight_and_noon() {
        assert_eq!(TimeFormat::Hour12.format(0, 0, None), "12:00 AM");
        assert_eq!(TimeFormat::Hour12.format(9, 5, None), "9:05 AM");
        assert_eq!(TimeFormat::Hour12.format(12, 0, Some(1)), "12:00:01 PM");
        assert_eq!(TimeFormat::Hour12.format(22, 13, None), "10:13 PM");
        assert_eq!(TimeFormat::Hour12.format(22, 13, Some(42)), "10:13:42 PM");
    }
}
