//! Loading the preview's saved settings, the bar and range picks the debugger and the Logs tab
//! ask for, what a run can see (its identity and the debugger's feed), the frame's tick and the
//! status text.

use super::{
    APPLY_DELAY, BacktestRange, CANDLE_KEY, MARKET_KEY, PreviewMarket, PreviewState, RANGE_KEY,
    RunIdentity, TIMEFRAME_KEY, YZOOM_KEY, inputs_fingerprint, inputs_path,
};
use crate::i18n::{tr, tr_n};
use crate::model::pine::script::ScriptType;
use crate::pine_studio::inputs::InputsStore;
use crate::store::SharedStore;
use crate::ui::chart::symbol_picker::SymbolPicker;
use crate::ui::{ChartCard, PREVIEW_INSTANCE};
use crate::workspace::StockListings;
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::market::history::OlderHistory;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{Kline, Timeframe};
use degenview_pine::compiler::program::InputSchema;
use degenview_pine::inputs::values::InputValues;
use eframe::egui;
use serde::Serialize;
use std::time::{Duration, Instant};

#[cfg(test)]
use degenview_market_core::DataSource;
#[cfg(test)]
use degenview_pine::compiler::program::InputValue;

impl PreviewState {
    /// Dresses the preview chart in the look new charts get (the app's unless the user chose a
    /// template), so it matches the charts beside it, and again whenever that choice or the
    /// template changes. Only the colours and the canvas: the preview keeps its own chart type.
    pub(super) fn follow_default_look(&mut self) {
        let Some(shared) = &self.shared else {
            return;
        };
        let chosen = degenview_market_core::lock::lock(shared).default_chart_template_cached();
        if self
            .followed_look
            .as_ref()
            .is_some_and(|seen| std::sync::Arc::ptr_eq(seen, &chosen))
        {
            return;
        }
        let look = chosen.look.unwrap_or_default();
        self.card.apply_template(
            &look,
            crate::model::chart::template::ApplyScope::ColorsAndCanvas,
        );
        self.followed_look = Some(chosen);
    }

    pub fn load(shared: &SharedStore) -> Self {
        let read = |f: &dyn Fn(&crate::store::Store) -> Option<PreviewMarket>| {
            shared.lock().ok().and_then(|store| f(&store))
        };
        let market = read(&|s| s.setting::<PreviewMarket>(MARKET_KEY))
            .filter(|m| m.source.takes_indicators())
            .unwrap_or_else(PreviewMarket::default_market);
        let (timeframe, candles, y_zoom) = shared
            .lock()
            .map(|store| {
                (
                    store
                        .setting::<Timeframe>(TIMEFRAME_KEY)
                        .unwrap_or(Timeframe::DAY_1),
                    store.setting::<usize>(CANDLE_KEY),
                    store.setting::<f64>(YZOOM_KEY),
                )
            })
            .unwrap_or_else(|_| (Timeframe::DAY_1, None, None));
        let mut card = ChartCard::default();
        // A script preview has no price-scale menu: its scale is always plain.
        card.set_scale_menu(false);
        card.set_preview();
        if let Some(count) = candles {
            card.set_visible_candles(count);
        }
        if let Some(zoom) = y_zoom.filter(|z| z.is_finite()) {
            card.set_y_zoom(zoom.clamp(0.25, 20.0));
        }
        let saved_zoom = (card.visible_candles(), card.y_zoom());
        let range = shared
            .lock()
            .ok()
            .and_then(|store| store.setting::<BacktestRange>(RANGE_KEY))
            .unwrap_or_default();
        Self {
            shared: Some(shared.clone()),
            market,
            timeframe,
            candles: Vec::new(),
            candles_fingerprint: crate::host::pine::chart::candles_fingerprint(&[]),
            loading: false,
            error: None,
            inbox: None,
            last_fetch: None,
            asked_restated: 0,
            candles_restated: 0,
            asked_feed: 0,
            candles_feed: None,
            fetched_for: None,
            range,
            older: OlderHistory::default(),
            backfill: None,
            card,
            followed_look: None,
            script_id: None,
            script_type: None,
            latest_source: None,
            changed_at: None,
            applied_source: None,
            stale: false,
            compile_failed: false,
            drawn_this_frame: false,
            market_picker: SymbolPicker::new(shared.clone()),
            saved_zoom,
            script_title: None,
            input_schema: InputSchema::default(),
            input_values: InputValues::new(),
            inputs_store: InputsStore::open(inputs_path()),
            inputs_dirty_at: None,
            picking_bar: false,
            picked_bar: None,
            picking_range: false,
            picked_range: None,
            crosshair: None,
            settings: None,
            listings: StockListings::default(),
        }
    }

