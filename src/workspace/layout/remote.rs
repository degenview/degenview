//! A saved layout changed underneath an open tab: another tab saved it, or iCloud Sync stored
//! another Mac's edit. The tab holds its own copy of the charts and writes all of it on a save, so
//! it has to take the change in first. Three-way, against the row as the tab last saw it: what
//! only one side changed is kept, and where both changed the same thing the tab's version wins,
//! as for drawings.

use crate::model::pine::instance::PineInstance;
use crate::model::{ChartConfig, ChartStudies, IndicatorConfig, LayoutSnapshot, SavedView};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use degenview_chart_core::grid;
use std::collections::HashSet;

/// The structure a stored layout holds, as a tab that opened it takes its fingerprint.
pub(super) fn snapshot_of(view: &SavedView) -> LayoutSnapshot {
    let ids: Vec<u64> = view.charts.iter().map(|chart| chart.id).collect();
    // Only a row from before columns were saved mints any, and the snapshot keeps no column id.
    let mut column_id = 0;
    let columns = grid::resolved(view.columns.as_deref(), &ids, &mut column_id);
    LayoutSnapshot {
        timeframe: view.timeframe,
        configs: view
            .charts
            .iter()
            .map(|chart| {
                let (indicators, scripts) = chart.opened_studies();
                ChartConfig {
                    id: chart.id,
                    symbol: chart.symbol.clone(),
                    source: chart.source,
                    timeframe: chart.timeframe,
                    scale_mode: chart.price_scale_mode(),
                    scale_inverted: chart.scale_inverted,
                    session: chart.session,
                    appearance: chart.appearance,
                    card: chart.card,
                    overlays: chart.overlays.clone(),
                    studies: Some(ChartStudies::new(indicators, &scripts)),
                }
            })
            .collect(),
        columns: columns.iter().map(|c| c.chart_ids().to_vec()).collect(),
        sizes: grid::sizes(&columns),
        sync: view.sync,
    }
}

fn pick<T: PartialEq + Clone>(base: &T, local: &T, remote: &T) -> T {
    if local == base { remote } else { local }.clone()
}

/// Each switch and setting on its own: one Mac's EMA and the other's volume both stay.
fn merge_indicators(
    base: IndicatorConfig,
    local: IndicatorConfig,
    remote: IndicatorConfig,
) -> IndicatorConfig {
    let value = |config| serde_json::to_value::<IndicatorConfig>(config).ok();
    let merged = || {
        let (base, mut merged, remote) = (value(base)?, value(local)?, value(remote)?);
        for (key, value) in merged.as_object_mut()? {
            if base.get(key) == Some(value) {
                *value = remote.get(key)?.clone();
            }
        }
        serde_json::from_value(merged).ok()
    };
    merged().unwrap_or_else(|| pick(&base, &local, &remote))
}

/// Whether two instances are the same edit of a script, as the layout's fingerprint compares them.
fn same_script(a: &PineInstance, b: &PineInstance) -> bool {
    let one =
        |i: &PineInstance| ChartStudies::new(IndicatorConfig::default(), std::slice::from_ref(i));
    one(a) == one(b)
}

/// The three-way merge of a list whose items have ids: items by `merge`, additions of both sides,
/// removals of either unless the other changed the item (or `keep` says it did).
fn merge_by_id<T: Clone>(
    base: &[T],
    local: &[T],
    remote: &[T],
    id: impl Fn(&T) -> u64,
    same: impl Fn(&T, &T) -> bool,
    keep: impl Fn(u64) -> bool,
    merge: impl Fn(&T, &T, &T) -> T,
) -> Vec<T> {
    let find = |list: &[T], wanted: u64| list.iter().find(|item| id(item) == wanted).cloned();
    let merged = |wanted: u64| match (
        find(base, wanted),
        find(local, wanted),
        find(remote, wanted),
    ) {
        (Some(base), Some(local), Some(remote)) => Some(merge(&base, &local, &remote)),
        // Removed elsewhere: it goes, unless it was edited here.
        (Some(base), Some(local), None) => (!same(&base, &local) || keep(wanted)).then_some(local),
        // Removed here.
        (Some(_), None, _) => None,
        (None, local, remote) => local.or(remote),
    };
    // The order is the other side's unless this one added, removed or reordered.
    let untouched = local.iter().map(&id).eq(base.iter().map(&id));
    let (first, then) = if untouched {
        (remote, local)
    } else {
        (local, remote)
    };
    let mut seen = HashSet::new();
    first
        .iter()
        .chain(then)
        .filter(|item| seen.insert(id(item)))
        .filter_map(|item| merged(id(item)))
        .collect()
}

