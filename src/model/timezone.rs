//! The app's time zone: chart axes, tags and tables, replay, order history and alerts. The
//! Portfolio page keeps the system zone, whose midnights its stored days are cut at.
//!
//! Kept in `model` so every layer (`model`, `ui`, `host`, `app`) can read the active choice
//! without importing `service`. The system offset provider is registered once at startup from
//! `lib.rs`, matching the pattern used by `model::pine::bundled`.

use degenview_market_core::market::bucket::Calendar;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The time zone dates and times are shown in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartTimezone {
    #[default]
    System,
    Utc,
    LosAngeles,
    Chicago,
    NewYork,
    SaoPaulo,
    London,
    Frankfurt,
    Athens,
    Moscow,
    Dubai,
    Mumbai,
    Bangkok,
    Singapore,
    Tokyo,
    Sydney,
}

impl ChartTimezone {
    /// Every selectable time zone in display order.
    pub const ALL: [Self; 16] = [
        Self::System,
        Self::Utc,
        Self::LosAngeles,
        Self::Chicago,
        Self::NewYork,
        Self::SaoPaulo,
        Self::London,
        Self::Frankfurt,
        Self::Athens,
        Self::Moscow,
        Self::Dubai,
        Self::Mumbai,
        Self::Bangkok,
        Self::Singapore,
        Self::Tokyo,
        Self::Sydney,
    ];

    /// Human-readable label shown in Settings.
    pub fn label(self) -> &'static str {
        match self {
            Self::System => crate::i18n::tr!("Same as system"),
            Self::Utc => crate::i18n::tr!("(UTC+0) UTC"),
            Self::LosAngeles => crate::i18n::tr!("(UTC-8) Los Angeles"),
            Self::Chicago => crate::i18n::tr!("(UTC-6) Chicago"),
            Self::NewYork => crate::i18n::tr!("(UTC-5) New York"),
            Self::SaoPaulo => crate::i18n::tr!("(UTC-3) São Paulo"),
            Self::London => crate::i18n::tr!("(UTC+0) London"),
            Self::Frankfurt => crate::i18n::tr!("(UTC+1) Frankfurt"),
            Self::Athens => crate::i18n::tr!("(UTC+2) Athens"),
            Self::Moscow => crate::i18n::tr!("(UTC+3) Moscow"),
            Self::Dubai => crate::i18n::tr!("(UTC+4) Dubai"),
            Self::Mumbai => crate::i18n::tr!("(UTC+5:30) Mumbai"),
            Self::Bangkok => crate::i18n::tr!("(UTC+7) Bangkok"),
            Self::Singapore => crate::i18n::tr!("(UTC+8) Singapore"),
            Self::Tokyo => crate::i18n::tr!("(UTC+9) Tokyo"),
            Self::Sydney => crate::i18n::tr!("(UTC+10) Sydney"),
        }
    }

    /// The IANA time zone identifier for city choices, or `"UTC"` for UTC.
    pub const fn iana_name(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::Utc => Some("UTC"),
            Self::LosAngeles => Some("America/Los_Angeles"),
            Self::Chicago => Some("America/Chicago"),
            Self::NewYork => Some("America/New_York"),
            Self::SaoPaulo => Some("America/Sao_Paulo"),
            Self::London => Some("Europe/London"),
            Self::Frankfurt => Some("Europe/Berlin"),
            Self::Athens => Some("Europe/Athens"),
            Self::Moscow => Some("Europe/Moscow"),
            Self::Dubai => Some("Asia/Dubai"),
            Self::Mumbai => Some("Asia/Kolkata"),
            Self::Bangkok => Some("Asia/Bangkok"),
            Self::Singapore => Some("Asia/Singapore"),
            Self::Tokyo => Some("Asia/Tokyo"),
            Self::Sydney => Some("Australia/Sydney"),
        }
    }

    /// Resolves the zone using IANA rules from [`degenview_pine::time::timezone`].
    pub fn zone(self) -> Option<degenview_pine::time::timezone::Zone> {
        self.iana_name()
            .and_then(degenview_pine::time::timezone::resolve)
    }

    /// Seconds east of UTC at `epoch_ms`, or `None` when following the system time zone.
    pub fn offset_at(self, epoch_ms: i64) -> Option<i64> {
        self.zone().map(|z| z.offset_at(epoch_ms))
    }

    pub const fn index(self) -> u8 {
        match self {
            Self::System => 0,
            Self::Utc => 1,
            Self::LosAngeles => 2,
            Self::Chicago => 3,
            Self::NewYork => 4,
            Self::SaoPaulo => 5,
            Self::London => 6,
            Self::Frankfurt => 7,
            Self::Athens => 8,
            Self::Moscow => 9,
            Self::Dubai => 10,
            Self::Mumbai => 11,
            Self::Bangkok => 12,
            Self::Singapore => 13,
            Self::Tokyo => 14,
            Self::Sydney => 15,
        }
    }

    pub const fn from_index(index: u8) -> Self {
        let index = index as usize;
        if index < Self::ALL.len() {
            Self::ALL[index]
        } else {
            Self::System
        }
    }
}

