//! The bars of the chart a script is debugged on, and how one of them is named in words.

use degenview_market_core::calendar::civil_from_days;
use degenview_pine::debug::BarBreak;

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
}
