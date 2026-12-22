//! `checkpoint`, `rewind` and `release` for a whole `RuntimeState` and the request sites inside it.
//! They destructure their struct completely, so a new field does not compile until it is placed:
//! marked in place when it grows with the chart, copied when it does not.

use std::sync::Arc;

use super::Log;
use super::outputs::{Marked, mark_all, restore_all};
use crate::builtins::ta;
use crate::outputs::{
    ArrowOutput, BoxOutput, CandleOutput, ColorOutput, FillOutput, HorizontalLine, LabelOutput,
    LineOutput, LinefillOutput, MarkerOutput, PlotOutput, PolylineOutput,
};
use crate::runtime::collection_history::HistoricalReads;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::reclaim::Schedule;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::{AlertEvent, RuntimeState, SecuritySite};
use crate::runtime::value::RuntimeValue;
use crate::strategy::broker::Broker;
use degenview_market_core::Kline;

/// What a checkpoint copies of a `RuntimeState`: what the script bounds (its names, its drawing
/// limits, the alert cap) and, of what grows with the chart, only the part that does not (an
/// output's settings, the broker without its trade list), with the series' lengths.
#[derive(Clone, Debug)]
pub struct StateMark {
    variables: FastMap<String, RuntimeValue>,
    local_history_bar: FastMap<String, i64>,
    expression_values: FastMap<String, RuntimeValue>,
    once_finished: Vec<usize>,
    detached_copies: Vec<usize>,
    historical: HistoricalReads,
    plots: Marked<PlotOutput>,
    hlines: FastMap<usize, HorizontalLine>,
    markers: Marked<MarkerOutput>,
    arrows: Marked<ArrowOutput>,
    backgrounds: Marked<ColorOutput>,
    bar_colors: Marked<ColorOutput>,
    fills: Marked<FillOutput>,
    lines: FastMap<usize, LineOutput>,
    labels: FastMap<usize, LabelOutput>,
    boxes: FastMap<usize, BoxOutput>,
    linefills: FastMap<usize, LinefillOutput>,
    polylines: FastMap<usize, PolylineOutput>,
    candles: Marked<CandleOutput>,
    alerts: Vec<AlertEvent>,
    broker: Broker,
    next_reference: usize,
    /// Handles are numbered again after a rewind, so what was weighed goes back with them.
    sweep: Schedule,
    bar_index: i64,
    instructions: usize,
}

impl RuntimeState {
    /// Marks the state so `rewind` can put it back as it is now.
    /// The last handle given out before the oldest checkpoint: a higher one names something made
    /// since, which taking the checkpoints back would lose.
    pub fn committed_reference(&self) -> usize {
        self.marks
            .first()
            .map_or(self.next_reference, |mark| mark.next_reference)
    }

    pub fn checkpoint(&mut self) {
        let Self {
            variables,
            histories,
            local_history_bar,
            expression_values,
            ta_states,
            // Stays drawn when the bar is taken back, as on TradingView.
            random: _,
            once_finished,
            plots,
            hlines,
            markers,
            arrows,
            backgrounds,
            bar_colors,
            fills,
            arrays,
            maps,
            matrices,
            instances,
            securities,
            lines,
            labels,
            boxes,
            linefills,
            polylines,
            tables,
            deleted_tables,
            candles,
            alerts,
            broker,
            next_reference,
            detached_copies,
            historical,
            sweep,
            bar_index,
            instructions,
            marks,
        } = self;
        histories.values_mut().for_each(Log::checkpoint);
        ta_states.values_mut().for_each(ta::State::checkpoint);
        securities.values_mut().for_each(SecuritySite::checkpoint);
        arrays.checkpoint();
        maps.checkpoint();
        matrices.checkpoint();
        instances.checkpoint();
        tables.checkpoint();
        deleted_tables.checkpoint();
        marks.push(StateMark {
            variables: variables.clone(),
            local_history_bar: local_history_bar.clone(),
            expression_values: expression_values.clone(),
            once_finished: once_finished.clone(),
            plots: mark_all(plots),
            hlines: hlines.clone(),
            markers: mark_all(markers),
            arrows: mark_all(arrows),
            backgrounds: mark_all(backgrounds),
            bar_colors: mark_all(bar_colors),
            fills: mark_all(fills),
            lines: lines.clone(),
            labels: labels.clone(),
            boxes: boxes.clone(),
            linefills: linefills.clone(),
            polylines: polylines.clone(),
            candles: mark_all(candles),
            alerts: alerts.clone(),
            broker: broker.checkpoint(),
            next_reference: *next_reference,
            detached_copies: detached_copies.clone(),
            historical: historical.clone(),
            sweep: *sweep,
            bar_index: *bar_index,
            instructions: *instructions,
        });
    }

