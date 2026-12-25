use super::{DegenViewApp, tabs::TabContent};
use crate::host::backup::{Command, Completion};
use crate::i18n::tr;
use crate::store::backup::Error;
use degenview_market_core::lock::lock;
use eframe::egui;

pub(super) fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-portable-backup")
}

impl DegenViewApp {
    pub(super) fn tick_backup(&mut self, ctx: &egui::Context) {
        if let Some(completion) = self.backup.poll() {
            match completion {
                Completion::Restart => {
                    self.restart_after_backup(ctx);
                    return;
                }
                Completion::Updated => {
                    ctx.request_repaint_of(viewport());
                    ctx.request_repaint_of(super::window::settings_viewport_id());
                    self.tabs.repaint_windows(ctx);
                }
            }
        }
        if let Some(command) = self.backup.take_request() {
            if matches!(command, Command::Restart) {
                self.restart_after_backup(ctx);
                return;
            }
            let flush = !matches!(command, Command::Choose);
            if flush && let Err(error) = self.flush_backup_edits() {
                self.backup.failed(error);
                ctx.request_repaint_of(viewport());
            } else {
                self.backup.start(ctx, self.store.clone(), command);
                self.tabs.repaint_windows(ctx);
                ctx.request_repaint_of(super::window::settings_viewport_id());
            }
        }
        if lock(&self.backup.view).open && !self.backup_exiting {
            let view = self.backup.view.clone();
            let builder = crate::ui::window::chrome::branded(
                egui::ViewportBuilder::default()
                    .with_title(tr!("Portable backup"))
                    .with_inner_size([570.0, 620.0])
                    .with_min_inner_size([380.0, 360.0]),
            );
            ctx.show_viewport_deferred(viewport(), builder, move |ui, _| {
                let mut view = lock(&view);
                crate::ui::settings::backup::show(ui, &mut view);
                if view.needs_root() {
                    ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
                }
            });
        }
    }

    fn flush_backup_edits(&mut self) -> Result<(), Error> {
        if !self.editor_themes.flush_for_backup(&lock(&self.store))
            || !self.app_themes.flush_for_backup(&lock(&self.store))
        {
            return Err(Error::Content);
        }
        for tab in self.tabs.slots() {
            match &mut *lock(&tab.content) {
                TabContent::Chart(workspace) => {
                    if !workspace.flush_autosave() {
                        return Err(Error::Content);
                    }
                }
                TabContent::Pine(pine) => pine.flush_backup_draft().map_err(|_| Error::Content)?,
                _ => {}
            }
        }
        if !self.save_session() {
            return Err(Error::Content);
        }
        Ok(())
    }

    fn restart_after_backup(&mut self, ctx: &egui::Context) {
        self.backup_exiting = true;
        self.updates.disarm_relaunch();
        self.reopen_on_exit = true;
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
    }
}
