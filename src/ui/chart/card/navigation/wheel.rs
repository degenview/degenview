//! How far a wheel zooms, measured on tradingview.com.
//!
//! TradingView reads a wheel event in browser pixels. Over the chart, 100 of them change the bar
//! spacing by a tenth and anything beyond 100 in one event counts as 100; fewer count in
//! proportion. Over the price axis a wheel is a drag of the price scale by 0.15 of the pixels.

use eframe::egui::{Event, InputState, Modifiers, MouseWheelUnit};

/// The pixels a browser gives one line of a wheel that reports lines. On macOS a slow notch is a
/// tenth of a line, so it arrives as 4 pixels; elsewhere a notch is one line and a full step.
const LINE_PIXELS: f32 = if cfg!(target_os = "macos") {
    40.0
} else {
    100.0
};
const PAGE_PIXELS: f32 = 120.0;
/// The pixels of one full step, and the share of the bar spacing it changes.
const STEP_PIXELS: f64 = 100.0;
const STEP_SPACING: f64 = 0.1;
/// The points a price scale is dragged for each wheel pixel.
const PRICE_DRAG_PER_PIXEL: f64 = 0.15;
/// The share of the scale's height a price drag adds to the distance it is measured from.
const PRICE_DRAG_PADDING: f64 = 0.2;

/// One wheel event that zooms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Step {
    /// Browser pixels, positive for wheeling up (zooming in).
    pub pixels: f64,
    /// Ctrl/⌘ was held: the zoom keeps the bar under the pointer.
    pub about_pointer: bool,
}

/// The frame's zooming wheel events. A mostly sideways one scrolls instead, as does one with
/// Shift held.
pub(super) fn steps(events: &[Event], zoom_modifier: Modifiers) -> Vec<Step> {
    events
        .iter()
        .filter_map(|event| {
            let Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } = event
            else {
                return None;
            };
            let vertical = if modifiers.alt {
                delta.x + delta.y
            } else if modifiers.shift || delta.x.abs() > delta.y.abs() {
                return None;
            } else {
                delta.y
            };
            let scale = match unit {
                MouseWheelUnit::Point => 1.0,
                MouseWheelUnit::Line => LINE_PIXELS,
                MouseWheelUnit::Page => PAGE_PIXELS,
            };
            let pixels = f64::from(vertical * scale);
            (pixels != 0.0 && pixels.is_finite()).then(|| Step {
                pixels,
                about_pointer: modifiers.matches_any(zoom_modifier),
            })
        })
        .collect()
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
        }
    }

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
    fn a_line_is_what_a_browser_makes_of_it() {
        // winit on macOS reports a slow notch as a tenth of a line.
        let notch = if cfg!(target_os = "macos") { 0.1 } else { 1.0 };
        let pixels = if cfg!(target_os = "macos") {
            4.0
        } else {
            100.0
        };
        let events = [wheel(
            MouseWheelUnit::Line,
            Vec2::new(0.0, notch),
            Modifiers::NONE,
        )];
        let found = steps(&events, Modifiers::COMMAND);
        assert_eq!(found.len(), 1);
        assert!(close(found[0].pixels, pixels));
        assert!(!found[0].about_pointer);
    }

    #[test]
    fn sideways_and_shifted_events_do_not_zoom() {
        let events = [
            wheel(MouseWheelUnit::Point, Vec2::new(9.0, 3.0), Modifiers::NONE),
            wheel(MouseWheelUnit::Point, Vec2::new(0.0, 9.0), Modifiers::SHIFT),
        ];
        assert!(steps(&events, Modifiers::COMMAND).is_empty());
    }

    #[test]
    fn the_zoom_modifier_zooms_about_the_pointer() {
        let events = [wheel(
            MouseWheelUnit::Point,
            Vec2::new(0.0, 9.0),
            Modifiers::COMMAND,
        )];
        assert!(steps(&events, Modifiers::COMMAND)[0].about_pointer);
    }
}
