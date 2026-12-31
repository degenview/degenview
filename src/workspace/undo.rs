//! Undo and redo of drawing, indicator and market changes, and how a burst of restyles becomes one
//! step. A session can edit for days, so the history is bounded: at most [`STEP_LIMIT`] steps, and
//! a script's source is shared by every copy of its instance.

use super::ChartWorkspace;
use super::chart::drawing_sets::SharedChanges;
use super::chart::{Chart, MarketState};
use crate::model::drawings::moved_by;
use crate::model::drawings::patch::DrawingPatch;
use crate::model::overlay::OverlayId;
use crate::model::pine::script::SavedScript;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::{Drawing, DrawingCommand, IndicatorConfig};
use crate::ui::{ViewMove, ViewStep};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::IndicatorFeed;
use degenview_market_core::market::session::SessionMode;
use eframe::egui;
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

/// The most steps Undo keeps: past it the oldest is dropped.
const STEP_LIMIT: usize = 200;

/// A reversible change: what each chart it touched held before, so undo can restore them together.
/// The stack is the workspace's, in the order things happened, whatever they changed.
pub(super) struct UndoEntry {
    /// The chart the change was made on. Linked symbols change others with it, and linking them
    /// changes only the others.
    pub(super) chart_id: u64,
    /// Never empty.
    pub(super) parts: Vec<(u64, Snapshot)>,
}

impl UndoEntry {
    fn of(chart_id: u64, before: Snapshot) -> Self {
        Self {
            chart_id,
            parts: vec![(chart_id, before)],
        }
    }
}

/// The part of a chart an undoable change touched.
pub(super) enum Snapshot {
    /// What a batch of commands did to the chart's drawings, drawing by drawing.
    Drawings(DrawingPatch),
    /// The built-in indicators applied on a market that gave `feed`: on another they are not all
    /// the chart has, or more than it can draw.
    BuiltIns {
        feed: IndicatorFeed,
        config: IndicatorConfig,
    },
    /// The scripts on the chart.
    Scripts(Vec<crate::model::pine::instance::PineInstance>),
    /// The market the chart showed before it was replaced. Putting it back reloads the candles.
    Market(MarketState),
    /// The markets compared on the chart, with their looks: configuration only, never candles.
    /// `scale_mode` is set only by the add that switched the axis to Percent and by the removal of
    /// the last market that switched it back to Regular, so undoing either puts the axis back too
    /// (and redo switches it again); any other step leaves the mode alone.
    Overlays {
        list: crate::model::overlay::OverlayList,
        scale_mode: Option<crate::model::chart::price_scale::PriceScaleMode>,
    },
    /// What part of the chart was on screen before a Zoom In or Zoom out, and which way applying it
    /// takes Zoom out's history (a zoom is undone by going back; its inverse goes forward).
    View { step: ViewStep, direction: ViewMove },
    /// Several of the above restored together: one step for a change that touched them all
    /// (Remove indicators takes the compared markets with it).
    All(Vec<Snapshot>),
    /// The hours the chart showed, put back with the market that a pick of hours moved it from.
    Session(SessionMode),
}

impl Snapshot {
    /// The market `chart` shows. The indicators and scripts are no part of it: the chart fits them
    /// to whatever market it is given.
    pub(super) fn market_of(chart: &Chart) -> Self {
        Self::Market(chart.market_state())
    }

    /// This snapshot with `part` restored in the same step.
    fn and(self, part: Self) -> Self {
        match self {
            Self::All(mut parts) => {
                parts.push(part);
                Self::All(parts)
            }
            other => Self::All(vec![other, part]),
        }
    }

    /// The built-in indicators `chart` has now.
    pub(super) fn built_ins_of(chart: &Chart) -> Self {
        Self::BuiltIns {
            feed: chart.indicator_feed(),
            config: chart.indicators,
        }
    }

    /// The scripts `chart` holds now.
    pub(super) fn scripts_of(chart: &Chart) -> Self {
        Self::Scripts(chart.chart.pine_instances().to_vec())
    }

    /// Whether restoring this swaps the chart's market, which needs its candles loaded again.
    fn changes_market(&self) -> bool {
        match self {
            Self::Market(_) => true,
            Self::All(parts) => parts.iter().any(Self::changes_market),
            _ => false,
        }
    }

    /// Whether the indicators and scripts this puts on a chart were those of a market that gave
    /// `feed`; true of a step about neither.
    fn fits(&self, feed: IndicatorFeed) -> bool {
        match self {
            Self::BuiltIns { feed: on, .. } => *on == feed,
            Self::Scripts(_) => feed == IndicatorFeed::Bars,
            Self::All(parts) => parts.iter().all(|part| part.fits(feed)),
            _ => true,
        }
    }

    /// Carries a saved script into the scripts this step would put back.
    fn take_saved_script(&mut self, saved: &SavedScript) {
        match self {
            Self::Scripts(scripts) => {
                for script in scripts {
                    script.take_saved(saved);
                }
            }
            Self::All(parts) => {
                for part in parts {
                    part.take_saved_script(saved);
                }
            }
            _ => {}
        }
    }

    /// Puts this snapshot on `chart` and returns what the chart held, to undo the undo. `None` when
    /// it cannot be put back (a view of bars the chart no longer shows, drawings all changed
    /// elsewhere since): nothing changed.
    fn swap_into(self, chart: &mut Chart, shared: &mut SharedChanges) -> Option<Snapshot> {
        Some(match self {
            Self::Drawings(step) => {
                let market = chart.drawing_market();
                let (inverse, changes) = chart.drawings.revert(&market, &step)?;
                *shared = changes;
                Self::Drawings(inverse)
            }
            Self::BuiltIns { feed, config } => Self::BuiltIns {
                feed,
                config: std::mem::replace(&mut chart.indicators, config),
            },
            Self::Session(session) => Self::Session(std::mem::replace(&mut chart.session, session)),
            Self::Scripts(mut scripts) => {
                let current = Self::scripts_of(chart);
                // The step says which scripts are on the chart, not how their panes are laid out:
                // a script still there keeps its pane as the user has it now.
                for script in &mut scripts {
                    if let Some(now) = chart
                        .chart
                        .pine_instances()
                        .iter()
                        .find(|i| i.id == script.id)
                    {
                        script.pane = now.pane;
                    }
                }
                chart.chart.set_pine_instances(scripts);
                current
            }
            Self::Market(state) => Self::Market(chart.swap_market(state)),
            Self::Overlays { list, scale_mode } => Self::Overlays {
                list: std::mem::replace(&mut chart.overlays, list),
                scale_mode: scale_mode.map(|mode| std::mem::replace(&mut chart.scale_mode, mode)),
            },
            Self::View { step, direction } => Self::View {
                step: chart.chart.apply_view(step, direction)?,
                direction: direction.inverse(),
            },
            Self::All(parts) => Self::All(
                parts
                    .into_iter()
                    .map(|part| part.swap_into(chart, shared))
                    .collect::<Option<Vec<_>>>()?,
            ),
        })
    }
}

