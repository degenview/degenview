use super::DegenViewApp;
use super::tabs::TabContent;
use crate::service::alert::macos_notifications;
use crate::service::sound::SystemSounder;
use eframe::egui;
use std::sync::Arc;
use std::time::Instant;

impl DegenViewApp {
    /// Keeps quotes coming for the market each chart tab shows, and repaints the tab windows
    /// when any quote moved. One owner asks for all of them, however many tabs and windows
    /// there are: the coordinator merges demand by market, so a market a sidebar, an alert or a
    /// portfolio card already follows costs nothing more. Unlike a sidebar's lease it does not
    /// lapse, so a tab in the background keeps its price.
    /// Tells the user what happened to their live orders: a short message at the foot of the
    /// focused tab and a system notification. Each notice arrives once (the broker crate's book
    /// deduplicates replayed messages) and none for the orders already open when a connection
    /// starts.
    pub(super) fn tick_broker_notices(&mut self) {
        let notices = self.broker_host.drain_notices();
        if notices.is_empty() {
            return;
        }
        let focused = self.tabs.focused_tab();
        for (broker, notice) in notices {
            let prefs = self.broker_host.prefs(broker);
            if !prefs.notify {
                continue;
            }
            let name = degenview_brokers::registry::by_id(broker)
                .map_or(broker.as_str(), |b| b.descriptor().display_name);
            let spec = self
                .broker_host
                .snapshot(broker)
                .and_then(|snapshot| snapshot.product(&notice.order.product).cloned());
            let text = crate::model::broker::ticket::notice_text(&notice, name, spec.as_ref());
            for slot in self.tabs.slots() {
                if slot.id() != focused {
                    continue;
                }
                if let Ok(mut content) = slot.content.lock()
                    && let TabContent::Chart(workspace) = &mut *content
                {
                    workspace.announce(format!("{}: {}", text.title, text.body), text.error);
                }
            }
            macos_notifications::notify_async(
                Arc::clone(&self.notifier),
                crate::model::alert::notification::NotificationContent {
                    title: text.title,
                    body: text.body,
                    identifier: text.identifier,
                    sound: false,
                    user_info: Vec::new(),
                },
                |_, _| {},
            );
        }
    }

    /// Prices the paper orders and positions of markets no chart on screen shows, so one placed
    /// from a tab that is hidden now, or over MCP, is watched all the same.
    pub(super) fn tick_paper_quotes(&mut self) {
        let mut paper = degenview_market_core::lock::lock(&self.paper);
        self.paper_quotes.tick(&mut paper, crate::clock::now_ms());
    }

    /// Plays the fill sound for paper orders this Mac filled since the last frame. A burst of fills
    /// is one sound, and one the user muted is none.
    pub(super) fn tick_paper_sound(&self) {
        degenview_market_core::lock::lock(&self.paper).announce_fills(&SystemSounder);
    }

    /// Quits, but first lets each Pine Studio window ask about its unsaved scripts, one window
    /// at a time. Closing the hidden root window ends the app through the same exit path ⌘Q
    /// always took, so the session is saved first.
    /// Saves the editor's themes a moment after they last changed, and picks up a font that has
    /// been read. The store is held only for the write.
    pub(super) fn tick_themes(&self) {
        if let Ok(store) = self.store.lock() {
            self.editor_themes.tick(&store, Instant::now());
            self.app_themes.tick(&store, Instant::now());
        }
    }

    /// Carries saved Pine scripts to the open charts that run them.
    pub(super) fn tick_saved_scripts(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        for saved in crate::store::scripts::saved::take() {
            self.tabs
                .each_chart(|workspace| changed |= workspace.script_saved(&saved));
        }
        if changed {
            self.tabs.repaint_windows(ctx);
        }
    }

    /// Applies what iCloud Sync fetched and reloads the stores this app holds in memory.
    pub(super) fn tick_sync(&mut self, ctx: &egui::Context) {
        // Script files change outside the database: tell sync when the library or the text being
        // typed changes.
        let mut unsaved = std::collections::HashSet::new();
        let mut signature = 0u64;
        for slot in self.tabs.slots() {
            if let Ok(content) = slot.content.try_lock()
                && let TabContent::Pine(manager) = &*content
            {
                signature ^= manager.library_signature();
                unsaved.extend(manager.open_unsaved_id());
            }
        }
        if signature != self.script_signature {
            self.script_signature = signature;
            self.sync.note_scripts_changed();
        }
        self.sync.set_unsaved_scripts(unsaved);
        let reports = self.sync.tick();
        if !reports.is_empty() {
            // A script, or an older build's list of script stars, may just have arrived.
            adopt_script_favorites(&self.store);
        }
        for report in reports {
            if (report.tables.contains("watchlist")
                || report.settings.contains("watchlist.flags")
                || report.settings.contains("watchlist.symbolDisplay"))
                && let Ok(mut watchlist) = self.watchlist.lock()
            {
                watchlist.reload();
            }
            if report.tables.contains("saved_view") {
                self.tabs
                    .each_chart(|workspace| workspace.merge_stored_layout());
            }
            if report.tables.contains("paper_account")
                && let Ok(mut paper) = self.paper.lock()
            {
                paper.reload();
            }
            if (report.tables.contains("portfolio")
                || report.tables.contains("portfolio_transaction"))
                && let Ok(mut portfolio) = self.portfolio.lock()
            {
                portfolio.reload();
            }
            if (report.tables.contains("editor_theme")
                || report
                    .settings
                    .contains(crate::model::editor_theme::prefs::KEY))
                && let Ok(store) = self.store.lock()
            {
                self.editor_themes.reload(&store);
            }
            if (report.tables.contains("app_theme")
                || report.settings.contains(crate::ui::theme::THEME_KEY)
                || report.settings.contains(crate::model::app_theme::SLOTS_KEY))
                && let Ok(store) = self.store.lock()
            {
                self.app_themes.reload(&store);
            }
            ctx.request_repaint();
        }
    }
}

/// Moves script stars an earlier build kept in the indicator picker's favorites onto the scripts.
pub(super) fn adopt_script_favorites(store: &crate::store::SharedStore) {
    if let Some(mut scripts) = crate::store::scripts::ScriptStore::default_location()
        && let Ok(store) = store.lock()
    {
        let _ = store.adopt_script_favorites(&mut scripts);
    }
}
