//! What a wheel or a touchpad swipe does, measured on tradingview.com.
//!
//! TradingView reads a wheel event in browser pixels. Over the chart, 100 of them change the bar
//! spacing by a tenth and anything beyond 100 in one event counts as 100; fewer count in
//! proportion. Over the price axis a wheel is a drag of the price scale by 0.15 of the pixels.
//! Sideways, 100 pixels scroll the bars by 80 points.
//!
//! Both are read from the frame's events, never from `InputState::smooth_scroll_delta`: that one
//! spreads a wheel that counts in lines over the following tenth of a second, and a Windows
//! touchpad counts in lines, so the chart trailed the fingers.

use eframe::egui::{Event, InputState, Modifiers, MouseWheelUnit};

const PAGE_PIXELS: f32 = 120.0;
/// The pixels of one full step, and the share of the bar spacing it changes.
const STEP_PIXELS: f64 = 100.0;
const STEP_SPACING: f64 = 0.1;
/// The points a price scale is dragged for each wheel pixel.
const PRICE_DRAG_PER_PIXEL: f64 = 0.15;
/// The share of the scale's height a price drag adds to the distance it is measured from.
const PRICE_DRAG_PADDING: f64 = 0.2;
/// The points the bars scroll for each pixel of a sideways move.
const PAN_PER_PIXEL: f32 = 0.8;

/// One wheel event that zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Step {
    /// Browser pixels, positive for wheeling up (zooming in).
    pub pixels: f64,
    /// Ctrl/⌘ was held: the zoom keeps the bar under the pointer.
    pub about_pointer: bool,
}

/// One frame's wheel events: what zooms, and how far they scroll sideways.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Wheel {
    pub steps: Vec<Step>,
    /// Points the bars move, positive to the right (older bars come into view).
    pub pan: f32,
}

/// The browser pixels of one line ([`crate::service::system::mouse`]).
#[derive(Clone, Copy)]
pub(super) struct Lines {
    /// Up and down, which is also what Shift turns sideways.
    pub vertical: fn() -> f32,
    /// A sideways wheel or swipe, which Windows sizes with a setting of its own.
    pub sideways: fn() -> f32,
}

/// Sorts the frame's wheel events. A mostly sideways one scrolls, as does one with Shift held;
/// any other zooms, as does every one with Alt held. Ctrl/⌘ never scrolls.
pub(super) fn read(events: &[Event], zoom_modifier: Modifiers, lines: Lines) -> Wheel {
    let mut wheel = Wheel::default();
    for event in events {
        let Event::MouseWheel {
            unit,
            delta,
            modifiers,
            ..
        } = event
        else {
            continue;
        };
        let pixels = |along: f32, line: fn() -> f32| {
            // An axis that did not move asks for no line size.
            if along == 0.0 {
                return 0.0;
            }
            along
                * match unit {
                    MouseWheelUnit::Point => 1.0,
                    MouseWheelUnit::Line => line(),
                    MouseWheelUnit::Page => PAGE_PIXELS,
                }
        };
        let zooming = modifiers.matches_any(zoom_modifier);
        let vertical = if modifiers.alt {
            delta.x + delta.y
        } else if modifiers.shift || delta.x.abs() > delta.y.abs() {
            let mut pan = pixels(delta.x, lines.sideways);
            if modifiers.shift {
                pan += pixels(delta.y, lines.vertical);
            }
            if !zooming && pan.is_finite() {
                wheel.pan += pan * PAN_PER_PIXEL;
            }
            continue;
        } else {
            delta.y
        };
        let pixels = f64::from(pixels(vertical, lines.vertical));
        if pixels != 0.0 && pixels.is_finite() {
            wheel.steps.push(Step {
                pixels,
                about_pointer: zooming,
            });
        }
    }
    wheel
}

/// The frame's pinch as a zoom factor, 1 for none. Not `InputState::zoom_delta`, which also holds
/// Ctrl/⌘ with the wheel: that is a wheel step here.
pub(super) fn pinch(input: &InputState) -> f32 {
    if let Some(touch) = input.multi_touch() {
        return touch.zoom_delta;
    }
    input
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Zoom(factor) => Some(*factor),
            _ => None,
        })
        .product()
}

