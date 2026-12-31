use super::DegenViewApp;

use super::tabs::TabContent;
use crate::pine_studio::PineStudio;
use degenview_market_core::lock::lock;
use eframe::egui;

impl DegenViewApp {
    /// The focused chart tab's open Pine editor, for the Edit menu.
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
                TabContent::Portfolio(_) => None,
            };
        }
        None
    }

    /// View ▸ Pine Editor: the editor of the focused chart tab, else of the first one, else of a
    /// new one.
    pub(super) fn open_pine_editor(&mut self, ctx: &egui::Context) {
        let focused = self.tabs.focused_tab();
        let is_chart = |content: &TabContent| matches!(content, TabContent::Chart(_));
        let target = self
            .tabs
            .find(|content| is_chart(content) && content.id() == focused)
            .or_else(|| self.tabs.find(is_chart))
            .unwrap_or_else(|| {
                let window = self.tabs.windows().focused_window();
                self.add_tab(window)
            });
        self.tabs.each_chart(|workspace| {
            if workspace.id() == target {
                workspace.open_code_editor();
            }
        });
        self.tabs.show(ctx, target);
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
