//! What lies over the charts (menus, sheets, a text field), which a press or a key meant for it must
//! not reach through, and what Esc lets go of when nothing does.

use crate::ui;
use crate::workspace::ChartWorkspace;
use eframe::egui;

/// What lies over the charts, as of the last frame drawn.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::workspace) struct OverCharts {
    menu: bool,
    anything: bool,
    /// The button is down on a press that was made to shut a menu.
    pub(super) press_spent: bool,
}

impl ChartWorkspace {
    /// Whether a menu or popover is up, which the next press outside it only shuts.
    fn menu_over_charts(&self, ctx: &egui::Context) -> bool {
        ui::kit::focus::any_menu_open(ctx)
            || ui::kit::popover::is_open(ctx)
            || self.context_menu_open()
    }

    /// Whether something lies over the charts that a plain key press is for, Esc or typing: any
    /// sheet or dialog, menu or popover, a text field, or the drawing properties window.
    pub(in crate::workspace) fn covered_for_keys(&self, ctx: &egui::Context) -> bool {
        self.menu_over_charts(ctx)
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
            || self.tools.properties_open()
            || ui::kit::focus::was_typing(ctx, self.typing_id())
    }

    /// Ends a frame: records what lies over the charts now that everything is drawn.
    pub(in crate::workspace) fn note_over_charts(&mut self, ctx: &egui::Context) {
        self.over_charts.menu = self.menu_over_charts(ctx);
        self.over_charts.anything = self.covered_for_keys(ctx);
    }

    /// Starts a frame: a press made while a menu was up is spent on shutting it.
    pub(in crate::workspace) fn note_press(&mut self, ctx: &egui::Context) {
        let (pressed, down, released) = ctx.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_down(),
                input.pointer.primary_released(),
            )
        });
        if pressed {
            self.over_charts.press_spent = self.over_charts.menu;
        } else if !down && !released {
            self.over_charts.press_spent = false;
        }
    }

    /// Where the workspace notes whether a field is being typed into.
    pub(in crate::workspace) fn typing_id(&self) -> egui::Id {
        egui::Id::unique(("typing-over-charts", self.id))
    }

    /// Ends a frame of the grid: an Esc that nothing in it took is the charts' own.
    pub(super) fn answer_escape(&mut self, ctx: &egui::Context) {
        if ui::kit::focus::escape_uncovered(ctx)
            && !self.replay.is_choosing_date()
            && !self.context_menu_open()
            && !self.sheet_over_charts()
            // A question about drawings takes the key itself.
            && !self.tools.has_dialog()
        {
            self.escape_over_charts(ctx);
        }
    }

    /// One press of Esc that no drawing or menu took lets go of one thing, the one taken up last:
    /// a pick of bars, a tool in hand, a script's setup, then the cursor mode or the selection.
    pub(in crate::workspace) fn escape_over_charts(&mut self, ctx: &egui::Context) {
        if self.replay.is_selecting_start() {
            self.replay.cancel_selection();
        } else if self.context.logs.picking {
            self.context.logs.picking = false;
        } else if !self.tools.put_down() {
            // A setup is given up for good, so an Esc meant for something on top of the chart
            // must not reach it.
            // egui shuts a menu as it draws it, so what was up a frame ago counts too.
            let covered = self.over_charts.anything || self.covered_for_keys(ctx);
            if (covered || !self.cancel_setup())
                && (covered || self.selected_indicator.take().is_none())
            {
                self.tools.escape();
            }
        }
    }
}
