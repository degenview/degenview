//! Running bars: a history replay, one bar or tick at a time, a script that fails on one, and
//! the output the run leaves.

use super::{Hooks, RunError, Session};
use crate::compiler::program::{BarEvent, BarPhase, ScriptType, VisualOutput};
use crate::outputs::drawings;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::state::AlertEvent;
#[cfg(any(test, feature = "test-support"))]
use crate::runtime::support::RuntimeResult;
use crate::runtime::types::{BarFlags, RuntimeContext};
use crate::{Diagnostic, DiagnosticCategory, SourceRange};
use degenview_market_core::Kline;

impl Session {
    /// Runs `bars` as history and returns the output. Tests read a whole run through this; the
    /// app loads history and reads the output separately.
    #[cfg(any(test, feature = "test-support"))]
    pub fn evaluate(&mut self, bars: &[Kline]) -> Result<RuntimeResult, RunError> {
        let states = self.load_history(bars, None, None)?;
        Ok(RuntimeResult {
            output: self.output(),
            bar_states: states,
        })
    }

    /// Loads `bars` as the chart's history. `live` is the live bar that follows the history, when
    /// there is one, as it stands now: it is not run here, but a request that looks ahead reads the
    /// period it is in with it, and its open is its real time, never `last open + the chart's length`
    /// (a calendar bar is not a fixed number of seconds long). `seed` is the chart's bar length, as the app
    /// measures it on its newest bar.
    pub fn load_history(
        &mut self,
        bars: &[Kline],
        live: Option<&Kline>,
        seed: Option<f64>,
    ) -> Result<Vec<BarFlags>, RunError> {
        if let Some(refusal) = self.refusal() {
            return Err(RunError::Script(refusal));
        }
        let live_open = live.map(|bar| bar.open_time);
        let precedes_live_bar = live_open.is_some();
        self.reset(None);
        self.start_deadline();
        self.infer_mintick(bars);
        if let Some(seed) = seed.filter(|s| *s > 0.0) {
            // The seed is the newest bar's length: the live bar's when one follows.
            let newest = live_open.or_else(|| bars.last().map(|last| last.open_time));
            self.bar_seconds =
                newest.map_or(seed, |open| crate::time::bucket::nominal_length(open, seed));
        }
        if let Some(known) = self.known_bar_seconds() {
            self.bar_seconds = known;
        } else if bars.len() > 1 {
            let previous = bars[bars.len() - 2].open_time;
            self.bar_seconds = crate::time::bucket::nominal_length(
                previous,
                (bars[bars.len() - 1].open_time - previous) as f64 / 1000.0,
            );
        }
        self.last_bar_index = bars.len() as i64 - 1 + (precedes_live_bar as i64);
        self.last_bar_time = live_open.or_else(|| bars.last().map(|bar| bar.open_time));
        self.first_bar_time = bars.first().map(|bar| bar.open_time).or(live_open);
        if self.keeps_series_bars {
            self.bar_opens = bars.iter().map(|bar| bar.open_time).collect();
            // The live bar that follows the history is the chart's newest, though it has not run.
            if precedes_live_bar && let Some(live) = self.last_bar_time {
                self.bar_opens.push(live);
            }
        }
        self.known_bars = self
            .keeps_known_bars
            .then(|| std::sync::Arc::new(bars.iter().chain(live).cloned().collect()));
        self.history_close = bars.last().map(|bar| {
            (
                self.bucket_end_of(bar.open_time),
                self.now_ms.filter(|_| precedes_live_bar),
            )
        });
        self.history_end = self.history_end_for(self.symbol.data_delay_ms);
        self.bulk_replay = true;
        let mut failed_bar = 0;
        let result = self.replay_history(bars, bars.len(), precedes_live_bar, &mut failed_bar);
        self.bulk_replay = false;
        if result.is_ok() {
            self.reclaim.collect_all(&mut self.working);
        }
        if matches!(result, Err(RunError::Script(_))) && self.halted.is_some() {
            self.settle_failed_replay(bars, failed_bar, precedes_live_bar);
        }
        self.deadline_at = None;
        result
    }

    /// Where the chart bar opening at `open_time` ends, as the chart's buckets are cut.
    fn bucket_end_of(&self, open_time: i64) -> i64 {
        let (grid, seconds) = (self.symbol.grid, self.bar_seconds);
        crate::time::bucket::end(
            grid,
            crate::time::bucket::start(grid, open_time, seconds),
            seconds,
        )
    }

