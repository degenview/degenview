//! Opening the Settings window.

use super::DegenViewApp;
use super::window::raise_viewport;
use crate::host::settings::{SettingsHost, SettingsPage};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::Mutex;

pub(super) use crate::host::settings::viewport_id as settings_viewport_id;

/// Opens Settings, on `page` if one is asked for. A window that is already open is raised, since
/// it may be hidden behind the tab windows.
pub(super) fn open_settings(
    host: &Mutex<SettingsHost>,
    ctx: &egui::Context,
    page: Option<SettingsPage>,
) {
    let mut host = lock(host);
    let was_open = host.is_open();
    match page {
        Some(page) => host.open_page(page),
        None => host.set_open(true),
    }
    if was_open {
        raise_viewport(ctx, settings_viewport_id());
    }
}

impl DegenViewApp {
    /// Opens Settings, on `page` if one is asked for: from the macOS menu, the strip's button and
    /// Ctrl+, elsewhere, or the part of the app that leads to that page.
    pub(super) fn open_settings(&self, ctx: &egui::Context, page: Option<SettingsPage>) {
        open_settings(&self.settings_host, ctx, page);
    }
}
