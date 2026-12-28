//! Buckets cut on a time zone's own clock ([`Grid::Zoned`](super::Grid)): days, weeks and months
//! of that zone, and intraday buckets counted from its midnight.
//!
//! This crate knows no time zone database. Whoever has one hands a [`ZoneRules`] in: the zone's
//! offsets as plain data.

use super::{bucket_start_ms, gcd, next_bucket_start_ms};
use crate::{TimeUnit, Timeframe};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// A time zone's offsets from UTC over time. Immutable, and held for the life of the program so
/// that a [`Grid`](super::Grid) stays a plain value.
#[derive(Debug, Eq, Hash, PartialEq)]
pub struct ZoneRules {
    /// The zone's IANA name, `Europe/Berlin`, or for a broker's server clock, which the database
    /// has no zone for, a name of its own (`MetaTrader/eu`).
    pub name: &'static str,
    /// Milliseconds ahead of UTC before the first of `changes`.
    pub first_offset_ms: i64,
    /// Where the offset changes, ascending: the UTC instant, and the offset from it on.
    pub changes: &'static [(i64, i64)],
    /// Whether the zone's weeks open on Sunday rather than Monday: a market whose weekend is
    /// Friday and Saturday trades its week from Sunday to Thursday.
    pub week_starts_sunday: bool,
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

    /// The longest length, an hour at most, that every offset of the zone since 1970 is a whole
    /// number of. A zone's rules begin with the sun's time in its city, to the second, which no
    /// intraday candle is as old as.
    pub(crate) fn step_ms(&self) -> i64 {
        self.changes
            .iter()
            .filter(|(at, _)| *at > 0)
            .map(|(_, offset)| *offset)
            .chain([self.offset_ms(0)])
            .fold(HOUR_MS, |step, offset| gcd(step, offset.abs()))
    }