    /// Runs the first `upto` of `bars` as history. `failed_bar` ends up as the index of the bar that
    /// failed, or of the last one run.
    fn replay_history(
        &mut self,
        bars: &[Kline],
        upto: usize,
        precedes_live_bar: bool,
        failed_bar: &mut usize,
    ) -> Result<Vec<BarFlags>, RunError> {
        let mut states = Vec::with_capacity(upto);
        for (index, bar) in bars[..upto].iter().enumerate() {
            *failed_bar = index;
            self.check_interruption()?;
            let is_last_history = index == bars.len() - 1;
            self.next_bar_time = match bars.get(index + 1) {
                Some(next) => Some(next.open_time),
                None => self.last_bar_time.filter(|_| precedes_live_bar),
            };
            let flags = self.execute(
                BarEvent {
                    candle: bar.clone(),
                    phase: BarPhase::Historical,
                },
                is_last_history && !precedes_live_bar,
                Some(is_last_history),
            )?;
            states.push(flags);
        }
        self.next_bar_time = None;
        Ok(states)
    }

    /// A history replay failed on `failed_bar`, which left `working` half run: its labels, drawings,
    /// alerts and fills are in it, and the state before the bar was never kept (copying it before
    /// every bar would slow every run). Run the bars before it again to get that state back. Nothing
    /// watches this second run: no breakpoint stops in it and the logs, which already hold what the
    /// failing bar wrote, are left alone.
    ///
    /// Those bars already ran within the evaluation's deadline, so running them again is not held to
    /// it (each bar still has a deadline of its own): cut short, it would leave another half-run
    /// bar. Should one of them fail all the same (the script may read the clock, or the provider
    /// answer differently), the history ends before that one instead.
    pub(super) fn settle_failed_replay(
        &mut self,
        bars: &[Kline],
        failed_bar: usize,
        precedes_live_bar: bool,
    ) {
        // The error to report is the first run's, whatever the later ones do.
        let Some(error) = self.halted.take() else {
            return;
        };
        let hooks = self.hooks.take();
        let logs = std::mem::take(&mut self.logs);
        self.deadline_at = None;
        self.bulk_replay = true;
        let mut upto = failed_bar;
        loop {
            self.restart_state();
            let mut reached = 0;
            // A cancelled run leaves no state, and nothing is waiting for what it made.
            let _ = self.replay_history(bars, upto, precedes_live_bar, &mut reached);
            if self.halted.is_none() {
                break;
            }
            upto = reached;
        }
        self.bulk_replay = false;
        self.hooks = hooks;
        self.logs = logs;
        self.halted = Some(error);
    }

    pub fn inferred_mintick(bars: &[Kline]) -> f64 {
        let mut decimals = 0i32;
        for bar in bars.iter().rev().take(200) {
            for price in [bar.open, bar.high, bar.low, bar.close] {
                if !price.is_finite() {
                    continue;
                }
                while decimals < 8 {
                    let scaled = price * 10f64.powi(decimals);
                    if (scaled - scaled.round()).abs() <= (1e-6f64).max(scaled.abs() * 1e-12) {
                        break;
                    }
                    decimals += 1;
                }
            }
        }
        10f64.powi(-decimals)
    }

    /// Recompute `mintick` from the bars when the caller did not supply one. `load_history` runs
    /// this before its execute loop; the host's `run_script`/`run_script_alerts` call it directly
    /// because they drive `execute` themselves.
    pub fn infer_mintick(&mut self, bars: &[Kline]) {
        if self.supplied_mintick.is_none() {
            self.mintick = Self::inferred_mintick(bars);
        }
    }

    /// Why the script may not run on this market at all: a strategy, whose orders are filled at
    /// the series' values, on a series whose values are no price.
    fn refusal(&self) -> Option<Diagnostic> {
        (self.program.declaration.strategy.is_some() && !self.symbol.simulates_orders).then(|| {
            Diagnostic::error(
                "PINE4045",
                DiagnosticCategory::Runtime,
                format!(
                    "A strategy cannot run on {}: its values are not prices. Run it on a price \
                     series and read this one with request.security(), or set what the series \
                     measures to Price in Settings ▸ Custom Sources.",
                    self.symbol.ticker_id
                ),
                SourceRange::default(),
            )
        })
    }

