//! The drawings of one chart: what is on screen for its market, and the sets of the markets it
//! showed before.
//!
//! [`ChartDrawings`] reads as one list, bottom first: the chart's own drawings of the market and
//! the shared ones it shows ([`crate::workspace::drawing::shared`]), so everything that draws,
//! selects, edits or lists drawings need not tell them apart. Nothing changes the list from
//! outside: every write is one of the methods here, and says what it changed of the shared ones.

use super::Chart;
use crate::model::drawings::layers::{self, Layer};
use crate::model::drawings::market::MarketDrawings;
use crate::model::drawings::own;
use crate::model::drawings::patch::{DrawingPatch, Renumbered};
use crate::model::drawings::synced::{FIRST_ID, Reach, SyncedDrawing};
use crate::model::drawings::{apply_commands, moved_by};
use crate::model::{Drawing, DrawingCommand};
use crate::workspace::drawing::is_ruler;
use degenview_market_core::InstrumentId;
use std::collections::{HashMap, HashSet};

/// Whether a drawing is shared between charts, which its id says.
pub(in crate::workspace) fn is_shared(drawing: &Drawing) -> bool {
    drawing.stored_id() >= FIRST_ID
}

/// Where a shared drawing belongs. Not in which layout: a chart only shows those of the tab's.
#[derive(Clone, Debug)]
struct Place {
    reach: Reach,
    market: String,
    z: i64,
}

/// What an edit changed of the shared drawings, for the workspace to publish.
#[derive(Debug, Default, PartialEq)]
pub(in crate::workspace) struct SharedChanges {
    pub put: Vec<SyncedDrawing>,
    pub remove: Vec<u64>,
    /// The stacking numbers that changed, for the undo step.
    pub renumbered: Renumbered,
}

impl SharedChanges {
    pub(in crate::workspace) fn is_empty(&self) -> bool {
        self.put.is_empty() && self.remove.is_empty()
    }
}

/// See the [module](self).
#[derive(Debug)]
pub(in crate::workspace) struct ChartDrawings {
    /// The drawings of the market on screen, bottom first.
    shown: Vec<Drawing>,
    /// The chart's own drawings of the markets it showed before, by market key.
    parked: MarketDrawings,
    /// The next id an own drawing takes, of whichever market ([`own::new_id`]).
    next_id: u64,
    /// Every shared drawing the chart has shown, so an undo can put one back where it was.
    places: HashMap<u64, Place>,
    /// The tab's layout, which is the one a drawing shared within a layout belongs to.
    layout: u64,
    /// How far a drawing made here is shared; `None` keeps it the chart's own.
    new_reach: Option<Reach>,
    /// The id the next shared drawing made here takes.
    next_shared: u64,
    /// What the shared drawings on screen were last read from, to read them only when it changes.
    pub(in crate::workspace) fed: Option<(u64, String, Option<u64>)>,
    /// The drawings of script panes whose script is off the chart now, by the script's instance
    /// id, oldest first. A drawing goes with its script, as on TradingView, but an undo that
    /// brings the script back (the same instance id) brings them back too. Never saved.
    buried: Vec<(u64, Vec<(String, Drawing)>)>,
}

/// How many removed scripts' drawings are kept for an undo: as many as the undo history holds.
const BURIED_LIMIT: usize = 64;

impl std::ops::Deref for ChartDrawings {
    type Target = [Drawing];

    fn deref(&self) -> &[Drawing] {
        &self.shown
    }
}

impl Default for ChartDrawings {
    fn default() -> Self {
        Self {
            shown: Vec::new(),
            parked: MarketDrawings::default(),
            next_id: own::new_id(),
            places: HashMap::new(),
            layout: 0,
            new_reach: None,
            next_shared: SyncedDrawing::new_id(),
            fed: None,
            buried: Vec::new(),
        }
    }
}

impl ChartDrawings {
    /// The first id the next drawing made here may take.
    pub(in crate::workspace) fn next_id(&self) -> u64 {
        match self.new_reach {
            Some(_) => self.next_shared,
            None => self.next_id,
        }
    }

    /// The id the next drawing of the chart's own takes, however new ones are shared.
    pub(in crate::workspace) fn own_next_id(&self) -> u64 {
        self.next_id
    }

    /// Takes every id below `next` as used: if the one on offer is among them, another is drawn.
    pub(in crate::workspace) fn reserve_ids(&mut self, next: u64) {
        if next <= FIRST_ID {
            if next > self.next_id {
                self.next_id = own::new_id();
            }
        } else if next > self.next_shared {
            self.next_shared = SyncedDrawing::new_id();
        }
    }