/// How many times the bars shown a step of `pixels` leaves: bar spacing grows by up to a tenth,
/// and the bars across the plot are its inverse.
pub(super) fn time_factor(pixels: f64) -> f64 {
    1.0 / (1.0 + STEP_SPACING * (pixels / STEP_PIXELS).clamp(-1.0, 1.0))
}

/// How many times the price range a step of `pixels` leaves, for a pointer `above_bottom` points
/// over the bottom of a scale `height` points tall. The nearer the bottom, the faster.
pub(super) fn price_factor(pixels: f64, above_bottom: f32, height: f32) -> f64 {
    let from =
        f64::from(above_bottom.max(0.0)) + PRICE_DRAG_PADDING * f64::from((height - 1.0).max(0.0));
    let to = from + PRICE_DRAG_PER_PIXEL * pixels;
    if to <= 0.0 {
        return 2.0;
    }
    (from / to).clamp(0.5, 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{TouchPhase, Vec2};

    fn wheel(unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) -> Event {
        Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            modifiers,
            source: eframe::egui::MouseWheelSource::Unknown,
        }
    }

    const LINES: Lines = Lines {
        vertical: || 40.0,
        sideways: || 100.0,
    };

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    /// Bar spacing after one event, from 10, as read on tradingview.com.
    #[test]
    fn the_bar_spacing_follows_tradingview() {
        for (pixels, spacing) in [
            (1.0, 10.01),
            (4.000244, 10.040_002),
            (50.0, 10.5),
            (100.0, 11.0),
            (500.0, 11.0),
            (-4.000244, 9.959_998),
            (-120.0, 9.0),
        ] {
            let after = 10.0 / time_factor(pixels);
            assert!(close(after, spacing), "{pixels}: {after}");
        }
    }

    /// The price span after one event, over a 347 point scale whose bottom is at y 389.
    #[test]
    fn the_price_range_follows_tradingview() {
        for (y, pixels, ratio) in [
            (80.0, 100.0, 0.961_851_5),
            (150.0, 100.0, 0.953_589_1),
            (150.0, 300.0, 0.872_593_4),
            (150.0, -100.0, 1.051_159_6),
            (250.0, 50.0, 0.965_229_5),
        ] {
            let factor = price_factor(pixels, 389.0 - y, 347.0);
            assert!((factor - ratio).abs() < 1e-4, "{y} {pixels}: {factor}");
        }
    }

    #[test]
    fn a_line_is_the_size_it_is_given() {
        let events = [wheel(
            MouseWheelUnit::Line,
            Vec2::new(0.0, 0.1),
            Modifiers::NONE,
        )];
        let found = read(&events, Modifiers::COMMAND, LINES).steps;
        assert_eq!(found.len(), 1);
        assert!(close(found[0].pixels, 4.0));
        assert!(!found[0].about_pointer);
        let none = Lines {
            vertical: || 0.0,
            sideways: || 0.0,
        };
        assert!(read(&events, Modifiers::COMMAND, none).steps.is_empty());
    }

    /// Sideways and shifted events scroll, at 80 points for 100 pixels, and do not zoom.
    #[test]
    fn sideways_and_shifted_events_scroll() {
        let events = [
            wheel(MouseWheelUnit::Point, Vec2::new(10.0, 3.0), Modifiers::NONE),
            wheel(MouseWheelUnit::Line, Vec2::new(0.5, 0.0), Modifiers::NONE),
            wheel(MouseWheelUnit::Line, Vec2::new(0.0, 1.0), Modifiers::SHIFT),
        ];
        let found = read(&events, Modifiers::COMMAND, LINES);
        assert!(found.steps.is_empty());
        assert_eq!(found.pan, 8.0 + 40.0 + 32.0);
    }

    #[test]
    fn the_zoom_modifier_zooms_about_the_pointer() {
        let events = [
            wheel(
                MouseWheelUnit::Point,
                Vec2::new(0.0, 9.0),
                Modifiers::COMMAND,
            ),
            wheel(
                MouseWheelUnit::Point,
                Vec2::new(9.0, 0.0),
                Modifiers::COMMAND,
            ),
        ];
        let found = read(&events, Modifiers::COMMAND, LINES);
        assert_eq!(found.steps.len(), 1);
        assert!(found.steps[0].about_pointer);
        assert_eq!(found.pan, 0.0);
    }
}
