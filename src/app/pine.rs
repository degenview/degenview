use super::DegenViewApp;

use super::tabs::TabContent;
use super::tabs::TabSlot;
use crate::pine_studio::PineStudio;
use degenview_market_core::lock::lock;
use eframe::egui;

impl DegenViewApp {
    /// The focused tab's Pine editor (the Pine Studio, or a chart tab's open panel), for the
    /// Edit menu.
    pub(super) fn with_focused_pine_studio<R>(
        &self,
        f: impl FnOnce(&mut PineStudio) -> R,
    ) -> Option<R> {
        let focused = self.tabs.focused_tab();
        for tab in self.tabs.slots() {
            let Ok(mut content) = tab.content.lock() else {
                continue;
            };
            if content.id() != focused {
                continue;
            }
            return match &mut *content {
                TabContent::Chart(workspace) => workspace.shown_code_editor_mut().map(f),
                TabContent::Pine(pine) => Some(f(pine)),
                TabContent::Portfolio(_) => None,
            };
        }
        None
    }

    pub(super) fn open_pine(&mut self, ctx: &egui::Context) {
        if let Some(id) = self
            .tabs
            .find(|content| matches!(content, TabContent::Pine(_)))
        {
            self.tabs.show(ctx, id);
            return;
        }

        let id = self.tabs.allocate_id();
        let slot = TabSlot::new(TabContent::Pine(Box::new(PineStudio::new(
            id,
            self.store.clone(),
            self.editor_themes.clone(),
        ))));
        self.tabs.register(slot, None);
    }

    /// Moves the editor docked in chart tab `tab` into the Pine Studio tab, unsaved typing and
    /// undo history included.
    pub(super) fn move_pine_editor(&mut self, ctx: &egui::Context, tab: u64, new_window: bool) {
        let script =
            self.tabs
                .content(tab)
                .and_then(|content| match &mut *content.lock().ok()? {
                    TabContent::Chart(workspace) => workspace.move_code_editor_out(),
                    _ => None,
                });
        self.open_pine(ctx);
        let Some(studio) = self
            .tabs
            .find(|content| matches!(content, TabContent::Pine(_)))
        else {
            return;
        };
        if let Some(script) = script
            && let Some(content) = self.tabs.content(studio)
            && let Ok(mut content) = content.lock()
            && let TabContent::Pine(pine) = &mut *content
        {
            pine.adopt_open(ctx, script);
        }
        if new_window {
            self.tabs.windows().move_to_new_window(studio);
        }
        self.tabs.repaint_windows(ctx);
    }

    /// The first chart tab's focused chart identity, for the Pine integration.
    pub(super) fn focused_pine_target(&self) -> Option<crate::workspace::PineChartTarget> {
        for tab in self.tabs.slots() {
            if let Ok(content) = tab.content.lock()
                && let TabContent::Chart(workspace) = &*content
            {
                return workspace.focused_pine_target();
            }
        }
        None
    }

    /// One-time compatibility check against the restored layout. An unrelated chart opened
    /// later must never silently turn a dormant webhook back on.
    pub(super) fn migrate_pine_alerts(&mut self) {
        if !std::mem::take(&mut self.check_legacy_alerts) {
            return;
        }
        let rows = lock(&self.store).pine_subscriptions_cached();
        if !rows.iter().any(|a| a.snapshot.is_none() && a.is_active()) {
            return;
        }
        let mut charts = Vec::new();
        for tab in self.tabs.slots() {
            if let Ok(content) = tab.content.lock()
                && let TabContent::Chart(workspace) = &*content
            {
                charts.extend(workspace.legacy_alert_charts());
            }
        }
        let confirmed = crate::host::pine::subscription::confirmed_legacy(&rows, &charts);
        let store = self.store.clone();
        crate::service::work_queue::submit(move || {
            use crate::model::alert::pine::{PineAlertSelector, PineAlertSnapshot};
            for row in rows
                .iter()
                .filter(|row| row.snapshot.is_none() && row.is_active())
            {
                if !lock(&store)
                    .begin_pine_alert_migration(row.id)
                    .unwrap_or(false)
                    || !confirmed.contains(&row.id)
                {
                    continue;
                }
                let program = degenview_pine::compiler::compile(
                    &row.source,
                    Default::default(),
                    &crate::store::scripts::registry::LibraryRegistry,
                );
                if !program
                    .alert_capabilities()
                    .supports(PineAlertSelector::LegacyAll)
                {
                    continue;
                }
                let mut migrated = row.clone();
                migrated.snapshot = Some(PineAlertSnapshot {
                    selector: PineAlertSelector::LegacyAll,
                    construction: crate::host::pine::subscription::legacy_origin(row, &charts)
                        .and_then(|c| c.construction),
                    libraries: program.alert_libraries(),
                    revision: 1,
                    desktop: true,
                    sound: true,
                    ..Default::default()
                });
                let _ = lock(&store).migrate_pine_alert(row, &migrated);
            }
        });
    }
}
