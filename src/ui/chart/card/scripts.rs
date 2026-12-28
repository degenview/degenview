//! The Pine scripts on a chart card: their instances and settings, the outputs the host's runs
//! hand back, the pane buttons, and the own pane an `overlay=false` script draws in.

use super::indicator_hit::{self, Targets};
use super::*;
use crate::model::SmallPrices;
use crate::model::chart::price_format::MAX_DECIMALS;
use crate::model::chart::value_format::ValueFormat;
use crate::model::pine::command::ScriptCommand;
use crate::model::pine::script::ScriptLanguage;
use degenview_pine::outputs::{MarkerLocation, YLocation};

impl ChartCard {
    pub fn pine_instances(&self) -> &[PineInstance] {
        &self.instances
    }

    /// An instance id this card has not given out, so a script waiting to be added, or one undo
    /// brings back, never shares another's.
    pub fn reserve_instance_id(&mut self) -> u64 {
        let held = self.instances.iter().map(|i| i.id).max().unwrap_or(0);
        self.last_instance_id = self.last_instance_id.max(held) + 1;
        self.last_instance_id
    }

    /// Puts an instance with its own reserved id on the chart, after the ones already there.
    pub fn insert_pine_instance(&mut self, instance: PineInstance) {
        self.instances.push(instance);
    }

    /// Brings a pane that fills the chart back down, so every pane and the price chart show.
    pub fn restore_panes(&mut self) {
        self.maximized_pane = None;
    }

