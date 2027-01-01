//! The variables of the frame looked at: a list to filter, fold out and walk with the arrow keys.

use eframe::egui::{
    self, Align, Id, Layout, ScrollArea, Sense, Stroke, Ui, UiBuilder, scroll_area, vec2,
};

use super::tree::{self, Tree};
use super::widgets::{ROW, flat_filter, placeholder};
use super::{Context, PanelUi};
use crate::i18n::tr;
use crate::pine_studio::debug::PanelAction;
use crate::pine_studio::debug::run::{Run, Shown};
use crate::ui::kit;
use crate::ui::theme;

/// "Variables", the frame they are of when it is not the innermost, and the filter.
pub fn header(ui: &mut Ui, shown: Option<&Shown>, filter: &mut String) {
    let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().rect_filled(header, 0.0, theme::ink(6));
    ui.painter().line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, kit::hairline()),
    );
    let mut row = ui.new_child(
        UiBuilder::new()
            .max_rect(header.shrink2(vec2(12.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    row.label(kit::text(
        tr!("Variables").to_uppercase(),
        kit::size::CAPTION + 0.5,
        kit::SEMIBOLD,
        theme::text_secondary(),
    ));
    if let Some(shown) = shown
        && shown.frame != shown.snapshot.frame
        && let Some(frame) = shown.frame_info()
    {
        row.label(kit::text(
            tr!("in {frame}", frame = frame.label),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_tertiary(),
        ));
    }
    row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let id = Id::unique("script-debug-filter");
        flat_filter(ui, id, filter, tr!("Filter variables"), 190.0);
    });
}

/// The variables, or what to say when there are none.
pub(super) fn list(ui: &mut Ui, context: &mut Context<'_>) {
    let Some(shown) = context.view.shown() else {
        placeholder(
            ui,
            tr!("Nothing to inspect"),
            tr!("Variables appear here when the script is stopped at a breakpoint or a step."),
        );
        return;
    };
    let state = &mut *context.state;
    let tree = Tree {
        shown,
        open_rows: &state.open_rows,
    };
    let lines = tree::variable_lines(tree, &state.filter);
    if lines.is_empty() {
        let title = if state.filter.trim().is_empty() {
            tr!("No variables in scope")
        } else {
            tr!("No matches")
        };
        placeholder(ui, title, "");
        return;
    }
    // The list takes the keyboard once a row is picked: arrows move, Right and Left open and close.
    let list_id = Id::unique("script-debug-variables-list");
    let focused = ui.memory(|memory| memory.has_focus(list_id));
    if focused {
        keep_arrow_keys(ui, list_id);
        let navigation = tree::navigate(ui, &lines, tree, state.cursor.as_deref(), context.actions);
        state.cursor = navigation.cursor;
        state.reveal = navigation.reveal.or(state.reveal);
    }
    let mut area = ScrollArea::vertical()
        .id_salt("script-debug-variables")
        .auto_shrink([false, false]);
    if let Some(offset) = state.scroll_to.take() {
        area = area.vertical_scroll_offset(offset);
    }
    let before = context.actions.len();
    let current = context.view.run.is_some_and(Run::is_paused);
    let output = ui
        .add_enabled_ui(current, |ui| {
            // `show_rows` sizes the content from this ui's row spacing; the rows are laid out with
            // none, so the spacing left on would add a blank strip below the last row that the
            // scroll bar counts but no row ever reaches.
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            area.show_rows(ui, ROW, lines.len(), |ui, range| {
                tree::show_rows(
                    ui,
                    &lines[range],
                    tree,
                    context.actions,
                    true,
                    state.cursor.as_deref(),
                );
            })
        })
        .inner;
    if context.actions[before..]
        .iter()
        .any(|action| matches!(action, PanelAction::Cursor(_)))
    {
        ui.memory_mut(|memory| memory.request_focus(list_id));
    }
    // The list is a stop on the Tab order, and says so while it has the keys.
    ui.interact(
        output.inner_rect,
        list_id,
        Sense::focusable_noninteractive(),
    );
    if focused {
        ui.painter().rect_stroke(
            output.inner_rect.shrink(1.0),
            0.0,
            Stroke::new(1.0, theme::with_alpha(theme::text_secondary(), 0.7)),
            egui::StrokeKind::Inside,
        );
    }
    bring_cursor_into_view(ui, state, &output);
}

/// The arrows are this list's: egui would otherwise move the focus with them.
fn keep_arrow_keys(ui: &Ui, list_id: Id) {
    ui.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            list_id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
}

/// Scrolls the next frame as far as it takes to show the line the keyboard moved to.
fn bring_cursor_into_view(ui: &Ui, state: &mut PanelUi, list: &scroll_area::ScrollAreaOutput<()>) {
    let Some(index) = state.reveal.take() else {
        return;
    };
    let top = index as f32 * ROW;
    let height = list.inner_rect.height();
    let offset = list.state.clamped_offset().y;
    if top < offset {
        state.scroll_to = Some(top);
    } else if top + ROW > offset + height {
        state.scroll_to = Some(top + ROW - height);
    }
    ui.ctx().request_repaint();
}
