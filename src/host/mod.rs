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
pub mod news;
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

/// What a job calls when it has its answer: asks for a frame of the window it was made in, which
/// is the one that asked, and of the main window. A feed or a worker that stays takes
/// [`main_window_notify`].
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

/// For a feed or a worker that lives as long as what it feeds. Its tab can move to another window
/// or be hidden, so the window it was opened in may not be the one that shows it: it wakes the main
/// window alone. A window showing live data redraws on its own timer as well.
pub fn main_window_notify(ctx: &egui::Context) -> Notify {
    let ctx = ctx.clone();
    Notify::new(move || wake(&ctx, egui::ViewportId::ROOT))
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

/// Asks for a frame of every open window, for a change they all show, like the themes.
/// `Context::request_repaint` names one window: the others showed the change only at their next
/// input.
pub fn wake_all(ctx: &egui::Context) {
    let windows: Vec<_> = ctx.input(|input| input.raw.viewports.keys().copied().collect());
    for window in windows {
        wake(ctx, window);
    }
}

/// A context with two windows, to see which of them a wake reaches.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use egui::ViewportId;

    pub(crate) const MAIN: ViewportId = ViewportId::ROOT;

    pub(crate) fn second() -> ViewportId {
        ViewportId::from_hash_of("a second window")
    }

    /// Runs a frame of `window`, with `during` in it. The main one shows the second while `open`.
    pub(crate) fn frame(
        ctx: &egui::Context,
        window: ViewportId,
        open: bool,
        during: impl Fn(&egui::Context),
    ) {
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
    pub(crate) fn rest(ctx: &egui::Context, open: bool) {
        for _ in 0..3 {
            frame(ctx, MAIN, open, |_| {});
            if open {
                frame(ctx, second(), open, |_| {});
            }
        }
        assert_eq!(asked(ctx), [false, false]);
    }

    /// Whether the main window and the second were asked for a frame.
    pub(crate) fn asked(ctx: &egui::Context) -> [bool; 2] {
        [MAIN, second()].map(|id| ctx.has_requested_repaint_for(&id))
    }

    pub(crate) fn finish_on_a_job_thread(notify: Notify) {
        std::thread::spawn(move || notify.notify())
            .join()
            .expect("the job ends");
    }

    /// The Notify of a job started while `window` draws.
    pub(crate) fn started_in(ctx: &egui::Context, window: ViewportId) -> Notify {
        let started = std::cell::RefCell::new(None);
        frame(ctx, window, true, |ctx| {
            started.replace(Some(Notify::from(ctx)));
        });
        started.into_inner().expect("the window drew")
    }

    pub(crate) fn two_windows() -> egui::Context {
        let ctx = egui::Context::default();
        // Without this egui draws the second window inside the first.
        ctx.set_embed_viewports(false);
        rest(&ctx, true);
        ctx
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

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
    fn a_worker_that_stays_wakes_only_the_main_window() {
        let ctx = two_windows();
        let notify = std::cell::RefCell::new(None);
        frame(&ctx, second(), true, |ctx| {
            notify.replace(Some(main_window_notify(ctx)));
        });
        rest(&ctx, true);
        finish_on_a_job_thread(notify.into_inner().expect("the window drew"));
        assert_eq!(asked(&ctx), [true, false]);
    }

    #[test]
    fn a_change_that_every_window_shows_wakes_all_that_are_open() {
        let ctx = two_windows();
        wake_all(&ctx);
        assert_eq!(asked(&ctx), [true, true]);

        // A window that closed is still in the input of a frame not drawn since.
        rest(&ctx, false);
        wake_all(&ctx);
        assert_eq!(asked(&ctx), [true, false]);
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
