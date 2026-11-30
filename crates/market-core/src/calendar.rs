//! The proleptic Gregorian calendar and the ISO-8601 and `YYYY-MM-DD HH:MM` spellings of an instant,
//! as epoch milliseconds. Pure arithmetic, so the market types (`market::bucket`) and the
//! venues that read or write a date (`degenview-market`) share one copy with the app's formatting
//! (`format`). It imports nothing.

/// Reads a UTC date and time the way `format::timestamp` writes it: `YYYY-MM-DD`, `YYYY-MM-DD HH:MM` or
/// `YYYY-MM-DD HH:MM:SS` (a `T` may stand for the space and a trailing `Z` is ignored). Returns
/// epoch milliseconds, or `None` for anything that is not a real calendar moment.
pub fn parse_timestamp(text: &str) -> Option<i64> {
    let text = text.trim().trim_end_matches(['Z', 'z']).trim();
    let (date, time) = match text.split_once([' ', 'T']) {
        Some((date, time)) => (date, time.trim()),
        None => (text, ""),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    if !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    let (mut hours, mut minutes, mut seconds) = (0i64, 0i64, 0i64);
    if !time.is_empty() {
        let mut clock = time.split(':');
        hours = clock.next()?.parse().ok()?;
        minutes = clock.next().map_or(Some(0), |part| part.parse().ok())?;
        seconds = clock.next().map_or(Some(0), |part| part.parse().ok())?;
        if clock.next().is_some() {
            return None;
        }
    }
    if !(0..24).contains(&hours) || !(0..60).contains(&minutes) || !(0..60).contains(&seconds) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(((days * 24 + hours) * 60 + minutes) * 60_000 + seconds * 1_000)
}

/// ISO-8601 UTC instant, the form Coinbase's `start`/`end` candle query expects.
pub fn iso8601(epoch_ms: i64) -> String {
    let seconds = epoch_ms.div_euclid(1_000);
    let days = seconds.div_euclid(86_400);
    let remainder = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z",
        remainder / 3_600,
        remainder % 3_600 / 60,
        remainder % 60
    )
}

/// The proleptic Gregorian `(year, month, day)` of a day count since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
pub fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let days = days_since_epoch + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

/// An RFC 3339 instant (`2024-01-15T15:00:00Z`, `2024-01-15T10:00:00.250-05:00`, the offset with
/// or without its colon) in epoch milliseconds, finer fractions cut off. `None` for a time that
/// names no zone, or is not a real calendar moment: an instant is never guessed.
pub fn parse_iso8601(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, rest) = text.split_once(['T', 't'])?;
    let mut parts = date.split('-');
    let (year, month, day) = (
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
    );
    if parts.next().is_some() || date.len() != 10 {
        return None;
    }
    let (clock, offset_secs) = split_offset(rest)?;
    let (clock, fraction) = match clock.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (clock, None),
    };
    let mut hms = clock.split(':');
    let (hour, minute, second) = (
        hms.next()?.parse::<i64>().ok()?,
        hms.next()?.parse::<i64>().ok()?,
        hms.next()?.parse::<i64>().ok()?,
    );
    if hms.next().is_some() || clock.len() != 8 {
        return None;
    }
    let millis = match fraction {
        None => 0,
        Some(digits) if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) => {
            let padded = format!("{digits:0<3}");
            padded[..3].parse::<i64>().ok()?
        }
        Some(_) => return None,
    };
    if !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second
        - offset_secs;
    Some(seconds * 1_000 + millis)
}

/// Splits the clock from its `Z` / `±hh:mm` / `±hhmm` suffix; the offset is in seconds.
fn split_offset(rest: &str) -> Option<(&str, i64)> {
    if let Some(clock) = rest.strip_suffix(['Z', 'z']) {
        return Some((clock, 0));
    }
    let index = rest.rfind(['+', '-'])?;
    let (clock, suffix) = rest.split_at(index);
    let sign = if suffix.starts_with('-') { -1 } else { 1 };
    let digits: String = suffix[1..].chars().filter(|c| *c != ':').collect();
    if digits.len() != 4 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = digits[2..].parse().ok()?;
    Some((clock, sign * (hours * 3_600 + minutes * 60)))
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Inverse of [`civil_from_days`]: the days since 1970-01-01 of a proleptic Gregorian date.
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_prime = (month + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_accept_the_usual_spellings_and_refuse_impossible_dates() {
        let day = parse_timestamp("2024-02-29").unwrap();
        assert_eq!(parse_timestamp("2024-02-29 00:00"), Some(day));
        assert_eq!(parse_timestamp("2024-02-29T00:00:00Z"), Some(day));
        assert_eq!(
            parse_timestamp("  2024-02-29 12:30  "),
            Some(day + 45_000_000)
        );
        assert_eq!(parse_timestamp("1970-01-01 00:00:01"), Some(1_000));
        for bad in [
            "",
            "2023-02-29",
            "2024-13-01",
            "2024-00-10",
            "2024-04-31",
            "2024-01-01 24:00",
            "2024-01-01 12:60",
            "2024-01-01 12:00:60",
            "yesterday",
            "2024-01",
            "2024-01-01-02",
            "2024-01-01 12:00:00:00",
            "0000-01-01",
            "99999-01-01",
            "2024-1-1 x",
        ] {
            assert_eq!(parse_timestamp(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn iso_timestamps_read_back_in_epoch_ms() {
        assert_eq!(parse_iso8601("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso8601("2024-01-15T15:00:00Z"),
            Some(1_705_330_800_000)
        );
        assert_eq!(
            parse_iso8601("2024-01-15T15:00:00.5Z"),
            Some(1_705_330_800_500)
        );
        assert_eq!(
            parse_iso8601("2024-01-15T15:00:00.123456Z"),
            Some(1_705_330_800_123)
        );
        // Kraken's websocket writes nine fractional digits.
        assert_eq!(
            parse_iso8601("2026-11-17T10:04:00.000000000Z"),
            Some(1_794_909_840_000)
        );
        assert_eq!(
            parse_iso8601("2024-02-29T00:00:00Z"),
            Some(1_709_164_800_000),
            "leap day"
        );
        for bad in [
            "",
            "yesterday",
            "2024-03-05",
            "2024-13-05T00:00:00Z",
            "2024-02-30T00:00:00Z",
            "2024-03-05T25:00:00Z",
            "2024-03-05T14:30Z",
            "2024-03-05T14:30:00",
            "2024-03-05T14:30:00+02",
        ] {
            assert_eq!(parse_iso8601(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_offset_names_the_same_instant_as_its_utc_spelling() {
        for (spelled, utc) in [
            ("2026-11-27T00:00:00-05:00", "2026-11-27T05:00:00Z"),
            ("2024-03-05T16:30:00+02:00", "2024-03-05T14:30:00Z"),
            ("2024-03-05T09:00:00-0530", "2024-03-05T14:30:00Z"),
            ("2026-11-30T19:59:00.250-05:00", "2026-12-01T00:59:00.250Z"),
        ] {
            let instant = parse_iso8601(utc);
            assert!(instant.is_some(), "{utc}");
            assert_eq!(parse_iso8601(spelled), instant, "{spelled}");
        }
    }
}
