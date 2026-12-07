//! The sheet that chooses the Broker page's tables: which are shown, their order, and their names.
//!
//! The draft is the host's views while the sheet is open; each edit is handed back and saved, so a
//! restart keeps it. The built-in tables are the app's presets; this sheet never adds a new kind.

use crate::host::ibkr::IbkrSnapshot;
use crate::i18n::tr;
use crate::model::broker_views::{BrokerViews, ViewId};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, sheet, size};
use crate::ui::theme;
use eframe::egui;

/// What the page keeps between frames while the sheet is open.
#[derive(Default)]
pub(super) struct ViewsState {
    open: bool,
    draft: BrokerViews,
}

impl ViewsState {
    /// Opens the sheet on the views the page is showing now.
    pub(super) fn open(&mut self, snapshot: &IbkrSnapshot) {
        self.open = true;
        self.draft = (*snapshot.views).clone();
    }
}

/// The app's own name for a table, before a rename.
fn default_title(id: ViewId) -> &'static str {
    match id {
        ViewId::Positions => tr!("Current positions"),
        ViewId::SoldOptions => tr!("Options sold"),
        ViewId::Trades => tr!("Past trades"),
        ViewId::OptionFills => tr!("Option fills"),
        ViewId::BondFills => tr!("Bond fills"),
    }
}

/// The sheet, when it is open. Returns the views to save after an edit; Done or Esc closes it.
pub(super) fn show(ctx: &egui::Context, state: &mut ViewsState) -> Option<BrokerViews> {
    if !state.open {
        return None;
    }
    let mut changed = false;
    let mut close = false;
    let (_, escaped) = sheet::show_escapable(
        ctx,
        egui::Id::unique("ibkr-views-sheet"),
        560.0,
        |ui| {
            ui.add_space(24.0);
            sheet::inset(ui, |ui| {
                sheet::header(
                    ui,
                    Icon::Sliders,
                    tr!("Views"),
                    tr!(
                        "Choose which tables the page shows, in what order, and what each is called."
                    ),
                    theme::ACCENT,
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if kit::push_button(ui, None, tr!("Show all"), true).clicked() {
                        for view in &mut state.draft.views {
                            if !view.shown {
                                view.shown = true;
                                changed = true;
                            }
                        }
                    }
                    if kit::push_button(ui, None, tr!("Hide all"), true).clicked() {
                        for view in &mut state.draft.views {
                            if view.shown {
                                view.shown = false;
                                changed = true;
                            }
                        }
                    }
                });
                ui.add_space(8.0);
                kit::divider(ui);
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("ibkr-views")
                    .max_height(340.0)
                    .show(ui, |ui| {
                        let count = state.draft.views.len();
                        let last = count.saturating_sub(1);
                        for index in 0..count {
                            let mut move_up = false;
                            let mut move_down = false;
                            let mut rename = None;
                            {
                                let view = &mut state.draft.views[index];
                                let title = view
                                    .title
                                    .clone()
                                    .unwrap_or_else(|| default_title(view.id).to_owned());
                                ui.horizontal(|ui| {
                                    ui.set_min_height(32.0);
                                    let shown_before = view.shown;
                                    kit::switch(ui, &mut view.shown, &title);
                                    if view.shown != shown_before {
                                        changed = true;
                                    }
                                    let hint = default_title(view.id);
                                    let mut text = view.title.clone().unwrap_or_default();
                                    let id = ui.scope_id().with(("ibkr-view-name", index, view.id));
                                    let response = kit::field_frame(false)
                                        .show(ui, |ui| {
                                            kit::plain_field(
                                                ui,
                                                id,
                                                &mut text,
                                                hint,
                                                size::BODY,
                                                kit::REGULAR,
                                                240.0,
                                            )
                                        })
                                        .inner;
                                    if response.changed() {
                                        rename = Some(if text.trim().is_empty() {
                                            None
                                        } else {
                                            Some(text)
                                        });
                                        changed = true;
                                    }
                                    let up = ui
                                        .add_enabled_ui(index > 0, |ui| {
                                            icons::button(
                                                ui,
                                                Icon::ChevronUp,
                                                22.0,
                                                theme::text_secondary(),
                                                tr!("Move up"),
                                            )
                                        })
                                        .inner
                                        .clicked();
                                    if up {
                                        move_up = true;
                                    }
                                    let down = ui
                                        .add_enabled_ui(index < last, |ui| {
                                            icons::button(
                                                ui,
                                                Icon::ChevronDown,
                                                22.0,
                                                theme::text_secondary(),
                                                tr!("Move down"),
                                            )
                                        })
                                        .inner
                                        .clicked();
                                    if down {
                                        move_down = true;
                                    }
                                });
                            }
                            if let Some(title) = rename {
                                state.draft.views[index].title = title;
                            }
                            if move_up {
                                state.draft.move_up(index);
                            }
                            if move_down {
                                state.draft.move_down(index);
                            }
                        }
                    });
            });
            sheet::footer(ui, |ui| {
                if kit::sheet_button(ui, tr!("Done"), true, true).clicked() {
                    close = true;
                }
            });
        },
    );
    if close || escaped {
        state.open = false;
    }
    changed.then(|| state.draft.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use eframe::egui::vec2;

    #[test]
    fn every_built_in_has_a_name() {
        for id in ViewId::ALL {
            assert!(!default_title(id).is_empty());
        }
    }

    /// The sheet in both themes: `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib
    /// ibkr_views_editor_gallery -- --ignored`.
    #[test]
    #[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib ibkr_views_editor_gallery -- --ignored"]
    fn ibkr_views_editor_gallery() {
        use crate::ui::render_tests::gallery_dir;
        use crate::ui::theme::{AppTheme, apply};
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(900.0, 600.0));
            apply(&screen.ctx, app_theme);
            let mut state = ViewsState {
                open: true,
                draft: BrokerViews::default(),
            };
            let mut output = None;
            for _ in 0..4 {
                output = Some(screen.run(Vec::new(), |ui| {
                    ui.painter()
                        .rect_filled(ui.max_rect(), 0.0, theme::background());
                    show(ui.ctx(), &mut state);
                }));
            }
            if let Some(output) = output
                && gallery_dir().is_some()
            {
                screen.save(&format!("ibkr-views-editor-{name}"), output);
            }
        }
    }
}