    /// The tab's layout, and how far a drawing made from now on is shared.
    pub(in crate::workspace) fn share_as(&mut self, layout: u64, new_reach: Option<Reach>) {
        self.layout = layout;
        self.new_reach = new_reach;
    }

    /// Applies a batch of commands to the drawings on screen. `None` when nothing changed.
    pub(in crate::workspace) fn apply(
        &mut self,
        market: &str,
        commands: Vec<DrawingCommand>,
    ) -> Option<SharedChanges> {
        let before = self.shared_rows();
        let were: HashSet<u64> = self.shown.iter().map(Drawing::stored_id).collect();
        let mut placed = moved_by(&commands, &self.shown);
        apply_commands(&mut self.shown, commands).then(|| {
            share_groups_alike(&mut self.shown);
            let new = self.shown.iter().map(Drawing::stored_id);
            placed.extend(new.filter(|id| !were.contains(id)));
            self.settle(market, before, &placed)
        })
    }

    /// Takes an edit of the drawings on screen back, and returns the step that redoes it; `None`
    /// when nothing of it is left to take back.
    pub(in crate::workspace) fn revert(
        &mut self,
        market: &str,
        step: &DrawingPatch,
    ) -> Option<(DrawingPatch, SharedChanges)> {
        let before = self.shared_rows();
        let inverse = step.revert(&mut self.shown)?;
        // The numbers the edit changed go back, unless changed again since. What comes back keeps
        // the number it had.
        for (id, (was, became)) in step.renumbered() {
            if let Some(place) = self.places.get_mut(id).filter(|place| place.z == *became) {
                place.z = *was;
            }
        }
        let changes = self.settle(market, before, step.moved());
        let inverse = inverse.renumbering(changes.renumbered.clone());
        Some((inverse, changes))
    }

    /// The shared drawings on screen, as rows.
    fn shared_rows(&self) -> Vec<SyncedDrawing> {
        self.shown
            .iter()
            .filter(|drawing| is_shared(drawing))
            .filter_map(|drawing| {
                let id = drawing.stored_id();
                let place = self.places.get(&id)?;
                Some(SyncedDrawing {
                    id,
                    scope: place.reach.scope(self.layout),
                    market: place.market.clone(),
                    z: place.z,
                    drawing: drawing.clone(),
                })
            })
            .collect()
    }

    /// After an edit: places the new shared drawings, numbers the stack so it is read back as it
    /// is now, and says which shared rows changed from `before`.
    fn settle(
        &mut self,
        market: &str,
        before: Vec<SyncedDrawing>,
        placed: &HashSet<u64>,
    ) -> SharedChanges {
        let mut layers = Vec::new();
        for drawing in self.shown.iter_mut().filter(|d| !is_ruler(d)) {
            let shared = is_shared(drawing);
            let z = if shared {
                // The number of a shared drawing is its row's, whatever a copy brought along.
                if let Some(filing) = drawing.filing_mut() {
                    filing.z = None;
                }
                self.places.get(&drawing.stored_id()).map(|place| place.z)
            } else {
                drawing.filing().and_then(|filing| filing.z)
            };
            layers.push(Layer {
                z,
                shared: shared.then(|| drawing.stored_id()),
                placed: placed.contains(&drawing.stored_id()),
                group: drawing
                    .filing()
                    .filter(|_| shared)
                    .and_then(|filing| filing.groups.first())
                    .map(|group| group.id),
            });
        }
        let numbers = layers::number(&layers);
        let new_reach = self.new_reach;
        for (drawing, number) in self.shown.iter_mut().filter(|d| !is_ruler(d)).zip(numbers) {
            if is_shared(drawing) {
                let said = drawing.filing().and_then(|filing| filing.reach);
                let place = self
                    .places
                    .entry(drawing.stored_id())
                    .or_insert_with(|| Place {
                        reach: said.or(new_reach).unwrap_or(Reach::Layout),
                        market: market.to_owned(),
                        z: 0,
                    });
                place.reach = said.unwrap_or(place.reach);
                place.z = number.unwrap_or(place.z);
                if let Some(filing) = drawing.filing_mut() {
                    filing.reach = Some(place.reach);
                }
            } else if let Some(filing) = drawing.filing_mut() {
                filing.z = number;
                filing.reach = None;
            }
        }
        let after = self.shared_rows();
        let renumbered = after
            .iter()
            .filter_map(|row| {
                let was = before.iter().find(|was| was.id == row.id)?.z;
                (was != row.z).then_some((row.id, (was, row.z)))
            })
            .collect();
        SharedChanges {
            renumbered,
            remove: before
                .iter()
                .map(|row| row.id)
                .filter(|id| after.iter().all(|row| row.id != *id))
                .collect(),
            put: after
                .into_iter()
                .filter(|row| !before.contains(row))
                .collect(),
        }
    }

