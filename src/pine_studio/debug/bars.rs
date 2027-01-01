//! The bars of the chart a script is debugged on, and how one of them is named in words.

use std::ops::Range;

use crate::ui::pine::bar_time;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::Calendar;
use degenview_pine::debug::BarBreak;

const DAY_MS: i64 = 86_400_000;

/// Which bars of the preview chart these are: their number, and the first and last open time.
pub type BarKey = (usize, i64, i64);

/// The bars of the preview chart, as the stops its pickers offer: cut into UTC days, each named for
/// the date picker.
#[derive(Default)]
pub struct ChartBars {
    /// Open times, oldest first.
    times: Vec<i64>,
    /// The bars of each day.
    days: Vec<Range<usize>>,
    day_labels: Vec<String>,
    /// The calendar the bars follow.
    calendar: Option<Calendar>,
    key: Option<BarKey>,
}

impl ChartBars {
    pub fn new(times: Vec<i64>, calendar: Option<Calendar>, key: Option<BarKey>) -> Self {
        let mut days: Vec<Range<usize>> = Vec::new();
        let mut day_labels = Vec::new();
        for (index, time) in times.iter().enumerate() {
            let day = time.div_euclid(DAY_MS);
            match days.last_mut() {
                Some(last) if times[last.start].div_euclid(DAY_MS) == day => last.end = index + 1,
                _ => {
                    days.push(index..index + 1);
                    day_labels.push(
                        bar_time::iso_date(calendar, *time)
                            .unwrap_or_else(|| bar_time_text(*time)[..10].to_owned()),
                    );
                }
            }
        }
        Self {
            times,
            days,
            day_labels,
            calendar,
            key,
        }
    }

    /// Whether they were made from the bars `key` names, on `calendar`.
    pub fn are(&self, key: Option<BarKey>, calendar: Option<Calendar>) -> bool {
        self.key == key && self.calendar == calendar
    }

    pub fn count(&self) -> usize {
        self.times.len()
    }

    pub fn calendar(&self) -> Option<Calendar> {
        self.calendar
    }

    pub fn open_time(&self, bar: usize) -> i64 {
        self.times[bar]
    }

    /// The days' names, for the date picker.
    pub fn day_labels(&self) -> &[String] {
        &self.day_labels
    }

    /// Whether some day has more than one bar.
    pub fn are_intraday(&self) -> bool {
        self.days.iter().any(|day| day.len() > 1)
    }

    /// The bars of the day `day` of the list of dates.
    pub fn of_day(&self, day: usize) -> Range<usize> {
        self.days[day].clone()
    }

    /// The day `bar` is in.
    pub fn day_of(&self, bar: usize) -> Option<usize> {
        self.days.iter().position(|day| day.contains(&bar))
    }

    /// The bar of the day `day` at the time of day `like` opens at, else that day's first.
    pub fn on_day(&self, day: usize, like: Option<usize>) -> usize {
        let time_of_day = |bar: usize| self.times[bar].rem_euclid(DAY_MS);
        let mut bars = self.of_day(day);
        let first = bars.start;
        like.and_then(|like| bars.find(|bar| time_of_day(*bar) == time_of_day(like)))
            .unwrap_or(first)
    }

    /// The bar a stop at `target` lands on: the one with its index, or the first that opens at its
    /// time or later. `None` when the chart has none.
    pub fn find(&self, target: BarBreak) -> Option<usize> {
        match target {
            BarBreak::Index(index) => usize::try_from(index).ok(),
            BarBreak::Time(time) => Some(self.times.partition_point(|open| *open < time)),
        }
        .filter(|bar| *bar < self.times.len())
    }
}