    /// Whether the script failed and stays stopped until the session is reset.
    pub fn is_halted(&self) -> bool {
        self.halted.is_some()
    }

    #[allow(clippy::result_large_err)]
    pub fn execute(
        &mut self,
        event: BarEvent,
        is_last: bool,
        is_last_history: Option<bool>,
    ) -> Result<BarFlags, RunError> {
        // A script that failed stays stopped: later bars do not run it (TradingView halts it too).
        if let Some(error) = &self.halted {
            return Err(RunError::Script(error.clone()));
        }
        if let Some(refusal) = self.refusal() {
            return Err(RunError::Script(refusal));
        }
        let owns_deadline = self.deadline_at.is_none();
        if owns_deadline {
            self.start_deadline();
        }
        let hooked = self.hooks.is_some();
        let realtime = event.phase.is_realtime();
        if hooked {
            // A bar that is cancelled or out of time before it starts is not a measured bar:
            // `execute_bar` would fail on its first line, after the recorder had opened it.
            if let Err(error) = self.check_interruption() {
                if owns_deadline {
                    self.deadline_at = None;
                }
                return Err(error);
            }
            self.hook_begin_bar();
        }
        let result = self.execute_bar(event, is_last, is_last_history);
        if hooked {
            let outcome = match &result {
                Ok(_) => crate::profile::BarOutcome::Completed,
                Err(RunError::Rejection) => crate::profile::BarOutcome::Skipped,
                Err(_) => crate::profile::BarOutcome::Cut,
            };
            self.hook_end_bar(outcome, realtime);
        }
        if owns_deadline {
            self.deadline_at = None;
        }
        result
    }

    fn execute_bar(
        &mut self,
        event: BarEvent,
        is_last: bool,
        is_last_history: Option<bool>,
    ) -> Result<BarFlags, RunError> {
        self.check_interruption()?;
        let open_time = event.candle.open_time;
        if let Some(committed_time) = self.last_committed_open_time
            && open_time <= committed_time
        {
            return Err(RunError::Rejection);
        }
        if let Some(previous) = self.last_open_time
            && open_time < previous
        {
            return Err(RunError::Rejection);
        }
        let is_new = Some(open_time) != self.last_open_time;
        if is_new {
            self.intrabar.clear();
            self.intrabar_objects.clear();
            self.once_per_bar_ledger.clear();
        }
        self.emitted_alerts.clear();
        if is_new
            && self.known_bar_seconds().is_none()
            && let Some(previous) = self.last_open_time
        {
            self.bar_seconds = crate::time::bucket::nominal_length(
                previous,
                (open_time - previous) as f64 / 1000.0,
            );
        }
        let confirmed = event.phase.is_confirmed();
        let realtime = event.phase.is_realtime();
        // Every bar starts from the confirmed ones: what an unconfirmed tick did is taken back.
        let replaying = matches!(event.phase, BarPhase::Historical);
        self.discard_uncommitted();
        // Marked so it can be taken back in turn: a tick, which the next one replaces, and a bar
        // run on its own, whose failure must leave the bars before it. `load_history` settles a
        // failed replay by running it again instead.
        if !(replaying && self.bulk_replay) {
            self.working.checkpoint();
            self.uncommitted = true;
        }
        self.close_last_brick(open_time);
        self.working.bar_index += 1;
        if self.keeps_series_bars && self.bar_opens.last().is_none_or(|last| open_time > *last) {
            self.bar_opens.push(open_time);
        }
        if self.working.bar_index >= self.last_bar_index {
            self.last_bar_index = self.working.bar_index;
            self.last_bar_time = Some(open_time);
        }
        // A history bar that arrives after the load (a bar replay step) is history too: the loaded
        // history now ends where it does. `load_history` has already set where its own bars end.
        if replaying && !self.bulk_replay {
            let end = self.bucket_end_of(open_time);
            self.history_close = self.history_close.map(|(loaded, at)| (loaded.max(end), at));
            self.history_end = self.history_end_for(self.symbol.data_delay_ms);
        }
        self.working.instructions = 0;
        let times = self.bar_times(open_time);
        self.logs
            .begin_bar(times, self.working.bar_index, realtime, confirmed);
        let chart_bar_index = self.working.bar_index;
        if let Some(Hooks::Debug(debug)) = self.hooks.as_deref_mut() {
            debug.begin_bar(chart_bar_index);
        }
        // The last handle of the confirmed bars: what is numbered after it, this bar made.
        self.slice_claims.enter_bar(self.working.next_reference);
        if !is_new {
            for (key, value) in self.intrabar.clone() {
                self.working.variables.insert(key, value);
            }
            self.restore_intrabar_objects();
            self.slice_claims.resumed(self.working.next_reference);
        }
        let flags = BarFlags {
            is_first: self.working.bar_index == 0,
            is_last,
            is_history: !realtime,
            is_realtime: realtime,
            is_new,
            is_confirmed: confirmed,
            is_last_confirmed_history: !realtime && (is_last_history.unwrap_or(is_last)),
        };
        let candle = event.candle;
        let mut context = RuntimeContext::new(candle.clone(), flags);
        context.time = times.opens_ms;
        if self.is_strategy() {
            self.working.broker.process(
                candle.clone(),
                context.time,
                self.working.bar_index as usize,
                self.mintick,
            );
        }
        let statements = std::mem::take(&mut self.program.statements);
        let outcome = self.run(&statements, &mut context);
        self.program.statements = statements;
        if let Err(error) = outcome {
            if error.category == DiagnosticCategory::Cancellation {
                // A run somebody stopped is not a failure of the script. Its state is a partial bar,
                // so a replay starts over; anything else just drops it with the next tick.
                if replaying {
                    self.working = self.fresh_state();
                    self.uncommitted = false;
                }
            } else {
                self.halt(&error);
            }
            return Err(RunError::Script(error));
        }
        if self.is_strategy() {
            self.finish_strategy_bar(candle.clone());
        }
        if !confirmed {
            self.mark_parted_slices();
            self.capture_intrabar_objects();
        }
        if confirmed {
            if self.keeps_series_bars {
                self.series_bars.push(crate::runtime::state::LoggedBar {
                    bar: candle.clone(),
                    seconds: self.bar_seconds,
                });
            }
            let builtins = self.read_history_builtins(&mut context);
            self.commit_histories(candle, context.time, builtins);
            if self.uncommitted {
                self.working.release();
                self.uncommitted = false;
            }
            // After the release: a checkpointed state is never swept.
            self.reclaim.collect(&mut self.working);
            self.intrabar.clear();
            self.intrabar_objects.clear();
            self.drop_closed_carried(open_time);
            self.last_committed_open_time = Some(open_time);
        }
        self.last_open_time = Some(open_time);
        Ok(flags)
    }