    /// The shared drawings to show now, which replace the ones shown.
    pub(in crate::workspace) fn set_shared<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a SyncedDrawing>,
    ) {
        let shared = rows
            .into_iter()
            .map(|row| {
                let place = Place {
                    reach: row.scope.reach(),
                    market: row.market.clone(),
                    z: row.z,
                };
                self.places.insert(row.id, place);
                let mut drawing = row.drawing.clone();
                if let Some(filing) = drawing.filing_mut() {
                    filing.reach = Some(row.scope.reach());
                }
                (row.z, drawing)
            })
            .collect();
        let (rulers, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shown)
            .into_iter()
            .partition(is_ruler);
        let own = rest.into_iter().filter(|d| !is_shared(d)).collect();
        self.shown = layers::merge(own, shared);
        self.shown.extend(rulers);
    }

    /// Makes the drawings on script panes agree with the scripts on the chart (`live`, their
    /// instance ids). The drawings of a script that is gone leave with it: a ruler is dropped,
    /// the rest are set aside under the script's id. A script that is back (an undo brought it)
    /// gets its drawings back. `market` is the one on screen. Cheap when nothing changed.
    pub(in crate::workspace) fn follow_panes(&mut self, market: &str, live: &[u64]) {
        let gone = |drawing: &Drawing| drawing.pane().is_some_and(|pane| !live.contains(&pane));
        if self.shown.iter().any(gone) || self.parked.all().any(gone) {
            let mut taken: Vec<(String, Drawing)> = Vec::new();
            self.shown.retain(|drawing| {
                if !gone(drawing) {
                    return true;
                }
                if !is_ruler(drawing) {
                    taken.push((market.to_owned(), drawing.clone()));
                }
                false
            });
            for key in self.parked.markets() {
                let mut set = self.parked.take(&key);
                set.retain(|drawing| {
                    if !gone(drawing) {
                        return true;
                    }
                    taken.push((key.clone(), drawing.clone()));
                    false
                });
                self.parked.put(&key, set);
            }
            for (key, drawing) in taken {
                let Some(pane) = drawing.pane() else { continue };
                match self.buried.iter_mut().find(|(id, _)| *id == pane) {
                    Some((_, held)) => held.push((key, drawing)),
                    None => self.buried.push((pane, vec![(key, drawing)])),
                }
            }
            if self.buried.len() > BURIED_LIMIT {
                self.buried.remove(0);
            }
        }
        if self.buried.iter().any(|(pane, _)| live.contains(pane)) {
            let (back, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.buried)
                .into_iter()
                .partition(|(pane, _)| live.contains(pane));
            self.buried = kept;
            for (_, drawings) in back {
                for (key, drawing) in drawings {
                    if key == market {
                        self.shown.push(drawing);
                    } else {
                        let mut set = self.parked.take(&key);
                        set.push(drawing);
                        self.parked.put(&key, set);
                    }
                }
            }
        }
    }

    /// The drawings on screen that are kept: all but the rulers.
    pub(in crate::workspace) fn without_rulers(&self) -> Vec<Drawing> {
        self.shown
            .iter()
            .filter(|drawing| !is_ruler(drawing))
            .cloned()
            .collect()
    }

    /// A ruler is a measurement on screen, not a drawing to keep.
    pub(in crate::workspace) fn drop_rulers(&mut self) {
        self.shown.retain(|drawing| !is_ruler(drawing));
    }

    /// The chart's own drawings on screen.
    fn own(&self) -> Vec<Drawing> {
        self.shown
            .iter()
            .filter(|drawing| !is_ruler(drawing) && !is_shared(drawing))
            .cloned()
            .collect()
    }

    /// Everything of the chart's own, market by market, rulers left out. `market` is the one on
    /// screen.
    fn stored(&self, market: &str) -> MarketDrawings {
        let mut all = self.parked.clone();
        all.put(market, self.own());
        all
    }

    /// Whether [`Self::stored`] would give `saved`, without building it: asked every frame.
    fn stored_is(&self, market: &str, saved: &MarketDrawings) -> bool {
        let shown = self
            .shown
            .iter()
            .filter(|drawing| !is_ruler(drawing) && !is_shared(drawing));
        let waiting = saved.sets().filter(|(key, _)| *key != market);
        shown.eq(saved.get(market)) && self.parked.sets().eq(waiting)
    }

    /// Replaces every set of the chart's own: the one of `market` goes on screen, the rest wait.
    /// A ruler and the shared drawings on screen stay, and ids already used stay taken.
    fn set_stored(&mut self, market: &str, mut stored: MarketDrawings) {
        if let Some(highest) = stored.highest_id() {
            self.reserve_ids((highest + 1).min(FIRST_ID));
        }
        // The canvas paints this order: it has to be the one the Object tree shows.
        stored.normalize();
        let shared = self
            .shared_rows()
            .into_iter()
            .map(|row| (row.z, row.drawing))
            .collect();
        self.shown.retain(is_ruler);
        let rulers = std::mem::take(&mut self.shown);
        self.shown = layers::merge(stored.take(market), shared);
        self.shown.extend(rulers);
        self.parked = stored;
    }

    /// The market on screen changed from `from` to `to`: keeps the chart's own drawings under the
    /// first and brings back those of the second. The shared ones of the second are read anew. A
    /// ruler measures the market it was drawn on, so it goes.
    fn switch_market(&mut self, from: &str, to: &str) {
        let left = self.own();
        self.shown = self.parked.take(to);
        self.parked.put(from, left);
        self.fed = None;
    }

    /// The list on screen, for tests that set a chart up.
    #[cfg(test)]
    pub(in crate::workspace) fn shown_mut(&mut self) -> &mut Vec<Drawing> {
        &mut self.shown
    }

    /// How many drawings wait for their market to be shown again.
    #[cfg(test)]
    fn parked_count(&self) -> usize {
        self.parked.count()
    }
}

