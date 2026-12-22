//! The Settings window as egui knows it: a viewport of its own, drawn apart from the main window.
//! `request_repaint` on a worker thread, where no window is being drawn, means the main window
//! alone, so an answer for a Settings page has to wake Settings by name, or the page shows it only
//! at its next input. Everything that works in the background for a page goes through [`wake`].

use crate::service::notify::Notify;
use eframe::egui;

pub fn id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-settings")
}

fn open_id() -> egui::Id {
    egui::Id::unique("settings_window_open")
}

/// Records whether the window is open. The main window says so each frame, before it shows it.
pub fn set_open(ctx: &egui::Context, open: bool) {
    ctx.data_mut(|data| data.insert_temp(open_id(), open));
}

/// Asks for another frame of the main window, and of Settings while it is open. Asking for a frame
/// of a closed window would have egui make it again.
pub fn wake(ctx: &egui::Context) {
    ctx.request_repaint_of(egui::ViewportId::ROOT);
    if ctx.data(|data| data.get_temp(open_id())) == Some(true) {
        ctx.request_repaint_of(id());
    }
}

/// [`wake`], for a job to call when it has an answer.
pub fn notify(ctx: &egui::Context) -> Notify {
    let ctx = ctx.clone();
    Notify::new(move || wake(&ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn woken_from_a_job_thread(ctx: &egui::Context) -> Vec<egui::ViewportId> {
        let woken = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&woken);
        ctx.set_request_repaint_callback(move |info| {
            record.lock().expect("not poisoned").push(info.viewport_id);
        });
        let notify = notify(ctx);
        std::thread::spawn(move || notify.notify())
            .join()
            .expect("the job ends");
        let woken = woken.lock().expect("not poisoned");
        woken.clone()
    }

    #[test]
    fn a_job_wakes_the_main_window_and_the_open_settings_window() {
        let ctx = egui::Context::default();
        set_open(&ctx, true);
        assert_eq!(
            woken_from_a_job_thread(&ctx),
            [egui::ViewportId::ROOT, id()]
        );
    }

    #[test]
    fn a_closed_settings_window_is_not_woken() {
        let ctx = egui::Context::default();
        assert_eq!(woken_from_a_job_thread(&ctx), [egui::ViewportId::ROOT]);
        let ctx = egui::Context::default();
        set_open(&ctx, true);
        set_open(&ctx, false);
        assert_eq!(woken_from_a_job_thread(&ctx), [egui::ViewportId::ROOT]);
    }
}