    /// Stops the script on `error` and goes back to the state before the failing bar, so the output
    /// keeps the bars before it in every category. A bar of a history replay is not marked and
    /// stays half run until `settle_failed_replay` runs the history again.
    fn halt(&mut self, error: &Diagnostic) {
        self.discard_uncommitted();
        self.halted = Some(error.clone());
    }

    /// Takes back the bar that was not confirmed, if there is one.
    fn discard_uncommitted(&mut self) {
        if std::mem::take(&mut self.uncommitted) {
            self.working.rewind();
        }
    }

    fn is_strategy(&self) -> bool {
        self.program.declaration.script_type == ScriptType::Strategy
    }

    /// When the bar `candle` ends, or how far into it the market has got. A stock's day, week or
    /// month ends with its last session, wherever its provider stamps it. A constructed bar that is
    /// not confirmed closes at no set time, so nothing past its open is known.
    fn reached(&self, candle: &Kline) -> i64 {
        if candle.close_time >= degenview_bars::synthetic::UNCONFIRMED_CLOSE_TIME {
            return candle.open_time;
        }
        let end = self
            .stock_calendar()
            .and_then(|calendar| calendar.closes_at(candle.open_time))
            .unwrap_or(candle.close_time + 1);
        self.now_ms.map_or(end, |now| {
            end.min(self.symbol.market_time_ms(now).max(candle.open_time))
        })
    }

    fn finish_strategy_bar(&mut self, candle: Kline) {
        let close = candle.close;
        let until = self.reached(&candle);
        let candle_for_risk = candle.clone();
        let bar_index = self.working.bar_index as usize;
        // Immediate closes go first, also where every market order fills at the close.
        self.working
            .broker
            .fill_immediate_closes(candle.clone(), bar_index, self.mintick);
        if self
            .program
            .declaration
            .strategy
            .as_ref()
            .is_some_and(|s| s.process_orders_on_close)
        {
            self.working
                .broker
                .fill_orders_at_close(candle, bar_index, self.mintick);
        }
        self.working.broker.record_equity(close, until);
        self.working
            .broker
            .check_risk(&candle_for_risk, bar_index, self.mintick);
    }