    /// Opens a script's own pane if it is folded to its title strip.
    pub fn unfold_pane(&mut self, id: u64) {
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.pane.collapsed = false;
        }
    }

    /// Replaces every instance (restoring a saved chart).
    /// Replaces the chart's scripts. A script that stays as it was written keeps its run, its
    /// outputs and its logs: only those that go, or come back with another source, start over.
    pub fn set_pine_instances(&mut self, instances: Vec<PineInstance>) {
        let stays = |old: &PineInstance| {
            instances.iter().any(|new| {
                new.id == old.id && new.source == old.source && new.language == old.language
            })
        };
        for old in self.instances.iter().filter(|old| !stays(old)) {
            self.pine.remove(old.id);
            self.mql.remove(old.id);
        }
        self.instances = instances;
        self.forget_absent_declarations();
    }

    /// Lets go of what was compiled for scripts no longer on the chart.
    fn forget_absent_declarations(&self) {
        self.declarations
            .retain(|id| self.instances.iter().any(|instance| instance.id == id));
    }

    /// Lets `update` change the scripts where they are; returns whether it changed any. The next
    /// frame runs a changed script again, keeping what it drew until then and its logging switch:
    /// unlike [`Self::set_pine_instances`], nothing is taken off the chart.
    pub fn update_pine_instances(
        &mut self,
        mut update: impl FnMut(&mut PineInstance) -> bool,
    ) -> bool {
        let mut changed = false;
        for instance in &mut self.instances {
            changed |= update(instance);
        }
        changed
    }

    /// Applies a script to the chart, after the ones already there. Returns the new instance's id.
    pub fn add_pine_instance(
        &mut self,
        script_id: Option<String>,
        name: &str,
        source: &str,
    ) -> u64 {
        self.add_pine_instance_in(script_id, name, source, ScriptLanguage::Pine)
    }

    pub fn add_pine_instance_in(
        &mut self,
        script_id: Option<String>,
        name: &str,
        source: &str,
        language: ScriptLanguage,
    ) -> u64 {
        let id = self.reserve_instance_id();
        self.insert_pine_instance(PineInstance::new_with_language(
            id, script_id, name, source, language,
        ));
        id
    }

    pub fn remove_pine_instance(&mut self, id: u64) {
        self.instances.retain(|instance| instance.id != id);
        self.pine.remove(id);
        self.mql.remove(id);
        self.forget_absent_declarations();
    }

    /// Makes the change a person or an agent asked for. Returns whether any script differs.
    pub fn apply_script_command(&mut self, command: &ScriptCommand) -> bool {
        let before = self.instances.clone();
        match command {
            ScriptCommand::Remove(id) => {
                self.remove_pine_instance(*id);
                if self.maximized_pane == Some(*id) {
                    self.maximized_pane = None;
                }
            }
            ScriptCommand::MoveTo(id, index) => self.move_pine_instance(*id, *index),
            ScriptCommand::Change(id, change) => {
                if let Some(inputs) = &change.inputs {
                    self.set_pine_instance_inputs(*id, inputs);
                }
                if let Some(style) = &change.style {
                    self.set_pine_instance_style(*id, style.clone());
                }
                if let Some(visible) = change.visible {
                    self.set_pine_visible(*id, visible);
                }
                if let Some(order) = change.order {
                    self.set_pine_visual_order(*id, order);
                }
            }
        }
        self.instances != before
    }

    /// The changes the card's own controls asked for since the last call, for the workspace to
    /// make as undo steps.
    pub fn take_script_commands(&mut self) -> Vec<ScriptCommand> {
        std::mem::take(&mut self.script_commands)
    }

    /// Does what the card's own controls asked for, at once: for a card no workspace owns, which
    /// keeps no history (the Pine Studio's preview).
    pub fn run_script_commands(&mut self) {
        for command in self.take_script_commands() {
            self.apply_script_command(&command);
        }
    }

    /// Moves an instance to `index` (clamped); draw order follows list order.
    pub fn move_pine_instance(&mut self, id: u64, index: usize) {
        if let Some(from) = self.instances.iter().position(|i| i.id == id) {
            let instance = self.instances.remove(from);
            let to = index.min(self.instances.len());
            self.instances.insert(to, instance);
        }
    }

    /// Sends an instance's visuals in front of or behind the chart's own candles; a restyle, so it
    /// never reruns the script.
    pub fn set_pine_visual_order(&mut self, id: u64, order: VisualOrder) {
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.visual_order = order;
        }
    }

    pub fn set_pine_visible(&mut self, id: u64, visible: bool) {
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.visible = visible;
        }
    }

    /// Sets an instance's style overrides; the next frame draws with them.
    pub fn set_pine_instance_style(&mut self, id: u64, overrides: HashMap<String, String>) {
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.style_overrides = overrides;
        }
    }

    /// Whether a script on this card reads the user's own data.
    pub fn pine_reads_own_data(&self) -> bool {
        self.pine.read_own_data() || self.mql.read_own_data()
    }

    /// What the user can restyle in an instance's output, as the script itself draws it. `None`
    /// until the script has run.
    pub fn pine_style_rows(&self, id: u64) -> Option<Vec<StyleRow>> {
        if self.is_mql(id) {
            self.mql.style_rows(id)
        } else {
            self.pine.style_rows(id)
        }
    }

    fn is_mql(&self, id: u64) -> bool {
        self.instances
            .iter()
            .find(|instance| instance.id == id)
            .is_some_and(|instance| instance.language == ScriptLanguage::Mql5)
    }

    /// Sets an instance's input overrides; its next run uses them.
    pub fn set_pine_instance_inputs(&mut self, id: u64, inputs: &HashMap<String, InputValue>) {
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.set_input_values(inputs);
        }
    }

    /// The messages an instance's script wrote with `log.*()` in its current run.
    pub fn pine_logs(&self, id: u64) -> Option<PineLogs<'_>> {
        if self.is_mql(id) {
            self.mql.logs(id)
        } else {
            self.pine.logs(id)
        }
    }

    /// Forgets the messages kept for an instance's run. The run goes on and writes more.
    pub fn clear_pine_logs(&mut self, id: u64) {
        if self.is_mql(id) {
            self.mql.clear_logs(id);
        } else {
            self.pine.clear_logs(id);
        }
    }

    /// Whether an instance keeps the messages it writes in realtime.
    pub fn pine_logging(&self, id: u64) -> bool {
        if self.is_mql(id) {
            self.mql.logging(id)
        } else {
            self.pine.logging(id)
        }
    }

    /// Turns the keeping of an instance's realtime messages on or off. Messages already kept stay.
    pub fn set_pine_logging(&mut self, id: u64, enabled: bool) {
        if self.is_mql(id) {
            self.mql.set_logging(id, enabled);
        } else {
            self.pine.set_logging(id, enabled);
        }
    }

    /// Whether a script on this chart is visible, so it runs: the chart is asked for the history
    /// scripts are meant to run over.
    pub fn runs_scripts(&self) -> bool {
        self.instances.iter().any(|instance| instance.visible)
    }

    pub fn pine_status(&self, id: u64) -> Option<InstanceStatus<'_>> {
        if self.is_mql(id) {
            self.mql.status(id)
        } else {
            self.pine.status(id)
        }
    }

    /// [`Self::pine_status`] of `instance` as it is applied now, on the chart of `symbol` from
    /// `candles` on `timeframe`: `None` where the last run is of something else, as on a chart no
    /// frame has drawn since it changed.
    pub fn current_pine_status(
        &self,
        instance: &PineInstance,
        symbol: &str,
        source: DataSource,
        timeframe: Timeframe,
        candles: &[Kline],
    ) -> Option<InstanceStatus<'_>> {
        let series = self.pine_series(symbol, source, Some(timeframe), candles);
        if instance.language == ScriptLanguage::Mql5 {
            self.mql.status_of(instance, &series)
        } else {
            self.pine.status_of(instance, &series)
        }
    }

    /// Whether the instance's latest run has been going on long enough to show a busy state. A
    /// hidden instance has no run, so it is never busy.
    pub fn pine_busy(&self, id: u64, now: Instant) -> bool {
        if self.is_mql(id) {
            self.mql.busy(id, now)
        } else {
            self.pine.busy(id, now)
        }
    }

    // The single-script preview (Pine Studio): one instance, id 0, that keeps its last good
    // output while a newer source fails to run.

    /// Makes this card Pine Studio's preview chart (see the `preview` field).
    pub fn set_preview(&mut self) {
        self.preview = true;
    }

    /// Where the last frame's status line and legend ended: what is laid over the chart stands
    /// under it.
    pub fn readouts_bottom(&self) -> f32 {
        self.readouts_bottom.get()
    }

    /// Sets (or clears) the one script the preview chart runs.
    pub fn set_pine_source(&mut self, source: Option<String>) {
        self.set_pine_source_with_language(source, ScriptLanguage::Pine);
    }

    pub fn set_pine_source_with_language(
        &mut self,
        source: Option<String>,
        language: ScriptLanguage,
    ) {
        match source {
            Some(source) => match self.instances.first_mut() {
                Some(instance)
                    if instance.id == PREVIEW_INSTANCE && instance.language == language =>
                {
                    instance.source = source.into()
                }
                _ => {
                    let mut instance = PineInstance::new_with_language(
                        PREVIEW_INSTANCE,
                        None,
                        "Preview",
                        &source,
                        language,
                    );
                    instance.set_input_values(&self.preview_inputs);
                    self.instances = vec![instance];
                    self.forget_absent_declarations();
                    self.pine.stop_all();
                    self.mql.stop_all();
                }
            },
            None => {
                self.instances.clear();
                self.forget_absent_declarations();
                self.pine.stop_all();
                self.mql.stop_all();
            }
        }
    }

    /// Sets the input overrides the preview script runs with.
    pub fn set_pine_inputs(&mut self, inputs: HashMap<String, InputValue>) {
        self.set_pine_instance_inputs(PREVIEW_INSTANCE, &inputs);
        self.preview_inputs = inputs;
    }

    /// The preview run's runtime failure, if it stopped early.
    pub fn pine_error(&self) -> Option<&Diagnostic> {
        if self.is_mql(PREVIEW_INSTANCE) {
            self.mql.error(PREVIEW_INSTANCE)
        } else {
            self.pine.error(PREVIEW_INSTANCE)
        }
    }

    /// Whether a preview run has finished cleanly, so a later failure leaves real output up.
    pub fn has_valid_pine_output(&self) -> bool {
        if self.is_mql(PREVIEW_INSTANCE) {
            self.mql.has_valid_output(PREVIEW_INSTANCE)
        } else {
            self.pine.has_valid_output(PREVIEW_INSTANCE)
        }
    }

    /// The preview run's output (strategy report, alerts), for the Report tab.
    pub fn pine_visual(&self) -> Option<&VisualOutput> {
        if self.is_mql(PREVIEW_INSTANCE) {
            self.mql.output(PREVIEW_INSTANCE)
        } else {
            self.pine.output(PREVIEW_INSTANCE)
        }
    }

    /// [`Self::pine_visual`] with the bars it was computed over.
    pub fn pine_computed(&self) -> Option<(&VisualOutput, &[Kline])> {
        if self.is_mql(PREVIEW_INSTANCE) {
            self.mql.computed(PREVIEW_INSTANCE)
        } else {
            self.pine.computed(PREVIEW_INSTANCE)
        }
    }

    /// What the scripts run over when the chart draws `symbol` from `candles` on `timeframe`.
    pub(super) fn pine_series(
        &self,
        symbol: &str,
        source: DataSource,
        timeframe: Option<Timeframe>,
        candles: &[Kline],
    ) -> Series {
        let chart_type = self.plotted_type(source);
        let construction = self.construction_of(chart_type);
        Series {
            symbol: body::symbol_info(symbol, source, chart_type, self.session),
            timeframe,
            construction,
            bar_seconds: body::source_bar_seconds(candles, timeframe, construction.is_some()),
        }
    }

    /// What `chart.bg_color` and `chart.fg_color` read: the background this chart is drawn with,
    /// its own or the theme's, and a foreground readable on it.
    pub fn script_theme(&self) -> ChartTheme {
        CanvasStyle::resolve(&self.appearance.canvas)
            .fill
            .script_theme(theme::background())
    }

    /// The visible instances' outputs in order, from the runs the host keeps for them: this frame
    /// hands them the bars it draws, so a run starts again when what the script reads changed.
    pub(super) fn pine_outputs(
        &mut self,
        ctx: &egui::Context,
        series: Series,
        bars: &[Kline],
    ) -> Vec<frame::Placed> {
        let chart = ChartFrame {
            bars,
            series,
            theme: self.script_theme(),
            visible_range: self.visible_open_range(bars),
        };
        let mut outputs = self.pine.update(ctx, &chart, &self.instances);
        let mql_visible = self
            .instances
            .iter()
            .any(|instance| instance.visible && instance.language == ScriptLanguage::Mql5);
        let custom_sources = if mql_visible
            && self.instances.iter().any(|instance| {
                instance.visible
                    && instance.language == ScriptLanguage::Mql5
                    && instance.source.contains("iCustom")
            }) {
            crate::ui::pine::script_catalog::scripts(ctx)
                .iter()
                .map(|script| (script.name.clone(), script.source.clone()))
                .collect::<HashMap<_, _>>()
        } else {
            HashMap::new()
        };
        let custom_files = if mql_visible {
            crate::ui::pine::script_catalog::include_files(ctx)
        } else {
            Default::default()
        };
        outputs.extend(self.mql.update_with_sources(
            ctx,
            &chart,
            &self.instances,
            &custom_sources,
            &custom_files,
        ));
        outputs.sort_by_key(|(_, _, id)| {
            self.instances
                .iter()
                .position(|instance| instance.id == *id)
                .unwrap_or(usize::MAX)
        });
        self.remember_pane_scales(&outputs);
        let mut outputs = self.with_empty_panes(outputs);
        // A script waiting for its inputs that draws under the chart has its pane already, empty.
        outputs.extend(
            self.setup
                .pending
                .iter()
                .filter(|pending| !pending.overlay)
                .map(|pending| (Arc::default(), VisualOrder::Script, pending.id)),
        );
        outputs
    }

    /// Keeps what each script pane drew this frame, for its drawings to stay on while the script
    /// has no output (hidden, failed, or running again after an edit). A pane that drew nothing yet (a script still waiting for its inputs) keeps what
    /// it had.
    fn remember_pane_scales(&mut self, outputs: &[frame::Placed]) {
        for (output, _, id) in outputs {
            if !output.overlay && output.bar_count > 0 && *id != PREVIEW_INSTANCE {
                self.pane_scales.insert(*id, Arc::clone(output));
            }
        }
        // A removed script's pane stays remembered for the undo that brings it back (ids are not
        // reused within a session); only a long list of them is cleared.
        if self.pane_scales.len() > MAX_REMEMBERED_PANES {
            let instances = &self.instances;
            self.pane_scales
                .retain(|id, _| instances.iter().any(|instance| instance.id == *id));
        }
    }

    /// The remembered output of every script pane that has none this frame (its script is hidden,
    /// failed, or has not answered since it was edited): what its scale is read from, so the
    /// pane's drawings stay where they were. A pane with an output of its own draws that.
    pub(super) fn held_pane_scales(
        &self,
        outputs: &[frame::Placed],
    ) -> HashMap<u64, Arc<VisualOutput>> {
        outputs
            .iter()
            .filter(|(output, _, id)| {
                !output.overlay && output.bar_count == 0 && *id != PREVIEW_INSTANCE
            })
            .filter_map(|(_, _, id)| Some((*id, Arc::clone(self.pane_scales.get(id)?))))
            .collect()
    }

    /// `outputs`, in the order of the scripts, with an empty one for every script that draws
    /// under the chart and has none: a hidden script keeps its pane, and one not yet run has it
    /// from the start.
    pub(super) fn with_empty_panes(&self, outputs: Vec<frame::Placed>) -> Vec<frame::Placed> {
        let mut rest = outputs.into_iter().peekable();
        let mut placed = Vec::new();
        for instance in &self.instances {
            let before = placed.len();
            while let Some(output) = rest.next_if(|(_, _, id)| *id == instance.id) {
                placed.push(output);
            }
            if placed.len() > before || instance.id == PREVIEW_INSTANCE {
                continue;
            }
            let declared =
                self.declarations
                    .of_instance(instance.id, &instance.source, instance.language);
            if declared.valid && !declared.overlay {
                placed.push((Arc::default(), VisualOrder::Script, instance.id));
            }
        }
        placed.extend(rest);
        placed
    }

    /// Takes a pane button. Order and removal change the chart's scripts, which the workspace does
    /// (`take_script_commands`); folding and maximizing are the pane's own layout.
    pub(super) fn apply_pane_action(&mut self, id: u64, action: PaneAction) {
        match action {
            PaneAction::MoveUp | PaneAction::MoveDown => {
                let Some(position) = self.pane_ids.iter().position(|pane| *pane == id) else {
                    return;
                };
                let neighbour = if action == PaneAction::MoveUp {
                    position.checked_sub(1)
                } else {
                    Some(position + 1)
                }
                .and_then(|index| self.pane_ids.get(index).copied());
                // Panes are drawn in the order of their scripts, so a pane trades places with its
                // neighbour by taking the neighbour's place in the instance list.
                if let Some(other) = neighbour
                    && let Some(index) = self.instances.iter().position(|i| i.id == other)
                {
                    self.script_commands.push(ScriptCommand::MoveTo(id, index));
                    // The next click, before the next frame, sees the new order.
                    if let Some(at) = self.pane_ids.iter().position(|pane| *pane == other) {
                        self.pane_ids.swap(position, at);
                    }
                }
            }
            PaneAction::ToggleCollapse => {
                if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
                    instance.pane.collapsed = !instance.pane.collapsed;
                }
                if self.maximized_pane == Some(id) {
                    self.maximized_pane = None;
                }
            }
            PaneAction::ToggleMaximize => {
                if self.maximized_pane == Some(id) {
                    self.maximized_pane = None;
                } else {
                    // A maximized pane is expanded: that is the state it returns to.
                    if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
                        instance.pane.collapsed = false;
                    }
                    self.maximized_pane = Some(id);
                }
            }
            PaneAction::Remove => self.script_commands.push(ScriptCommand::Remove(id)),
        }
    }
}