fn merge_studies(base: &ChartStudies, local: &ChartStudies, remote: &ChartStudies) -> ChartStudies {
    ChartStudies {
        indicators: merge_indicators(base.indicators, local.indicators, remote.indicators),
        scripts: merge_by_id(
            &base.scripts,
            &local.scripts,
            &remote.scripts,
            |script| script.id,
            same_script,
            |_| false,
            |b, l, r| if same_script(b, l) { r } else { l }.clone(),
        ),
    }
}

fn merge_config(base: &ChartConfig, local: &ChartConfig, remote: &ChartConfig) -> ChartConfig {
    let market = |c: &ChartConfig| (c.symbol.clone(), c.source);
    let (symbol, source) = pick(&market(base), &market(local), &market(remote));
    ChartConfig {
        id: local.id,
        symbol,
        source,
        timeframe: pick(&base.timeframe, &local.timeframe, &remote.timeframe),
        scale_mode: pick(&base.scale_mode, &local.scale_mode, &remote.scale_mode),
        scale_inverted: pick(
            &base.scale_inverted,
            &local.scale_inverted,
            &remote.scale_inverted,
        ),
        session: pick(&base.session, &local.session, &remote.session),
        appearance: pick(&base.appearance, &local.appearance, &remote.appearance),
        card: pick(&base.card, &local.card, &remote.card),
        overlays: pick(&base.overlays, &local.overlays, &remote.overlays),
        studies: match (&base.studies, &local.studies, &remote.studies) {
            (Some(b), Some(l), Some(r)) => Some(merge_studies(b, l, r)),
            _ => local.studies.clone(),
        },
    }
}

/// Whether the other side's columns and sizes are taken: this one did not rearrange.
fn takes_arrangement(base: &LayoutSnapshot, local: &LayoutSnapshot) -> bool {
    local.columns == base.columns && local.sizes == base.sizes
}

/// `local` with what `remote` changed since `base`. Charts in `keep` were drawn on here.
fn merge(
    base: &LayoutSnapshot,
    local: &LayoutSnapshot,
    remote: &LayoutSnapshot,
    keep: &HashSet<u64>,
) -> LayoutSnapshot {
    let configs = merge_by_id(
        &base.configs,
        &local.configs,
        &remote.configs,
        |config| config.id,
        |a, b| a == b,
        |id| keep.contains(&id),
        merge_config,
    );
    let from = if takes_arrangement(base, local) {
        remote
    } else {
        local
    };
    let mut columns = from.columns.clone();
    let ids: HashSet<u64> = configs.iter().map(|config| config.id).collect();
    let mut placed = HashSet::new();
    for column in &mut columns {
        column.retain(|id| ids.contains(id) && placed.insert(*id));
    }
    columns.retain(|column| !column.is_empty());
    for config in &configs {
        if !placed.contains(&config.id) {
            columns.push(vec![config.id]);
        }
    }
    LayoutSnapshot {
        timeframe: pick(&base.timeframe, &local.timeframe, &remote.timeframe),
        configs,
        columns,
        sizes: from.sizes.clone(),
        sync: pick(&base.sync, &local.sync, &remote.sync),
    }
}

impl ChartWorkspace {
    /// Takes into the live charts, and into what they are compared with, what the open layout's
    /// row changed since this tab last saw it. Writes nothing.
    pub(super) fn merge_stored_structure(&mut self, view: &SavedView) {
        let Some(base) = self.layout.stored.take() else {
            return;
        };
        let stored = snapshot_of(view);
        if stored != base {
            self.reserve_ids(stored.configs.iter().map(|config| config.id));
            self.separate_new_charts(&base, &stored);
            let drawn_on: HashSet<u64> = self
                .charts
                .iter()
                .filter(|chart| {
                    let saved = self.layout.saved_drawings.get(&chart.id);
                    saved.is_some_and(|saved| !chart.stored_drawings_are(saved))
                })
                .map(|chart| chart.id)
                .collect();
            let live = self.layout_snapshot();
            let merged = merge(&base, &live, &stored, &drawn_on);
            if let Some(baseline) = self.layout.baseline.take() {
                self.layout.baseline = Some(merge(&base, &baseline, &stored, &HashSet::new()));
            }
            self.adopt_structure(view, takes_arrangement(&base, &live), &live, merged);
        }
        self.layout.stored = Some(stored);
    }

