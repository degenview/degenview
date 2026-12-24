//! Whose a press on the plot is, between the chart and what is drawn over it.

use eframe::egui::{self, Rect};

/// The claim of something drawn over the plot (the event markers, the legend, the price axis's
/// plus button) on the pointer.
///
/// A press belongs to what it was made on until its release has been seen, wherever it is dragged:
/// where a drag ends never counts, or a drawing dragged over the thing would be dropped there.
#[derive(Default)]
pub(super) struct PressClaim {
    /// Whether the press being held was made on it.
    press: Option<bool>,
}

impl PressClaim {
    /// Whether the pointer is this thing's, which lies at `areas`: from a press made on it until
    /// the release, and with no button down while it rests on it.
    pub(super) fn holds(&mut self, ctx: &egui::Context, areas: &[Rect]) -> bool {
        let (pressed, down, released, at) = ctx.input(|input| {
            let pointer = &input.pointer;
            (
                pointer.any_pressed(),
                pointer.any_down(),
                pointer.any_released(),
                pointer.press_origin().or_else(|| pointer.latest_pos()),
            )
        });
        let on_it = at.is_some_and(|at| areas.iter().any(|area| area.contains(at)));
        if pressed {
            self.press = Some(on_it);
        }
        match self.press {
            Some(own) if down || released => own,
            _ => {
                self.press = None;
                !down && on_it
            }
        }
    }
}
