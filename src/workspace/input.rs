//! Keyboard shortcuts on the workspace.

use super::ChartWorkspace;
use crate::model::Tool;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::chart::snapshot::SnapshotAction;
use crate::ui::shortcut;
use crate::ui::workspace::chart_typing::{self, Typed};
use crate::ui::workspace::interval_jump::IntervalJump;
use eframe::egui;

impl ChartWorkspace {
    pub(super) fn handle_keyboard(&mut self, ui: &egui::Ui) {
        // A sheet over the charts has the keyboard: none of these shortcuts, the snapshot ones
        // included, act on the charts under it.
        if self.sheet_over_charts() || self.code_editor_has_keyboard() {
            return;
        }
        // Not under another picker, and not while typing: the field keeps Ctrl+K where it means
        // something else.
        if !self.symbol_picker.is_open()
            && !self.indicator_picker.is_open()
            && ui.input_mut(|input| shortcut::SYMBOL_SEARCH.consume(input))
        {
            self.open_symbol_picker();
            return;
        }
        // With the pointer on a chart, the plus button's keys act at the level it stands on. Read
        // before what is typed: Shift+T is one of them, and types a letter.
        let plus_key = crate::ui::kit::focus::chords_reach(ui) && self.handle_plus_keys(ui);
        if !plus_key && self.open_on_typing(ui) {
            return;
        }
        // A text field (the properties dialog's) keeps its own undo and its Option+letters, and a
        // modal dialog keeps everything.
        let reach = crate::ui::kit::focus::chords_reach(ui);
        let (undo, redo) =
            ui.input(|input| (shortcut::UNDO.peek(input), shortcut::REDO.peek(input)));
        if undo && reach {
            self.undo(ui.ctx());
        }
        if redo && reach {
            self.redo(ui.ctx());
        }
        if reach && ui.input_mut(|input| shortcut::HIDE_DRAWINGS.consume(input)) {
            self.tools.toggle_hide_all();
        }
        if reach && ui.input_mut(|input| shortcut::OBJECT_TREE.consume(input)) {
            self.toggle_object_tree();
        }
        // Alt+R resets the focused chart's view.
        if reach
            && ui.input_mut(|input| shortcut::RESET_VIEW.consume(input))
            && let Some(chart_id) = self.resolved_focused_id()
            && let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id)
        {
            chart.chart.reset_view_for_user();
        }
        // Alt+Shift+→ scrolls the focused chart to its most recent bar.
        if reach
            && ui.input_mut(|input| shortcut::SCROLL_TO_LATEST.consume(input))
            && let Some(chart_id) = self.resolved_focused_id()
            && let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id)
        {
            chart.chart.scroll_to_latest_for_user();
        }
        // Alt+G opens "Go to" for the focused chart.
        if reach
            && ui.input_mut(|input| shortcut::GO_TO.consume(input))
            && let Some(chart_id) = self.resolved_focused_id()
        {
            self.open_go_to(chart_id);
        }
        // Alt (Option) and a letter arm a line tool, like the strip's tile does.
        if reach {
            for tool in Tool::GROUPED {
                let pressed = shortcut::tool(tool)
                    .is_some_and(|shortcut| ui.input_mut(|input| shortcut.consume(input)));
                if pressed {
                    self.toggle_tool(tool);
                    self.sync_drawing_prefs();
                }
            }
        }
        // Alt+P and Alt+L switch the focused chart's price scale, and press again to go back to
        // Regular.
        if reach && let Some(chart_id) = self.resolved_focused_id() {
            for target in [PriceScaleMode::Percent, PriceScaleMode::Logarithmic] {
                let pressed = shortcut::scale_mode(target)
                    .is_some_and(|shortcut| ui.input_mut(|input| shortcut.consume(input)));
                if let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id)
                    && pressed
                {
                    self.set_scale_mode(chart_id, chart.scale_mode.toggled(target));
                }
            }
        }
        // Alt+I flips the focused chart's price scale, and flips it back.
        if reach
            && ui.input_mut(|input| shortcut::SCALE_INVERT.consume(input))
            && let Some(chart_id) = self.resolved_focused_id()
            && let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id)
        {
            self.set_scale_inverted(chart_id, !chart.scale_inverted);
        }
        // The snapshot shortcuts act on the focused chart, the one whose frame is lit.
        if reach && let Some(chart_id) = self.resolved_focused_id() {
            for action in [
                SnapshotAction::Download,
                SnapshotAction::CopyImage,
                SnapshotAction::CopyLink,
            ] {
                let pressed = shortcut::snapshot(action)
                    .is_some_and(|shortcut| ui.input_mut(|input| shortcut.consume(input)));
                if pressed {
                    self.begin_snapshot(ui.ctx(), chart_id, action);
                }
            }
        }
        // macOS owns Save in its menu (`NativeCommand::SaveCurrentLayout`); everywhere else the
        // shortcut is handled here, in the tab that has focus.
        if !shortcut::is_mac()
            && !self.layout.is_prompting()
            && ui.input_mut(|input| shortcut::SAVE.consume(input))
        {
            self.save_layout(ui.ctx());
        }
    }

    /// Opens what the person started typing on the chart, as on TradingView: the interval box for
    /// a number, else the symbol search with the text in its box. Only when nothing else is taking
    /// the keyboard: no text field, popup or picker. Returns whether the search opened.
    pub(super) fn open_on_typing(&mut self, ui: &egui::Ui) -> bool {
        if self.interval_jump.is_some()
            || self.symbol_picker.is_open()
            || self.indicator_picker.is_open()
            || self.market_charts() == 0
            // What a press of Esc would be for keeps what is typed too.
            || self.covered_for_keys(ui.ctx())
            || !crate::ui::kit::focus::keys_reach(ui)
            // A selected table cell starts editing with what is typed.
            || crate::ui::table_cell_selected(ui.ctx())
        {
            return false;
        }
        let typed = ui.input_mut(|input| {
            let modifiers = input.modifiers;
            chart_typing::take(&mut input.events, modifiers)
        });
        match typed {
            Some(Typed::Interval(seed)) if self.can_pick_timeframe() => {
                self.interval_jump = Some(IntervalJump::new(seed, self.id));
            }
            Some(Typed::Symbol(seed)) => {
                self.symbol_picker.open_typed(&seed);
                return true;
            }
            Some(Typed::Interval(_)) | None => {}
        }
        false
    }
}
