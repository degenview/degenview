//! Buckets cut on a time zone's own clock ([`Grid::Zoned`](super::Grid)): days, weeks and months
//! of that zone, and intraday buckets counted from its midnight.
//!
//! This crate knows no time zone database. Whoever has one hands a [`ZoneRules`] in: the zone's
//! offsets as plain data.

use super::{bucket_start_ms, next_bucket_start_ms};
use crate::Timeframe;

const DAY_MS: i64 = 86_400_000;

/// A time zone's offsets from UTC over time. Immutable, and held for the life of the program so
/// that a [`Grid`](super::Grid) stays a plain value.
#[derive(Debug, Eq, Hash, PartialEq)]
pub struct ZoneRules {
    /// The zone's IANA name, `Europe/Berlin`.
    pub name: &'static str,
    /// Milliseconds ahead of UTC before the first of `changes`.
    pub first_offset_ms: i64,
    /// Where the offset changes, ascending: the UTC instant, and the offset from it on.
    pub changes: &'static [(i64, i64)],
}

impl ZoneRules {
    /// How far ahead of UTC the zone is at the instant `utc_ms`.
    pub fn offset_ms(&self, utc_ms: i64) -> i64 {
        match self.changes.partition_point(|(at, _)| *at <= utc_ms) {
            0 => self.first_offset_ms,
            held => self.changes[held - 1].1,
        }
    }

    /// The zone's wall clock at the instant `utc_ms`, as milliseconds since the epoch of that
    /// clock.
    pub fn local_ms(&self, utc_ms: i64) -> i64 {
        utc_ms + self.offset_ms(utc_ms)
    }

    /// The instant the zone's clock reads `local_ms`: the first of the two where a clock is set
    /// back over it, and the instant it jumps past it where a clock is set forward over it.
    pub fn utc_ms(&self, local_ms: i64) -> i64 {
        let earlier = local_ms - self.offset_ms(local_ms - DAY_MS);
        let later = local_ms - self.offset_ms(local_ms + DAY_MS);
        let reads = |utc: i64| self.local_ms(utc) == local_ms;
        match (reads(earlier), reads(later)) {
            (true, true) => earlier.min(later),
            (true, false) => earlier,
            (false, true) => later,
            (false, false) => earlier.max(later),
        }
    }

    /// The open of the bucket of `timeframe` that holds `t_ms`, and the open of the one after it.
    ///
    /// Intraday buckets count real time from the zone's midnight, so a day that a clock change
    /// makes shorter or longer has fewer or more of them. Longer ones are the calendar's days,
    /// weeks and months, each opening at the zone's midnight.
    pub(super) fn bucket(&self, timeframe: Timeframe, t_ms: i64) -> (i64, i64) {
        let local = self.local_ms(t_ms);
        if timeframe.is_intraday() {
            let today = local.div_euclid(DAY_MS) * DAY_MS;
            let midnight = self.utc_ms(today);
            let length = timeframe.nominal_ms();
            let start = midnight + (t_ms - midnight).div_euclid(length) * length;
            let next = (start + length).min(self.utc_ms(today + DAY_MS));
            return (start, next);
        }
        (
            self.utc_ms(bucket_start_ms(timeframe, local)),
            self.utc_ms(next_bucket_start_ms(timeframe, local)),
        )
    }
}

/// Vietnam: UTC+7 all year, permanent since the 1970s — no clock changes to list, which is all
/// the data Vietcap serves needs.
pub static VIETNAM_ZONE: ZoneRules = ZoneRules {
    name: "Asia/Ho_Chi_Minh",
    first_offset_ms: 7 * 60 * 60_000,
    changes: &[],
};

#[cfg(test)]
mod tests {
    use super::super::Grid;
    use super::*;
    use crate::calendar::days_from_civil;

    const HOUR_MS: i64 = 3_600_000;

    fn utc(year: i64, month: i64, day: i64, hour: i64) -> i64 {
        days_from_civil(year, month, day) * DAY_MS + hour * HOUR_MS
    }

    /// Berlin in 2026: one hour ahead, two from 29 March 01:00 UTC to 25 October 01:00 UTC.
    fn berlin() -> &'static ZoneRules {
        let changes = Box::leak(Box::new([
            (utc(2026, 3, 29, 1), 2 * HOUR_MS),
            (utc(2026, 10, 25, 1), HOUR_MS),
        ]));
        Box::leak(Box::new(ZoneRules {
            name: "Europe/Berlin",
            first_offset_ms: HOUR_MS,
            changes,
        }))
    }

    #[test]
    fn a_day_opens_at_the_zones_midnight() {
        let grid = Grid::Zoned(berlin());
        let morning = utc(2026, 1, 15, 8);
        assert_eq!(
            grid.bucket_start_ms(Timeframe::DAY_1, morning),
            utc(2026, 1, 14, 23)
        );
        assert_eq!(
            grid.next_bucket_start_ms(Timeframe::DAY_1, morning),
            utc(2026, 1, 15, 23)
        );
        // 23:30 UTC is already the next day there.
        let late = utc(2026, 1, 15, 23) + HOUR_MS / 2;
        assert_eq!(
            grid.bucket_start_ms(Timeframe::DAY_1, late),
            utc(2026, 1, 15, 23)
        );
        assert_eq!(grid.dated_ms(utc(2026, 1, 14, 23)), utc(2026, 1, 15, 0));
    }

    #[test]
    fn clock_changes_make_a_day_shorter_or_longer() {
        let grid = Grid::Zoned(berlin());
        for (day, hours) in [(utc(2026, 3, 29, 12), 23), (utc(2026, 10, 25, 12), 25)] {
            let open = grid.bucket_start_ms(Timeframe::DAY_1, day);
            let next = grid.next_bucket_start_ms(Timeframe::DAY_1, day);
            assert_eq!((next - open) / HOUR_MS, hours);
            // The hour buckets of the day are consecutive and fill it exactly.
            let mut start = open;
            let mut count = 0;
            while start < next {
                assert_eq!(grid.bucket_start_ms(Timeframe::HOUR_1, start), start);
                start = grid.next_bucket_start_ms(Timeframe::HOUR_1, start);
                count += 1;
            }
            assert_eq!((start, count), (next, hours));
        }
    }

    #[test]
    fn months_start_at_the_zones_midnight_either_side_of_a_change() {
        let grid = Grid::Zoned(berlin());
        let april = utc(2026, 4, 10, 0);
        assert_eq!(
            grid.bucket_start_ms(Timeframe::MONTH_1, april),
            utc(2026, 3, 31, 22)
        );
        assert_eq!(
            grid.session_end_ms(Timeframe::MONTH_1, utc(2026, 3, 31, 22)),
            utc(2026, 4, 30, 22)
        );
    }
}