    /// The open of the bucket of `timeframe` that holds `t_ms`, and the open of the one after it.
    ///
    /// Intraday buckets count real time from the zone's midnight, so a day that a clock change
    /// makes shorter or longer has fewer or more of them. Longer ones are the calendar's days,
    /// weeks and months, each opening at the zone's midnight.
    pub(super) fn bucket(&self, timeframe: Timeframe, t_ms: i64) -> (i64, i64) {
        let local = self.local_ms(t_ms);
        if self.week_starts_sunday && timeframe.unit() == TimeUnit::Week {
            // Calendar weeks count from Monday: moving every day one later makes Sunday the first.
            return (
                self.utc_ms(bucket_start_ms(timeframe, local + DAY_MS) - DAY_MS),
                self.utc_ms(next_bucket_start_ms(timeframe, local + DAY_MS) - DAY_MS),
            );
        }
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
    week_starts_sunday: false,
};

/// Riyadh: UTC+3 all year. Saudi Arabia has kept it since 1 January 1962 and has no summer time.
/// Its weeks open on Sunday: the Saudi Exchange trades Sunday to Thursday, and TradingView's weekly
/// bars of `TADAWUL:2222` begin on Sunday (measured 2026-12-15: the week of the 13th holds Sunday
/// to Tuesday).
pub static RIYADH_ZONE: ZoneRules = ZoneRules {
    name: "Asia/Riyadh",
    first_offset_ms: 3 * 3_600_000,
    changes: &[],
    week_starts_sunday: true,
};

/// Bogotá: UTC-5 all year. Colombia has kept UTC-5 without summer time since 1993, and the Bolsa
/// de Valores de Colombia trades shares on this clock. Its weeks open Monday.
pub static BOGOTA_ZONE: ZoneRules = ZoneRules {
    name: "America/Bogota",
    first_offset_ms: -5 * 3_600_000,
    changes: &[],
    week_starts_sunday: false,
};

/// Istanbul: UTC+3 all year since 27 March 2016, when Turkey's summer time became permanent
/// (confirmed by decree on 7 September). Before it the clocks changed twice a year on Europe's
/// rule, with Turkey's own exceptions (2011 and 2014 a day or two late, the autumn of 2015 put off
/// from 25 October to 8 November). The changes are the tz database's, back to 2000; earlier
/// ones keep UTC+2, which moves no day's date.
pub static ISTANBUL_ZONE: ZoneRules = ZoneRules {
    name: "Europe/Istanbul",
    first_offset_ms: 2 * 3_600_000,
    changes: &[
        (954_025_200_000, 3 * 3_600_000),   // 2000-03-25 23:00 UTC
        (972_774_000_000, 2 * 3_600_000),   // 2000-10-28 23:00 UTC
        (985_474_800_000, 3 * 3_600_000),   // 2001-03-24 23:00 UTC
        (1_004_223_600_000, 2 * 3_600_000), // 2001-10-27 23:00 UTC
        (1_017_529_200_000, 3 * 3_600_000), // 2002-03-30 23:00 UTC
        (1_035_673_200_000, 2 * 3_600_000), // 2002-10-26 23:00 UTC
        (1_048_978_800_000, 3 * 3_600_000), // 2003-03-29 23:00 UTC
        (1_067_122_800_000, 2 * 3_600_000), // 2003-10-25 23:00 UTC
        (1_080_428_400_000, 3 * 3_600_000), // 2004-03-27 23:00 UTC
        (1_099_177_200_000, 2 * 3_600_000), // 2004-10-30 23:00 UTC
        (1_111_878_000_000, 3 * 3_600_000), // 2005-03-26 23:00 UTC
        (1_130_626_800_000, 2 * 3_600_000), // 2005-10-29 23:00 UTC
        (1_143_327_600_000, 3 * 3_600_000), // 2006-03-25 23:00 UTC
        (1_162_076_400_000, 2 * 3_600_000), // 2006-10-28 23:00 UTC
        (1_174_784_400_000, 3 * 3_600_000), // 2007-03-25 01:00 UTC
        (1_193_533_200_000, 2 * 3_600_000), // 2007-10-28 01:00 UTC
        (1_206_838_800_000, 3 * 3_600_000), // 2008-03-30 01:00 UTC
        (1_224_982_800_000, 2 * 3_600_000), // 2008-10-26 01:00 UTC
        (1_238_288_400_000, 3 * 3_600_000), // 2009-03-29 01:00 UTC
        (1_256_432_400_000, 2 * 3_600_000), // 2009-10-25 01:00 UTC
        (1_269_738_000_000, 3 * 3_600_000), // 2010-03-28 01:00 UTC
        (1_288_486_800_000, 2 * 3_600_000), // 2010-10-31 01:00 UTC
        (1_301_274_000_000, 3 * 3_600_000), // 2011-03-28 01:00 UTC
        (1_319_936_400_000, 2 * 3_600_000), // 2011-10-30 01:00 UTC
        (1_332_637_200_000, 3 * 3_600_000), // 2012-03-25 01:00 UTC
        (1_351_386_000_000, 2 * 3_600_000), // 2012-10-28 01:00 UTC
        (1_364_691_600_000, 3 * 3_600_000), // 2013-03-31 01:00 UTC
        (1_382_835_600_000, 2 * 3_600_000), // 2013-10-27 01:00 UTC
        (1_396_227_600_000, 3 * 3_600_000), // 2014-03-31 01:00 UTC
        (1_414_285_200_000, 2 * 3_600_000), // 2014-10-26 01:00 UTC
        (1_427_590_800_000, 3 * 3_600_000), // 2015-03-29 01:00 UTC
        (1_446_944_400_000, 2 * 3_600_000), // 2015-11-08 01:00 UTC: the autumn change was put off
        (1_459_040_400_000, 3 * 3_600_000), // 2016-03-27 01:00 UTC: summer time for good
    ],
    week_starts_sunday: false,
};

/// Moscow: UTC+3 since 26 October 2014. From 27 March 2011 to then it kept UTC+4 all year, and the
/// years before it (back to 2007, where the Moscow Exchange's candles begin) changed clocks on the
/// last Sundays of March and October, as Europe's do now.
pub static MOSCOW_ZONE: ZoneRules = ZoneRules {
    name: "Europe/Moscow",
    first_offset_ms: 3 * 3_600_000,
    changes: &[
        (1_174_777_200_000, 4 * 3_600_000), // 2007-03-25 02:00 MSK
        (1_193_526_000_000, 3 * 3_600_000), // 2007-10-28 03:00 MSD
        (1_206_831_600_000, 4 * 3_600_000), // 2008-03-30
        (1_224_975_600_000, 3 * 3_600_000), // 2008-10-26
        (1_238_281_200_000, 4 * 3_600_000), // 2009-03-29
        (1_256_425_200_000, 3 * 3_600_000), // 2009-10-25
        (1_269_730_800_000, 4 * 3_600_000), // 2010-03-28
        (1_288_479_600_000, 3 * 3_600_000), // 2010-10-31
        (1_301_180_400_000, 4 * 3_600_000), // 2011-03-27: summer time for good
        (1_414_274_400_000, 3 * 3_600_000), // 2014-10-26: winter time for good
    ],
    week_starts_sunday: false,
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
            week_starts_sunday: false,
        }))
    }

    #[test]
    fn moscow_follows_its_clock_changes() {
        let at = |year, month, day, hour| utc(year, month, day, hour);
        assert_eq!(MOSCOW_ZONE.offset_ms(at(2006, 7, 1, 0)), 3 * HOUR_MS);
        // The 2007 to 2010 changes land on the last Sundays of March and October.
        for (year, march, october) in [
            (2007, 25, 28),
            (2008, 30, 26),
            (2009, 29, 25),
            (2010, 28, 31),
        ] {
            assert_eq!(
                MOSCOW_ZONE.offset_ms(at(year, 3, march - 1, 12)),
                3 * HOUR_MS
            );
            assert_eq!(MOSCOW_ZONE.offset_ms(at(year, 3, march, 12)), 4 * HOUR_MS);
            assert_eq!(
                MOSCOW_ZONE.offset_ms(at(year, 10, october - 1, 12)),
                4 * HOUR_MS
            );
            assert_eq!(
                MOSCOW_ZONE.offset_ms(at(year, 10, october, 12)),
                3 * HOUR_MS
            );
        }
        // Permanent summer time, then permanent winter time.
        assert_eq!(MOSCOW_ZONE.offset_ms(at(2011, 12, 15, 0)), 4 * HOUR_MS);
        assert_eq!(MOSCOW_ZONE.offset_ms(at(2014, 10, 25, 21)), 4 * HOUR_MS);
        assert_eq!(MOSCOW_ZONE.offset_ms(at(2014, 10, 25, 22)), 3 * HOUR_MS);
        assert_eq!(MOSCOW_ZONE.offset_ms(at(2026, 12, 15, 0)), 3 * HOUR_MS);
        // The instants are the changes' own: 02:00 and 03:00 on the clock the zone leaves.
        assert_eq!(MOSCOW_ZONE.changes[0].0, at(2007, 3, 24, 23));
        assert_eq!(MOSCOW_ZONE.changes[9].0, at(2014, 10, 25, 22));
    }

    #[test]
    fn istanbul_follows_europes_clock_to_2016_and_keeps_summer_time_after() {
        let at = |year, month, day, hour| utc(year, month, day, hour);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(1999, 12, 1, 0)), 2 * HOUR_MS);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2008, 7, 1, 0)), 3 * HOUR_MS);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2008, 12, 1, 0)), 2 * HOUR_MS);
        // The autumn of 2015 was put off to 8 November.
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2015, 10, 30, 12)), 3 * HOUR_MS);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2015, 11, 8, 2)), 2 * HOUR_MS);
        // Summer time for good from 27 March 2016.
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2016, 3, 27, 0)), 2 * HOUR_MS);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2016, 3, 27, 1)), 3 * HOUR_MS);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2016, 12, 15, 0)), 3 * HOUR_MS);
        assert_eq!(ISTANBUL_ZONE.offset_ms(at(2026, 12, 15, 0)), 3 * HOUR_MS);
        assert!(
            ISTANBUL_ZONE
                .changes
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0)
        );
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

    #[test]
    fn riyadh_weeks_open_on_sunday_and_hold_the_saudi_trading_week() {
        let riyadh_midnight = |year, month, day| utc(year, month, day, 0) - 3 * HOUR_MS;
        let week = Timeframe::WEEK_1;
        // Wednesday 16 December 2026: its week opens on Sunday the 13th and the next on the 20th.
        let (start, next) = RIYADH_ZONE.bucket(week, utc(2026, 12, 16, 9));
        assert_eq!(start, riyadh_midnight(2026, 12, 13));
        assert_eq!(next, riyadh_midnight(2026, 12, 20));
        // Sunday itself, and the Saturday before it (the weekend, which closes the week before).
        assert_eq!(RIYADH_ZONE.bucket(week, utc(2026, 12, 13, 7)).0, start);
        assert_eq!(
            RIYADH_ZONE.bucket(week, utc(2026, 12, 12, 9)).0,
            riyadh_midnight(2026, 12, 6)
        );
        // Days, months and hours are the zone's, as for any other.
        assert_eq!(
            RIYADH_ZONE.bucket(Timeframe::DAY_1, utc(2026, 12, 16, 9)).0,
            riyadh_midnight(2026, 12, 16)
        );
        assert_eq!(
            RIYADH_ZONE
                .bucket(Timeframe::MONTH_1, utc(2026, 12, 16, 9))
                .0,
            riyadh_midnight(2026, 12, 1)
        );
        // Vietnam keeps Monday.
        assert_eq!(
            VIETNAM_ZONE.bucket(week, utc(2026, 12, 16, 9)).0,
            utc(2026, 12, 14, 0) - 7 * HOUR_MS
        );
    }

    #[test]
    fn a_saudi_week_folds_from_sunday_to_thursday() {
        use crate::Kline;
        // Daily bars as Tadawul trades them: Sunday 6 to Thursday 10 December and Sunday 13 to
        // Tuesday 15 (measured on `2222.SR`, 2026-12-15).
        let day = |date: i64, close: f64| Kline {
            open_time: utc(2026, 12, date, 0) - 3 * HOUR_MS,
            close_time: utc(2026, 12, date + 1, 0) - 3 * HOUR_MS - 1,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        };
        let days: Vec<Kline> = [
            (6, 1.0),
            (7, 2.0),
            (8, 3.0),
            (9, 4.0),
            (10, 5.0),
            (13, 6.0),
            (14, 7.0),
            (15, 8.0),
        ]
        .iter()
        .map(|(date, close)| day(*date, *close))
        .collect();
        let weeks = Grid::Zoned(&RIYADH_ZONE).fold(&days, Timeframe::WEEK_1, false);
        assert_eq!(weeks.len(), 2);
        assert_eq!(
            (weeks[0].open, weeks[0].close, weeks[0].volume),
            (1.0, 5.0, 5.0)
        );
        assert_eq!(
            (weeks[1].open, weeks[1].close, weeks[1].volume),
            (6.0, 8.0, 3.0)
        );
        assert_eq!(weeks[1].open_time, utc(2026, 12, 13, 0) - 3 * HOUR_MS);
    }
}