/// A group is shared as one, or a chart showing it would show part of it: the members of a group
/// that differ all become as far shared as its furthest, so none leaves a chart it was on.
fn share_groups_alike(drawings: &mut [Drawing]) {
    let group_of = |drawing: &Drawing| drawing.filing()?.groups.first().map(|group| group.id);
    let reach_of = |drawing: &Drawing| drawing.filing().and_then(|filing| filing.reach);
    let mut furthest: HashMap<u64, Option<Reach>> = HashMap::new();
    for drawing in drawings.iter() {
        if let Some(group) = group_of(drawing) {
            let reach = furthest.entry(group).or_default();
            *reach = (*reach).max(reach_of(drawing));
        }
    }
    for drawing in drawings.iter_mut() {
        let Some(&reach) = group_of(drawing).and_then(|group| furthest.get(&group)) else {
            continue;
        };
        if reach == reach_of(drawing) {
            continue;
        }
        if !is_shared(drawing) {
            *drawing = drawing.clone().with_id(SyncedDrawing::new_id());
        }
        if let Some(filing) = drawing.filing_mut() {
            filing.reach = reach;
        }
    }
}

impl Chart {
    /// What this chart's drawings are filed under: the market it shows now.
    pub(in crate::workspace) fn drawing_market(&self) -> String {
        InstrumentId::new(self.source, &self.symbol).key()
    }

    /// Everything drawn on the chart, market by market, rulers left out: what is saved, and what
    /// a layout is compared with.
    pub(in crate::workspace) fn stored_drawings(&self) -> MarketDrawings {
        self.drawings.stored(&self.drawing_market())
    }

    /// Whether [`Self::stored_drawings`] is `saved`.
    pub(in crate::workspace) fn stored_drawings_are(&self, saved: &MarketDrawings) -> bool {
        self.drawings.stored_is(&self.drawing_market(), saved)
    }

    /// Puts `stored` on the chart: the set of the market it shows becomes the drawings, the rest
    /// wait.
    pub(in crate::workspace) fn set_stored_drawings(&mut self, stored: MarketDrawings) {
        let market = self.drawing_market();
        self.drawings.set_stored(&market, stored);
    }