    /// Keeps what happened since the newest `checkpoint` and drops its mark.
    pub fn release(&mut self) {
        if self.marks.pop().is_none() {
            return;
        }
        self.histories.values_mut().for_each(Log::release);
        self.ta_states.values_mut().for_each(ta::State::release);
        self.securities.values_mut().for_each(SecuritySite::release);
        self.arrays.release();
        self.maps.release();
        self.matrices.release();
        self.instances.release();
        self.tables.release();
        self.deleted_tables.release();
        self.broker.release();
    }

    /// Puts the state back as the newest `checkpoint` found it; false when there is none.
    pub fn rewind(&mut self) -> bool {
        let Some(mark) = self.marks.pop() else {
            return false;
        };
        let StateMark {
            variables,
            local_history_bar,
            expression_values,
            once_finished,
            plots,
            hlines,
            markers,
            arrows,
            backgrounds,
            bar_colors,
            fills,
            lines,
            labels,
            boxes,
            linefills,
            polylines,
            candles,
            alerts,
            broker,
            next_reference,
            detached_copies,
            historical,
            sweep,
            bar_index,
            instructions,
        } = mark;
        self.histories.retain(|_, history| history.rewind());
        self.ta_states.retain(|_, state| state.rewind());
        self.securities.retain(|_, site| site.rewind());
        self.arrays.rewind();
        self.maps.rewind();
        self.matrices.rewind();
        self.instances.rewind();
        self.tables.rewind();
        self.deleted_tables.rewind();
        self.variables = variables;
        self.local_history_bar = local_history_bar;
        self.expression_values = expression_values;
        self.once_finished = once_finished;
        restore_all(&mut self.plots, plots);
        self.hlines = hlines;
        restore_all(&mut self.markers, markers);
        restore_all(&mut self.arrows, arrows);
        restore_all(&mut self.backgrounds, backgrounds);
        restore_all(&mut self.bar_colors, bar_colors);
        restore_all(&mut self.fills, fills);
        self.lines = lines;
        self.labels = labels;
        self.boxes = boxes;
        self.linefills = linefills;
        self.polylines = polylines;
        restore_all(&mut self.candles, candles);
        self.alerts = alerts;
        self.broker.rewind(broker);
        self.next_reference = next_reference;
        self.detached_copies = detached_copies;
        self.historical = historical;
        self.sweep = sweep;
        self.bar_index = bar_index;
        self.instructions = instructions;
        true
    }
}

/// What a checkpoint copies of a request site; its state and candles are marked in place.
#[derive(Clone, Debug)]
pub struct SiteMark {
    bucket: Option<i64>,
    accumulated: Option<Kline>,
    has_pending_bars: bool,
    is_warmed_up: bool,
    completed_through: Option<i64>,
    window_start: Option<i64>,
    first_candle: Option<Kline>,
    ahead: Option<(i64, SiteValue)>,
    known: Option<Arc<Vec<Kline>>>,
    last_result: SiteValue,
    processed_bar: Option<i64>,
    bar_result: SiteValue,
}

impl SecuritySite {
    /// Marks the site, one a request inside a throw-away evaluation may complete candles on.
    fn checkpoint(&mut self) {
        let Self {
            bucket,
            accumulated,
            has_pending_bars,
            is_warmed_up,
            completed_through,
            window_start,
            first_candle,
            ahead,
            known,
            state,
            bars,
            last_result,
            processed_bar,
            bar_result,
            marks,
        } = self;
        state.checkpoint();
        bars.checkpoint();
        marks.push(SiteMark {
            bucket: *bucket,
            accumulated: accumulated.clone(),
            has_pending_bars: *has_pending_bars,
            is_warmed_up: *is_warmed_up,
            completed_through: *completed_through,
            window_start: *window_start,
            first_candle: first_candle.clone(),
            ahead: ahead.clone(),
            known: known.clone(),
            last_result: last_result.clone(),
            processed_bar: *processed_bar,
            bar_result: bar_result.clone(),
        });
    }

    fn release(&mut self) {
        if self.marks.pop().is_none() {
            return;
        }
        self.state.release();
        self.bars.release();
    }

    fn rewind(&mut self) -> bool {
        let Some(mark) = self.marks.pop() else {
            return false;
        };
        let SiteMark {
            bucket,
            accumulated,
            has_pending_bars,
            is_warmed_up,
            completed_through,
            window_start,
            first_candle,
            ahead,
            known,
            last_result,
            processed_bar,
            bar_result,
        } = mark;
        self.state.rewind();
        self.bars.rewind();
        self.bucket = bucket;
        self.accumulated = accumulated;
        self.has_pending_bars = has_pending_bars;
        self.is_warmed_up = is_warmed_up;
        self.completed_through = completed_through;
        self.window_start = window_start;
        self.first_candle = first_candle;
        self.ahead = ahead;
        self.known = known;
        self.last_result = last_result;
        self.processed_bar = processed_bar;
        self.bar_result = bar_result;
        true
    }
}