    /// A chart added here and one added elsewhere under the same id are two charts: the one
    /// stored keeps the id.
    fn separate_new_charts(&mut self, base: &LayoutSnapshot, stored: &LayoutSnapshot) {
        let known: HashSet<u64> = base.configs.iter().map(|config| config.id).collect();
        let live = self.layout_snapshot();
        let taken: Vec<u64> = live
            .configs
            .iter()
            .filter(|config| !known.contains(&config.id))
            .filter(|config| {
                stored
                    .configs
                    .iter()
                    .any(|other| other.id == config.id && other != *config)
            })
            .map(|config| config.id)
            .collect();
        for old in taken {
            let new = self.fresh_id();
            self.forget_chart_references(old);
            if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == old) {
                chart.id = new;
            }
            grid::remove(&mut self.columns, old);
            self.place_in_grid(new);
            if self.focused == Some(old) {
                self.focused = Some(new);
            }
        }
    }

    /// Drops what remembers a chart's old content: undo steps and tools mid-way.
    fn forget_chart_references(&mut self, chart_id: u64) {
        self.history.forget_chart(chart_id);
        self.tools.forget_chart(chart_id);
        self.script_setups.forget_chart(chart_id);
    }

    /// Makes the live tab what `merged` says, taking from the stored row what a fingerprint does
    /// not hold.
    fn adopt_structure(
        &mut self,
        view: &SavedView,
        arrange: bool,
        live: &LayoutSnapshot,
        merged: LayoutSnapshot,
    ) {
        let timeframes: Vec<(u64, _)> = self
            .charts
            .iter()
            .map(|chart| (chart.id, chart.timeframe_in(self.shared_timeframe)))
            .collect();
        let ids: Vec<u64> = merged.configs.iter().map(|config| config.id).collect();
        for gone in live.configs.iter().filter(|c| !ids.contains(&c.id)) {
            self.remove_chart(gone.id);
            self.layout.saved_drawings.remove(&gone.id);
        }
        self.shared_timeframe = merged.timeframe;
        let mut reload = HashSet::new();
        let mut charts = std::mem::take(&mut self.charts);
        for config in &merged.configs {
            let row = view.charts.iter().find(|chart| chart.id == config.id);
            let at = charts.iter().position(|chart| chart.id == config.id);
            let (mut chart, mut changed) = match at {
                Some(at) => (charts.remove(at), false),
                None => (Chart::unfetched(config), true),
            };
            if !live.configs.contains(config) {
                self.forget_chart_references(config.id);
                changed |= chart.adopt(config, row);
            }
            let before = timeframes.iter().find(|(id, _)| *id == config.id);
            let shown = chart.timeframe_in(self.shared_timeframe);
            if changed || before.is_some_and(|(_, before)| *before != shown) {
                chart.fetch_again();
                reload.insert(chart.id);
            }
            self.charts.push(chart);
        }
        if arrange {
            let stored: Vec<u64> = view.charts.iter().map(|chart| chart.id).collect();
            self.columns = grid::resolved(view.columns.as_deref(), &stored, &mut self.next_id);
        }
        let placed: Vec<u64> = self
            .columns
            .iter()
            .flat_map(|column| column.chart_ids().to_vec())
            .collect();
        for gone in placed.iter().filter(|id| !ids.contains(id)) {
            grid::remove(&mut self.columns, *gone);
        }
        for missing in ids.iter().filter(|id| !placed.contains(id)) {
            self.place_in_grid(*missing);
        }
        if self.focused.is_none_or(|id| !ids.contains(&id)) {
            self.focused = ids.first().copied();
        }
        if self.sync != merged.sync {
            self.sync = merged.sync;
            self.sync_hub.reset();
        }
        self.reconcile_selection();
        for chart_id in reload {
            self.replay.rebase_on_new_bars(Some(chart_id));
        }
        self.link_state.series_changed();
        self.follow_shared_drawings();
        self.take_library_scripts();
    }
}