/// Whether a script pane drawn in `rect` shows its values, and is not shrunk to its title strip.
pub(super) fn shows_values(rect: egui::Rect) -> bool {
    rect.height() > crate::model::chart::canvas::COLLAPSED_PANE_HEIGHT
}

/// The hidden scale of an overlay with `scale = scale.none`: fitted to the values it has on the
/// bars `visible` shows, and laid across the band of the price scale `band` with the chart's own
/// margins, so the overlay sits where a second price scale would put it. It is linear whatever
/// the price axis does, and nothing on screen reads it. Its `location.absolute` markers and its
/// labels at a price get their room here, as what hangs off a candle does on the price axis.
pub(super) fn own_scale(
    pine: &VisualOutput,
    visible: VisibleBars,
    margins: chart::canvas::ChartMargins,
    band: &PriceScale,
    slot: f32,
) -> PriceScale {
    let (low, high) = crate::ui::pine::geometry::pane_value_range(pine, visible, 0.0);
    use crate::ui::pine::geometry::{label_room, marker_room, shown_labels, shown_markers};
    let markers = shown_markers(pine, visible).filter(|m| m.location == MarkerLocation::Absolute);
    let labels = shown_labels(pine, visible).filter(|label| label.yloc == YLocation::Price);
    let room = marker_room(markers, slot).max(label_room(labels, slot));
    let (above, below) = room_shares(room, band.height);
    let (minimum, maximum) = chart::canvas::price_range(low, high, margins, (above, below), false);
    PriceScale::linear(minimum, maximum, band.top, band.height)
}

