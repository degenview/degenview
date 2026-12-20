//! The two ways to read a series whose figures are revised or published late.
//!
//! [`latest`] is the record as it stands now, by the time each value describes. [`as_known`] is
//! what a person watching would have seen, by the time each value became known: what a chart, a
//! script, an alert and a replay read, so that none of them sees a figure before it existed.

use crate::observation::{Observation, Scanned};

/// The newest version of every observation, ascending by the time it describes.
pub fn latest(mut observations: Vec<Observation>) -> Vec<Observation> {
    observations.sort_by(|a, b| {
        (a.event_ms, &a.key, a.available_ms, a.ingested_ms).cmp(&(
            b.event_ms,
            &b.key,
            b.available_ms,
            b.ingested_ms,
        ))
    });
    let mut kept: Vec<Observation> = Vec::with_capacity(observations.len());
    for observation in observations {
        match kept.last_mut() {
            Some(last) if last.event_ms == observation.event_ms && last.key == observation.key => {
                *last = observation;
            }
            _ => kept.push(observation),
        }
    }
    kept
}

/// What the series read at each moment it changed, ascending by that moment.
///
/// The value of a series at a time is that of the newest period published by then. A later
/// revision of an older period changes the record ([`latest`]) but not what the series reads, so it
/// adds nothing here; of several periods published together only the newest is read.
pub fn as_known(mut observations: Vec<Observation>) -> Vec<Observation> {
    observations.sort_by_key(|o| (o.available_ms, o.event_ms, o.ingested_ms));
    let mut state = AsKnown::default();
    let mut read: Vec<Observation> = observations
        .into_iter()
        .filter_map(|observation| state.take(observation))
        .collect();
    read.extend(state.finish());
    read
}

/// When an observation's times are what [`AsKnown`] goes by.
pub(crate) trait Published {
    /// The period described, when it became known and when it arrived.
    fn times(&self) -> (i64, i64, i64);
}

impl Published for Observation {
    fn times(&self) -> (i64, i64, i64) {
        (self.event_ms, self.available_ms, self.ingested_ms)
    }
}

impl Published for Scanned {
    fn times(&self) -> (i64, i64, i64) {
        (self.event_ms, self.available_ms, self.ingested_ms)
    }
}

/// [`as_known`] one observation at a time: they go in ascending by when they became known, then by
/// period, and what the series read comes out.
pub(crate) struct AsKnown<T> {
    /// The reading of the latest moment, which another of that moment may still replace.
    held: Option<T>,
    /// The newest period read so far.
    period_ms: i64,
}

impl<T> Default for AsKnown<T> {
    fn default() -> Self {
        Self::after(i64::MIN)
    }
}

impl<T> AsKnown<T> {
    /// Goes on from a series that has read as far as the period `period_ms`.
    pub(crate) fn after(period_ms: i64) -> Self {
        Self {
            held: None,
            period_ms,
        }
    }

    pub(crate) fn period_ms(&self) -> i64 {
        self.period_ms
    }

    /// The reading that is settled now that nothing more of its moment can come.
    pub(crate) fn finish(&mut self) -> Option<T> {
        self.held.take()
    }
}

impl<T: Published> AsKnown<T> {
    pub(crate) fn take(&mut self, next: T) -> Option<T> {
        let (period, available, ingested) = next.times();
        if period < self.period_ms {
            return None;
        }
        if let Some(held) = &self.held {
            let (held_period, held_available, held_ingested) = held.times();
            if held_available == available {
                if (period, ingested) >= (held_period, held_ingested) {
                    self.period_ms = period;
                    self.held = Some(next);
                }
                return None;
            }
        }
        self.period_ms = period;
        self.held.replace(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::FieldName;
    use crate::observation::Values;

    fn figure(period: i64, published: i64, value: f64) -> Observation {
        Observation {
            event_ms: period,
            available_ms: published,
            ingested_ms: published,
            key: String::new(),
            values: Values::Fields(vec![(FieldName::parse("v").unwrap(), value)]),
        }
    }

    fn value(observation: &Observation) -> f64 {
        match &observation.values {
            Values::Fields(fields) => fields[0].1,
            _ => unreachable!(),
        }
    }

    fn seen(observations: &[Observation]) -> Vec<(i64, f64)> {
        observations
            .iter()
            .map(|o| (o.available_ms, value(o)))
            .collect()
    }

    /// January, published in February; February, in March; then January revised.
    fn releases() -> Vec<Observation> {
        vec![
            figure(1, 20, 100.0),
            figure(2, 30, 200.0),
            figure(1, 35, 111.0),
            figure(2, 40, 222.0),
        ]
    }

    #[test]
    fn revising_an_older_period_does_not_move_the_series_back() {
        assert_eq!(
            seen(&as_known(releases())),
            [(20, 100.0), (30, 200.0), (40, 222.0)]
        );
    }

    #[test]
    fn the_record_holds_each_periods_newest_figure() {
        let record = latest(releases());
        let figures: Vec<_> = record.iter().map(|o| (o.event_ms, value(o))).collect();
        assert_eq!(figures, [(1, 111.0), (2, 222.0)]);
    }

    #[test]
    fn periods_published_together_read_as_the_newest() {
        let together = vec![figure(2, 30, 200.0), figure(1, 30, 100.0)];
        assert_eq!(seen(&as_known(together)), [(30, 200.0)]);
    }

    #[test]
    fn nothing_published_later_changes_what_was_known_at_a_cutoff() {
        // Every order of arrival and every cutoff: reading all and cutting equals cutting first.
        let all = releases();
        for turn in 0..all.len() {
            let mut shuffled = all.clone();
            shuffled.rotate_left(turn);
            for cutoff in 0..50 {
                let before: Vec<_> = shuffled
                    .iter()
                    .filter(|o| o.available_ms < cutoff)
                    .cloned()
                    .collect();
                let mut whole = as_known(shuffled.clone());
                whole.retain(|o| o.available_ms < cutoff);
                assert_eq!(as_known(before), whole, "cutoff {cutoff}");
            }
        }
    }
}
