//! The status strip under the code and console: the changed-line counts and notices. Saving is ⌘S
//! or the script menu's Save.

use super::EditorState;
use super::diff::DiffSnapshot;
use crate::i18n::tr_n;
use crate::ui::theme;
use eframe::egui::{self, Align, Rect, RichText, Ui, UiBuilder, Vec2};

/// The changed-line counts and the latest notice, from `lead` past the left end: the room a
/// host's own control takes.
pub(in crate::pine_studio) fn status_bar(
    ui: &mut Ui,
    bar: Rect,
    state: &EditorState,
    changes: &DiffSnapshot,
    lead: f32,
) {
    crate::pine_studio::drawer::bottom_bar::paint(ui, bar);
    let mut room = bar.shrink2(Vec2::new(12.0, 0.0));
    // The host's own control stands at the left end.
    room.min.x += lead;
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    inner.spacing_mut().item_spacing.x = 5.0;
    if !changes.is_clean() {
        let (added, removed) = (changes.lines_added(), changes.lines_removed());
        inner
            .label(
                RichText::new(format!("+{added}"))
                    .size(10.0)
                    .color(theme::editor_diff_added()),
            )
            .on_hover_text(tr_n!(
                added,
                "{count} line added since the last save",
                "{count} lines added since the last save"
            ));
        inner
            .label(
                RichText::new(format!("−{removed}"))
                    .size(10.0)
                    .color(theme::editor_diff_deleted()),
            )
            .on_hover_text(tr_n!(
                removed,
                "{count} line removed since the last save",
                "{count} lines removed since the last save"
            ));
    }
    if let Some((text, at)) = state.notice.as_ref()
        && let Some(left) =
            crate::pine_studio::library::external::NOTICE_FOR.checked_sub(at.elapsed())
    {
        inner.add_space(8.0);
        inner.add(
            egui::Label::new(
                RichText::new(text.as_str())
                    .size(10.0)
                    .color(theme::text_secondary()),
            )
            .truncate(),
        );
        inner.ctx().request_repaint_after(left);
    }
}
