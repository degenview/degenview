//! What the preview chart's legend row does: hide the script, and open its Inputs and Style
//! popover, the one a workspace's chart opens. The inputs are the ones the drawer's Inputs tab
//! edits.

use super::PreviewState;
use crate::ui::PREVIEW_INSTANCE;
use crate::ui::chart::indicator_action::Action;
use crate::ui::pine::settings_popover::{Outcome, PineSettingsPopover};
use degenview_pine::inputs::values::{self, InputValues};
use eframe::egui::{self, Rect};
use std::collections::HashMap;
use std::time::Instant;

impl PreviewState {
    pub(super) fn legend_action(&mut self, action: Action) {
        match action {
            Action::ToggleVisible(_) => {
                if let Some(visible) = self
                    .card
                    .pine_instances()
                    .first()
                    .map(|instance| instance.visible)
                {
                    self.card.set_pine_visible(PREVIEW_INSTANCE, !visible);
                }
            }
            Action::ConfigureScript(_, anchor) => self.toggle_settings(anchor),
            // The rest adds, removes or moves indicators, which a preview of one script has not.
            _ => {}
        }
    }

    fn toggle_settings(&mut self, anchor: Rect) {
        if self.settings.take().is_some() {
            return;
        }
        let Some(instance) = self.card.pine_instances().first() else {
            return;
        };
        let rows = self
            .card
            .pine_style_rows(PREVIEW_INSTANCE)
            .unwrap_or_default();
        let mut popover =
            PineSettingsPopover::open(super::chart::CHART_ID, instance, rows, None, anchor);
        popover.set_undockable();
        if let Some(shared) = &self.shared {
            let store = degenview_market_core::lock::lock(shared);
            popover.set_compact(store.script_inputs_compact());
            popover.set_auto_apply(store.script_inputs_auto_apply());
        }
        self.settings = Some(popover);
    }

    /// Draws the popover, while it is up, and applies what it returns.
    pub(super) fn show_settings(&mut self, ctx: &egui::Context) {
        let Some(mut popover) = self.settings.take() else {
            return;
        };
        let Some(instance) = self.card.pine_instances().first() else {
            return;
        };
        popover.follow(instance);
        let (compact, auto_apply) = (popover.is_compact(), popover.is_auto_apply());
        let outcome = popover.show(ctx);
        if let Some(shared) = &self.shared {
            let store = degenview_market_core::lock::lock(shared);
            if popover.is_compact() != compact {
                let _ = store.set_script_inputs_compact(popover.is_compact());
            }
            if popover.is_auto_apply() != auto_apply {
                let _ = store.set_script_inputs_auto_apply(popover.is_auto_apply());
            }
        }
        match outcome {
            Outcome::Open => self.settings = Some(popover),
            Outcome::Cancel => {}
            // It offers no properties: the preview keeps none.
            Outcome::Apply { inputs, style, .. } => self.apply_settings(inputs, style),
            Outcome::Live { inputs, style, .. } => {
                self.settings = Some(popover);
                self.apply_settings(inputs, style);
            }
        }
    }

    pub(super) fn apply_settings(
        &mut self,
        inputs: Option<InputValues>,
        style: Option<HashMap<String, String>>,
    ) {
        if let Some(inputs) = inputs {
            self.input_values = values::prune_values(&inputs, &self.input_schema);
            self.card.set_pine_inputs(self.input_values.clone());
            self.inputs_dirty_at = Some(Instant::now());
        }
        if let Some(style) = style {
            self.card.set_pine_instance_style(PREVIEW_INSTANCE, style);
        }
    }
}
