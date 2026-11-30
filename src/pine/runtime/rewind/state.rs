//! `checkpoint` and `rewind` for a whole `RuntimeState` and the request sites inside it. Both
//! destructure their struct completely, so a new field does not compile until it is placed: marked
//! in place when it grows with the chart, copied when it does not.

use std::sync::Arc;

use super::Log;
use crate::pine::builtins::ta;
use crate::pine::outputs::{
    ArrowOutput, BoxOutput, CandleOutput, ColorOutput, FillOutput, HorizontalLine, LabelOutput,
    LineOutput, LinefillOutput, MarkerOutput, PlotOutput, PolylineOutput, TableOutput,
};
use crate::pine::runtime::fast_hash::FastMap;
use crate::pine::runtime::reclaim::Schedule;
use crate::pine::runtime::site_value::SiteValue;
use crate::pine::runtime::state::{AlertEvent, RuntimeState, SecuritySite};
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::strategy::broker::Broker;
use degenview_market_core::Kline;

/// What a checkpoint copies of a `RuntimeState`: what the script bounds (its names, its drawing
/// limits, the alert cap) and what a request's state does not have at all (plots, a broker's
/// trades), never anything with an entry per bar of the request's series.
#[derive(Clone, Debug)]
pub struct StateMark {
    variables: FastMap<String, RuntimeValue>,
    local_history_bar: FastMap<String, i64>,
    expression_values: FastMap<String, RuntimeValue>,
    once_finished: Vec<usize>,
    plots: FastMap<usize, PlotOutput>,
    hlines: FastMap<usize, HorizontalLine>,
    markers: FastMap<usize, MarkerOutput>,
    arrows: FastMap<usize, ArrowOutput>,
    backgrounds: FastMap<usize, ColorOutput>,
    bar_colors: FastMap<usize, ColorOutput>,
    fills: FastMap<usize, FillOutput>,
    lines: FastMap<usize, LineOutput>,
    labels: FastMap<usize, LabelOutput>,
    boxes: FastMap<usize, BoxOutput>,
    linefills: FastMap<usize, LinefillOutput>,
    polylines: FastMap<usize, PolylineOutput>,
    tables: FastMap<usize, TableOutput>,
    candles: FastMap<usize, CandleOutput>,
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
    pub fn checkpoint(&mut self) {
        let Self {
            variables,
            histories,
            local_history_bar,
            expression_values,
            ta_states,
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
            candles,
            alerts,
            broker,
            next_reference,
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
        marks.push(StateMark {
            variables: variables.clone(),
            local_history_bar: local_history_bar.clone(),
            expression_values: expression_values.clone(),
            once_finished: once_finished.clone(),
            plots: plots.clone(),
            hlines: hlines.clone(),
            markers: markers.clone(),
            arrows: arrows.clone(),
            backgrounds: backgrounds.clone(),
            bar_colors: bar_colors.clone(),
            fills: fills.clone(),
            lines: lines.clone(),
            labels: labels.clone(),
            boxes: boxes.clone(),
            linefills: linefills.clone(),
            polylines: polylines.clone(),
            tables: tables.clone(),
            candles: candles.clone(),
            alerts: alerts.clone(),
            broker: broker.clone(),
            next_reference: *next_reference,
            sweep: *sweep,
            bar_index: *bar_index,
            instructions: *instructions,
        });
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
            tables,
            candles,
            alerts,
            broker,
            next_reference,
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
        self.variables = variables;
        self.local_history_bar = local_history_bar;
        self.expression_values = expression_values;
        self.once_finished = once_finished;
        self.plots = plots;
        self.hlines = hlines;
        self.markers = markers;
        self.arrows = arrows;
        self.backgrounds = backgrounds;
        self.bar_colors = bar_colors;
        self.fills = fills;
        self.lines = lines;
        self.labels = labels;
        self.boxes = boxes;
        self.linefills = linefills;
        self.polylines = polylines;
        self.tables = tables;
        self.candles = candles;
        self.alerts = alerts;
        self.broker = broker;
        self.next_reference = next_reference;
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
    completed_candles: usize,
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
            completed_candles,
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
            completed_candles: *completed_candles,
            window_start: *window_start,
            first_candle: first_candle.clone(),
            ahead: ahead.clone(),
            known: known.clone(),
            last_result: last_result.clone(),
            processed_bar: *processed_bar,
            bar_result: bar_result.clone(),
        });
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
            completed_candles,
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
        self.completed_candles = completed_candles;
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
