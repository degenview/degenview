pub mod alert;
pub mod broker;
pub mod depth;
pub mod editor_theme;
pub mod language;
pub mod lease_map;
pub mod liquidation;
pub mod mcp;
pub mod memo;
pub mod paper;
pub mod pine;
pub mod portfolio;
pub mod settings;
pub mod snapshot;
pub mod sync;
pub mod tab;
pub mod taker_flow;
pub mod trading;
pub mod tradingview;
pub mod update;

use crate::service::notify::Notify;
use eframe::egui;

/// What a feed or a job calls when it has something to show: asks `ctx` for another frame.
impl From<&egui::Context> for Notify {
    fn from(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        Notify::new(move || ctx.request_repaint())
    }
}