/// Puts a step on `stack`, dropping the oldest past [`STEP_LIMIT`].
fn push(stack: &mut VecDeque<UndoEntry>, entry: UndoEntry) {
    stack.push_back(entry);
    if stack.len() > STEP_LIMIT {
        stack.pop_front();
    }
}

/// How long after a restyle another of the same drawings still counts as the same edit.
pub(super) const RESTYLE_WINDOW: Duration = Duration::from_millis(800);

/// The drawings a batch restyles, when that is all the batch does; else none.
fn restyled_drawings(commands: &[DrawingCommand]) -> Vec<u64> {
    commands
        .iter()
        .map(|command| match command {
            DrawingCommand::Style { id, .. } => Some(*id),
            _ => None,
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// Whether restyling `drawings` of `chart_id` at `now` continues `last`.
fn restyle_merges(
    last: Option<&(u64, Vec<u64>, Instant)>,
    chart_id: u64,
    drawings: &[u64],
    now: Instant,
) -> bool {
    !drawings.is_empty()
        && last.is_some_and(|(chart, last, at)| {
            *chart == chart_id
                && last == drawings
                && now.saturating_duration_since(*at) <= RESTYLE_WINDOW
        })
}

/// The workspace's undo and redo stacks, and the runs of edits that collapse into one step (a
/// drawing's restyles, an overlay's colour drag). A new step ends the redo line and both runs. Undo
/// and redo move a step between the stacks, so together they never hold more than [`STEP_LIMIT`].
#[derive(Default)]
pub(super) struct UndoHistory {
    undo: VecDeque<UndoEntry>,
    redo: VecDeque<UndoEntry>,
    /// The last restyle, so a burst of them (dragging a colour picker) is one undo step.
    last_restyle: Option<(u64, Vec<u64>, Instant)>,
    /// The overlay colour edit just made, with no step taken since: chart, overlay and when. A
    /// drag of the colour picker continues it instead of stacking steps.
    last_overlay_style: Option<(u64, OverlayId, Instant)>,
}

impl UndoHistory {
    /// Takes a new step: what `chart_id` held before the change. It ends the redo line and any
    /// run of restyles.
    pub(super) fn record(&mut self, chart_id: u64, before: Snapshot) {
        self.record_change(chart_id, vec![(chart_id, before)]);
    }

    /// [`Self::record`] for one change that touched several charts, made on `chart_id`. A change
    /// that touched none is no step.
    pub(super) fn record_change(&mut self, chart_id: u64, parts: Vec<(u64, Snapshot)>) {
        if parts.is_empty() {
            return;
        }
        push(&mut self.undo, UndoEntry { chart_id, parts });
        self.redo.clear();
        self.end_runs();
    }

    /// A save is no step, and no step brings back the source from before it.
    pub(super) fn take_saved_script(&mut self, saved: &SavedScript) {
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            for (_, snapshot) in &mut entry.parts {
                snapshot.take_saved_script(saved);
            }
        }
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// How many steps Undo can take.
    #[cfg(test)]
    pub(super) fn steps(&self) -> usize {
        self.undo.len()
    }

    /// Forgets every step: they belonged to a layout that is no longer open.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets every step of a chart that is gone: pressing Undo would find nothing to put back.
    /// A step that touched other charts too keeps theirs.
    pub(super) fn forget_chart(&mut self, chart_id: u64) {
        self.forget(|id, _| id == chart_id);
    }

    /// Forgets what a chart's market, changed without an undo step, makes wrong to put back: the
    /// drawing steps taken on the market it left, and the indicator steps of a market that gave
    /// indicators something else than the `feed` of the new one.
    pub(super) fn forget_for_new_market(&mut self, chart_id: u64, feed: IndicatorFeed) {
        self.forget(|id, before| {
            id == chart_id
                && (matches!(before, Snapshot::Drawings(_))
                    || (!before.changes_market() && !before.fits(feed)))
        });
    }

    /// Drops what `gone` matches of the steps, undoable or redoable, and the steps left with
    /// nothing. A run of restyles ends too: its step may be among them. So does a colour run that
    /// lost a step; with none lost it goes on, as a chart forgets its views whenever it reloads.
    fn forget(&mut self, gone: impl Fn(u64, &Snapshot) -> bool) {
        self.last_restyle = None;
        let held = self.undo.len() + self.redo.len();
        for stack in [&mut self.undo, &mut self.redo] {
            stack.retain_mut(|entry| {
                entry.parts.retain(|(chart, before)| !gone(*chart, before));
                !entry.parts.is_empty()
            });
        }
        if self.undo.len() + self.redo.len() != held {
            self.last_overlay_style = None;
        }
    }

    /// Takes a drawing edit: `before` is the step to push, `None` when the edit continues the last
    /// restyle; `restyle` is the drawings a batch of restyles alone is about and when, which starts
    /// (or continues) a run.
    fn record_drawing_edit(
        &mut self,
        chart_id: u64,
        before: Option<Snapshot>,
        restyle: Option<(Vec<u64>, Instant)>,
    ) {
        if let Some(before) = before {
            push(&mut self.undo, UndoEntry::of(chart_id, before));
        }
        self.redo.clear();
        self.last_overlay_style = None;
        self.last_restyle = restyle.map(|(drawings, at)| (chart_id, drawings, at));
    }

    /// Takes a restyle that continues the last one into its step.
    fn extend_restyle(&mut self, later: DrawingPatch) {
        if let Some((_, Snapshot::Drawings(step))) = self
            .undo
            .back_mut()
            .and_then(|entry| entry.parts.first_mut())
        {
            step.then(later);
        }
    }

    /// Whether restyling `drawings` of `chart_id` at `now` continues the last restyle.
    fn continues_restyle(&self, chart_id: u64, drawings: &[u64], now: Instant) -> bool {
        restyle_merges(self.last_restyle.as_ref(), chart_id, drawings, now)
    }

    fn end_restyle_run(&mut self) {
        self.last_restyle = None;
    }

    fn end_runs(&mut self) {
        self.last_restyle = None;
        self.last_overlay_style = None;
    }

    /// Takes the newest step off the undo stack (or the redo stack).
    fn pop(&mut self, undoing: bool) -> Option<UndoEntry> {
        self.end_runs();
        if undoing {
            self.undo.pop_back()
        } else {
            self.redo.pop_back()
        }
    }

    /// Puts what a step replaced on the other stack, so the step can be taken back.
    fn push_inverse(&mut self, undoing: bool, entry: UndoEntry) {
        if undoing {
            push(&mut self.redo, entry);
        } else {
            push(&mut self.undo, entry);
        }
    }

    /// Whether a colour edit of `overlay` on `chart_id` at `now` continues the last one: the same
    /// overlay, no other step since, and within the restyle window.
    pub(super) fn continues_overlay_style(
        &self,
        chart_id: u64,
        overlay: OverlayId,
        now: Instant,
    ) -> bool {
        self.last_overlay_style.is_some_and(|(chart, last, at)| {
            chart == chart_id
                && last == overlay
                && now.saturating_duration_since(at) <= RESTYLE_WINDOW
        })
    }

    /// Notes the overlay edit just made: a colour edit of `(chart, overlay)` at `at` starts or
    /// continues a run, anything else (`None`) ends it.
    pub(super) fn set_overlay_style_run(&mut self, run: Option<(u64, OverlayId, Instant)>) {
        self.last_overlay_style = run;
    }

    /// Moves the overlay colour run back in time by `age`, as if the user had paused.
    #[cfg(test)]
    pub(super) fn age_overlay_style_run(&mut self, age: Duration) {
        if let Some((_, _, at)) = &mut self.last_overlay_style {
            *at -= age;
        }
    }
}

impl ChartWorkspace {
    pub(super) fn apply_drawing_commands(&mut self, chart_id: u64, commands: Vec<DrawingCommand>) {
        if commands.is_empty() {
            return;
        }
        if !self.charts.iter().any(|chart| chart.id == chart_id) {
            return;
        }
        // The chart has to know the tab's layout and show what others shared before it edits.
        self.follow_shared_drawings();
        // The toolbar's restyle of one drawing (and Paste style) sets what the tool's next drawing
        // looks like.
        let chosen = commands.iter().filter_map(|command| match command {
            DrawingCommand::Style {
                drawing,
                remember: true,
                ..
            } => Some(drawing),
            _ => None,
        });
        let looks: HashSet<u64> = chosen.clone().map(Drawing::stored_id).collect();
        self.remember_restyle(chosen);
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        let restyled = restyled_drawings(&commands);
        let now = Instant::now();
        let merge = self.history.continues_restyle(chart_id, &restyled, now);
        let picked = |drawings: &[Drawing]| -> Vec<Drawing> {
            drawings
                .iter()
                .filter(|drawing| restyled.contains(&drawing.id()))
                .cloned()
                .collect()
        };
        // A restyle that merges into the last step needs a copy of its own drawings alone.
        let before: Vec<Drawing> = if merge {
            picked(&chart.drawings)
        } else {
            chart.drawings.without_rulers()
        };
        // One batch is one undo step, and a batch that changes nothing (or only a ruler) none.
        let market = chart.drawing_market();
        let moved = moved_by(&commands, &chart.drawings);
        if let Some(shared) = chart.drawings.apply(&market, commands) {
            // A restyle that follows another of the same drawings moments ago is part of it.
            let step = if merge {
                if let Some(later) = DrawingPatch::between(&before, &picked(&chart.drawings)) {
                    self.history.extend_restyle(later.restyling(looks));
                }
                None
            } else {
                DrawingPatch::between(&before, &chart.drawings.without_rulers()).map(|step| {
                    step.moving(moved)
                        .restyling(looks)
                        .renumbering(shared.renumbered.clone())
                })
            };
            self.history.record_drawing_edit(
                chart_id,
                step.map(Snapshot::Drawings),
                (!restyled.is_empty()).then(|| (restyled.clone(), now)),
            );
            self.publish_shared(shared);
        } else if restyled.is_empty() {
            self.history.end_restyle_run();
        }
    }

    /// Puts the view a zoom left on the undo stack: Zoom In and Zoom out are steps like any edit,
    /// and a new step ends the redo line.
    pub(super) fn remember_view(&mut self, chart_id: u64, step: ViewStep, direction: ViewMove) {
        self.history
            .record(chart_id, Snapshot::View { step, direction });
    }

    /// Forgets the views `chart_id` could be put back to (all charts when `None`): they were
    /// positions in a series that is no longer there.
    pub(super) fn forget_views(&mut self, chart_id: Option<u64>) {
        let gone = |chart: u64, before: &Snapshot| {
            matches!(before, Snapshot::View { .. }) && chart_id.is_none_or(|id| chart == id)
        };
        self.history.forget(gone);
    }

    pub(super) fn undo(&mut self, ctx: &egui::Context) {
        self.step_through(true, ctx);
    }

    pub(super) fn redo(&mut self, ctx: &egui::Context) {
        self.step_through(false, ctx);
    }

    /// Shows `item` on `chart_id` as one undo step: the market it had comes back.
    /// `prediction` is the pick of a prediction event's choices. With symbols linked the other
    /// charts follow, in the same step. Returns whether anything changed.
    pub(super) fn replace_chart_market(
        &mut self,
        chart_id: u64,
        item: &WatchlistInstrument,
        prediction: Option<&SearchResult>,
        ctx: &egui::Context,
    ) -> bool {
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return false;
        };
        let before = Snapshot::market_of(chart);
        self.replace_market_from(chart_id, item, prediction, before, ctx)
    }

    /// [`Self::replace_chart_market`] to a market picked for the hours it has: the chart shows
    /// `session` there, and undoing puts the hours back with the market.
    pub(super) fn replace_market_showing(
        &mut self,
        chart_id: u64,
        item: &WatchlistInstrument,
        session: SessionMode,
        ctx: &egui::Context,
    ) -> bool {
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return false;
        };
        let before = Snapshot::market_of(chart);
        let shown = std::mem::replace(&mut chart.session, session);
        self.replace_market_from(
            chart_id,
            item,
            None,
            before.and(Snapshot::Session(shown)),
            ctx,
        )
    }

    fn replace_market_from(
        &mut self,
        chart_id: u64,
        item: &WatchlistInstrument,
        prediction: Option<&SearchResult>,
        before: Snapshot,
        ctx: &egui::Context,
    ) -> bool {
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return false;
        };
        let market = chart.market_state();
        self.switch_chart(chart_id, item, ctx);
        if let Some(result) = prediction {
            self.title_prediction(chart_id, result, ctx);
        }
        let mut parts = Vec::new();
        if self
            .charts
            .iter()
            .any(|chart| chart.id == chart_id && !chart.shows(&market))
        {
            parts.push((chart_id, before));
        }
        parts.extend(self.follow_symbol(chart_id, ctx));
        let changed = !parts.is_empty();
        self.history.record_change(chart_id, parts);
        changed
    }

    /// One press of Undo (or Redo): the newest step moves from one stack to the other. A view of
    /// bars the chart no longer shows cannot be put back, so it is dropped and the step beneath it
    /// is the one this press takes: a press that did nothing would be worse than skipping.
    /// A drawing on its way (a held arrow, a drag) is settled before history moves, or it
    /// would be stored afterwards as a new edit and empty Redo.
    fn end_drawing_moves(&mut self) {
        let moves: Vec<(u64, DrawingCommand)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| Some((chart.id, chart.chart.end_drawing_move()?)))
            .collect();
        for (chart_id, command) in moves {
            self.apply_drawing_commands(chart_id, vec![command]);
        }
    }

    fn step_through(&mut self, undoing: bool, ctx: &egui::Context) {
        self.end_drawing_moves();
        self.follow_shared_drawings();
        loop {
            let Some(entry) = self.history.pop(undoing) else {
                return;
            };
            let mut inverse = Vec::new();
            let mut reloads = Vec::new();
            for (chart_id, before) in entry.parts {
                let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
                    continue;
                };
                let changes_market = before.changes_market();
                let mut shared = SharedChanges::default();
                let Some(after) = before.swap_into(chart, &mut shared) else {
                    continue;
                };
                if changes_market {
                    reloads.push(chart_id);
                }
                // A look taken back or repeated is the last one the drawing was given.
                if let Snapshot::Drawings(step) = &after {
                    self.remember_restyle(step.restyled());
                }
                inverse.push((chart_id, after));
                self.publish_shared(shared);
            }
            if inverse.is_empty() {
                continue;
            }
            let moved = UndoEntry {
                chart_id: entry.chart_id,
                parts: inverse,
            };
            self.history.push_inverse(undoing, moved);
            // The chart the change was made on is turned to and told to linked tabs; those that
            // followed it only load.
            for &chart_id in reloads.iter().filter(|&&id| id != entry.chart_id) {
                self.reload_market(chart_id, ctx);
            }
            if reloads.contains(&entry.chart_id) {
                self.market_changed(entry.chart_id, ctx);
                if let Some(chart) = self.charts.iter().find(|chart| chart.id == entry.chart_id) {
                    let item = self.favorite_item(chart);
                    self.announce_market(&item);
                }
            }
            return;
        }
    }

    /// Puts `before` back on a chart outside the undo stacks.
    pub(super) fn put_back(&mut self, chart_id: u64, before: Snapshot, ctx: &egui::Context) {
        if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) {
            let mut shared = SharedChanges::default();
            let reloads = before.changes_market();
            before.swap_into(chart, &mut shared);
            self.publish_shared(shared);
            if reloads {
                self.reload_market(chart_id, ctx);
            }
        }
    }

    pub(super) fn drop_rulers(&mut self) {
        for chart in &mut self.charts {
            chart.drop_rulers();
        }
    }
}

