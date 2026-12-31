//! What one touchpad gesture says to egui.
//!
//! DirectManipulation reports a gesture as the transform of a content it moves: how far it has
//! gone and how large it has grown since the gesture began. The differences become the wheel and
//! pinch events egui already knows.

use eframe::egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2};

/// Where DirectManipulation is with a gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The fingers are moving.
    Touching,
    /// The fingers were lifted and the content coasts.
    Coasting,
    /// Nothing moves: the gesture is over.
    Rest,
}

/// A pinch below this change of scale is the jitter of two fingers that only scroll.
const SCALE_JITTER: f32 = 1e-4;

/// One gesture at a time of one window.
#[derive(Debug)]
pub struct Gesture {
    /// The content's transform as last heard of, in physical pixels.
    scale: f32,
    offset: Vec2,
    status: Status,
    /// A scroll was started and not ended yet.
    scrolling: bool,
    /// The gesture changed the scale: what moves the content from then on is the zoom's centring.
    pinching: bool,
    events: Vec<Queued>,
    ending: bool,
}

/// An event waiting for a frame.
#[derive(Debug, PartialEq)]
enum Queued {
    Scroll {
        /// In physical pixels.
        delta: Vec2,
        coasting: bool,
    },
    Pinch(f32),
}

impl Default for Gesture {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: Vec2::ZERO,
            status: Status::Rest,
            scrolling: false,
            pinching: false,
            events: Vec::new(),
            ending: false,
        }
    }
}

impl Gesture {
    /// The content's transform is now `scale` and `offset`.
    pub fn content(&mut self, scale: f32, offset: Vec2) {
        if !(scale.is_finite() && scale > 0.0 && offset.is_finite()) {
            return;
        }
        if (scale - self.scale).abs() > SCALE_JITTER {
            self.pinching = true;
            self.events.push(Queued::Pinch(scale / self.scale));
            self.scale = scale;
        }
        let delta = offset - self.offset;
        self.offset = offset;
        if !self.pinching && delta != Vec2::ZERO {
            self.events.push(Queued::Scroll {
                delta,
                coasting: self.status == Status::Coasting,
            });
        }
    }

    /// The gesture's state changed. `true` when it came to rest away from where it started: the
    /// content is counted from the start again, and the caller has to put it back there.
    pub fn status(&mut self, status: Status) -> bool {
        let mut put_back = false;
        if status == Status::Rest && self.status != Status::Rest {
            put_back = self.scale != 1.0 || self.offset != Vec2::ZERO;
            self.scale = 1.0;
            self.offset = Vec2::ZERO;
            self.pinching = false;
            self.ending = true;
        }
        self.status = status;
        put_back
    }

    pub fn resting(&self) -> bool {
        self.status == Status::Rest
    }

    /// Whether frames still have something to take.
    pub fn pending(&self) -> bool {
        !self.events.is_empty() || self.ending
    }

    /// This frame's events. The end of a scroll comes in a frame of its own: egui drops what it
    /// holds of a frame's scrolling when it hears the end.
    pub fn take(&mut self, pixels_per_point: f32, modifiers: Modifiers) -> Vec<Event> {
        let wheel = |delta: Vec2, phase: TouchPhase, coasting: bool| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta,
            phase,
            source: if coasting {
                MouseWheelSource::Momentum
            } else {
                MouseWheelSource::Trackpad
            },
            modifiers,
        };
        let mut events = Vec::new();
        if self.events.is_empty() && self.ending {
            self.ending = false;
            if std::mem::take(&mut self.scrolling) {
                events.push(wheel(Vec2::ZERO, TouchPhase::End, false));
            }
        }
        for queued in self.events.drain(..) {
            match queued {
                Queued::Scroll { delta, coasting } => {
                    if !self.scrolling {
                        self.scrolling = true;
                        events.push(wheel(Vec2::ZERO, TouchPhase::Start, coasting));
                    }
                    let points = delta / pixels_per_point.max(f32::EPSILON);
                    events.push(wheel(points, TouchPhase::Move, coasting));
                }
                Queued::Pinch(factor) => events.push(Event::Zoom(factor)),
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(events: &[Event]) -> Vec<(TouchPhase, Vec2)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::MouseWheel { phase, delta, .. } => Some((*phase, *delta)),
                _ => None,
            })
            .collect()
    }

    fn take(gesture: &mut Gesture) -> Vec<(TouchPhase, Vec2)> {
        moves(&gesture.take(2.0, Modifiers::NONE))
    }

    #[test]
    fn a_swipe_and_its_coast_scroll_by_what_the_content_moved() {
        let mut gesture = Gesture::default();
        gesture.status(Status::Touching);
        gesture.content(1.0, Vec2::new(10.0, 0.0));
        gesture.content(1.0, Vec2::new(30.0, 0.0));
        assert_eq!(
            take(&mut gesture),
            [
                (TouchPhase::Start, Vec2::ZERO),
                (TouchPhase::Move, Vec2::new(5.0, 0.0)),
                (TouchPhase::Move, Vec2::new(10.0, 0.0)),
            ]
        );
        gesture.status(Status::Coasting);
        gesture.content(1.0, Vec2::new(36.0, 0.0));
        gesture.status(Status::Rest);
        assert!(gesture.resting());
        assert_eq!(
            take(&mut gesture),
            [(TouchPhase::Move, Vec2::new(3.0, 0.0))],
            "the end waits for a frame of its own"
        );
        assert!(gesture.pending());
        assert_eq!(take(&mut gesture), [(TouchPhase::End, Vec2::ZERO)]);
        assert!(!gesture.pending());
    }

    #[test]
    fn going_back_to_the_start_at_rest_moves_nothing() {
        let mut gesture = Gesture::default();
        gesture.status(Status::Touching);
        gesture.content(1.0, Vec2::new(0.0, 8.0));
        assert!(gesture.status(Status::Rest), "the content moved");
        take(&mut gesture);
        take(&mut gesture);
        // Putting it back is reported as a gesture of its own, which moves nothing and is not
        // to be put back again.
        gesture.status(Status::Touching);
        gesture.content(1.0, Vec2::ZERO);
        assert!(!gesture.status(Status::Rest));
        assert_eq!(take(&mut gesture), []);
    }

    #[test]
    fn a_pinch_zooms_by_each_change_and_does_not_scroll() {
        let mut gesture = Gesture::default();
        gesture.status(Status::Touching);
        gesture.content(1.5, Vec2::new(-40.0, -30.0));
        gesture.content(3.0, Vec2::new(-90.0, -70.0));
        let events = gesture.take(1.0, Modifiers::NONE);
        assert_eq!(events, [Event::Zoom(1.5), Event::Zoom(2.0)]);
    }
}
