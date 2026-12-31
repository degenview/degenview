//! A chart let go while the pointer is still moving goes on and slows down, as measured on
//! tradingview.com with timed pointer events.
//!
//! It leaves at the speed of the drag, up to 530 points a second, and that speed dies away with a
//! time constant of 85 ms: about 45 points at most, over under a third of a second. Only time
//! scrolls; prices stay where the drag put them. A pointer that rested before the release lets the
//! chart stop dead.

/// The fastest a let-go chart travels, in points a second.
const TOP_SPEED: f64 = 530.0;
/// The speed falls to 1/e in this long, in seconds.
const TIME_CONSTANT: f64 = 0.085;
/// The glide ends this many points short of where it would creep to.
const STOP_SHORT: f64 = 1.6;
/// A pointer still for longer than this, in seconds, has no speed left.
const RESTED: f64 = 0.1;
/// The speed of a movement this long ago counts half as much as the newest.
const HALF_LIFE: f64 = 1.0 / 60.0;

/// The pointer's sideways speed over a drag.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui::chart::card) struct Speed {
    /// Points from where the press was, and when the pointer last got there.
    x: f32,
    time: f64,
    /// Points a second, once a movement has been timed.
    speed: Option<f64>,
}

impl Speed {
    /// A drag of the press made at `time`.
    pub fn pressed(time: f64) -> Self {
        Self {
            x: 0.0,
            time,
            speed: None,
        }
    }

    /// The pointer is `x` points from the press at `time`. A frame in which it did not move says
    /// nothing: a mouse may report less often than the screen refreshes.
    pub fn sample(&mut self, x: f32, time: f64) {
        if x == self.x {
            return;
        }
        let elapsed = time - self.time;
        if elapsed <= 0.0 {
            self.x = x;
            return;
        }
        // How fast a movement after a rest was made is not known until the next one.
        self.speed = (elapsed <= RESTED).then(|| {
            let now = (f64::from(x - self.x) / elapsed).clamp(-TOP_SPEED, TOP_SPEED);
            let weight = 1.0 - 0.5_f64.powf(elapsed / HALF_LIFE);
            self.speed
                .map_or(now, |before| before + (now - before) * weight)
        });
        (self.x, self.time) = (x, time);
    }

    /// The glide a release at `time` starts, if the pointer was still moving fast enough.
    pub fn released(&self, time: f64) -> Option<Glide> {
        let reach = self.speed? * TIME_CONSTANT;
        (time - self.time <= RESTED && reach.abs() > STOP_SHORT)
            .then_some(Glide { reach, since: time })
    }
}

/// The travel after a release.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui::chart::card) struct Glide {
    /// Where the chart would creep to, in points from where it was let go.
    reach: f64,
    since: f64,
}

impl Glide {
    /// The points travelled by `time`, and whether that is the end.
    pub fn travelled(&self, time: f64) -> (f32, bool) {
        let end = self.reach.abs() - STOP_SHORT;
        let elapsed = (time - self.since).max(0.0);
        let by_now = self.reach.abs() * (1.0 - (-elapsed / TIME_CONSTANT).exp());
        let points = by_now.min(end) * self.reach.signum();
        (points as f32, by_now >= end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drag at `speed` points a second, sampled every 16 ms, then let go.
    fn flicked(speed: f64) -> Option<Glide> {
        let mut drag = Speed::pressed(0.0);
        let mut time = 0.0;
        for step in 1..=8 {
            time = f64::from(step) * 0.016;
            drag.sample((speed * time) as f32, time);
        }
        drag.released(time + 0.016)
    }

    fn end(glide: Glide) -> f32 {
        let (points, over) = glide.travelled(glide.since + 1.0);
        assert!(over);
        points
    }

    /// Distances read on tradingview.com after drags at these speeds.
    #[test]
    fn the_glide_is_as_long_as_tradingviews() {
        for (speed, points) in [
            (106.0, 7.3),
            (260.0, 20.0),
            (520.0, 39.6),
            (1047.0, 43.3),
            (3103.0, 43.3),
        ] {
            let found = end(flicked(speed).unwrap());
            assert!((found - points).abs() < 3.0, "{speed}: {found}");
            assert_eq!(end(flicked(-speed).unwrap()), -found);
        }
        assert!(flicked(10.0).is_none(), "too slow to be worth a frame");
    }

    #[test]
    fn it_slows_down_and_stops() {
        let glide = flicked(2000.0).unwrap();
        let at = |seconds| glide.travelled(glide.since + seconds);
        assert_eq!(at(0.0), (0.0, false));
        let (first, _) = at(0.085);
        let (second, _) = at(0.17);
        assert!(first > 2.0 * (second - first), "{first} {second}");
        assert!(!at(0.25).1);
        assert!(at(0.32).1);
    }

    #[test]
    fn a_pointer_that_rested_stops_the_chart_where_it_is() {
        let mut drag = Speed::pressed(0.0);
        drag.sample(20.0, 0.016);
        drag.sample(40.0, 0.032);
        assert!(drag.released(0.1).is_some());
        assert!(drag.released(0.2).is_none(), "held still before letting go");
        drag.sample(60.0, 0.5);
        assert!(drag.released(0.516).is_none(), "one move after a rest");
        drag.sample(80.0, 0.516);
        assert!(drag.released(0.532).is_some(), "moving again");
    }
}