impl Chart {
    /// Takes every measurement off the chart: the Ruler's and the one made with Shift.
    pub(super) fn drop_rulers(&mut self) {
        self.drawings.drop_rulers();
        self.chart.end_measure();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;
    use crate::model::drawings::template::style_for;
    use crate::model::pine::command::NewScript;
    use crate::model::pine::instance::PineInstance;
    use crate::workspace::test_support::{
        chart_with_drawings, drawing_ids, empty_workspace, rectangle,
    };

    #[test]
    fn restyles_of_one_drawing_in_a_burst_are_one_edit() {
        let now = Instant::now();
        let soon = now + Duration::from_millis(300);
        let late = now + Duration::from_secs(2);
        let last = Some((1, vec![7], now));
        let last = last.as_ref();
        assert!(restyle_merges(last, 1, &[7], soon));
        assert!(
            !restyle_merges(last, 1, &[7], late),
            "a pause starts a new edit"
        );
        assert!(!restyle_merges(last, 1, &[8], soon), "another drawing");
        assert!(!restyle_merges(last, 1, &[7, 8], soon), "more drawings");
        assert!(!restyle_merges(last, 2, &[7], soon), "another chart");
        assert!(!restyle_merges(None, 1, &[7], soon));
    }

    /// A removed chart leaves no presses behind, and a market gets no indicators back from a step
    /// taken on one that gave them something else to work from.
    #[test]
    fn steps_that_can_no_longer_be_taken_are_forgotten() {
        let script = || Snapshot::Scripts(Vec::new());
        let mut history = UndoHistory::default();
        history.record(1, script());
        history.record(2, script());
        history.forget_chart(2);
        assert_eq!(history.steps(), 1);
        history.record(1, Snapshot::Drawings(DrawingPatch::default()));
        history.forget_for_new_market(1, IndicatorFeed::Bars);
        assert_eq!(history.steps(), 1, "its scripts still fit");
        history.record(1, Snapshot::All(vec![script()]));
        history.forget_for_new_market(1, IndicatorFeed::Nothing);
        assert_eq!(history.steps(), 0);

        let ema = || Snapshot::BuiltIns {
            feed: IndicatorFeed::Values,
            config: IndicatorConfig::default(),
        };
        history.record(1, ema());
        history.forget_for_new_market(1, IndicatorFeed::Values);
        assert_eq!(history.steps(), 1, "another market of the same kind");
        history.forget_for_new_market(1, IndicatorFeed::Bars);
        assert_eq!(history.steps(), 0, "it knows nothing of what waited");
    }

    #[test]
    fn the_oldest_step_goes_when_the_history_is_full() {
        let mut history = UndoHistory::default();
        let steps = STEP_LIMIT as u64 + 5;
        for chart in 1..=steps {
            history.record(chart, Snapshot::Scripts(Vec::new()));
        }
        assert_eq!(history.steps(), STEP_LIMIT);
        assert_eq!(history.undo.front().map(|entry| entry.chart_id), Some(6));
        assert_eq!(history.undo.back().map(|entry| entry.chart_id), Some(steps));
    }

    /// Drawing edits push through their own path, which must respect the limit too.
    #[test]
    fn drawing_edits_are_bounded_and_undo_moves_steps_to_redo() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        for time in 1..=STEP_LIMIT as i64 + 5 {
            workspace.apply_drawing_commands(
                chart,
                vec![DrawingCommand::Replace {
                    id: 1,
                    drawing: rectangle(1, time * 1000),
                }],
            );
        }
        assert_eq!(workspace.history.undo.len(), STEP_LIMIT);
        for _ in 0..STEP_LIMIT + 5 {
            workspace.undo(&egui::Context::default());
        }
        assert_eq!(workspace.history.redo.len(), STEP_LIMIT);
        assert_eq!(
            workspace.charts[0].drawings[0].anchors()[0].time_ms,
            5000,
            "the five oldest edits can no longer be taken back"
        );
    }

