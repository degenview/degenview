//! The one way scripts are put on a chart and changed there: each call is one undo step.

use crate::model::pine::command::{NewScript, ScriptCommand};
use crate::model::pine::instance::PineInstance;
use crate::model::pine::script::SavedScript;
use crate::store::scripts::saved;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use crate::workspace::pine::setup::AddOutcome;
use crate::workspace::undo::Snapshot;

impl ChartWorkspace {
    /// Puts a script on a chart as it is given, after the ones already there, asking for
    /// nothing: an agent's add, or a person's once nothing needs asking (`add_script`). `None`
    /// when the chart is not one that takes indicators in this workspace.
    pub fn insert_script(&mut self, chart_id: u64, script: NewScript) -> Option<u64> {
        let chart = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id && Chart::takes_indicators(chart))?;
        let before = Snapshot::scripts_of(chart);
        let id = chart
            .chart
            .add_pine_instance(script.script_id, &script.name, &script.source);
        chart.chart.set_pine_instance_inputs(id, &script.inputs);
        chart.chart.set_pine_visible(id, script.visible);
        self.history.record(chart_id, before);
        Some(id)
    }

    /// Adds a script to the focused chart (the Pine Studio's "Add to Chart").
    pub fn add_script_on_focused(&mut self, script: NewScript) -> AddOutcome {
        match self.resolved_focused_id() {
            Some(id) => self.add_script(id, script),
            None => AddOutcome::Refused,
        }
    }

    /// Runs a script's newly saved source on every chart it is on, where the person's inputs,
    /// style and layout stay. Not an undo step. Returns whether any chart changed.
    pub fn script_saved(&mut self, saved: &SavedScript) -> bool {
        let changed = self.update_scripts(|instance| instance.take_saved(saved));
        self.history.take_saved_script(saved);
        self.script_setups.take_saved_script(saved);
        changed
    }

    /// Charts just loaded from a layout or a session run their scripts as the library has them
    /// now, not as they were when the chart was stored.
    pub(in crate::workspace) fn take_library_scripts(&mut self) {
        self.update_scripts(|instance| {
            instance
                .saved_script_id()
                .and_then(saved::current)
                .is_some_and(|script| instance.take_saved(&script))
        });
    }

    /// Lets `update` change each chart's scripts. Returns whether it changed any.
    fn update_scripts(&mut self, mut update: impl FnMut(&mut PineInstance) -> bool) -> bool {
        let mut changed = false;
        for chart in &mut self.charts {
            let mut instances = chart.chart.pine_instances().to_vec();
            let mut here = false;
            for instance in &mut instances {
                here |= update(instance);
            }
            if here {
                chart.chart.set_pine_instances(instances);
                changed = true;
            }
        }
        changed
    }

    /// The eye of an applied script: shows it, or hides it and keeps its settings.
    pub fn toggle_script(&mut self, chart_id: u64, instance_id: u64) {
        let visible = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| {
                chart
                    .chart
                    .pine_instances()
                    .iter()
                    .find(|instance| instance.id == instance_id)
            })
            .map(|instance| instance.visible);
        if let Some(visible) = visible {
            self.edit_script(chart_id, &ScriptCommand::show(instance_id, !visible));
        }
    }

    /// Changes a script on a chart. Returns whether anything differed (only then is there an undo
    /// step), or `None` when the chart has no such script.
    pub fn edit_script(&mut self, chart_id: u64, command: &ScriptCommand) -> Option<bool> {
        let chart = self.charts.iter_mut().find(|chart| chart.id == chart_id)?;
        let instance = command.instance();
        if !chart
            .chart
            .pine_instances()
            .iter()
            .any(|candidate| candidate.id == instance)
        {
            return None;
        }
        let before = Snapshot::scripts_of(chart);
        let changed = chart.chart.apply_script_command(command);
        if changed {
            self.history.record(chart_id, before);
        }
        Some(changed)
    }
}