/// How a script's pane writes its numbers: as its declaration says, else with places chosen for
/// the value.
pub(super) fn pane_format(pine: &VisualOutput) -> ValueFormat {
    ValueFormat::declared(pine.format.as_deref(), pine.precision, PriceFormat::AUTO)
}

/// The value labels a script pane writes on its axis, with the value each stands at and whether it
/// is bold. The painter and the axis width both read this, so the axis is as wide as the labels it
/// draws.
pub(super) fn pane_labels(
    pine: &VisualOutput,
    visible: VisibleBars,
    shown: &[Kline],
    plot_height: f32,
    slot: f32,
    zoom: f64,
    style: &CanvasStyle,
) -> Vec<(f64, String, bool)> {
    let (low, high) = pane_range(pine, visible, shown, plot_height, slot, zoom);
    let y = |value: f64| (f64::from(plot_height) * (high - value) / (high - low)) as f32;
    // A pane is short: it keeps at least two labels, closer together if it must.
    let mut gap = style.price_label_gap();
    let mut marks = Vec::new();
    for _ in 0..4 {
        marks = degenview_chart_core::axis::price::marks(
            &degenview_chart_core::axis::price::PriceAxis {
                top: high,
                bottom: low,
                height: plot_height,
                min_gap: gap,
                decimals: None,
                logarithmic: false,
                y: &y,
            },
        );
        if marks.len() >= 2 {
            break;
        }
        gap /= 2.0;
    }
    let ticks: Vec<f64> = marks.iter().map(|mark| mark.value).collect();
    let step = tick_step(&ticks);
    let format = pane_format(pine);
    marks
        .into_iter()
        .map(|mark| {
            // A tick that is zero up to rounding is zero: "0", not eight decimals of nothing, or
            // zero as the declared format writes it, never "-0".
            let zero = mark.value.abs() < (high - low).abs() * 1e-9;
            let label = match format {
                ValueFormat::Price(_) if zero => "0".to_owned(),
                _ => format.tick(if zero { 0.0 } else { mark.value }, step),
            };
            (mark.value, label, mark.bold)
        })
        .collect()
}