    /// The chart shows another market than `from`, the key it showed.
    pub(super) fn file_drawings(&mut self, from: &str) {
        let now = self.drawing_market();
        if now != from {
            self.drawings.switch_market(from, &now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ChartDrawings;
    use crate::model::Drawing;
    use crate::model::drawings::market::MarketDrawings;
    use crate::model::drawings::synced::FIRST_ID;
    use crate::model::watchlist::WatchlistInstrument;
    use crate::workspace::test_support::{
        chart_with_drawings, drawing_ids, empty_workspace, rectangle,
    };
    use crate::workspace::{Chart, ChartWorkspace};
    use degenview_market_core::DataSource;
    use eframe::egui;

    fn show(workspace: &mut ChartWorkspace, chart: u64, source: DataSource, symbol: &str) {
        let item = WatchlistInstrument::from_market(source, symbol, symbol);
        workspace.switch_chart(chart, &item, &egui::Context::default());
    }

    fn draw(workspace: &mut ChartWorkspace, chart: u64, id: u64) {
        let chart = workspace.charts.iter_mut().find(|c| c.id == chart).unwrap();
        chart
            .drawings
            .shown_mut()
            .push(rectangle(id, id as i64 * 100));
        chart.drawings.reserve_ids(id + 1);
    }

    fn on_pane(mut drawing: Drawing, pane: u64) -> Drawing {
        drawing.set_pane(Some(pane));
        drawing
    }

    #[test]
    fn the_drawings_of_a_script_pane_leave_with_the_script_and_come_back_with_it() {
        let mut set = ChartDrawings::default();
        set.shown_mut().push(rectangle(1, 100));
        set.shown_mut().push(on_pane(rectangle(2, 200), 9));
        set.parked
            .put("OTHER:MARKET", vec![on_pane(rectangle(3, 300), 9)]);
        let ids = |set: &ChartDrawings| -> Vec<u64> { set.iter().map(Drawing::id).collect() };

        set.follow_panes("BTC", &[9]);
        assert_eq!(ids(&set), [1, 2], "the script is there");

        // The script goes, here and in the market parked: the price drawing stays.
        set.follow_panes("BTC", &[]);
        assert_eq!(ids(&set), [1]);
        assert!(set.parked.get("OTHER:MARKET").is_empty());
        assert!(
            set.stored("BTC")
                .all()
                .all(|drawing| drawing.pane().is_none()),
            "nothing of it is saved"
        );

        // Undoing the script's removal brings it back with its drawings, each to its market.
        set.follow_panes("BTC", &[9]);
        assert_eq!(ids(&set), [1, 2]);
        assert_eq!(set.parked.get("OTHER:MARKET").len(), 1);
    }

    #[test]
    fn a_script_that_never_comes_back_leaves_its_drawings_to_nobody() {
        let mut set = ChartDrawings::default();
        set.shown_mut().push(on_pane(rectangle(2, 200), 9));
        set.follow_panes("BTC", &[]);
        // Another script takes the id of a different one: the buried drawings are not its.
        set.follow_panes("BTC", &[10]);
        assert!(set.iter().next().is_none());
    }

    #[test]
    fn a_chart_keeps_a_set_of_drawings_for_each_market_it_shows() {
        let mut workspace = empty_workspace(1);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);

        show(&mut workspace, chart, DataSource::Binance, "ETHUSDT");
        assert!(
            drawing_ids(&workspace, chart).is_empty(),
            "nothing drawn here yet"
        );
        draw(&mut workspace, chart, 3);

        show(&mut workspace, chart, DataSource::Binance, "BTCUSDT");
        assert_eq!(drawing_ids(&workspace, chart), [1, 2]);
        show(&mut workspace, chart, DataSource::Binance, "ETHUSDT");
        assert_eq!(drawing_ids(&workspace, chart), [3]);
    }

    #[test]
    fn the_same_symbol_on_another_source_is_another_market() {
        let mut workspace = empty_workspace(2);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        show(&mut workspace, chart, DataSource::Okx, "BTC-USDT");
        assert!(drawing_ids(&workspace, chart).is_empty());
        show(&mut workspace, chart, DataSource::Binance, "btcusdt");
        assert_eq!(
            drawing_ids(&workspace, chart),
            [1],
            "the same market, spelled otherwise"
        );
    }

    #[test]
    fn a_drawing_never_takes_an_id_a_parked_set_holds() {
        let mut workspace = empty_workspace(3);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 7]);
        workspace.charts[0].drawings.reserve_ids(8);
        show(&mut workspace, chart, DataSource::Binance, "ETHUSDT");
        assert!(workspace.charts[0].drawings.next_id() >= 8);
        let stored = workspace.charts[0].stored_drawings();
        assert_eq!(stored.highest_id(), Some(7));
    }

