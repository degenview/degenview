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
pub mod volume_profile;

use crate::service::notify::Notify;
use eframe::egui;

/// What a feed or a job calls when it has something to show: asks `ctx` for another frame.
impl From<&egui::Context> for Notify {
    fn from(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        Notify::new(move || ctx.request_repaint())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_notify_built_from_a_context_asks_it_for_a_frame_from_a_job_thread() {
        let ctx = egui::Context::default();
        let repaints = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&repaints);
        ctx.set_request_repaint_callback(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let notify = Notify::from(&ctx);
        assert_eq!(repaints.load(Ordering::SeqCst), 0);
        std::thread::spawn(move || notify.notify())
            .join()
            .expect("the job ends");
        assert_eq!(repaints.load(Ordering::SeqCst), 1);
    }
}
