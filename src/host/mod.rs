pub mod alert;
pub mod app_theme;
pub mod broker;
pub mod calendar;
pub mod custom;
pub mod depth;
pub mod doji;
pub mod editor_theme;
pub mod fundamentals;
pub mod language;
pub mod lease_map;
pub mod liquidation;
pub mod mcp;
pub mod memo;
pub mod paper;
pub mod pine;
pub mod portfolio;
pub mod settings;
pub mod setup;
pub mod snapshot;
pub mod sync;
pub mod tab;
pub mod taker_flow;
pub mod trading;
pub mod tradingview;
pub mod update;

use crate::service::notify::Notify;
use eframe::egui;

/// What a feed or a job calls when it has something to show: asks for a frame of the window it was
/// made in, which is the one that asked, and of the main window.
///
/// A thread must not call `Context::request_repaint` itself. It names no window: it wakes whichever
/// one egui happens to be drawing, else the main one, so a window of its own, like Settings or
/// Alerts, showed an answer only at its next input.
impl From<&egui::Context> for Notify {
    fn from(ctx: &egui::Context) -> Self {
        let window = ctx.viewport_id();
        let ctx = ctx.clone();
        Notify::new(move || wake(&ctx, window))
    }
}

/// Asks for a frame of the main window, and of `window` while it is open. Asking for a frame of a
/// closed window can have egui make it again.
pub fn wake(ctx: &egui::Context, window: egui::ViewportId) {
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    // Being drawn right now (its first frame is not counted yet), or drawn before and not closed.
    let open = ctx.viewport_id() == window || ctx.cumulative_pass_nr_for(window) > 0;
    if open && window != egui::ViewportId::ROOT {
        ctx.request_repaint_of(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::ViewportId;

    const MAIN: ViewportId = ViewportId::ROOT;

    fn second() -> ViewportId {
        ViewportId::from_hash_of("a second window")
    }

    /// Runs a frame of `window`, with `during` in it. The main one shows the second while `open`.
    fn frame(ctx: &egui::Context, window: ViewportId, open: bool, during: impl Fn(&egui::Context)) {
        let input = egui::RawInput {
            viewport_id: window,
            viewports: [MAIN, second()]
                .into_iter()
                .map(|id| (id, egui::ViewportInfo::default()))
                .collect(),
            ..Default::default()
        };
        let mut drawn = ctx.run_ui(input, |ui| {
            if window == MAIN && open {
                let builder = egui::ViewportBuilder::default();
                ui.ctx()
                    .show_viewport_deferred(second(), builder, |_, _| {});
            }
            during(ui.ctx());
        });
        // Nothing paints here, and egui insists that textures are taken.
        drawn.textures_delta.clear();
    }

    /// Frames until every request made so far is met: egui answers each with two.
    fn rest(ctx: &egui::Context, open: bool) {
        for _ in 0..3 {
            frame(ctx, MAIN, open, |_| {});
            if open {
                frame(ctx, second(), open, |_| {});
            }
        }
        assert_eq!(asked(ctx), [false, false]);
    }

    /// Whether the main window and the second were asked for a frame.
    fn asked(ctx: &egui::Context) -> [bool; 2] {
        [MAIN, second()].map(|id| ctx.has_requested_repaint_for(&id))
    }

    fn finish_on_a_job_thread(notify: Notify) {
        std::thread::spawn(move || notify.notify())
            .join()
            .expect("the job ends");
    }

    /// The Notify of a job started while `window` draws.
    fn started_in(ctx: &egui::Context, window: ViewportId) -> Notify {
        let started = std::cell::RefCell::new(None);
        frame(ctx, window, true, |ctx| {
            started.replace(Some(Notify::from(ctx)));
        });
        started.into_inner().expect("the window drew")
    }

    fn two_windows() -> egui::Context {
        let ctx = egui::Context::default();
        // Without this egui draws the second window inside the first.
        ctx.set_embed_viewports(false);
        rest(&ctx, true);
        ctx
    }

    #[test]
    fn a_job_wakes_the_window_that_started_it_and_the_main_one() {
        let ctx = two_windows();
        let notify = started_in(&ctx, second());
        rest(&ctx, true);
        finish_on_a_job_thread(notify);
        assert_eq!(asked(&ctx), [true, true]);

        let notify = started_in(&ctx, MAIN);
        rest(&ctx, true);
        finish_on_a_job_thread(notify);
        assert_eq!(asked(&ctx), [true, false]);
    }

    #[test]
    fn a_job_that_ends_while_a_window_first_draws_still_wakes_it() {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        frame(&ctx, MAIN, true, |_| {});
        frame(&ctx, second(), true, |ctx| {
            finish_on_a_job_thread(Notify::from(ctx));
            assert!(ctx.has_requested_repaint_for(&second()));
        });
    }

    #[test]
    fn a_job_does_not_ask_for_a_window_that_closed() {
        let ctx = two_windows();
        let notify = started_in(&ctx, second());
        rest(&ctx, false);
        finish_on_a_job_thread(notify);
        assert_eq!(asked(&ctx), [true, false]);
    }
}
