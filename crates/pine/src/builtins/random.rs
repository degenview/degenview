//! `math.random(min, max, seed)`: a float in `[min, max)`, drawn as TradingView draws it
//! (measured 2026-12-20): from Java's `java.util.Random`, as `min + nextDouble * (max - min)`.
//!
//! - A seed gives TradingView's own numbers. Each call site, in each function instance, keeps a
//!   generator per seed it has been given: going back to an earlier seed goes on with its sequence.
//! - Without a seed, or with 0, the draws come from the session's one generator, seeded from the
//!   clock when the session is made: a script loaded again draws other values, a session that runs
//!   its history again draws the same ones.
//! - An na seed is not "no seed": it draws the sequence of Java's seed 0.
//! - No generator is rolled back with an unconfirmed bar: every tick of the live bar draws anew.
//!
//! Not copied: TradingView gives a *series* zero (a loop counter at 0, `bar_index` on the first
//! bar) the fixed sequence of a generator whose state is 0, while a constant or input zero is no
//! seed. A value here does not say which it was, so every zero is no seed.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::runtime::fast_hash::FastMap;

const MULTIPLIER: u64 = 0x5_DEEC_E66D;
const MASK: u64 = (1 << 48) - 1;

/// The most generators a series keeps. A script that makes up a new seed on every call would
/// otherwise grow the map for as long as it runs.
const KEPT: usize = 1 << 16;

/// `java.util.Random`: a 48-bit linear congruential generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Generator(u64);

impl Generator {
    pub fn seeded(seed: i64) -> Self {
        Self((seed as u64 ^ MULTIPLIER) & MASK)
    }

    /// A seed for a session's unseeded draws: the clock and a process-wide count, so two sessions
    /// made in the same millisecond differ, scrambled because neighbouring seeds draw alike.
    pub fn clock_seed() -> i64 {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let mut seed =
            (crate::time::now_ms() as u64).wrapping_add(count.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        seed = (seed ^ (seed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        seed = (seed ^ (seed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (seed ^ (seed >> 31)) as i64
    }

    fn bits(&mut self, count: u32) -> u64 {
        self.0 = self.0.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
        self.0 >> (48 - count)
    }

    /// The next value in `[min, max)`.
    pub fn draw(&mut self, min: f64, max: f64) -> f64 {
        // `nextDouble`: 53 bits over two steps.
        let unit = ((self.bits(26) << 27) + self.bits(27)) as f64 / (1u64 << 53) as f64;
        let value = min + unit * (max - min);
        // The sum can round up to `max`.
        if min < max && value >= max {
            max.next_down()
        } else {
            value
        }
    }
}

/// The seeded generators of one series (the chart's, or a request's), by call site and seed.
#[derive(Clone, Debug, Default)]
pub struct Generators(FastMap<(usize, i64), Generator>);

impl Generators {
    /// The next value of the generator `seed` has at call site `site`.
    pub fn draw(&mut self, site: usize, seed: i64, min: f64, max: f64) -> f64 {
        let key = (site, seed);
        if self.0.len() >= KEPT && !self.0.contains_key(&key) {
            return Generator::seeded(seed).draw(min, max);
        }
        self.0
            .entry(key)
            .or_insert_with(|| Generator::seeded(seed))
            .draw(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_draws_what_tradingview_draws() {
        // Read off a TradingView chart: the first draws of seeds 7, -7 and 123456789012.
        for (seed, expected) in [
            (7, [0.7306990421, 0.7491696031, 0.3483097030]),
            (-7, [0.2691218093, 0.6731811903, 0.5214896373]),
            (123_456_789_012, [0.0138359384, 0.5246133122, 0.3789783604]),
        ] {
            let mut generator = Generator::seeded(seed);
            for value in expected {
                let drawn = generator.draw(0.0, 1.0);
                assert!((drawn - value).abs() < 1e-9, "seed {seed}: {drawn}");
            }
        }
    }

    #[test]
    fn draws_stay_in_the_half_open_range() {
        let mut generator = Generator::seeded(1);
        for (min, max) in [(0.0, 1.0), (5.0, 7.0), (-3.0, -2.5), (1e16, 1e16 + 2.0)] {
            for _ in 0..10_000 {
                let value = generator.draw(min, max);
                assert!(
                    min <= value && value < max,
                    "{value} outside [{min}, {max})"
                );
            }
        }
        assert_eq!(generator.draw(2.0, 2.0), 2.0);
    }

    #[test]
    fn a_seed_goes_on_with_its_sequence_after_another() {
        let mut generators = Generators::default();
        let mut alone = Generator::seeded(1);
        assert_eq!(generators.draw(0, 1, 0.0, 1.0), alone.draw(0.0, 1.0));
        generators.draw(0, 2, 0.0, 1.0);
        assert_eq!(generators.draw(0, 1, 0.0, 1.0), alone.draw(0.0, 1.0));
    }

    #[test]
    fn sessions_made_together_draw_differently() {
        assert_ne!(Generator::clock_seed(), Generator::clock_seed());
    }
}
