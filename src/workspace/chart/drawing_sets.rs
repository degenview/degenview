//! The drawings of one chart: the set of the market on screen and the sets of the markets it
//! showed before.
//!
//! [`ChartDrawings`] reads as the list of the market on screen, so everything that draws, selects,
//! edits or lists drawings sees that market's alone. The sets of the other markets wait and come
//! back when the chart shows them again. Nothing changes the list from outside: every write is one
//! of the methods here.

use super::Chart;
use crate::model::drawings::market::MarketDrawings;
use crate::model::drawings::{apply_commands, groups};
use crate::model::{Drawing, DrawingCommand};
use crate::workspace::drawing::is_ruler;
use degenview_market_core::InstrumentId;

/// See the [module](self).
#[derive(Debug)]
pub(in crate::workspace) struct ChartDrawings {
    /// The drawings of the market on screen, bottom first.
    shown: Vec<Drawing>,
    /// The drawings of the markets the chart showed before, by market key.
    parked: MarketDrawings,
    /// The next id a drawing takes: one counter for every market, ids being unique per chart.
    next_id: u64,
}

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
            next_id: 1,
        }
    }
}

impl ChartDrawings {
    /// The first id no drawing of this chart has had.
    pub(in crate::workspace) fn next_id(&self) -> u64 {
        self.next_id
    }

    /// Takes every id below `next` as used. The counter never goes back.
    pub(in crate::workspace) fn reserve_ids(&mut self, next: u64) {
        self.next_id = self.next_id.max(next);
    }

    /// Applies a batch of commands to the drawings on screen. Whether anything changed.
    pub(in crate::workspace) fn apply(&mut self, commands: Vec<DrawingCommand>) -> bool {
        apply_commands(&mut self.shown, commands)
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

    /// Puts `drawings` on screen as an undo or redo does, and returns the ones kept that they
    /// replace. Going back is an edit like any other: what it makes of the groups is the newest,
    /// so a computer that has the undone claim does not redo it.
    pub(in crate::workspace) fn put_back(&mut self, drawings: Vec<Drawing>) -> Vec<Drawing> {
        let was = groups::claims(&self.shown);
        let replaced = std::mem::replace(&mut self.shown, drawings);
        groups::supersede(&was, &mut self.shown);
        replaced.into_iter().filter(|d| !is_ruler(d)).collect()
    }

    /// Everything drawn on the chart, market by market, rulers left out. `market` is the one on
    /// screen.
    fn stored(&self, market: &str) -> MarketDrawings {
        let mut all = self.parked.clone();
        all.put(market, self.without_rulers());
        all
    }

    /// Replaces every set: the one of `market` goes on screen, the rest wait. A ruler on screen
    /// stays, and ids already used stay taken.
    fn set_stored(&mut self, market: &str, mut stored: MarketDrawings) {
        if let Some(highest) = stored.highest_id() {
            self.reserve_ids(highest + 1);
        }
        // The canvas paints this order: it has to be the one the Object tree shows.
        stored.normalize();
        self.shown.retain(is_ruler);
        let mut shown = stored.take(market);
        shown.append(&mut self.shown);
        self.shown = shown;
        self.parked = stored;
    }

    /// The market on screen changed from `from` to `to`: keeps what is drawn under the first and
    /// brings back what was drawn on the second. A ruler measures the market it was drawn on, so
    /// it goes.
    fn switch_market(&mut self, from: &str, to: &str) {
        self.drop_rulers();
        let left = std::mem::replace(&mut self.shown, self.parked.take(to));
        self.parked.put(from, left);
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
    use crate::model::Drawing;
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
