//! How a chart writes the time of day on the crosshair, the time tags and the time axis.
//!
//! The date marks along the axis stay short. The clock marks use this format. The default is the
//! 24-hour clock the tags already used.

use crate::i18n::tr;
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
    pub fn format(self, hour: i64, minute: i64, second: Option<i64>) -> String {
        match self {
            Self::Hour24 => match second {
                Some(second) => format!("{hour:02}:{minute:02}:{second:02}"),
                None => format!("{hour:02}:{minute:02}"),
            },
            Self::Hour12 => {
                let hour12 = match hour.rem_euclid(24) % 12 {
                    0 => 12,
                    hour => hour,
                };
                let clock = match second {
                    Some(second) => format!("{hour12}:{minute:02}:{second:02}"),
                    None => format!("{hour12}:{minute:02}"),
                };
                if hour.rem_euclid(24) < 12 {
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
    use crate::model::ChartAppearance;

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

    #[test]
    fn an_old_row_and_a_round_trip_keep_the_format() {
        let old: ChartAppearance = serde_json::from_str(r#"{"bullish":[1,2,3]}"#).unwrap();
        assert_eq!(old.time_format, TimeFormat::Hour24);
        let appearance = ChartAppearance {
            time_format: TimeFormat::Hour12,
            ..ChartAppearance::default()
        };
        let json = serde_json::to_string(&appearance).unwrap();
        assert!(json.contains(r#""time_format":"hour12""#), "{json}");
        let back: ChartAppearance = serde_json::from_str(&json).unwrap();
        assert_eq!(back.time_format, TimeFormat::Hour12);
    }
}
