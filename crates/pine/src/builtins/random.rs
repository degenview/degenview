//! `math.random(min, max, seed)`: a float in `[min, max)` from splitmix64. Each run state has its
//! own generators, so an unconfirmed realtime tick that is rolled back takes its draws back with it.
//!
//! Without a seed, every call draws from one generator per state, seeded from the clock when the
//! state is made: like TradingView, a script reloaded draws different values. With a seed, each call
//! site has a generator of its own, seeded with it, so the same script draws the same values on
//! every run (a site whose seed changes starts again from the new one).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::runtime::fast_hash::FastMap;
use crate::runtime::value::RuntimeValue;

/// The generators of one run state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Random {
    shared: u64,
    /// By call site: the seed it was given and where its generator stands.
    seeded: FastMap<usize, (i64, u64)>,
}

impl Default for Random {
    /// The shared generator starts from the clock and a process-wide count, so two states made in
    /// the same instant do not draw the same values.
    fn default() -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() as u64);
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let mut start = nanos ^ count.wrapping_mul(0xD1B5_4A32_D192_ED03);
        Self {
            shared: splitmix64(&mut start),
            seeded: FastMap::default(),
        }
    }
}

impl Random {
    /// The next value of `math.random(min, max, seed)` at call site `site`; na when `min` or `max`
    /// is na or not finite. A seed that is na is no seed.
    pub fn draw(&mut self, min: f64, max: f64, seed: Option<i64>, site: usize) -> RuntimeValue {
        if !(min.is_finite() && max.is_finite()) {
            return RuntimeValue::Na;
        }
        let state = match seed {
            Some(seed) => {
                let entry = self.seeded.entry(site).or_insert((seed, seed as u64));
                if entry.0 != seed {
                    *entry = (seed, seed as u64);
                }
                &mut entry.1
            }
            None => &mut self.shared,
        };
        // `min + u * (max - min)` can round up to `max`; such a draw is taken again.
        for _ in 0..8 {
            let unit = (splitmix64(state) >> 11) as f64 / (1u64 << 53) as f64;
            let value = min + unit * (max - min);
            if value < max || max <= min {
                return RuntimeValue::Float(value);
            }
        }
        RuntimeValue::Float(min)
    }
}

/// Steele, Lea and Flood's splitmix64: advances `state` and returns the next 64 random bits.
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn float(value: RuntimeValue) -> f64 {
        match value {
            RuntimeValue::Float(x) => x,
            other => panic!("not a float: {other:?}"),
        }
    }

    #[test]
    fn draws_stay_in_the_half_open_range() {
        let mut random = Random::default();
        for (min, max) in [(0.0, 1.0), (5.0, 7.0), (-3.0, -2.5), (0.0, 1e-300)] {
            for _ in 0..10_000 {
                let value = float(random.draw(min, max, None, 0));
                assert!(
                    min <= value && value < max,
                    "{value} outside [{min}, {max})"
                );
            }
        }
    }

    #[test]
    fn a_range_that_is_na_or_empty() {
        let mut random = Random::default();
        assert_eq!(random.draw(f64::NAN, 1.0, None, 0), RuntimeValue::Na);
        assert_eq!(random.draw(0.0, f64::INFINITY, None, 0), RuntimeValue::Na);
        assert_eq!(float(random.draw(2.0, 2.0, None, 0)), 2.0);
    }

    #[test]
    fn a_seed_repeats_its_sequence_on_every_site_and_state() {
        let sequence = |random: &mut Random, site| {
            (0..5)
                .map(|_| float(random.draw(0.0, 1.0, Some(42), site)))
                .collect::<Vec<_>>()
        };
        let mut first = Random::default();
        let mut second = Random::default();
        let expected = sequence(&mut first, 1);
        assert_eq!(sequence(&mut second, 1), expected, "another state");
        assert_eq!(
            sequence(&mut first, 2),
            expected,
            "another site starts afresh"
        );
        assert_ne!(
            float(Random::default().draw(0.0, 1.0, Some(43), 1)),
            expected[0],
            "another seed"
        );
    }

    #[test]
    fn a_new_seed_restarts_its_site() {
        let mut random = Random::default();
        let first = float(random.draw(0.0, 1.0, Some(1), 0));
        random.draw(0.0, 1.0, Some(2), 0);
        assert_eq!(float(random.draw(0.0, 1.0, Some(1), 0)), first);
    }

    #[test]
    fn states_made_together_draw_differently() {
        let mut first = Random::default();
        let mut second = Random::default();
        assert_ne!(
            first.draw(0.0, 1.0, None, 0),
            second.draw(0.0, 1.0, None, 0)
        );
    }
}