    /// Waits for a click on a candle of the chart, in the debugger's colours.
    pub fn begin_bar_pick(&mut self) {
        // One "click a candle" at a time.
        self.picking_range = false;
        self.picking_bar = true;
        self.picked_bar = None;
        self.card.set_pick_kind(crate::ui::PickKind::StopAtBar);
    }

    /// What a click on a candle does, without the chart: the same end state.
    #[cfg(test)]
    pub(crate) fn pick_for_test(&mut self, open_time_ms: i64) {
        self.picked_bar = Some(open_time_ms);
        self.cancel_bar_pick();
    }

    pub fn cancel_bar_pick(&mut self) {
        self.picking_bar = false;
        self.card.set_pick_kind(crate::ui::PickKind::default());
    }

    pub fn is_picking_bar(&self) -> bool {
        self.picking_bar
    }

    /// Waits for a drag over the bars of the chart, whose log messages the Logs tab then lists.
    pub fn begin_range_pick(&mut self) {
        self.picking_bar = false;
        self.picking_range = true;
        self.picked_range = None;
        self.card.set_pick_kind(crate::ui::PickKind::LogsRange);
    }

    pub fn cancel_range_pick(&mut self) {
        self.picking_range = false;
        self.card.set_pick_kind(crate::ui::PickKind::default());
    }

    pub fn is_picking_range(&self) -> bool {
        self.picking_range
    }

    /// The bars dragged over since the last call: the open times of the first and the last.
    pub fn take_picked_range(&mut self) -> Option<(i64, i64)> {
        self.picked_range.take()
    }

    /// What the Logs tab lists, to show as a band over those bars.
    pub fn set_logs_range(&mut self, range: Option<(i64, i64)>) {
        self.card.set_logs_range(range);
    }

    /// What a drag over bars does, without the chart: the same end state.
    #[cfg(test)]
    pub(crate) fn pick_range_for_test(&mut self, from_ms: i64, to_ms: i64) {
        self.picked_range = Some((from_ms, to_ms));
        self.cancel_range_pick();
    }

    /// The candle clicked since the last call, as its open time in milliseconds.
    pub fn take_picked_bar(&mut self) -> Option<i64> {
        self.picked_bar.take()
    }

    /// Stands in for the candles the preview would fetch.
    #[cfg(test)]
    pub(crate) fn set_candles_for_test(&mut self, candles: Vec<Kline>) {
        self.set_candles(candles);
    }

    /// Replaces the candles, keeping their fingerprint with them.
    pub(super) fn set_candles(&mut self, candles: Vec<Kline>) {
        self.candles_fingerprint = crate::host::pine::chart::candles_fingerprint(&candles);
        self.candles = candles;
    }

    /// What the chart's bars are, cheaply: how many, and the first and last open times.
    pub fn bar_key(&self) -> Option<(usize, i64, i64)> {
        Some((
            self.candles.len(),
            self.candles.first()?.open_time,
            self.candles.last()?.open_time,
        ))
    }

    /// Sets one input value as if the person had typed it.
    #[cfg(test)]
    pub fn set_input_for_test(&mut self, name: &str, value: InputValue) {
        self.input_values.insert(name.to_owned(), value);
    }

    /// Switches to the same symbol on another data source, leaving the candles as they were.
    #[cfg(test)]
    pub(crate) fn select_source_for_test(&mut self, source: DataSource) {
        let candles = self.candles.clone();
        self.select_market(PreviewMarket {
            ticker: self.market.ticker.clone(),
            source,
        });
        self.set_candles(candles);
    }

    #[cfg(test)]
    pub(crate) fn set_visible_candles_for_test(&mut self, count: usize) {
        self.card.set_visible_candles(count);
    }

    /// What a profile of `source` has to be of, besides the text, to be current now. The visible
    /// range and the chart's colours are part of it only for a script that reads them, as for the
    /// chart's own runs.
    pub fn run_identity(&self, source: &str, now_ms: i64) -> RunIdentity {
        use std::hash::{Hash, Hasher};
        let mut market = std::collections::hash_map::DefaultHasher::new();
        self.market.ticker.hash(&mut market);
        self.market.source.hash(&mut market);
        self.timeframe.label().hash(&mut market);
        RunIdentity {
            candles: self.candles_fingerprint,
            last_is_closed: crate::host::pine::chart::last_candle_is_closed(
                &self.candles,
                self.market.source.market_time_ms(
                    &self.market.ticker,
                    SessionMode::Regular,
                    now_ms,
                ),
            ),
            market: market.finish(),
            theme: crate::host::pine::chart::reads_chart_colors(source)
                .then(|| self.card.script_theme()),
            inputs: inputs_fingerprint(&self.input_values),
            visible_range: crate::host::pine::chart::reads_visible_range(source)
                .then(|| self.card.visible_open_range(&self.candles))
                .flatten(),
        }
    }