    /// A drawing's id names its record in iCloud. Two Macs that hold one layout, or one that
    /// opens it again after a delete, must not give different drawings one id.
    #[test]
    fn a_new_drawing_takes_an_id_no_other_mac_will_take() {
        let open = || {
            let mut saved = MarketDrawings::default();
            saved.put("BINANCE:BTCUSDT", vec![rectangle(3, 0)]);
            let mut set = ChartDrawings::default();
            set.set_stored("BINANCE:BTCUSDT", saved);
            set
        };
        let (mut here, elsewhere) = (open(), open());
        let first = here.next_id();
        assert_ne!(first, elsewhere.next_id());
        assert_ne!(first, open().next_id(), "nor does a deleted one come back");
        assert!(first < FIRST_ID, "it stays the chart's own");

        here.reserve_ids(first + 1);
        let second = here.next_id();
        assert!(second != first && second < FIRST_ID);
    }

    #[test]
    fn showing_the_market_it_already_shows_changes_no_drawing() {
        let mut workspace = empty_workspace(4);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        show(&mut workspace, chart, DataSource::Binance, "BTCUSDT");
        assert_eq!(drawing_ids(&workspace, chart), [1, 2]);
        assert_eq!(workspace.charts[0].drawings.parked_count(), 0);
    }

    #[test]
    fn a_ruler_stays_on_the_market_it_measured() {
        let mut workspace = empty_workspace(5);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        workspace.charts[0]
            .drawings
            .shown_mut()
            .push(Drawing::Ruler {
                id: 9,
                a: crate::model::Anchor {
                    time_ms: 0,
                    price: 1.0,
                },
                b: crate::model::Anchor {
                    time_ms: 10,
                    price: 2.0,
                },
                pane: None,
            });
        show(&mut workspace, chart, DataSource::Binance, "ETHUSDT");
        show(&mut workspace, chart, DataSource::Binance, "BTCUSDT");
        assert_eq!(drawing_ids(&workspace, chart), [1]);
    }

    #[test]
    fn the_drawings_of_every_market_are_saved_and_come_back_with_the_chart() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        show(&mut workspace, chart, DataSource::Binance, "ETHUSDT");
        draw(&mut workspace, chart, 3);

        let saved = workspace.persisted().charts.remove(0);
        assert_eq!(saved.drawings.count(), 3);
        let reopened = Chart::restored(saved, workspace.shared_timeframe, &ctx);
        assert_eq!(
            reopened
                .drawings
                .iter()
                .map(Drawing::id)
                .collect::<Vec<_>>(),
            [3]
        );
        assert!(reopened.drawings.next_id() >= 4);

        let mut workspace = empty_workspace(7);
        workspace.charts.push(reopened);
        let chart = workspace.charts[0].id;
        show(&mut workspace, chart, DataSource::Binance, "BTCUSDT");
        assert_eq!(drawing_ids(&workspace, chart), [1, 2]);
    }

    #[test]
    fn what_refers_to_the_old_market_s_drawings_is_let_go_when_the_market_changes() {
        let mut workspace = empty_workspace(9);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2]);
        let second = chart_with_drawings(&mut workspace, "SOLUSDT", &[1]);
        workspace.tools.select(first, vec![1, 2]);
        workspace.tools.ask_to_remove_all(first);

        show(&mut workspace, second, DataSource::Binance, "ADAUSDT");
        assert_eq!(
            workspace.tools.selected_on(first),
            [1, 2],
            "another chart's is kept"
        );
        assert_eq!(workspace.tools.removal_asked(), Some(first));

        show(&mut workspace, first, DataSource::Binance, "ETHUSDT");
        assert!(workspace.tools.selected_on(first).is_empty());
        assert_eq!(workspace.tools.removal_asked(), None);
    }

    #[test]
    fn two_charts_of_one_market_keep_their_own_drawings() {
        let mut workspace = empty_workspace(8);
        let first = chart_with_drawings(&mut workspace, "BTCUSDT", &[1]);
        let second = chart_with_drawings(&mut workspace, "ETHUSDT", &[1, 2]);
        show(&mut workspace, second, DataSource::Binance, "BTCUSDT");
        assert!(drawing_ids(&workspace, second).is_empty());
        assert_eq!(drawing_ids(&workspace, first), [1]);
    }
}