    pub fn emit(&mut self, alert: AlertEvent) {
        self.emitted_alerts.push(alert);
    }

    pub fn output(&self) -> VisualOutput {
        let w = &self.working;
        let linefills: Vec<_> = w
            .linefills
            .values()
            .filter(|lf| w.lines.contains_key(&lf.line1) && w.lines.contains_key(&lf.line2))
            .cloned()
            .collect();
        let bar_count = (w.bar_index + 1) as usize;
        let mut output = VisualOutput {
            overlay: self.program.declaration.overlay,
            bar_count,
            calendar: self.calendar(),
            plots: sorted_by_id(&w.plots)
                .into_iter()
                .map(crate::outputs::PlotOutput::shifted)
                .collect(),
            hlines: sorted_by_id(&w.hlines),
            markers: sorted_by_id(&w.markers)
                .into_iter()
                .map(crate::outputs::MarkerOutput::finished)
                .collect(),
            arrows: sorted_by_id(&w.arrows)
                .into_iter()
                .map(crate::outputs::ArrowOutput::finished)
                .collect(),
            backgrounds: sorted_by_id(&w.backgrounds)
                .into_iter()
                .map(crate::outputs::ColorOutput::finished)
                .collect(),
            bar_colors: sorted_by_id(&w.bar_colors)
                .into_iter()
                .map(crate::outputs::ColorOutput::finished_bar_colors)
                .collect(),
            fills: sorted_by_id(&w.fills)
                .into_iter()
                .map(|fill| {
                    let offset = match fill.anchors {
                        crate::outputs::FillAnchors::Plots(a, b) => {
                            let offset = |id| w.plots.values().find(|plot| plot.id == id);
                            offset(a)
                                .zip(offset(b))
                                .map_or(0, |(a, b)| a.offset.min(b.offset))
                        }
                        crate::outputs::FillAnchors::Hlines(..) => 0,
                    };
                    crate::outputs::FillOutput {
                        constant: self.program.constant_fills.contains(&fill.id),
                        ..fill
                    }
                    .shifted(offset)
                })
                .collect(),
            lines: sorted_by_id(&w.lines),
            labels: sorted_by_id(&w.labels),
            boxes: sorted_by_id(&w.boxes),
            linefills: {
                let mut v: Vec<_> = linefills.into_iter().collect();
                v.sort_by_key(|lf| lf.id);
                v
            },
            polylines: sorted_by_id(&w.polylines),
            tables: sorted_by_id(&w.tables),
            candles: sorted_by_id(&w.candles)
                .into_iter()
                .map(crate::outputs::CandleOutput::finished)
                .collect(),
            alerts: w.alerts.clone(),
            strategy: if self.is_strategy() {
                Some(crate::strategy::StrategyReport {
                    chart: self.symbol.chart,
                    ..w.broker.report()
                })
            } else {
                None
            },
            // An overlay goes behind the candles unless it says otherwise, as TradingView's do;
            // the user can still send any script's visuals to the front or the back.
            behind_chart: self.program.declaration.overlay
                && self.program.declaration.behind_chart.unwrap_or(true),
            scale_none: self.program.declaration.scale_none,
            format: self.program.declaration.format.clone(),
            precision: self.program.declaration.precision,
        };
        // A bar that has not closed is in no history yet.
        let recorded = w.histories.get("time").map_or(0, |times| times.len());
        let forming = (w.bar_index + 1) as usize > recorded;
        let stamps = self
            .first_bar_time
            .zip(self.last_open_time)
            .map(|(first, newest)| {
                if self.runs_on_bricks() {
                    // No calendar counts from a brick's stamp: it is found by its `time`.
                    (self.bar_opens(first), self.bar_opens(newest))
                } else {
                    (first, newest)
                }
            });
        drawings::place_by_time(
            &mut output,
            w,
            stamps,
            forming,
            self.calendar(),
            self.bar_seconds,
        );
        output
    }
}

fn sorted_by_id<T: Clone>(map: &FastMap<usize, T>) -> Vec<T> {
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_key(|(id, _)| **id);
    entries.into_iter().map(|(_, v)| v.clone()).collect()
}