/// Active chart time zone and its change revision packed into one atomic word:
/// bits 0-7 hold the `ChartTimezone` index, bits 16-63 hold the revision counter.
struct Active(AtomicU64);

const TZ_MASK: u64 = 0xff;
const REVISION_SHIFT: u32 = 16;

impl Active {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn timezone(&self) -> ChartTimezone {
        ChartTimezone::from_index((self.0.load(Ordering::Acquire) & TZ_MASK) as u8)
    }

    fn revision(&self) -> u64 {
        self.0.load(Ordering::Acquire) >> REVISION_SHIFT
    }

    fn set(&self, tz: ChartTimezone) {
        let state = u64::from(tz.index());
        // A repeat of what is already set is not a change, and repaints nothing.
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                let unchanged = old & TZ_MASK;
                (unchanged != state)
                    .then(|| state | ((old >> REVISION_SHIFT) + 1) << REVISION_SHIFT)
            });
    }
}

static ACTIVE: Active = Active::new();
static SYSTEM_OFFSET_PROVIDER: OnceLock<fn(i64) -> i64> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// A time zone one test thread asks for, so tests do not change what other threads see.
    static OVERRIDE: std::cell::Cell<Option<ChartTimezone>> = const { std::cell::Cell::new(None) };
}

/// Registers the function that resolves the system UTC offset at a given epoch millisecond.
/// Called once at startup from `lib.rs`.
pub fn set_system_offset_provider(provider: fn(i64) -> i64) {
    let _ = SYSTEM_OFFSET_PROVIDER.set(provider);
}

/// The chart time zone currently in use.
pub fn active_timezone() -> ChartTimezone {
    #[cfg(test)]
    if let Some(tz) = OVERRIDE.get() {
        return tz;
    }
    ACTIVE.timezone()
}

/// Switches the active chart time zone, bumping [`revision`] when it actually changed.
pub fn set_active_timezone(tz: ChartTimezone) {
    ACTIVE.set(tz);
}

/// Runs `body` with `tz` active on this thread only, restoring the previous choice afterwards.
#[cfg(test)]
pub fn with_timezone<R>(tz: ChartTimezone, body: impl FnOnce() -> R) -> R {
    struct Reset(Option<ChartTimezone>);
    impl Drop for Reset {
        fn drop(&mut self) {
            OVERRIDE.set(self.0);
        }
    }
    let _reset = Reset(OVERRIDE.get());
    OVERRIDE.set(Some(tz));
    body()
}

/// Changes whenever the active chart time zone changes, so open windows know to repaint.
pub fn revision() -> u64 {
    ACTIVE.revision()
}

/// Seconds east of UTC at `epoch_ms` for the active chart time zone, falling back to
/// `system_offset_fn(epoch_ms)` when `ChartTimezone::System` is selected.
pub fn active_offset_secs(epoch_ms: i64, system_offset_fn: impl FnOnce(i64) -> i64) -> i64 {
    active_timezone()
        .offset_at(epoch_ms)
        .unwrap_or_else(|| system_offset_fn(epoch_ms))
}

/// Seconds east of UTC at `epoch_ms` using the registered system offset provider when
/// `ChartTimezone::System` is active (or `0` if none has been registered, as in unit tests).
pub fn effective_offset_secs(epoch_ms: i64) -> i64 {
    active_offset_secs(epoch_ms, |ms| {
        SYSTEM_OFFSET_PROVIDER
            .get()
            .map_or(0, |provider| provider(ms))
    })
}

/// `YYYY-MM-DD HH:MM` in the chart's time zone.
pub fn chart_timestamp(epoch_ms: i64) -> String {
    crate::format::timestamp_with_offset(epoch_ms, effective_offset_secs(epoch_ms))
}

const DAY_MS: i64 = 86_400_000;

