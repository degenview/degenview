//! What a person looking for trouble in a series wants to know: where data is missing and where it
//! was given more than once.

use crate::definition::{DataKind, SessionCalendar, SymbolDefinition};
use crate::observation::Observation;

/// How many of the longest pauses are described.
const PAUSES_KEPT: usize = 20;
/// A pause this many times the usual step is out of the ordinary where no exact schedule exists:
/// a weekend in daily data is three.
const UNUSUAL: i64 = 4;

/// A stretch with nothing in it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pause {
    /// The last time before it and the first after.
    pub from_ms: i64,
    pub to_ms: i64,
    /// Candles that should be there and are not, for candles that trade around the clock.
    pub missing: Option<u64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Inspection {
    /// The longest pauses, longest first.
    pub pauses: Vec<Pause>,
    /// How many there are in all.
    pub pause_count: usize,
    /// Observations replaced by a later publication of the same time.
    pub revised: usize,
    /// The usual distance between one time and the next.
    pub usual_step_ms: Option<i64>,
}

/// Examines `observations` of the series `definition`, in any order.
pub fn inspect(observations: &[Observation], definition: &SymbolDefinition) -> Inspection {
    let mut identities: Vec<(i64, &str)> = observations
        .iter()
        .map(|observation| (observation.event_ms, observation.key.as_str()))
        .collect();
    identities.sort_unstable();
    let versions = identities.len();
    identities.dedup();
    let revised = versions - identities.len();

    let mut times: Vec<i64> = identities.iter().map(|(time, _)| *time).collect();
    times.dedup();
    let mut steps: Vec<i64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    steps.sort_unstable();
    let usual = steps.get(steps.len() / 2).copied();

    let schedule = definition
        .resolution
        .filter(|_| definition.kind == DataKind::Candles)
        .filter(|_| definition.calendar == SessionCalendar::Continuous);
    let mut pauses: Vec<Pause> = times
        .windows(2)
        .filter_map(|pair| {
            let (from_ms, to_ms) = (pair[0], pair[1]);
            let missing = match schedule {
                Some(timeframe) => {
                    let grid = definition.grid();
                    let mut next = grid.next_bucket_start_ms(timeframe, from_ms);
                    let to_bar = grid.bucket_start_ms(timeframe, to_ms);
                    let mut missing = 0;
                    // A bounded walk: a hole of years in minute data needs no exact count.
                    while next < to_bar && missing < 100_000 {
                        missing += 1;
                        next = grid.next_bucket_start_ms(timeframe, next);
                    }
                    (missing > 0).then_some(Some(missing))?
                }
                None => {
                    let unusual = usual.is_some_and(|usual| to_ms - from_ms > usual * UNUSUAL);
                    unusual.then_some(None)?
                }
            };
            Some(Pause {
                from_ms,
                to_ms,
                missing,
            })
        })
        .collect();
    let pause_count = pauses.len();
    pauses.sort_by_key(|pause| (pause.from_ms - pause.to_ms, pause.from_ms));
    pauses.truncate(PAUSES_KEPT);
    Inspection {
        pauses,
        pause_count,
        revised,
        usual_step_ms: usual,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::SymbolCode;
    use crate::observation::Values;
    use degenview_market_core::Timeframe;

    const HOUR: i64 = 3_600_000;

    fn at(hour: i64) -> Observation {
        Observation::at(hour * HOUR, Values::Tick { price: 1.0 })
    }

    fn series(kind: DataKind) -> SymbolDefinition {
        let mut definition = SymbolDefinition::new(SymbolCode::parse("S").unwrap(), "s", kind);
        definition.resolution = Some(Timeframe::HOUR_1);
        definition
    }

    #[test]
    fn candles_around_the_clock_count_what_is_missing() {
        let held = [at(0), at(1), at(5), at(6), at(8)];
        let found = inspect(&held, &series(DataKind::Candles));
        let pauses: Vec<_> = found
            .pauses
            .iter()
            .map(|pause| (pause.from_ms / HOUR, pause.to_ms / HOUR, pause.missing))
            .collect();
        assert_eq!(pauses, [(1, 5, Some(3)), (6, 8, Some(1))]);
        assert_eq!((found.pause_count, found.revised), (2, 0));
    }

    #[test]
    fn other_data_only_reports_pauses_far_from_the_usual_step() {
        let mut later = at(3);
        later.available_ms += HOUR;
        let held = [at(0), at(1), at(2), at(3), later, at(6), at(40)];
        let found = inspect(&held, &series(DataKind::Ticks));
        assert_eq!(found.usual_step_ms, Some(HOUR));
        assert_eq!(found.pause_count, 1);
        assert_eq!(found.pauses[0].missing, None);
        assert_eq!(found.revised, 1);
        assert_eq!(
            inspect(&[], &series(DataKind::Ticks)),
            Inspection::default()
        );
    }
}
