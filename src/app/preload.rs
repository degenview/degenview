//! Fetching the Favorites ahead of being asked for (see `service::preload`).

use super::DegenViewApp;
use degenview_market_core::lock::lock;
use eframe::egui;

impl DegenViewApp {
    /// Keeps the Favorites fetched at the timeframe of the chart in use. Called each frame.
    pub(super) fn tick_preload(&mut self, ctx: &egui::Context) {
        let Some(timeframe) = self.tabs.active_chart_timeframe() else {
            return;
        };
        self.preloader
            .want(lock(&self.watchlist).favorite_markets(), timeframe);
        self.preloader.run(&self.series_cache, &ctx.into());
    }
}