/// How many script panes a chart remembers the scale of before it lets go of those of removed
/// scripts.
const MAX_REMEMBERED_PANES: usize = 16;

/// The part of a script pane its values are drawn in: top and bottom leave just enough room for
/// the outermost axis labels.
pub(super) fn pane_plot(price_plot: Rect, pane: Rect) -> Rect {
    Rect::from_min_max(
        Pos2::new(price_plot.left(), pane.top() + 8.0),
        Pos2::new(price_plot.right(), pane.bottom() - 8.0),
    )
}

/// `room` over and under a scale `height` points high, as shares of it.
fn room_shares(room: crate::ui::pine::geometry::ScriptRoom, height: f32) -> (f64, f64) {
    let height = f64::from(height.max(1.0));
    (
        f64::from(room.above) / height,
        f64::from(room.below) / height,
    )
}

/// The values at the bottom and top of a script pane `height` points high with `slot` points
/// from bar to bar: what the script draws and the chart prices it hangs things off, padded, with
/// room past them for its markers and labels; then stretched by `zoom`, the pane's axis drag.
fn pane_range(
    pine: &VisualOutput,
    visible: VisibleBars,
    shown: &[Kline],
    height: f32,
    slot: f32,
    zoom: f64,
) -> (f64, f64) {
    if let Some((low, high)) = pine.declared_bounds {
        return (low, high);
    }
    use crate::ui::pine::geometry::{
        label_room, marker_room, pane_domain, shown_labels, shown_markers,
    };
    const PADDING: f64 = 0.1;
    let (low, high) = pane_domain(pine, visible, shown, PADDING);
    let room = marker_room(shown_markers(pine, visible), slot)
        .max(label_room(shown_labels(pine, visible), slot));
    let (above, below) = room_shares(room, height);
    // The room gives way as on the price axis, here the padding being the margins.
    let spare = chart::canvas::MARKER_ROOM_SHARE * (1.0 - 2.0 * PADDING / (1.0 + 2.0 * PADDING));
    let fit = (spare / (above + below)).min(1.0);
    let (above, below) = (above * fit, below * fit);
    let total = (high - low) / (1.0 - above - below);
    let fitted = PriceRange::new(low - total * below, high + total * above);
    let shown = VerticalViewport { zoom, manual: None }.resolve(fitted, false);
    (shown.minimum, shown.maximum)
}

