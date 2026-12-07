//! The two ways to read a series whose figures are revised or published late.
//!
//! [`latest`] is the record as it stands now, by the time each value describes. [`as_known`] is
//! what a person watching would have seen, by the time each value became known: what a chart, a
//! script, an alert and a replay read, so that none of them sees a figure before it existed.

use crate::observation::Observation;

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
    observations.sort_by(|a, b| {
        (a.available_ms, a.event_ms, a.ingested_ms).cmp(&(
            b.available_ms,
            b.event_ms,
            b.ingested_ms,
        ))
    });
    let mut read: Vec<Observation> = Vec::with_capacity(observations.len());
    for observation in observations {
        match read.last_mut() {
            Some(last) if observation.event_ms < last.event_ms => {}
            Some(last) if observation.available_ms == last.available_ms => *last = observation,
            _ => read.push(observation),
        }
    }
    read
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