    /// A full history keeps its length whatever is recorded, so the length cannot tell whether a
    /// step was taken since a colour edit.
    #[test]
    fn a_step_ends_a_colour_run_in_a_full_history() {
        let mut history = UndoHistory::default();
        for _ in 0..STEP_LIMIT {
            history.record(1, Snapshot::Scripts(Vec::new()));
        }
        let now = Instant::now();
        history.set_overlay_style_run(Some((1, OverlayId(7), now)));
        assert!(history.continues_overlay_style(1, OverlayId(7), now));
        history.record(1, Snapshot::Scripts(Vec::new()));
        assert!(!history.continues_overlay_style(1, OverlayId(7), now));
    }

    /// Changing a script's settings must not copy its source into the step.
    #[test]
    fn steps_hold_one_copy_of_a_source_whatever_settings_change() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let id = workspace
            .insert_script(
                chart,
                NewScript {
                    script_id: None,
                    name: "a".into(),
                    source: "plot(close)".into(),
                    inputs: Default::default(),
                    visible: true,
                },
            )
            .expect("added");
        for _ in 0..3 {
            workspace.toggle_script(chart, id);
        }
        let live = workspace.charts[0].chart.pine_instances()[0]
            .source
            .as_ptr();
        let held: Vec<*const u8> = workspace
            .history
            .undo
            .iter()
            .flat_map(|entry| &entry.parts)
            .filter_map(|(_, before)| match before {
                Snapshot::Scripts(scripts) => scripts.first().map(|s| s.source.as_ptr()),
                _ => None,
            })
            .collect();
        assert_eq!(held, vec![live; 3], "the steps after the add");
    }

    #[test]
    fn removing_a_chart_takes_its_steps_with_it() {
        let mut workspace = empty_workspace(3);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let drawings = Snapshot::Drawings(DrawingPatch::default());
        workspace.history.record(chart, drawings);
        assert!(workspace.history.can_undo());
        workspace.remove_chart(chart);
        assert!(!workspace.history.can_undo());
    }

    #[test]
    fn only_a_batch_of_restyles_alone_is_one() {
        let drawing = Drawing::Ruler {
            id: 3,
            a: crate::model::Anchor {
                time_ms: 0,
                price: 1.0,
            },
            b: crate::model::Anchor {
                time_ms: 1,
                price: 2.0,
            },
            pane: None,
        };
        let style = DrawingCommand::Style {
            id: 3,
            drawing: drawing.clone(),
            remember: true,
        };
        assert_eq!(restyled_drawings(std::slice::from_ref(&style)), [3]);
        assert_eq!(restyled_drawings(&[style.clone(), style.clone()]), [3, 3]);
        assert!(restyled_drawings(&[style, DrawingCommand::Remove(3)]).is_empty());
        assert!(restyled_drawings(&[]).is_empty());
    }

    #[test]
    fn one_batch_of_drawing_commands_is_one_undo_step_and_redo_replays_it() {
        let mut workspace = empty_workspace(8);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        // Draw, move (two commands at once), delete: three steps.
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(2, 500))]);
        workspace.apply_drawing_commands(
            chart,
            vec![
                DrawingCommand::Replace {
                    id: 1,
                    drawing: rectangle(1, 900),
                },
                DrawingCommand::Replace {
                    id: 2,
                    drawing: rectangle(2, 950),
                },
            ],
        );
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(1)]);
        assert_eq!(drawing_ids(&workspace, chart), vec![2]);

        workspace.undo(&egui::Context::default());
        assert_eq!(drawing_ids(&workspace, chart), vec![1, 2]);
        assert_eq!(
            workspace.charts[0].drawings[0].anchors()[0].time_ms,
            900,
            "the move came back as one step"
        );
        workspace.undo(&egui::Context::default());
        assert_eq!(workspace.charts[0].drawings[0].anchors()[0].time_ms, 100);
        workspace.undo(&egui::Context::default());
        assert_eq!(drawing_ids(&workspace, chart), vec![1]);
        workspace.undo(&egui::Context::default());
        assert_eq!(
            drawing_ids(&workspace, chart),
            vec![1],
            "nothing earlier to undo"
        );

        for _ in 0..3 {
            workspace.redo(&egui::Context::default());
        }
        assert_eq!(drawing_ids(&workspace, chart), vec![2]);
        // A new edit clears what could be redone.
        workspace.undo(&egui::Context::default());
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(3, 0))]);
        workspace.redo(&egui::Context::default());
        assert_eq!(drawing_ids(&workspace, chart), vec![1, 2, 3]);
    }

    #[test]
    fn a_ruler_and_a_batch_that_changes_nothing_leave_no_undo_entry() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let ruler = Drawing::Ruler {
            id: 50,
            a: crate::model::Anchor {
                time_ms: 0,
                price: 1.0,
            },
            b: crate::model::Anchor {
                time_ms: 9,
                price: 2.0,
            },
            pane: None,
        };
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(ruler)]);
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Replace {
                id: 1,
                drawing: rectangle(1, 100),
            }],
        );
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(404)]);
        assert!(workspace.history.undo.is_empty(), "no entries");
        assert_eq!(workspace.charts[0].drawings.len(), 2, "the ruler is there");
        // A persisted chart never carries it.
        assert!(
            workspace.persisted().charts[0]
                .drawings
                .all()
                .all(|d| !d.is_ruler())
        );
    }

    #[test]
    fn putting_the_tool_down_takes_the_ruler_with_it() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let ruler = Drawing::Ruler {
            id: 50,
            a: crate::model::Anchor {
                time_ms: 0,
                price: 1.0,
            },
            b: crate::model::Anchor {
                time_ms: 9,
                price: 2.0,
            },
            pane: None,
        };
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(ruler)]);
        workspace.toggle_tool(Tool::Ruler);
        workspace.put_down_tool();
        assert_eq!(workspace.tools.active_tool(), Tool::Cursor);
        assert_eq!(drawing_ids(&workspace, chart), vec![1], "the ruler is gone");
    }

    #[test]
    fn a_burst_of_restyles_is_one_undo_step() {
        let mut workspace = empty_workspace(10);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let restyle = |width: f32| {
            let mut drawing = rectangle(1, 100);
            let mut style = *drawing.style().expect("style");
            style.stroke.width = width;
            drawing.set_style(style);
            DrawingCommand::Style {
                id: 1,
                drawing,
                remember: true,
            }
        };
        // Dragging a colour picker sends one restyle per frame.
        for width in [3.0, 4.0, 5.0, 6.0] {
            workspace.apply_drawing_commands(chart, vec![restyle(width)]);
        }
        assert_eq!(workspace.history.undo.len(), 1);
        assert_eq!(
            workspace.charts[0].drawings[0]
                .style()
                .unwrap()
                .stroke
                .width,
            6.0
        );
        workspace.undo(&egui::Context::default());
        assert_eq!(
            workspace.charts[0].drawings[0]
                .style()
                .unwrap()
                .stroke
                .width,
            Tool::Rectangle.default_style().stroke.width,
            "back to how it was before the burst"
        );
        // After an undo the next restyle starts a new step.
        workspace.apply_drawing_commands(chart, vec![restyle(8.0)]);
        workspace.apply_drawing_commands(chart, vec![restyle(9.0)]);
        assert_eq!(workspace.history.undo.len(), 1);
        // Another edit in between ends the burst.
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(2, 300))]);
        workspace.apply_drawing_commands(chart, vec![restyle(10.0)]);
        assert_eq!(workspace.history.undo.len(), 3);
    }

    #[test]
    fn restyling_several_drawings_is_one_step_and_no_tools_default() {
        let mut workspace = empty_workspace(13);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let restyle = |id: u64, width: f32| {
            let mut drawing = rectangle(id, id as i64 * 100);
            let mut style = *drawing.style().expect("style");
            style.stroke.width = width;
            drawing.set_style(style);
            DrawingCommand::Style {
                id,
                drawing,
                remember: false,
            }
        };
        let own = Tool::Rectangle.default_style().stroke.width;
        // The second drawing has the first width picked already, and changes only later.
        workspace.apply_drawing_commands(chart, vec![restyle(1, 6.0), restyle(2, own)]);
        workspace.apply_drawing_commands(chart, vec![restyle(1, 8.0), restyle(2, 8.0)]);
        assert_eq!(workspace.history.undo.len(), 1);
        // A control only one of them has (a fill among lines) is still a restyle of several.
        workspace.apply_drawing_commands(chart, vec![restyle(1, 9.0)]);
        assert!(workspace.drawing_templates().defaults().is_empty());
        assert_eq!(
            workspace.history.undo.len(),
            2,
            "other drawings, another edit"
        );

        workspace.undo(&egui::Context::default());
        workspace.undo(&egui::Context::default());
        for drawing in workspace.charts[0].drawings.iter() {
            assert_eq!(drawing.style().expect("style").stroke.width, own);
        }
        assert!(
            workspace.drawing_templates().defaults().is_empty(),
            "taking it back sets none either"
        );
    }

    /// TradingView makes the last thickness a user picked on a tool the thickness of that tool's
    /// next drawing, per tool and not for drawings that exist already.
    #[test]
    fn a_restyle_becomes_the_tools_default_for_the_next_drawing() {
        let mut workspace = empty_workspace(11);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let mut drawing = rectangle(1, 100);
        let mut style = *drawing.style().expect("style");
        style.stroke.width = 4.0;
        drawing.set_style(style);
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Style {
                id: 1,
                drawing,
                remember: true,
            }],
        );

        let defaults = workspace.drawing_templates().defaults().clone();
        assert_eq!(defaults[&Tool::Rectangle].stroke.width, 4.0);
        assert!(
            !defaults.contains_key(&Tool::Ellipse),
            "another tool keeps its own look"
        );
        // A restyle that matches the built-in look stores nothing new.
        let mut other = empty_workspace(12);
        let chart = chart_with_drawings(&mut other, "BTCUSDT", &[1]);
        other.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Style {
                id: 1,
                drawing: rectangle(1, 100),
                remember: true,
            }],
        );
        assert!(other.drawing_templates().defaults().is_empty());
    }

    /// The thickness a tool's next drawing starts with.
    fn next_width(workspace: &mut ChartWorkspace, tool: Tool) -> f32 {
        let defaults = workspace.drawing_templates().defaults().clone();
        style_for(tool, &defaults).stroke.width
    }

    fn thick(id: u64, width: f32) -> Drawing {
        let mut drawing = rectangle(id, id as i64 * 100);
        let mut style = *drawing.style().expect("style");
        style.stroke.width = width;
        drawing.set_style(style);
        drawing
    }

    /// Measured on TradingView: a restyle that is undone or redone gives the tool's next drawing
    /// the look it put back on the drawing, which need not be the default from before.
    #[test]
    fn undoing_and_redoing_a_restyle_takes_the_tools_default_along() {
        let mut workspace = empty_workspace(15);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let ctx = egui::Context::default();
        let restyle = |workspace: &mut ChartWorkspace, id: u64, width: f32| {
            workspace.history.end_restyle_run();
            let drawing = thick(id, width);
            workspace.apply_drawing_commands(
                chart,
                vec![DrawingCommand::Style {
                    id,
                    drawing,
                    remember: true,
                }],
            );
        };

        restyle(&mut workspace, 1, 4.0);
        restyle(&mut workspace, 2, 1.0);
        restyle(&mut workspace, 1, 6.0);
        assert_eq!(next_width(&mut workspace, Tool::Rectangle), 6.0);
        workspace.undo(&ctx);
        assert_eq!(next_width(&mut workspace, Tool::Rectangle), 4.0);
        workspace.redo(&ctx);
        assert_eq!(next_width(&mut workspace, Tool::Rectangle), 6.0);

        // A burst is one step, and undoing it puts back the look from before all of it.
        restyle(&mut workspace, 2, 3.0);
        let drawing = thick(2, 5.0);
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Style {
                id: 2,
                drawing,
                remember: true,
            }],
        );
        workspace.undo(&ctx);
        assert_eq!(next_width(&mut workspace, Tool::Rectangle), 1.0);
    }

    #[test]
    fn undoing_anything_but_a_restyle_leaves_the_tools_default() {
        let mut workspace = empty_workspace(16);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let ctx = egui::Context::default();
        let drawing = thick(1, 4.0);
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Style {
                id: 1,
                drawing,
                remember: true,
            }],
        );

        // An edit that is no restyle (an MCP client's) may change the look all the same.
        let drawing = thick(2, 8.0);
        for command in [
            DrawingCommand::Replace { id: 2, drawing },
            DrawingCommand::Add(rectangle(3, 300)),
            DrawingCommand::Remove(2),
        ] {
            workspace.apply_drawing_commands(chart, vec![command]);
            workspace.undo(&ctx);
            assert_eq!(next_width(&mut workspace, Tool::Rectangle), 4.0);
            workspace.redo(&ctx);
            assert_eq!(next_width(&mut workspace, Tool::Rectangle), 4.0);
            workspace.undo(&ctx);
        }
    }

    // MARK: Zoom steps

    /// What the grid does when a card reports a zoom: record the view it left.
    fn zoomed(workspace: &mut ChartWorkspace, chart_id: u64, visible: usize, offset: f64) {
        let card = &mut workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .expect("chart")
            .chart;
        card.zoom_to_for_test(visible, offset);
        let before = card.take_zoomed().expect("zoomed");
        workspace.remember_view(chart_id, before, ViewMove::Back);
    }

    fn chart_offset(workspace: &ChartWorkspace, chart_id: u64) -> f64 {
        workspace
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .expect("chart")
            .chart
            .saved_viewport()
            .right_offset
    }

    fn history(workspace: &ChartWorkspace) -> usize {
        workspace.charts[0].chart.zoom_history_len()
    }

    #[test]
    fn a_zoom_is_an_undo_step_and_redo_replays_it() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.mark_clean();
        zoomed(&mut workspace, chart, 40, 30.0);

        workspace.undo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 0.0, "back where it was");
        workspace.redo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 30.0, "zoomed again");
        workspace.undo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 0.0);
        assert!(
            !workspace.is_dirty(),
            "a view is not part of what a layout stores"
        );
    }

    #[test]
    fn a_new_step_ends_the_redo_line_and_steps_run_in_the_order_they_happened() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(1)]);
        zoomed(&mut workspace, chart, 40, 30.0);

        // Undo takes the zoom first, then the removal.
        workspace.undo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 0.0);
        assert!(
            drawing_ids(&workspace, chart).is_empty(),
            "the zoom came last"
        );
        workspace.undo(&egui::Context::default());
        assert_eq!(drawing_ids(&workspace, chart), vec![1]);

        // Zooming again after an undo drops what could have been redone.
        zoomed(&mut workspace, chart, 60, 10.0);
        assert!(workspace.history.redo.is_empty());
    }

    #[test]
    fn zoom_out_is_an_undo_step_and_the_history_follows_undo_and_redo() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.focused = Some(chart);
        zoomed(&mut workspace, chart, 40, 30.0);
        assert!(workspace.charts[0].chart.can_zoom_out());

        workspace.zoom_out_focused();
        assert_eq!(chart_offset(&workspace, chart), 0.0);
        assert!(!workspace.charts[0].chart.can_zoom_out());
        assert_eq!(workspace.history.undo.len(), 2, "Zoom out is a step too");

        // Undoing it zooms back in, and Zoom out is offered again.
        workspace.undo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 30.0);
        assert!(workspace.charts[0].chart.can_zoom_out());
        // Undoing the zoom itself leaves nothing to zoom out of.
        workspace.undo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 0.0);
        assert!(!workspace.charts[0].chart.can_zoom_out());
        // Redo brings both back, history included.
        workspace.redo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 30.0);
        assert!(workspace.charts[0].chart.can_zoom_out());
        workspace.redo(&egui::Context::default());
        assert_eq!(chart_offset(&workspace, chart), 0.0);
        assert!(!workspace.charts[0].chart.can_zoom_out());
    }

    #[test]
    fn undoing_past_the_history_cap_never_offers_a_forward_zoom_out() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let cap = crate::model::chart::viewport::zoom::MAX_BACK;
        let zooms = cap + 2;
        for i in 1..=zooms {
            zoomed(&mut workspace, chart, 120 - 10 * i, 10.0 * i as f64);
        }
        assert_eq!(history(&workspace), cap, "the history keeps the newest few");

        // Undo every zoom: the history empties as the zooms it lists are undone and stays empty
        // for the ones it had already forgotten.
        for undone in 1..=zooms {
            workspace.undo(&egui::Context::default());
            assert_eq!(
                history(&workspace),
                cap.saturating_sub(undone),
                "after undoing {undone}"
            );
            assert_eq!(
                workspace.charts[0].chart.can_zoom_out(),
                undone < cap,
                "Zoom out is only offered for a zoom that can still be undone, {undone}"
            );
        }
        assert_eq!(chart_offset(&workspace, chart), 0.0);

        // Redo them all: each one offers the view it came from, up to the cap.
        for redone in 1..=zooms {
            workspace.redo(&egui::Context::default());
            assert_eq!(
                history(&workspace),
                redone.min(cap),
                "after redoing {redone}"
            );
            assert!(workspace.charts[0].chart.can_zoom_out());
        }
        assert_eq!(chart_offset(&workspace, chart), 10.0 * zooms as f64);
    }

    #[test]
    fn a_view_of_another_series_is_dropped_and_the_step_beneath_it_is_undone() {
        let mut workspace = empty_workspace(9);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(1)]);
        zoomed(&mut workspace, chart, 40, 30.0);
        // The bars the offset counted are gone.
        workspace.charts[0]
            .chart
            .set_chart_type(crate::model::ChartType::Renko);
        let viewport = workspace.charts[0].chart.saved_viewport();

        workspace.undo(&egui::Context::default());
        assert_eq!(
            workspace.charts[0].chart.saved_viewport(),
            viewport,
            "the stale view was not put on the new series"
        );
        assert!(
            !workspace.charts[0].chart.can_zoom_out(),
            "and made no Zoom out"
        );
        assert_eq!(
            drawing_ids(&workspace, chart),
            vec![1],
            "the press undid the step beneath it instead of doing nothing"
        );
        assert!(workspace.history.undo.is_empty());
    }

    #[test]
    fn views_are_forgotten_with_the_series_they_belonged_to() {
        let mut workspace = empty_workspace(9);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[2]);
        zoomed(&mut workspace, first, 40, 30.0);
        zoomed(&mut workspace, second, 40, 30.0);
        workspace.apply_drawing_commands(first, vec![DrawingCommand::Remove(1)]);
        workspace.forget_views(Some(first));
        // The other chart's view and the drawing step stay.
        assert_eq!(workspace.history.undo.len(), 2);
        assert!(workspace.history.undo.iter().any(|e| e.chart_id == second));
        workspace.forget_views(None);
        assert_eq!(workspace.history.undo.len(), 1);
        assert!(matches!(
            workspace.history.undo[0].parts[..],
            [(_, Snapshot::Drawings(_))]
        ));
    }

    fn replace(
        workspace: &mut ChartWorkspace,
        chart: u64,
        source: degenview_market_core::DataSource,
        symbol: &str,
        ctx: &egui::Context,
    ) -> bool {
        let item = WatchlistInstrument::from_market(source, symbol, symbol);
        workspace.replace_chart_market(chart, &item, None, ctx)
    }

    fn market(workspace: &ChartWorkspace) -> (degenview_market_core::DataSource, String) {
        (
            workspace.charts[0].source,
            workspace.charts[0].symbol.clone(),
        )
    }

    #[test]
    fn replacing_a_chart_is_one_undo_step_that_brings_back_its_market() {
        use degenview_market_core::DataSource;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(11);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.charts[0].indicators.show_ema = true;

        assert!(replace(
            &mut workspace,
            chart,
            DataSource::Coinbase,
            "ETH-USD",
            &ctx
        ));
        assert_eq!(market(&workspace), (DataSource::Coinbase, "ETH-USD".into()));
        assert!(
            workspace.charts[0].indicators.show_ema,
            "a market keeps them"
        );
        assert_eq!(workspace.history.undo.len(), 1);

        workspace.undo(&ctx);
        assert_eq!(market(&workspace), (DataSource::Binance, "BTCUSDT".into()));
        assert_eq!(drawing_ids(&workspace, chart), vec![1]);
        workspace.redo(&ctx);
        assert_eq!(market(&workspace), (DataSource::Coinbase, "ETH-USD".into()));
        workspace.undo(&ctx);
        assert_eq!(market(&workspace), (DataSource::Binance, "BTCUSDT".into()));
    }

    #[test]
    fn undo_walks_back_through_drawings_and_market_changes_in_the_order_they_happened() {
        use degenview_market_core::DataSource;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let add = |workspace: &mut ChartWorkspace, id| {
            workspace.apply_drawing_commands(
                chart,
                vec![DrawingCommand::Add(rectangle(id, id as i64 * 100))],
            );
        };
        add(&mut workspace, 2);
        assert!(replace(
            &mut workspace,
            chart,
            DataSource::Binance,
            "ETHUSDT",
            &ctx
        ));
        add(&mut workspace, 3);
        assert_eq!(drawing_ids(&workspace, chart), vec![3]);

        workspace.undo(&ctx);
        assert!(drawing_ids(&workspace, chart).is_empty());
        workspace.undo(&ctx);
        assert_eq!(market(&workspace).1, "BTCUSDT");
        assert_eq!(drawing_ids(&workspace, chart), vec![1, 2]);
        workspace.undo(&ctx);
        assert_eq!(drawing_ids(&workspace, chart), vec![1]);

        workspace.redo(&ctx);
        workspace.redo(&ctx);
        assert_eq!(market(&workspace).1, "ETHUSDT");
        assert!(drawing_ids(&workspace, chart).is_empty());
        workspace.redo(&ctx);
        assert_eq!(drawing_ids(&workspace, chart), vec![3]);
    }

    #[test]
    fn a_market_that_takes_fewer_indicators_removes_the_others_and_undo_brings_them_back() {
        use degenview_market_core::DataSource;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(12);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.charts[0].indicators.show_ema = true;
        workspace.charts[0].indicators.show_volume = true;
        workspace.charts[0]
            .chart
            .add_pine_instance(None, "Mine", "plot(close)");

        for (source, symbol, ema) in [
            (DataSource::Polymarket, "some-market", true),
            (DataSource::CoinMarketCap, "fear-greed", false),
        ] {
            assert!(replace(&mut workspace, chart, source, symbol, &ctx));
            assert_eq!(
                workspace.charts[0].indicators,
                IndicatorConfig {
                    show_ema: ema,
                    ..IndicatorConfig::default()
                }
            );
            assert!(workspace.charts[0].chart.pine_instances().is_empty());
            assert_eq!(workspace.history.undo.len(), 1, "one step for both");

            workspace.undo(&ctx);
            assert_eq!(market(&workspace), (DataSource::Binance, "BTCUSDT".into()));
            assert!(workspace.charts[0].indicators.show_ema);
            assert!(workspace.charts[0].indicators.show_volume);
            assert_eq!(workspace.charts[0].chart.pine_instances().len(), 1);
            workspace.redo(&ctx);
            assert!(workspace.charts[0].chart.pine_instances().is_empty());
            workspace.undo(&ctx);
        }
    }

    /// The chart's scripts with `change` applied to the one named `name`.
    fn lay_out(workspace: &mut ChartWorkspace, name: &str, change: impl Fn(&mut PineInstance)) {
        let mut scripts = workspace.charts[0].chart.pine_instances().to_vec();
        scripts
            .iter_mut()
            .filter(|script| script.name == name)
            .for_each(change);
        workspace.charts[0].chart.set_pine_instances(scripts);
    }

    fn layout_of(workspace: &ChartWorkspace, name: &str) -> (bool, Option<f32>) {
        let script = workspace.charts[0]
            .chart
            .pine_instances()
            .iter()
            .find(|script| script.name == name)
            .expect("script");
        (script.pane.collapsed, script.pane.share)
    }

    #[test]
    fn undo_and_redo_of_a_script_change_leave_the_panes_as_the_user_has_them() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(14);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.charts[0]
            .chart
            .add_pine_instance(None, "First", "plot(close)");
        workspace
            .history
            .record(chart, Snapshot::scripts_of(&workspace.charts[0]));
        workspace.charts[0]
            .chart
            .add_pine_instance(None, "Second", "plot(close)");
        // Laid out after the step was recorded: the snapshot knows nothing of it.
        lay_out(&mut workspace, "First", |script| {
            script.pane.share = Some(0.25);
            script.pane.collapsed = true;
        });

        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].chart.pine_instances().len(), 1);
        assert_eq!(layout_of(&workspace, "First"), (true, Some(0.25)));
        workspace.redo(&ctx);
        assert_eq!(workspace.charts[0].chart.pine_instances().len(), 2);
        assert_eq!(layout_of(&workspace, "First"), (true, Some(0.25)));
    }

    #[test]
    fn a_saved_script_reaches_its_charts_and_undo_does_not_bring_the_old_source_back() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(18);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let script = |id: &str| {
            let id = Some(id.to_owned());
            crate::model::pine::command::NewScript::new(id, "Old name", "plot(open)")
        };
        let mine = workspace
            .insert_script(chart, script("mine"))
            .expect("added");
        workspace
            .insert_script(chart, script("other"))
            .expect("added");
        workspace.toggle_script(chart, mine);

        let saved = SavedScript {
            id: "mine".into(),
            name: "New name".into(),
            source: "plot(close)".into(),
        };
        let sources = |workspace: &ChartWorkspace| {
            workspace.charts[0]
                .chart
                .pine_instances()
                .iter()
                .map(|i| (i.source.to_string(), i.visible))
                .collect::<Vec<_>>()
        };
        let (new, old) = ("plot(close)".to_owned(), "plot(open)".to_owned());

        workspace.charts[0].chart.set_pine_logging(mine, false);
        assert!(workspace.script_saved(&saved));
        assert!(!workspace.charts[0].chart.pine_logging(mine));
        assert_eq!(
            sources(&workspace),
            [(new.clone(), false), (old.clone(), true)]
        );
        assert!(!workspace.script_saved(&saved), "nothing left to change");

        // The save is no step: undo takes back the eye, on the saved source.
        workspace.undo(&ctx);
        assert_eq!(sources(&workspace), [(new.clone(), true), (old, true)]);
        workspace.undo(&ctx);
        assert_eq!(sources(&workspace), [(new, true)]);
    }

    #[test]
    fn undoing_a_script_step_leaves_the_built_in_indicators_alone() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(16);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let id = workspace
            .insert_script(
                chart,
                crate::model::pine::command::NewScript::new(None, "Mine", "plot(close)"),
            )
            .expect("added");
        workspace.toggle_script(chart, id);
        // The built-in's eye and period record no step of their own.
        workspace.charts[0].indicators.show_ema = true;
        workspace.charts[0].indicators.ema_period = 200;
        let as_set = workspace.charts[0].indicators;

        workspace.undo(&ctx);
        assert!(workspace.charts[0].chart.pine_instances()[0].visible);
        assert_eq!(workspace.charts[0].indicators, as_set);
        workspace.undo(&ctx);
        assert!(workspace.charts[0].chart.pine_instances().is_empty());
        assert_eq!(workspace.charts[0].indicators, as_set);
    }

    #[test]
    fn undoing_a_script_step_keeps_the_runs_of_the_scripts_that_stay() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(17);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        let script =
            |name: &str| crate::model::pine::command::NewScript::new(None, name, "plot(close)");
        let kept = workspace
            .insert_script(chart, script("Kept"))
            .expect("added");
        workspace
            .insert_script(chart, script("Other"))
            .expect("added");
        // As the person leaves it after a run: a choice only a run's bookkeeping holds.
        workspace.charts[0].chart.set_pine_logging(kept, false);

        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].chart.pine_instances().len(), 1);
        assert!(!workspace.charts[0].chart.pine_logging(kept));
    }

    #[test]
    fn a_script_that_comes_back_has_the_layout_it_was_removed_with() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(15);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        workspace.charts[0]
            .chart
            .add_pine_instance(None, "Mine", "plot(close)");
        lay_out(&mut workspace, "Mine", |script| {
            script.pane.share = Some(0.4)
        });
        workspace
            .history
            .record(chart, Snapshot::scripts_of(&workspace.charts[0]));
        workspace.charts[0].chart.set_pine_instances(Vec::new());

        workspace.undo(&ctx);
        assert_eq!(layout_of(&workspace, "Mine"), (false, Some(0.4)));
    }

    #[test]
    fn showing_the_same_market_or_following_a_link_leaves_no_step() {
        use degenview_market_core::DataSource;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(13);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        assert!(!replace(
            &mut workspace,
            chart,
            DataSource::Binance,
            "BTCUSDT",
            &ctx
        ));
        assert!(!replace(
            &mut workspace,
            999,
            DataSource::Binance,
            "ETHUSDT",
            &ctx
        ));
        assert!(workspace.history.undo.is_empty());

        // Tab Linking moves the market without it being this tab's own edit.
        let item = WatchlistInstrument::from_market(DataSource::Binance, "ETHUSDT", "ETHUSDT");
        assert!(workspace.switch_chart(chart, &item, &ctx));
        assert!(workspace.history.undo.is_empty());
    }

    #[test]
    fn a_new_replacement_ends_the_redo_line() {
        use degenview_market_core::DataSource;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(14);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
        replace(&mut workspace, chart, DataSource::Binance, "ETHUSDT", &ctx);
        workspace.undo(&ctx);
        assert_eq!(workspace.history.redo.len(), 1);
        replace(&mut workspace, chart, DataSource::Binance, "SOLUSDT", &ctx);
        assert!(workspace.history.redo.is_empty());
        workspace.undo(&ctx);
        assert_eq!(market(&workspace), (DataSource::Binance, "BTCUSDT".into()));
    }
}