/// The value scale of a script pane, fitted to what the script draws over the `visible` bars.
pub(super) fn pane_scale(
    pine: &VisualOutput,
    visible: VisibleBars,
    shown: &[Kline],
    plot: Rect,
    slot: f32,
    zoom: f64,
) -> PriceScale {
    let (low, high) = pane_range(pine, visible, shown, plot.height(), slot, zoom);
    PriceScale::linear(low, high, plot.top(), plot.height())
}

/// The scale a value can be read on in the script pane at `pane`. A folded pane, and one with
/// nothing to scale (a script still waiting for its inputs), has none.
pub(super) fn readable_pane_scale(
    pine: &VisualOutput,
    visible: VisibleBars,
    shown: &[Kline],
    price_plot: Rect,
    pane: Rect,
    slot: f32,
    zoom: f64,
) -> Option<PriceScale> {
    (shows_values(pane) && crate::ui::pine::geometry::pane_has_scale(pine, visible, shown)).then(
        || {
            let plot = pane_plot(price_plot, pane);
            pane_scale(pine, visible, shown, plot, slot, zoom)
        },
    )
}

/// A script pane a drawing can be made on or picked in: where its values are drawn and the scale
/// they are read on.
pub(super) struct PaneInput {
    /// The script's instance id, which the pane's drawings are filed under.
    pub id: u64,
    /// The pane, with its axis.
    pub rect: Rect,
    /// The part of it the values are drawn in.
    pub area: Rect,
    pub scale: PriceScale,
    pub format: PriceFormat,
}

