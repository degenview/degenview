//! Window chrome, the tab strip, tab-link menu, the update indicator and the sheet it opens.

pub mod chrome;
pub mod corners;
pub mod tab_bar;
pub mod tab_link_menu;
pub mod update_indicator;
pub mod update_sheet;

use eframe::egui;

/// Asks every open window for a frame, for a change they all show. `Context::request_repaint`
/// wakes only the window being drawn, or the main one outside a frame: another would show the
/// change once the pointer moved over it.
pub fn repaint_all(ctx: &egui::Context) {
    ctx.request_repaint();
    let open: Vec<_> = ctx.input(|input| input.raw.viewports.keys().copied().collect());
    for window in open {
        ctx.request_repaint_of(window);
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use eframe::egui::{self, ViewportId};
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    /// A context with two windows open, and which of them were asked for a frame since they drew.
    pub(crate) struct TwoWindows {
        pub ctx: egui::Context,
        asked: Arc<Mutex<HashSet<ViewportId>>>,
    }

    impl TwoWindows {
        pub fn open() -> Self {
            let windows = Self {
                ctx: egui::Context::default(),
                asked: Arc::default(),
            };
            let seen = Arc::clone(&windows.asked);
            // Without this egui draws the second window inside the first.
            windows.ctx.set_embed_viewports(false);
            windows.ctx.set_request_repaint_callback(move |info| {
                seen.lock().expect("asked").insert(info.viewport_id);
            });
            windows.draw();
            windows
        }

        /// Draws both windows until every request made so far is met: egui gives each two frames.
        pub fn draw(&self) {
            for id in [ViewportId::ROOT, Self::second()].repeat(3) {
                let input = egui::RawInput {
                    viewport_id: id,
                    viewports: [ViewportId::ROOT, Self::second()]
                        .into_iter()
                        .map(|id| (id, egui::ViewportInfo::default()))
                        .collect(),
                    ..Default::default()
                };
                // Nothing paints here, and egui insists that textures are taken.
                let mut drawn = self.ctx.run_ui(input, |ui| {
                    if id == ViewportId::ROOT {
                        // egui forgets a window that the main one no longer shows.
                        let window = egui::ViewportBuilder::default();
                        ui.ctx()
                            .show_viewport_deferred(Self::second(), window, |_, _| {});
                    }
                });
                drawn.textures_delta.clear();
            }
            self.asked.lock().expect("asked").clear();
        }

        fn second() -> ViewportId {
            ViewportId::from_hash_of("a second window")
        }

        pub fn second_was_asked(&self) -> bool {
            self.asked.lock().expect("asked").contains(&Self::second())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::TwoWindows;

    #[test]
    fn a_frame_is_asked_of_every_open_window() {
        let windows = TwoWindows::open();
        windows.ctx.request_repaint();
        assert!(!windows.second_was_asked(), "egui wakes one window");
        super::repaint_all(&windows.ctx);
        assert!(windows.second_was_asked());
    }
}