/// A bar index (`500`), or a UTC time (`2026-10-24 12:00`, `2026-10-24T12:00`, `2026-10-24`).
pub fn parse_bar_break(text: &str) -> Option<BarBreak> {
    let text = text.trim();
    if let Ok(index) = text.parse::<i64>() {
        return (index >= 0).then_some(BarBreak::Index(index));
    }
    let (date, time) = match text.split_once([' ', 'T']) {
        Some((date, time)) => (date, time.trim_end_matches('Z')),
        None => (text, "00:00"),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut clock = time.split(':');
    let hour: i64 = clock.next()?.parse().ok()?;
    let minute: i64 = clock.next().map_or(Some(0), |m| m.parse().ok())?;
    let second: i64 = clock.next().map_or(Some(0), |s| s.parse().ok())?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
        return None;
    }
    // Days since 1970-01-01 (Howard Hinnant's civil-from-days, inverted).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(BarBreak::Time(
        (days * 86_400 + hour * 3_600 + minute * 60 + second) * 1_000,
    ))
}

/// `2026-10-24 12:00` (UTC).
pub fn format_time(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// A bar's open time as a person types it: `2026-10-24 12:00`, with seconds only when it has them.
pub fn bar_time_text(ms: i64) -> String {
    let base = format_time(ms);
    match ms.div_euclid(1000).rem_euclid(60) {
        0 => base,
        seconds => format!("{base}:{seconds:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;

    #[test]
    fn a_bar_break_is_an_index_or_a_utc_time() {
        assert_eq!(parse_bar_break("500"), Some(BarBreak::Index(500)));
        assert_eq!(parse_bar_break(" 0 "), Some(BarBreak::Index(0)));
        assert_eq!(parse_bar_break("-3"), None);
        assert_eq!(
            parse_bar_break("1970-01-02 00:00"),
            Some(BarBreak::Time(86_400_000))
        );
        assert_eq!(
            parse_bar_break("2026-10-24 12:00"),
            Some(BarBreak::Time(1_792_843_200_000))
        );
        assert_eq!(
            parse_bar_break("2026-10-24T12:00:30Z"),
            Some(BarBreak::Time(1_792_843_230_000))
        );
        assert_eq!(
            parse_bar_break("2000-03-01"),
            Some(BarBreak::Time(951_868_800_000))
        );
        assert_eq!(parse_bar_break("2026-13-01"), None);
        assert_eq!(parse_bar_break("2026-10-24 25:00"), None);
        assert_eq!(parse_bar_break("soon"), None);
        assert_eq!(parse_bar_break(""), None);
    }

    #[test]
    fn times_are_written_in_utc() {
        assert_eq!(format_time(0), "1970-01-01 00:00");
        assert_eq!(format_time(1_792_843_200_000), "2026-10-24 12:00");
        assert_eq!(
            format_time(951_868_800_000 + 3_600_000 * 5 + 60_000 * 7),
            "2000-03-01 05:07"
        );
        assert_eq!(format_time(-1000), "1969-12-31 23:59");
    }

    #[test]
    fn a_picked_bar_round_trips_through_the_text_the_break_parses() {
        for ms in [
            0,
            1_792_843_200_000,
            1_792_843_230_000,
            951_868_800_000 + 60_000 * 7,
        ] {
            let text = bar_time_text(ms);
            assert_eq!(parse_bar_break(&text), Some(BarBreak::Time(ms)), "{text}");
        }
    }

    #[test]
    fn the_list_of_dates_names_a_stocks_bars_by_their_trading_dates() {
        use degenview_market_core::calendar::parse_iso8601;
        use degenview_market_core::market::bucket::Grid;
        let labels = |grid, timeframe, times: &[&str]| {
            let times = times
                .iter()
                .map(|time| parse_iso8601(time).unwrap())
                .collect();
            ChartBars::new(times, Some(Calendar { grid, timeframe }), None).day_labels
        };
        let days = ["2026-12-22T05:00:00Z", "2026-12-23T05:00:00Z"];
        assert_eq!(
            labels(Grid::UsEquities, Timeframe::DAY_1, &days),
            ["2026-12-22", "2026-12-23"]
        );
        // The week of Labor Day opens on Tuesday; a crypto week has its Monday.
        let weeks = ["2026-08-31T04:00:00Z", "2026-09-07T04:00:00Z"];
        assert_eq!(
            labels(Grid::UsEquities, Timeframe::WEEK_1, &weeks),
            ["2026-08-31", "2026-09-08"]
        );
        assert_eq!(
            labels(Grid::Utc, Timeframe::WEEK_1, &weeks),
            ["2026-08-31", "2026-09-07"]
        );
    }
}