impl PaneInput {
    /// The step one arrow key moves a drawing by, in the pane's own values: a unit of the last
    /// place its values are written with.
    pub(super) fn step(&self) -> f64 {
        10f64.powi(-i32::from(self.format.decimals.unwrap_or(0)))
    }
}

/// The panes that show values and can have drawings: not a folded one, one with nothing to scale
/// yet, or the preview of a script being written.
pub(super) fn pane_inputs(
    pane_rects: &[Rect],
    specs: &[PaneSpec],
    outputs: &[(u64, &Arc<VisualOutput>)],
    bars: &[Kline],
    view: &super::view::View,
    price_plot: Rect,
) -> Vec<PaneInput> {
    let shown = &bars[view.start..view.end];
    pane_rects
        .iter()
        .zip(specs)
        .zip(outputs)
        .filter(|(_, (id, _))| *id != PREVIEW_INSTANCE)
        .filter_map(|((rect, spec), (id, pine))| {
            let scale = readable_pane_scale(
                pine,
                view.visible,
                shown,
                price_plot,
                *rect,
                view.slot_width,
                spec.zoom,
            )?;
            Some(PaneInput {
                id: *id,
                rect: *rect,
                area: pane_plot(price_plot, *rect),
                format: pane_price_format(pine, &scale),
                scale,
            })
        })
        .collect()
}

/// The crosshair's tag for a value in the pane of `pine`: in the script's declared format. A
/// script's values are not prices, so without one the chart's price format is not theirs either:
/// one pane writes every tag with the same places, taken from its range: a thousandth of it or
/// finer, which is finer than a pointer can aim. So a value near zero on a wide range is not given
/// digits nobody can mean, and the longest tag is at one of the range's ends.
pub(super) fn pane_tag_label(pine: &VisualOutput, scale: &PriceScale, value: f64) -> String {
    match pane_format(pine) {
        ValueFormat::Price(_) => scale.tag_label(range_format(scale), value),
        declared => declared.text(Some(value)),
    }
}

/// The places a pane's values are written with when its script declares none: from its range.
fn range_format(scale: &PriceScale) -> PriceFormat {
    let span = (scale.maximum - scale.minimum).abs();
    let places = (3.0 - span.log10().floor()).clamp(0.0, f64::from(MAX_DECIMALS)) as u8;
    PriceFormat {
        decimals: Some(places),
        small: SmallPrices::Decimals,
        in_units: false,
    }
}

/// How a drawing on the pane of `pine` writes a value (a line's tag, a ruler's readout, a
/// level's label): with the places the script declares, else those its range calls for. Units of
/// a declared percent or volume format are not written: a drawing's labels are plain numbers.
pub(super) fn pane_price_format(pine: &VisualOutput, scale: &PriceScale) -> PriceFormat {
    match pane_format(pine) {
        ValueFormat::Fixed(places) | ValueFormat::Percent(places) => PriceFormat {
            decimals: Some(places),
            small: SmallPrices::Decimals,
            in_units: false,
        },
        ValueFormat::Price(_) | ValueFormat::Volume => range_format(scale),
    }
}

/// A script pane whose value axis can be stretched.
pub(super) struct PaneAxis {
    /// The script's instance id.
    pub id: u64,
    /// The pane, with its axis.
    pub rect: Rect,
    /// The part of it the values are drawn in.
    pub area: Rect,
}

/// The panes whose axis answers a drag: those that show values and write them, so not a folded
/// one, one standing on a remembered scale, or the preview of a script being written.
pub(super) fn pane_axes(layout: &frame::FrameLayout) -> Vec<PaneAxis> {
    layout
        .pane_rects
        .iter()
        .zip(&layout.pane_outputs)
        .filter(|(rect, (id, pine))| {
            *id != PREVIEW_INSTANCE && pine.bar_count > 0 && shows_values(**rect)
        })
        .map(|(rect, (id, _))| PaneAxis {
            id: *id,
            rect: *rect,
            area: pane_plot(layout.plot, *rect),
        })
        .collect()
}