/// A moment as the wall clock of the chart's time zone, in epoch milliseconds read as if UTC.
pub fn moment_local_ms(epoch_ms: i64) -> i64 {
    epoch_ms.saturating_add(effective_offset_secs(epoch_ms).saturating_mul(1_000))
}

/// A bar's open as the wall clock it is read by: midnight of its date where the bar is told by one
/// ([`Calendar::trading_date`]), which no time zone moves, else the chart's time zone.
pub fn bar_local_ms(epoch_ms: i64, calendar: Calendar) -> i64 {
    calendar
        .trading_date(epoch_ms)
        .map_or_else(|| moment_local_ms(epoch_ms), |day| day * DAY_MS)
}

/// A bar's open as a list writes it: the date alone for a day and longer.
pub fn bar_timestamp(epoch_ms: i64, calendar: Calendar) -> String {
    let mut text = crate::format::timestamp(bar_local_ms(epoch_ms, calendar));
    if calendar.is_dated() {
        text.truncate("YYYY-MM-DD".len());
    }
    text
}

/// The instant a wall clock (`local_ms`, read as if UTC) names in the zone `offset` (seconds east
/// of an instant). A time a clock change repeats is the first of the two; one it skips moves on.
pub fn utc_from_local_ms(local_ms: i64, offset: impl Fn(i64) -> i64) -> i64 {
    let before = offset(local_ms - DAY_MS);
    let after = offset(local_ms + DAY_MS);
    let early = local_ms - before * 1_000;
    if offset(early) == before {
        return early;
    }
    let late = local_ms - after * 1_000;
    if offset(late) == after { late } else { early }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;
    use degenview_market_core::market::bucket::Grid;

    fn calendar(timeframe: Timeframe) -> Calendar {
        Calendar {
            grid: Grid::Utc,
            timeframe,
        }
    }

    #[test]
    fn every_city_names_a_zone() {
        for tz in ChartTimezone::ALL {
            assert_eq!(
                tz.zone().is_some(),
                tz != ChartTimezone::System,
                "{:?}",
                tz.iana_name()
            );
        }
    }

    #[test]
    fn all_timezones_round_trip_index_and_serde() {
        assert_eq!(ChartTimezone::ALL.len(), 16);
        for (expected_idx, tz) in ChartTimezone::ALL.iter().copied().enumerate() {
            assert_eq!(tz.index() as usize, expected_idx);
            assert_eq!(ChartTimezone::from_index(tz.index()), tz);
            let json = serde_json::to_string(&tz).expect("serialize");
            let decoded: ChartTimezone = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(decoded, tz);
        }
        assert_eq!(ChartTimezone::from_index(255), ChartTimezone::System);
    }

    #[test]
    fn active_bumps_revision_only_on_change() {
        let active = Active::new();
        assert_eq!(active.timezone(), ChartTimezone::System);
        assert_eq!(active.revision(), 0);

        active.set(ChartTimezone::Tokyo);
        assert_eq!(active.timezone(), ChartTimezone::Tokyo);
        assert_eq!(active.revision(), 1);

        active.set(ChartTimezone::Tokyo);
        assert_eq!(active.revision(), 1);

        active.set(ChartTimezone::Mumbai);
        assert_eq!(active.timezone(), ChartTimezone::Mumbai);
        assert_eq!(active.revision(), 2);
    }

    #[test]
    fn city_zones_follow_daylight_saving_transitions() {
        // 2026-01-15 12:00 UTC (winter) and 2026-07-01 13:30 UTC (summer).
        let winter_ms = 1_768_478_400_000;
        let summer_ms = 1_782_912_600_000;

        assert_eq!(ChartTimezone::System.offset_at(winter_ms), None);
        assert_eq!(ChartTimezone::Utc.offset_at(winter_ms), Some(0));

        // New York: EST (UTC-5) in winter, EDT (UTC-4) in summer.
        assert_eq!(
            ChartTimezone::NewYork.offset_at(winter_ms),
            Some(-5 * 3_600)
        );
        assert_eq!(
            ChartTimezone::NewYork.offset_at(summer_ms),
            Some(-4 * 3_600)
        );

        // Chicago: CST (UTC-6) in winter, CDT (UTC-5) in summer.
        assert_eq!(
            ChartTimezone::Chicago.offset_at(winter_ms),
            Some(-6 * 3_600)
        );
        assert_eq!(
            ChartTimezone::Chicago.offset_at(summer_ms),
            Some(-5 * 3_600)
        );

        // Los Angeles: PST (UTC-8) in winter, PDT (UTC-7) in summer.
        assert_eq!(
            ChartTimezone::LosAngeles.offset_at(winter_ms),
            Some(-8 * 3_600)
        );
        assert_eq!(
            ChartTimezone::LosAngeles.offset_at(summer_ms),
            Some(-7 * 3_600)
        );

        // London: GMT (UTC+0) in winter, BST (UTC+1) in summer.
        assert_eq!(ChartTimezone::London.offset_at(winter_ms), Some(0));
        assert_eq!(ChartTimezone::London.offset_at(summer_ms), Some(3_600));

        // Frankfurt (Berlin rule): CET (UTC+1) in winter, CEST (UTC+2) in summer.
        assert_eq!(ChartTimezone::Frankfurt.offset_at(winter_ms), Some(3_600));
        assert_eq!(
            ChartTimezone::Frankfurt.offset_at(summer_ms),
            Some(2 * 3_600)
        );

        // Athens: EET (UTC+2) in winter, EEST (UTC+3) in summer.
        assert_eq!(ChartTimezone::Athens.offset_at(winter_ms), Some(2 * 3_600));
        assert_eq!(ChartTimezone::Athens.offset_at(summer_ms), Some(3 * 3_600));

        // Sydney (southern hemisphere): AEDT (UTC+11) in January, AEST (UTC+10) in July.
        assert_eq!(ChartTimezone::Sydney.offset_at(winter_ms), Some(11 * 3_600));
        assert_eq!(ChartTimezone::Sydney.offset_at(summer_ms), Some(10 * 3_600));

        // Year-round fixed zones.
        assert_eq!(ChartTimezone::Moscow.offset_at(winter_ms), Some(3 * 3_600));
        assert_eq!(ChartTimezone::Moscow.offset_at(summer_ms), Some(3 * 3_600));
        assert_eq!(ChartTimezone::Dubai.offset_at(summer_ms), Some(4 * 3_600));
        assert_eq!(
            ChartTimezone::Mumbai.offset_at(summer_ms),
            Some(5 * 3_600 + 1_800)
        );
        assert_eq!(ChartTimezone::Tokyo.offset_at(summer_ms), Some(9 * 3_600));
    }

    #[test]
    fn sao_paulo_historical_daylight_saving() {
        // In 2018, Brazil observed DST in summer: 14:00 UTC on January 10, 2018 was 12:00 local (UTC-2).
        // 1_515_592_800_000 is 2018-01-10T14:00:00Z.
        let jan_10_2018_14_00_utc_ms = 1_515_592_800_000;
        assert_eq!(
            ChartTimezone::SaoPaulo.offset_at(jan_10_2018_14_00_utc_ms),
            Some(-2 * 3_600)
        );

        // After DST abolition in 2019, São Paulo is permanently UTC-3 year-round.
        // 1_768_053_600_000 is 2026-01-10T14:00:00Z.
        let jan_10_2026_14_00_utc_ms = 1_768_053_600_000;
        assert_eq!(
            ChartTimezone::SaoPaulo.offset_at(jan_10_2026_14_00_utc_ms),
            Some(-3 * 3_600)
        );
    }

    #[test]
    fn a_wall_clock_names_one_instant_across_clock_changes() {
        let berlin = |ms| ChartTimezone::Frankfurt.offset_at(ms).unwrap();
        // 2023-10-29 02:30 happens twice in Berlin: the first is 00:30 UTC.
        assert_eq!(
            utc_from_local_ms(1_698_546_600_000, berlin),
            1_698_539_400_000
        );
        // 2024-03-31 02:30 does not happen: it moves on to 03:30, 01:30 UTC.
        assert_eq!(
            utc_from_local_ms(1_711_852_200_000, berlin),
            1_711_848_600_000
        );
        // 2023-11-14 23:13 is plain winter time.
        assert_eq!(
            utc_from_local_ms(1_700_003_580_000, berlin),
            1_699_999_980_000
        );
    }

    #[test]
    fn a_daily_bar_keeps_its_date_and_an_intraday_bar_moves() {
        // 2024-03-05 00:00 UTC.
        let open = 1_709_596_800_000;
        with_timezone(ChartTimezone::NewYork, || {
            assert_eq!(
                bar_timestamp(open, calendar(Timeframe::DAY_1)),
                "2024-03-05"
            );
            assert_eq!(
                bar_timestamp(open, calendar(Timeframe::HOUR_1)),
                "2024-03-04 19:00"
            );
        });
    }
}