    /// The calendar the chart's bars follow.
    pub fn bar_calendar(&self) -> Calendar {
        let market = &self.market;
        let grid = market
            .source
            .session_grid(&market.ticker, SessionMode::Regular);
        Calendar {
            grid,
            timeframe: self.timeframe,
        }
    }

    /// The open times of the chart's bars, oldest first.
    pub fn bar_open_times(&self) -> Vec<i64> {
        self.candles.iter().map(|bar| bar.open_time).collect()
    }

    /// The bars the preview chart shows, as a debugging session receives them: frozen, with the
    /// symbol and inputs the script runs on now. `None` until the chart has candles.
    pub fn debug_feed(&self, now_ms: i64) -> Option<crate::pine_studio::debug::DebugFeed> {
        if self.candles.is_empty() {
            return None;
        }
        Some(crate::pine_studio::debug::DebugFeed {
            bars: self.candles.clone(),
            symbol: ChartCard::pine_symbol_info(&self.market.ticker, self.market.source),
            inputs: self.input_values.clone(),
            now_ms,
            visible_range: self.card.visible_open_range(&self.candles),
            theme: self.card.script_theme(),
            timeframe: Some(self.timeframe),
            label: format!("{} · {}", self.market.ticker, self.timeframe.label()),
        })
    }

    /// Points the preview at another script; its source arrives through `source_changed`.
    pub fn script_changed(&mut self, id: &str) {
        if self.script_id.as_deref() == Some(id) {
            return;
        }
        self.script_id = Some(id.to_owned());
        self.latest_source = None;
        self.changed_at = None;
        self.applied_source = None;
        self.stale = false;
        self.compile_failed = false;
        self.card.set_pine_source(None);
        self.settings = None;
        self.flush_inputs();
        self.input_schema = InputSchema::default();
        self.input_values = self.inputs_store.inputs(id);
        self.card.set_pine_inputs(self.input_values.clone());
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        self.receive_candles();
        self.receive_older();
        // Persist the scroll zoom and price zoom once they settle.
        let zoom = (self.card.visible_candles(), self.card.y_zoom());
        if zoom != self.saved_zoom {
            self.saved_zoom = zoom;
            self.save(CANDLE_KEY, &zoom.0);
            self.save(YZOOM_KEY, &zoom.1);
        }
        if self.changed_at.is_some() {
            ctx.request_repaint_after(APPLY_DELAY);
        }
        if self
            .inputs_dirty_at
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(500))
        {
            self.flush_inputs();
        } else if self.inputs_dirty_at.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.drawn_this_frame = false;
    }

    pub(super) fn save<T: Serialize>(&self, key: &str, value: &T) {
        if let Some(shared) = &self.shared
            && let Ok(store) = shared.lock()
        {
            let _ = store.set_setting(key, value);
        }
    }

    pub fn status_text(&self) -> String {
        if self.script_type == Some(ScriptType::Library) {
            return tr!("Libraries export functions — they don't draw on a chart.").to_owned();
        }
        if self.runtime_error().is_some() {
            return if self.card.has_valid_pine_output() {
                tr!("Runtime failed — last valid output remains active").to_owned()
            } else {
                tr!("Runtime failed").to_owned()
            };
        }
        if self.compile_failed {
            return if self.applied_source.is_some() {
                tr!("Compile failed — last valid output remains active").to_owned()
            } else {
                tr!("Compile failed").to_owned()
            };
        }
        let Some(applied) = &self.applied_source else {
            return tr!("No script applied").to_owned();
        };
        if self.evaluating() {
            return tr!("Evaluating…").to_owned();
        }
        let _ = applied;
        let title = self.title_hint();
        let bars = self.candles.len();
        if self.candles.is_empty() {
            tr_n!(
                bars,
                "Applied {title} · {count} bar",
                "Applied {title} · {count} bars",
                title = title
            )
        } else {
            tr_n!(
                bars,
                "Applied {title} · {count} bar · live",
                "Applied {title} · {count} bars · live",
                title = title
            )
        }
    }

    /// Whether the applied script has no result to show yet: the candles are still coming, or its
    /// run has been going on long enough to say so (`ChartCard::pine_busy`).
    fn evaluating(&self) -> bool {
        self.applied_source.is_some()
            && ((self.loading && self.candles.is_empty())
                || self.card.pine_busy(PREVIEW_INSTANCE, Instant::now()))
    }

    /// Whether the status bar shows its busy indicator: exactly while it reads "Evaluating…".
    pub fn is_busy(&self) -> bool {
        self.script_type != Some(ScriptType::Library)
            && self.runtime_error().is_none()
            && !self.compile_failed
            && self.evaluating()
    }

    fn title_hint(&self) -> String {
        self.script_title.clone().unwrap_or_default()
    }
}