/// The own pane under the candles for `overlay=false` scripts, ported from `PineScriptPaneView`:
/// a value axis fitted to the script's outputs, sharing the price chart's horizontal layout so
/// bar slots line up with the candles above (the time axis stays up there). The pane takes the
/// canvas' grid, scale text and separator like the price chart does, each with its own scale.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_script_pane(
    painter: &egui::Painter,
    pane: Rect,
    price_plot: Rect,
    pine: &VisualOutput,
    shown: &[Kline],
    visible: VisibleBars,
    slot_width: f32,
    zoom: f64,
    x_for_index: &dyn Fn(i64) -> f32,
    width_for: &dyn Fn(i64) -> f32,
    style: &CanvasStyle,
    tick_xs: &[f32],
    pointer: Option<Pos2>,
    click: Option<Pos2>,
    drawings: &mut dyn FnMut(Pass, &egui::Painter, Rect, &PriceScale),
) -> DrawnPane {
    let plot = pane_plot(price_plot, pane);
    if plot.height() <= 1.0 {
        return DrawnPane::default();
    }
    let scale = pane_scale(pine, visible, shown, plot, slot_width, zoom);
    let y_for = |value: f64| scale.y(value);
    let labels = pane_labels(pine, visible, shown, plot.height(), slot_width, zoom, style);
    if let Some(grid) = style.vertical_grid {
        for x in tick_xs {
            if *x >= plot.left() && *x <= plot.right() {
                canvas::vertical(painter, *x, (plot.top(), plot.bottom()), grid);
            }
        }
    }
    for (value, label, bold) in labels {
        let y = y_for(value);
        if !y.is_finite() || y < plot.top() - 0.5 || y > plot.bottom() + 0.5 {
            continue;
        }
        if let Some(grid) = style.horizontal_grid {
            canvas::horizontal(painter, (plot.left(), plot.right()), y, grid);
        }
        price_text::paint_weighted(
            painter,
            Pos2::new(pane.right() - 7.0, y),
            Align2::RIGHT_CENTER,
            &label,
            style.price_font(),
            style.text_color,
            bold,
        );
    }
    // The user's drawings sit under the script's plots, as on TradingView.
    drawings(Pass::Under, painter, plot, &scale);
    let layer = PineLayer {
        pine,
        candles: shown,
        tail: visible.tail,
        in_pane: true,
        plot,
        // `location.top` and `bottom` stand from the lines the highest and lowest values reach.
        margins: {
            let (low, high) = crate::ui::pine::geometry::pane_domain(pine, visible, shown, 0.0);
            egui::Rangef::new(scale.y(high), scale.y(low))
        },
        slot_width,
        x_for_index,
        width_for,
        y_for: &y_for,
        // What hangs off a bar stands at that bar's price, read on the pane's own scale.
        price_y: &y_for,
        inverted: false,
    };
    let clipped = painter.with_clip_rect(plot.expand2(Vec2::new(0.0, 0.0)));
    layer.draw_background(&clipped);
    layer.draw_foreground(&clipped);
    drawings(Pass::Over, painter, plot, &scale);
    // Tables pin to the plot's corners and are never price-anchored, so they sit outside the
    // series clip.
    let tables = layer.draw_tables(painter);
    // The tooltip of a label or cell under the pointer, measured only while it is over the pane.
    let tooltip = pointer
        .filter(|pointer| plot.contains(*pointer) && layer.has_tooltips())
        .and_then(|pointer| {
            chart_render::target_at(&layer.hover_targets(painter), pointer).cloned()
        });
    let clicked = click.is_some_and(|at| {
        plot.contains(at)
            && indicator_hit::covers(painter, at, Targets::LINES_AND_MESHES, |painter| {
                layer.draw_targets(painter);
                layer.draw_trades_in_front(painter);
            })
    });
    DrawnPane {
        tooltip,
        tables,
        clicked,
    }
}

/// What a script pane's drawing leaves for the parts painted over it.
#[derive(Default)]
pub(super) struct DrawnPane {
    /// The tooltip of the label or table cell under the pointer.
    pub tooltip: Option<HoverTarget>,
    /// Where the script's tables stand, for the pane's buttons to keep clear of.
    pub tables: Vec<Rect>,
    /// Whether the click given was on what the script drew.
    pub clicked: bool,
}
